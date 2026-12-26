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
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use ow_assets::anim_seq::load_anim_set;
use ow_assets::animation::BoundClip;
use ow_assets::gestalt_mesh::AssembledGestaltMesh;
use ow_assets::mesh::read_mesh;
use ow_assets::placement::{HALF_TURN, component_to_world, normalize_axis};
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_assets::skeletal_lods::{
    NativeSkeletalMesh, SkeletalSocket, bind_sequence_by_bone_name, lod0_to_skeletal_mesh,
};
use ow_assets::story_cast::{
    align_root_track_to_bind_convention, extract_material_diffuses_for_skeletal_mesh_from_packages,
    extract_material_normals_for_skeletal_mesh_from_packages,
};
use ow_assets::texture::{GpuTexture, read_texture};
use ow_core::num::{
    atan2_f64, cos_f64, exp_f64, pow_f64, round_half_even, sin_f64, sqrt_f64, trunc_i32_f64,
    trunc_i64_wrap_i32,
};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet};
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, NoArrayTypes, PropEntry, PropValue};
use ow_package::tables::RF_TEMPLATE_MASK;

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
    STORY_ACTOR_SPECULAR_POWER, rgba_to_gpu_texture,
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
/// Maximum cached 3D world pickup mesh templates held by [`WorldPickupMeshLayer`] (**UNVERIFIED**
/// host cache cap).
pub const MAX_WORLD_PICKUP_TEMPLATE_CACHE: usize = 256;
/// Maximum negative-cache entries memorized for failed world pickup decodes (**UNVERIFIED** host
/// cache cap).
pub const MAX_WORLD_PICKUP_FAILED_KEYS: usize = 512;
/// Maximum raw base-Gestalt `NativeSkeletalMesh` entries cached by [`WorldPickupMeshLayer`]
/// (**UNVERIFIED** host cache cap).
pub const MAX_WORLD_PICKUP_GEAR_BASE_CACHE: usize = 64;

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
        if !p.is_file() {
            continue;
        }
        match Package::load(p) {
            Ok(pkg) => pkgs.push(pkg),
            Err(err) => {
                eprintln!(
                    "ow-host(loot_meshes): failed to load map package {}: {err}",
                    p.display()
                );
            }
        }
    }
    if pkgs.is_empty() {
        return DetMap::new();
    }
    let pkg_refs: Vec<&Package> = pkgs.iter().map(Arc::as_ref).collect();
    load_loot_container_templates_from_packages(&pkg_refs, Some(cooked_dir))
}

/// Cooked UE3 actor placement transform for a world loot container (`Location`, full 3D
/// `Rotation(Pitch, Yaw, Roll)`, `DrawScale`, `DrawScale3D`).
///
/// Preserves pitched/rolled terrain and barge placements (such as the tilted `Glacial_P` exit
/// barge deck) that yaw-only world matrices previously flattened into the floor (**UNVERIFIED**
/// against live runtime actor updates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerActorTransform {
    pub location: [f32; 3],
    pub rotation: Rotator,
    pub draw_scale: f32,
    pub draw_scale3d: [f32; 3],
}

impl Default for ContainerActorTransform {
    fn default() -> Self {
        Self {
            location: [0.0; 3],
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0; 3],
        }
    }
}

impl ContainerActorTransform {
    /// Builds a horizontal yaw-only actor transform from `(pos_uu, yaw_rad)`.
    pub fn from_pos_yaw(pos_uu: [f32; 3], yaw_rad: f32) -> Option<Self> {
        if !pos_uu.iter().all(|c| c.is_finite()) || !yaw_rad.is_finite() {
            return None;
        }
        let yaw_units = normalize_axis(trunc_i64_wrap_i32(round_half_even(
            f64::from(yaw_rad) * (HALF_TURN / std::f64::consts::PI),
        )));
        Some(Self {
            location: pos_uu,
            rotation: Rotator::new(0, yaw_units, 0),
            draw_scale: 1.0,
            draw_scale3d: [1.0; 3],
        })
    }

    pub fn is_valid(&self) -> bool {
        self.location.iter().all(|c| c.is_finite())
            && self.draw_scale.is_finite()
            && self.draw_scale != 0.0
            && self.draw_scale3d.iter().all(|c| c.is_finite() && *c != 0.0)
    }

    pub fn to_placement(&self) -> Placement {
        Placement::new(
            self.location,
            self.rotation,
            self.draw_scale,
            self.draw_scale3d,
        )
    }

    pub fn yaw_rad(&self) -> f64 {
        f64::from(normalize_axis(self.rotation.yaw)) * (std::f64::consts::PI / HALF_TURN)
    }
}

/// Cooked UE3 `SkeletalMeshComponent` sub-transform (`Translation`, `Rotation`, `Scale`,
/// `Scale3D`) extracted from an `InteractiveObjectDefinition` or placed actor sub-component
/// (e.g. `BullymongPile` `Translation.Z = +26.75`, `CardboardBox` `Scale = 2.5`; **UNVERIFIED**
/// runtime component override parity).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContainerComponentTransform {
    pub translation: [f32; 3],
    pub rotation: Rotator,
    pub scale: f32,
    pub scale3d: [f32; 3],
}

impl Default for ContainerComponentTransform {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            rotation: Rotator::default(),
            scale: 1.0,
            scale3d: [1.0; 3],
        }
    }
}

impl ContainerComponentTransform {
    pub fn is_valid(&self) -> bool {
        self.translation.iter().all(|c| c.is_finite())
            && self.scale.is_finite()
            && self.scale != 0.0
            && self.scale3d.iter().all(|c| c.is_finite() && *c != 0.0)
    }

    pub fn is_identity(&self) -> bool {
        self.translation.iter().all(|c| c.abs() < 1e-6)
            && normalize_axis(self.rotation.pitch) == 0
            && normalize_axis(self.rotation.yaw) == 0
            && normalize_axis(self.rotation.roll) == 0
            && (self.scale - 1.0).abs() < 1e-6
            && self.scale3d.iter().all(|c| (*c - 1.0).abs() < 1e-6)
    }

    pub fn to_placement(&self) -> Placement {
        Placement::new(self.translation, self.rotation, self.scale, self.scale3d)
    }
}

fn component_placement_with_lift(
    component: &ContainerComponentTransform,
    ground_lift_z_uu: f32,
) -> Option<Placement> {
    if !component.is_valid() || !ground_lift_z_uu.is_finite() {
        return None;
    }
    let mut comp_pl = component.to_placement();
    // Apply bounded anti-z-fighting floor lift along the container's local +Z axis ONLY when the
    // cooked `SkeletalMeshComponent` has no explicit vertical offset (leaving definitions such as
    // `BullymongPile` with `Translation.Z = +26.75` untouched; **UNVERIFIED** host heuristic).
    if ground_lift_z_uu > 0.0 && component.translation[2].abs() < 1e-3 {
        let comp_z_scale = (f64::from(component.scale) * f64::from(component.scale3d[2])).abs();
        let lift = f64::from(ground_lift_z_uu) * comp_z_scale;
        if lift.is_finite() {
            comp_pl.location[2] = (f64::from(comp_pl.location[2]) + lift) as f32;
        }
    }
    Some(comp_pl)
}

/// Composes a loot container's full UE3 world [`Affine`] from its cooked actor placement
/// (`Location`, `Rotation(Pitch, Yaw, Roll)`, `DrawScale`, `DrawScale3D`), its cooked
/// `SkeletalMeshComponent` sub-transform (`Translation`, `Rotation`, `Scale`, `Scale3D`), and an
/// optional bounded flat-bottom `ground_lift_z_uu` along local `+Z`, using exact UE3
/// [`component_to_world`] composition order (`component` first, then `actor`).
pub fn compose_container_world_affine(
    actor: &ContainerActorTransform,
    component: &ContainerComponentTransform,
    ground_lift_z_uu: f32,
) -> Option<Affine> {
    if !actor.is_valid() {
        return None;
    }
    let comp_pl = component_placement_with_lift(component, ground_lift_z_uu)?;
    let actor_pl = actor.to_placement();
    component_to_world(&comp_pl, &actor_pl)
}

/// Composes an attached child actor placement on top of a `Base` parent actor's world transform
/// using UE3 `RelativeLocation`/`RelativeRotation` order (`child` first, then `base`).
pub fn compose_attached_actor_affine(
    child_relative: &ContainerActorTransform,
    base_world: &Affine,
) -> Option<Affine> {
    if !child_relative.is_valid() || !base_world.is_finite() {
        return None;
    }
    let world = child_relative.to_placement().affine()?.then(base_world);
    world.is_finite().then_some(world)
}

fn compose_container_world_affine_from_pos_yaw(
    pos_uu: [f32; 3],
    yaw_rad: f32,
    component: &ContainerComponentTransform,
    ground_lift_z_uu: f32,
) -> Option<Affine> {
    let actor_affine = container_world_affine(pos_uu, yaw_rad)?;
    if component.is_identity() && ground_lift_z_uu <= 0.0 {
        return Some(actor_affine);
    }
    let comp_pl = component_placement_with_lift(component, ground_lift_z_uu)?;
    let world = comp_pl.affine()?.then(&actor_affine);
    world.is_finite().then_some(world)
}

#[derive(Debug, Clone, Copy)]
struct StoredContainerActor {
    actor: ContainerActorTransform,
    resolved_affine: Option<Affine>,
    component_override: Option<ContainerComponentTransform>,
}

const CONTAINER_BUCKET_INV_CELL_UU: f64 = 0.25; // 4 uu spatial bucket cells
const CONTAINER_POS_MATCH_MAX_DIST_SQ_UU: f64 = 0.25; // <= 0.5 uu position match tolerance
const CONTAINER_YAW_MATCH_MAX_RAD: f64 = 0.025; // ~1.43 deg wrapped yaw tolerance

fn container_bucket_key(pos_uu: [f32; 3]) -> Option<[i32; 3]> {
    if !pos_uu.iter().all(|c| c.is_finite()) {
        return None;
    }
    let q = |v: f32| trunc_i32_f64(round_half_even(f64::from(v) * CONTAINER_BUCKET_INV_CELL_UU));
    Some([q(pos_uu[0]), q(pos_uu[1]), q(pos_uu[2])])
}

fn wrapped_angle_diff_rad(a: f64, b: f64) -> f64 {
    let tau = std::f64::consts::TAU;
    let pi = std::f64::consts::PI;
    (a - b + pi).rem_euclid(tau) - pi
}

/// Map-scoped lookup table of cooked full-3D UE3 container actor transforms (`Location`,
/// `Rotation(Pitch, Yaw, Roll)`, `DrawScale`, `DrawScale3D`, optional `Base` attachment chain) and
/// per-archetype `InteractiveObjectDefinition` `SkeletalMeshComponent` transforms (`Translation`,
/// `Rotation`, `Scale`, `Scale3D`).
///
/// Shared identically by [`LootContainerMeshLayer`] (for 3D skeletal mesh, status LED, and cavity
/// backing placement) and [`ContainerSocketPoseTable`] (for perched pickup socket evaluation) so
/// tilted and scaled containers and their tray/shelf pickups stay rigidly aligned (**UNVERIFIED**
/// runtime parity).
#[derive(Debug, Clone, Default)]
pub struct CookedContainerTransformTable {
    actor_buckets: DetMap<[i32; 3], Vec<StoredContainerActor>>,
    component_by_hint: DetMap<LootContainerMeshHint, ContainerComponentTransform>,
    actor_count: usize,
}

impl CookedContainerTransformTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.actor_count == 0 && self.component_by_hint.is_empty()
    }

    pub fn actor_count(&self) -> usize {
        self.actor_count
    }

    pub fn component_count(&self) -> usize {
        self.component_by_hint.len()
    }

    /// Inserts a cooked placed container actor transform into the spatial bucket table.
    pub fn insert_actor_transform(&mut self, actor: ContainerActorTransform) {
        self.insert_actor_record(StoredContainerActor {
            actor,
            resolved_affine: None,
            component_override: None,
        });
    }

    fn insert_actor_record(&mut self, rec: StoredContainerActor) {
        if !rec.actor.is_valid() {
            return;
        }
        let Some(key) = container_bucket_key(rec.actor.location) else {
            return;
        };
        self.actor_buckets.entry(key).or_default().push(rec);
        self.actor_count = self.actor_count.saturating_add(1);
    }

    /// Inserts or replaces the cooked `SkeletalMeshComponent` transform for archetype `hint`.
    pub fn insert_component_transform(
        &mut self,
        hint: LootContainerMeshHint,
        component: ContainerComponentTransform,
    ) {
        if component.is_valid() {
            self.component_by_hint.insert(hint, component);
        }
    }

    /// Returns the cooked `SkeletalMeshComponent` transform for archetype `hint` (identity when
    /// absent).
    pub fn component_transform(&self, hint: LootContainerMeshHint) -> ContainerComponentTransform {
        self.component_by_hint.get(&hint).copied().unwrap_or_default()
    }

    fn find_actor_record(&self, pos_uu: [f32; 3], yaw_rad: f32) -> Option<&StoredContainerActor> {
        if self.actor_count == 0 || !yaw_rad.is_finite() {
            return None;
        }
        let center = container_bucket_key(pos_uu)?;
        let query_yaw = f64::from(yaw_rad);
        let mut best: Option<(f64, f64, bool, &StoredContainerActor)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for dz in -1..=1 {
                    let key = [
                        center[0].saturating_add(dx),
                        center[1].saturating_add(dy),
                        center[2].saturating_add(dz),
                    ];
                    let Some(bucket) = self.actor_buckets.get(&key) else {
                        continue;
                    };
                    for rec in bucket {
                        let ex = f64::from(rec.actor.location[0]) - f64::from(pos_uu[0]);
                        let ey = f64::from(rec.actor.location[1]) - f64::from(pos_uu[1]);
                        let ez = f64::from(rec.actor.location[2]) - f64::from(pos_uu[2]);
                        let d2 = ex * ex + ey * ey + ez * ez;
                        if !d2.is_finite() || d2 > CONTAINER_POS_MATCH_MAX_DIST_SQ_UU {
                            continue;
                        }
                        let dyaw = wrapped_angle_diff_rad(rec.actor.yaw_rad(), query_yaw).abs();
                        if !dyaw.is_finite() || dyaw > CONTAINER_YAW_MATCH_MAX_RAD {
                            continue;
                        }
                        let has_extra = normalize_axis(rec.actor.rotation.pitch) != 0
                            || normalize_axis(rec.actor.rotation.roll) != 0
                            || (rec.actor.draw_scale - 1.0).abs() > 1e-5
                            || rec.actor.draw_scale3d.iter().any(|s| (*s - 1.0).abs() > 1e-5)
                            || rec.resolved_affine.is_some()
                            || rec.component_override.is_some();
                        let better = match best {
                            None => true,
                            Some((bd2, bdyaw, b_extra, _)) => {
                                d2 + 1e-6 < bd2
                                    || ((d2 - bd2).abs() <= 1e-6 && dyaw + 1e-6 < bdyaw)
                                    || ((d2 - bd2).abs() <= 1e-6
                                        && (dyaw - bdyaw).abs() <= 1e-6
                                        && has_extra
                                        && !b_extra)
                            }
                        };
                        if better {
                            best = Some((d2, dyaw, has_extra, rec));
                        }
                    }
                }
            }
        }
        best.map(|(_, _, _, rec)| rec)
    }

    /// Looks up the full cooked UE3 actor placement matching `(pos_uu, yaw_rad)`.
    pub fn find_actor_transform(
        &self,
        pos_uu: [f32; 3],
        yaw_rad: f32,
    ) -> Option<ContainerActorTransform> {
        self.find_actor_record(pos_uu, yaw_rad).map(|r| r.actor)
    }

    /// Resolves the exact composed UE3 world [`Affine`] for a container of archetype `hint` at
    /// `(pos_uu, yaw_rad)` with optional flat-bottom `ground_lift_z_uu`.
    ///
    /// Uses the cooked full-3D actor transform (`Pitch`/`Yaw`/`Roll`/`DrawScale`/`DrawScale3D` +
    /// optional `Base` attachment) and `SkeletalMeshComponent` sub-transform whenever present in
    /// this table, falling back cleanly to `(pos_uu, yaw_rad)` composed with any archetype
    /// component transform.
    pub fn resolve_world_affine(
        &self,
        hint: LootContainerMeshHint,
        pos_uu: [f32; 3],
        yaw_rad: f32,
        ground_lift_z_uu: f32,
    ) -> Option<Affine> {
        if let Some(rec) = self.find_actor_record(pos_uu, yaw_rad) {
            let comp = rec
                .component_override
                .unwrap_or_else(|| self.component_transform(hint));
            if let Some(base_aff) = rec.resolved_affine {
                let comp_pl = component_placement_with_lift(&comp, ground_lift_z_uu)?;
                let world = comp_pl.affine()?.then(&base_aff);
                return world.is_finite().then_some(world);
            }
            return compose_container_world_affine(&rec.actor, &comp, ground_lift_z_uu);
        }
        let comp = self.component_transform(hint);
        compose_container_world_affine_from_pos_yaw(pos_uu, yaw_rad, &comp, ground_lift_z_uu)
    }
}

fn read_prop_vec3_opt(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    };
    Some([axis("X")?, axis("Y")?, axis("Z")?])
}

fn read_prop_rotator_opt(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Int(v)) => *v,
        _ => 0,
    };
    Some(Rotator::new(axis("Pitch"), axis("Yaw"), axis("Roll")))
}

fn read_prop_float_opt(entries: &[PropEntry], name: &str) -> Option<f32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn read_prop_bool_opt(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn read_prop_object_opt(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn read_tagged_with_fallback(pkg: &Package, exp: i32, primary_off: usize) -> Option<Vec<PropEntry>> {
    if let Ok(stream) = props::read_tagged(pkg, exp, primary_off, &NoArrayTypes) {
        return Some(stream.entries);
    }
    if primary_off == 8
        && let Ok(stream) = props::read_tagged(pkg, exp, 16, &NoArrayTypes)
    {
        return Some(stream.entries);
    }
    if primary_off != 4
        && let Ok(stream) = props::read_tagged(pkg, exp, 4, &NoArrayTypes)
    {
        return Some(stream.entries);
    }
    None
}

fn read_component_transform_from_entries(entries: &[PropEntry]) -> Option<ContainerComponentTransform> {
    let comp = ContainerComponentTransform {
        translation: read_prop_vec3_opt(entries, "Translation").unwrap_or([0.0; 3]),
        rotation: read_prop_rotator_opt(entries, "Rotation").unwrap_or_default(),
        scale: read_prop_float_opt(entries, "Scale").unwrap_or(1.0),
        scale3d: read_prop_vec3_opt(entries, "Scale3D").unwrap_or([1.0; 3]),
    };
    comp.is_valid().then_some(comp)
}

fn resolve_actor_base_chain_affine(
    pkg: &Package,
    exp: i32,
    depth: usize,
    visited: &mut DetSet<i32>,
) -> Option<Affine> {
    if depth >= 8 || exp <= 0 || !visited.insert(exp) {
        return None;
    }
    let entries = read_tagged_with_fallback(pkg, exp, 26)?;
    let location_opt = read_prop_vec3_opt(&entries, "Location");
    let rotation_opt = read_prop_rotator_opt(&entries, "Rotation");
    let draw_scale = read_prop_float_opt(&entries, "DrawScale").unwrap_or(1.0);
    let draw_scale3d = read_prop_vec3_opt(&entries, "DrawScale3D").unwrap_or([1.0; 3]);
    let rel_loc = read_prop_vec3_opt(&entries, "RelativeLocation");
    let rel_rot = read_prop_rotator_opt(&entries, "RelativeRotation");
    let base_ref = read_prop_object_opt(&entries, "Base").filter(|&r| r > 0);

    let loc_is_absent_or_zero = location_opt
        .is_none_or(|l| l[0].abs() < 1e-6 && l[1].abs() < 1e-6 && l[2].abs() < 1e-6);
    if let Some(base_exp) = base_ref
        && (rel_loc.is_some() || rel_rot.is_some())
        && loc_is_absent_or_zero
        && let Some(base_aff) = resolve_actor_base_chain_affine(pkg, base_exp, depth + 1, visited)
    {
        let rel_tx = ContainerActorTransform {
            location: rel_loc.unwrap_or([0.0; 3]),
            rotation: rel_rot.unwrap_or_default(),
            draw_scale,
            draw_scale3d,
        };
        return compose_attached_actor_affine(&rel_tx, &base_aff);
    }

    let tx = ContainerActorTransform {
        location: location_opt.unwrap_or([0.0; 3]),
        rotation: rotation_opt.unwrap_or_default(),
        draw_scale,
        draw_scale3d,
    };
    if !tx.is_valid() {
        return None;
    }
    tx.to_placement().affine()
}

fn export_is_under_iodef(pkg: &Package, exp: i32) -> bool {
    let mut cur = exp;
    for _ in 0..5 {
        let Ok(obj) = pkg.object(cur) else {
            return false;
        };
        if obj.outer <= 0 {
            return false;
        }
        cur = obj.outer;
        if let Some(cls) = export_class_leaf(pkg, cur)
            && (cls.eq_ignore_ascii_case("InteractiveObjectDefinition")
                || cls.eq_ignore_ascii_case("WillowInteractiveObjectDefinition")
                || cls.eq_ignore_ascii_case("InteractiveObjectBalanceDefinition"))
        {
            return true;
        }
        if let Ok(path) = pkg.path_of(cur)
            && path.starts_with("TheWorld.PersistentLevel")
        {
            return false;
        }
    }
    false
}

/// Extracts cooked full-3D container actor transforms (`Location`, `Rotation(Pitch, Yaw, Roll)`,
/// `DrawScale`, `DrawScale3D`, optional `Base` attachment chain) and per-archetype
/// `InteractiveObjectDefinition` `SkeletalMeshComponent` transforms (`Translation`, `Rotation`,
/// `Scale`, `Scale3D`) from loaded UE3 map/sublevel packages (**UNVERIFIED** host extraction).
pub fn extract_cooked_container_transforms_from_packages(
    pkgs: &[&Package],
) -> CookedContainerTransformTable {
    let mut table = CookedContainerTransformTable::new();

    // Map each `LootContainerMeshHint`'s cooked `SkeletalMesh` leaves (lowercase) to
    // `(hint, leaf_priority)` where priority `0` is the primary archetype mesh.
    let mut mesh_leaf_to_hints: DetMap<String, Vec<(LootContainerMeshHint, usize)>> = DetMap::new();
    for &hint in LootContainerMeshHint::ALL {
        for (prio, &leaf) in hint.skeletal_mesh_leaves().iter().enumerate() {
            mesh_leaf_to_hints
                .entry(leaf.to_ascii_lowercase())
                .or_default()
                .push((hint, prio));
        }
    }
    let mut best_comp_prio: DetMap<LootContainerMeshHint, (usize, bool)> = DetMap::new();

    for &pkg in pkgs {
        for (zero_idx, entry) in pkg.exports.iter().enumerate() {
            let Ok(exp) = i32::try_from(zero_idx + 1) else {
                break;
            };
            let Some(cls) = export_class_leaf(pkg, exp) else {
                continue;
            };

            // 1. Per-archetype `InteractiveObjectDefinition` `SkeletalMeshComponent` transforms
            //    (e.g. `BullymongPile` `Translation.Z = +26.75`, `CardboardBox` `Scale = 2.5`).
            if cls.eq_ignore_ascii_case("SkeletalMeshComponent") && export_is_under_iodef(pkg, exp) {
                let Some(entries) = read_tagged_with_fallback(pkg, exp, 8) else {
                    continue;
                };
                let Some(mesh_ref) = read_prop_object_opt(&entries, "SkeletalMesh") else {
                    continue;
                };
                let Ok(mesh_path) = pkg.path_of(mesh_ref) else {
                    continue;
                };
                let mesh_leaf = mesh_path
                    .rsplit('.')
                    .next()
                    .unwrap_or(&mesh_path)
                    .to_ascii_lowercase();
                let Some(targets) = mesh_leaf_to_hints.get(&mesh_leaf) else {
                    continue;
                };
                let Some(comp) = read_component_transform_from_entries(&entries) else {
                    continue;
                };
                let non_identity = !comp.is_identity();
                for &(hint, prio) in targets {
                    let replace = match best_comp_prio.get(&hint).copied() {
                        None => true,
                        Some((prev_prio, prev_non_id)) => {
                            prio < prev_prio || (prio == prev_prio && non_identity && !prev_non_id)
                        }
                    };
                    if replace {
                        best_comp_prio.insert(hint, (prio, non_identity));
                        table.insert_component_transform(hint, comp);
                    }
                }
                continue;
            }

            // 2. Placed container actor full 3D transforms (`PopulationOpportunityPoint`,
            //    `WillowInteractiveObject`, `InteractiveObject`, `DynamicSMActor`).
            if (entry.object_flags & RF_TEMPLATE_MASK) != 0 {
                continue;
            }
            let is_opp = cls.eq_ignore_ascii_case("WillowPopulationOpportunityPoint")
                || cls.eq_ignore_ascii_case("PopulationOpportunityPoint");
            let is_wio = cls.eq_ignore_ascii_case("WillowInteractiveObject")
                || cls.eq_ignore_ascii_case("InteractiveObject")
                || cls.eq_ignore_ascii_case("DynamicSMActor");
            if !is_opp && !is_wio {
                continue;
            }
            let Ok(obj_path) = pkg.path_of(exp) else {
                continue;
            };
            if obj_path.split('.').any(|seg| seg.starts_with("Default__")) {
                continue;
            }
            let Some(entries) = read_tagged_with_fallback(pkg, exp, 26) else {
                continue;
            };
            if is_wio && read_prop_bool_opt(&entries, "bHidden") == Some(true) {
                continue;
            }

            let location_opt = read_prop_vec3_opt(&entries, "Location");
            let rotation_opt = read_prop_rotator_opt(&entries, "Rotation");
            let draw_scale = read_prop_float_opt(&entries, "DrawScale").unwrap_or(1.0);
            let draw_scale3d = read_prop_vec3_opt(&entries, "DrawScale3D").unwrap_or([1.0; 3]);
            let rel_loc = read_prop_vec3_opt(&entries, "RelativeLocation");
            let rel_rot = read_prop_rotator_opt(&entries, "RelativeRotation");
            let base_ref = read_prop_object_opt(&entries, "Base").filter(|&r| r > 0);

            let mut resolved_affine: Option<Affine> = None;
            let mut actor = ContainerActorTransform {
                location: location_opt.unwrap_or([0.0; 3]),
                rotation: rotation_opt.unwrap_or_default(),
                draw_scale,
                draw_scale3d,
            };
            let loc_is_absent_or_zero = location_opt
                .is_none_or(|l| l[0].abs() < 1e-6 && l[1].abs() < 1e-6 && l[2].abs() < 1e-6);
            if let Some(base_exp) = base_ref
                && (rel_loc.is_some() || rel_rot.is_some())
                && loc_is_absent_or_zero
            {
                let mut visited = DetSet::new();
                visited.insert(exp);
                if let Some(base_aff) =
                    resolve_actor_base_chain_affine(pkg, base_exp, 1, &mut visited)
                {
                    let rel_tx = ContainerActorTransform {
                        location: rel_loc.unwrap_or([0.0; 3]),
                        rotation: rel_rot.unwrap_or_default(),
                        draw_scale,
                        draw_scale3d,
                    };
                    if let Some(composed) = compose_attached_actor_affine(&rel_tx, &base_aff) {
                        actor.location = [
                            composed.translation[0] as f32,
                            composed.translation[1] as f32,
                            composed.translation[2] as f32,
                        ];
                        let fwd = composed.rows[0];
                        let yaw_rad = atan2_f64(fwd[1], fwd[0]);
                        actor.rotation.yaw = normalize_axis(trunc_i64_wrap_i32(round_half_even(
                            yaw_rad * (HALF_TURN / std::f64::consts::PI),
                        )));
                        resolved_affine = Some(composed);
                    }
                }
            } else if location_opt.is_none() {
                continue;
            }

            let component_override = if is_wio {
                read_prop_object_opt(&entries, "SkeletalMeshComponent")
                    .or_else(|| read_prop_object_opt(&entries, "Mesh"))
                    .filter(|&r| r > 0 && r != exp)
                    .and_then(|comp_exp| read_tagged_with_fallback(pkg, comp_exp, 8))
                    .and_then(|comp_entries| read_component_transform_from_entries(&comp_entries))
                    .filter(|c| !c.is_identity())
            } else {
                None
            };

            if actor.is_valid() {
                table.insert_actor_record(StoredContainerActor {
                    actor,
                    resolved_affine,
                    component_override,
                });
            }
        }
    }

    table
}

fn templates_content_fingerprint(templates: &LoadedLootContainerTemplates) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, v: u64| {
        *h ^= v;
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for (&hint, tmpl) in templates {
        mix(&mut h, (hint as u64).wrapping_add(1));
        mix(&mut h, tmpl.mesh.vertices.len() as u64);
        mix(&mut h, tmpl.mesh.bones.len() as u64);
        mix(&mut h, tmpl.mesh.indices.len() as u64);
        mix(&mut h, tmpl.sockets.len() as u64);
        for v in tmpl.mesh.vertices.iter().take(4) {
            mix(&mut h, u64::from(v.position[0].to_bits()));
            mix(&mut h, u64::from(v.position[1].to_bits()));
            mix(&mut h, u64::from(v.position[2].to_bits()));
        }
        if let Some((_, dur)) = tmpl.open_clip.as_ref() {
            mix(&mut h, u64::from(dur.to_bits()));
        }
    }
    h
}

const COOKED_TRANSFORM_CACHE_CAPACITY: usize = 8;

fn cooked_transform_cache() -> &'static Mutex<Vec<(u64, CookedContainerTransformTable)>> {
    static CACHE: OnceLock<Mutex<Vec<(u64, CookedContainerTransformTable)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Vec::new()))
}

fn store_cached_cooked_transforms(fingerprint: u64, table: CookedContainerTransformTable) {
    if table.is_empty() {
        return;
    }
    if let Ok(mut guard) = cooked_transform_cache().lock() {
        if let Some(pos) = guard.iter().position(|(fp, _)| *fp == fingerprint) {
            guard.remove(pos);
        } else if guard.len() >= COOKED_TRANSFORM_CACHE_CAPACITY {
            guard.remove(0);
        }
        guard.push((fingerprint, table));
    }
}

fn take_cached_cooked_transforms(fingerprint: u64) -> Option<CookedContainerTransformTable> {
    let guard = cooked_transform_cache().lock().ok()?;
    guard
        .iter()
        .rev()
        .find(|(fp, _)| *fp == fingerprint)
        .map(|(_, tbl)| tbl.clone())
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
        let native_mesh = match lod0_to_skeletal_mesh(pkgs[pkg_idx], exp) {
            Ok(m) => m,
            Err(err) => {
                eprintln!(
                    "ow-host(loot_meshes): failed to decode {:?} SkeletalMesh export {}: {err}",
                    hint, exp
                );
                continue;
            }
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
    if !out.is_empty() {
        let cooked_transforms = extract_cooked_container_transforms_from_packages(pkgs);
        if !cooked_transforms.is_empty() {
            store_cached_cooked_transforms(templates_content_fingerprint(&out), cooked_transforms);
        }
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
                let _aligned = align_root_track_to_bind_convention(mesh, &mut bound);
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

        let top_hits = ranked_bones.first().map_or(0, |(_, hits)| hits.len());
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
                hits.first()
                    .and_then(|(p0, _)| {
                        normalize_vec3([p0[0] - c[0], p0[1] - c[1], p0[2] - c[2]])
                    })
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
    // Accumulate bind-pose model-space rotation for each bone so hinge rotations apply around true
    // model-space axes (`+Z` for doors, horizontal hinge for lids) even when 3ds Max / UE3 rigs
    // carry non-identity `-90/+90 deg` bone bind rotations (such as `Skel_StorageLocker`).
    let mut bind_model_rot: Vec<anim_math::Quat> = Vec::with_capacity(skeleton.bone_count());
    for (bone_idx, local) in skeleton.bind.iter().enumerate() {
        let q_model = match skeleton.parents.get(bone_idx).copied().flatten() {
            Some(p) if p < bind_model_rot.len() => {
                anim_math::normalize(anim_math::mul(bind_model_rot[p], local.rotation))
                    .unwrap_or(local.rotation)
            }
            _ => local.rotation,
        };
        bind_model_rot.push(q_model);
    }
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
        let (axis_model, sign) = if is_door {
            let is_right_door = lower.contains("right")
                || lower.starts_with("r_")
                || lower.ends_with("_r");
            ([0.0, 0.0, 1.0], if is_right_door { -1.0 } else { 1.0 })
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
        let parent_model_rot = skeleton
            .parents
            .get(bone_idx)
            .copied()
            .flatten()
            .and_then(|p| bind_model_rot.get(p).copied())
            .unwrap_or([0.0, 0.0, 0.0, 1.0]);
        let axis_parent = anim_math::rotate(anim_math::conjugate(parent_model_rot), axis_model);
        if let Some(delta_q) = axis_angle_quat(axis_parent, sign * angle_rad)
            && let Some(next_q) =
                anim_math::normalize(anim_math::mul(delta_q, locals[bone_idx].rotation))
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
/// returns `(unit_dir, world_length)`, or `None` if degenerate or non-finite.
fn transform_local_dir_and_scale_with_skin(
    world_mat: &Mat4,
    skin_mat: &Mat4,
    local_d: [f32; 3],
) -> Option<([f32; 3], f32)> {
    if !local_d.iter().all(|c| c.is_finite()) {
        return None;
    }
    let skinned = skin_mat.apply([local_d[0], local_d[1], local_d[2], 0.0]);
    let world = world_mat.apply([skinned[0], skinned[1], skinned[2], 0.0]);
    if !world[0].is_finite() || !world[1].is_finite() || !world[2].is_finite() {
        return None;
    }
    let len = sqrt_f64(
        f64::from(world[0]) * f64::from(world[0])
            + f64::from(world[1]) * f64::from(world[1])
            + f64::from(world[2]) * f64::from(world[2]),
    );
    if !(len.is_finite() && len > 1e-6) {
        return None;
    }
    let unit = [
        (f64::from(world[0]) / len) as f32,
        (f64::from(world[1]) / len) as f32,
        (f64::from(world[2]) / len) as f32,
    ];
    let len_f32 = len as f32;
    (unit.iter().all(|c| c.is_finite()) && len_f32.is_finite() && len_f32 > 0.0)
        .then_some((unit, len_f32))
}

/// Transforms a bind-space direction vector `local_d` through `skin_mat` and `world_mat` and
/// unit-normalizes it, returning `None` if degenerate or non-finite.
pub fn transform_local_dir_with_skin(
    world_mat: &Mat4,
    skin_mat: &Mat4,
    local_d: [f32; 3],
) -> Option<[f32; 3]> {
    transform_local_dir_and_scale_with_skin(world_mat, skin_mat, local_d).map(|(dir, _)| dir)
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

fn fallback_interior_shelf_affine(
    hint: LootContainerMeshHint,
    world_affine: &Affine,
    socket_name: &str,
) -> Option<Affine> {
    if !world_affine.is_finite() {
        return None;
    }
    let (local_off, local_yaw_deg, local_pitch_deg) =
        hint.fallback_socket_local_pose(Some(socket_name), 0, 1);
    let ly = f64::from(local_yaw_deg).to_radians();
    let lp = f64::from(local_pitch_deg).to_radians();
    let (sy, cy) = (sin_f64(ly), cos_f64(ly));
    let (sp, cp) = (sin_f64(lp), cos_f64(lp));
    let local_aff = Affine {
        rows: [
            [cp * cy, cp * sy, sp],
            [-sy, cy, 0.0],
            [-sp * cy, -sp * sy, cp],
        ],
        translation: [
            f64::from(local_off[0]),
            f64::from(local_off[1]),
            f64::from(local_off[2]),
        ],
    };
    let composed = local_aff.then(world_affine);
    composed.is_finite().then_some(composed)
}

fn fallback_interior_shelf_pose_affine(
    hint: LootContainerMeshHint,
    world_affine: &Affine,
    socket_name: &str,
) -> Option<([f32; 3], f32, f32)> {
    let composed = fallback_interior_shelf_affine(hint, world_affine, socket_name)?;
    affine_to_world_pose_deg(&composed)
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

fn affine_unit_basis(world: &Affine) -> Option<[[f32; 3]; 3]> {
    if !world.is_finite() {
        return None;
    }
    let norm_row = |r: [f64; 3]| -> Option<[f32; 3]> {
        let len = sqrt_f64(r[0] * r[0] + r[1] * r[1] + r[2] * r[2]);
        if !(len.is_finite() && len > 1e-6) {
            return None;
        }
        let out = [(r[0] / len) as f32, (r[1] / len) as f32, (r[2] / len) as f32];
        out.iter().all(|c| c.is_finite()).then_some(out)
    };
    let x = norm_row(world.rows[0])?;
    let y_raw = norm_row(world.rows[1])?;
    let z_raw = norm_row(world.rows[2])?;
    // Gram-Schmidt orthonormalize while preserving handedness from the cooked socket basis.
    let dot_xy = x[0] * y_raw[0] + x[1] * y_raw[1] + x[2] * y_raw[2];
    let y_orth = [
        y_raw[0] - x[0] * dot_xy,
        y_raw[1] - x[1] * dot_xy,
        y_raw[2] - x[2] * dot_xy,
    ];
    let y = normalize_vec3(y_orth).unwrap_or(y_raw);
    let z_cross = cross_vec3(x, y);
    let z_sign = if dot_vec3(z_cross, z_raw) < 0.0 { -1.0 } else { 1.0 };
    let z = normalize_vec3([
        z_cross[0] * z_sign,
        z_cross[1] * z_sign,
        z_cross[2] * z_sign,
    ])
    .unwrap_or(z_raw);
    Some([x, y, z])
}

fn affine_to_world_pose_and_basis(world: &Affine) -> Option<([f32; 3], f32, f32, [[f32; 3]; 3])> {
    let (pos, yaw_deg, pitch_deg) = affine_to_world_pose_deg(world)?;
    let basis = affine_unit_basis(world)?;
    Some((pos, yaw_deg, pitch_deg, basis))
}

fn eval_socket_affine_on_skeleton_affine(
    hint: LootContainerMeshHint,
    skeleton: &Skeleton,
    sockets: &[SkeletalSocket],
    open_clip: Option<&(BoundClip, f32)>,
    world_affine: &Affine,
    socket_name: &str,
    open_fraction: f32,
) -> Option<Affine> {
    if !world_affine.is_finite() {
        return None;
    }
    let sock = sockets
        .iter()
        .find(|s| s.socket_name.eq_ignore_ascii_case(socket_name))
        .or_else(|| sockets.first());
    let Some(sock) = sock else {
        return fallback_interior_shelf_affine(hint, world_affine, socket_name);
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
    if let Some(world) =
        socket_world_affine(skeleton, &pose, world_affine, &sock.bone_name, &relative)
    {
        return Some(world);
    }
    fallback_interior_shelf_affine(hint, world_affine, socket_name)
}

fn eval_socket_pose_on_skeleton_affine(
    hint: LootContainerMeshHint,
    skeleton: &Skeleton,
    sockets: &[SkeletalSocket],
    open_clip: Option<&(BoundClip, f32)>,
    world_affine: &Affine,
    socket_name: &str,
    open_fraction: f32,
) -> Option<([f32; 3], f32, f32)> {
    let world = eval_socket_affine_on_skeleton_affine(
        hint,
        skeleton,
        sockets,
        open_clip,
        world_affine,
        socket_name,
        open_fraction,
    )?;
    affine_to_world_pose_deg(&world)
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
    eval_socket_pose_on_skeleton_affine(
        hint,
        skeleton,
        sockets,
        open_clip,
        &actor_affine,
        socket_name,
        open_fraction,
    )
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
    cooked_transforms: CookedContainerTransformTable,
}

impl ContainerSocketPoseTable {
    pub fn new() -> Self {
        Self {
            entries: DetMap::new(),
            cooked_transforms: CookedContainerTransformTable::new(),
        }
    }

    pub fn with_cooked_transforms(mut self, transforms: CookedContainerTransformTable) -> Self {
        self.cooked_transforms = transforms;
        self
    }

    pub fn register_cooked_transforms(&mut self, transforms: CookedContainerTransformTable) {
        self.cooked_transforms = transforms;
    }

    pub fn cooked_transforms(&self) -> &CookedContainerTransformTable {
        &self.cooked_transforms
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
        for (&hint, tmpl) in templates {
            if !table.insert_template(tmpl) {
                eprintln!(
                    "ow-host(loot_meshes): skipped invalid container skeleton for {hint:?} when building socket pose table"
                );
            }
        }
        if let Some(cached) = take_cached_cooked_transforms(templates_content_fingerprint(templates)) {
            table.cooked_transforms = cached;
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

    /// Evaluates `actor_world * component_local * bone_open_pose(open_fraction) * socket_local`
    /// using an explicit full 3D [`ContainerActorTransform`] and [`ContainerComponentTransform`],
    /// returning `(world_pos_uu, yaw_deg, pitch_deg)`.
    pub fn evaluate_socket_world_pose_with_transform(
        &self,
        hint: LootContainerMeshHint,
        actor: &ContainerActorTransform,
        component: &ContainerComponentTransform,
        socket_name: &str,
        open_fraction: f32,
    ) -> Option<([f32; 3], f32, f32)> {
        let world_affine = compose_container_world_affine(actor, component, 0.0)?;
        if let Some(entry) = self.entries.get(&hint) {
            eval_socket_pose_on_skeleton_affine(
                hint,
                &entry.skeleton,
                &entry.sockets,
                entry.open_clip.as_ref(),
                &world_affine,
                socket_name,
                open_fraction,
            )
        } else {
            fallback_interior_shelf_pose_affine(hint, &world_affine, socket_name)
        }
    }

    /// Evaluates `actor_world * bone_open_pose(open_fraction) * socket_local` for `socket_name`,
    /// returning `(world_pos_uu, yaw_deg, pitch_deg, orthonormal_basis)` so tilted containers and
    /// rolled/vertical sockets preserve full 3D orientation without gimbal lock (**UNVERIFIED**).
    pub fn evaluate_socket_world_pose_with_basis(
        &self,
        hint: LootContainerMeshHint,
        actor_pos_uu: [f32; 3],
        actor_yaw_rad: f32,
        socket_name: &str,
        open_fraction: f32,
    ) -> Option<([f32; 3], f32, f32, [[f32; 3]; 3])> {
        let world_affine = if self.cooked_transforms.is_empty() {
            container_world_affine(actor_pos_uu, actor_yaw_rad)?
        } else {
            self.cooked_transforms
                .resolve_world_affine(hint, actor_pos_uu, actor_yaw_rad, 0.0)?
        };
        let sock_affine = if let Some(entry) = self.entries.get(&hint) {
            eval_socket_affine_on_skeleton_affine(
                hint,
                &entry.skeleton,
                &entry.sockets,
                entry.open_clip.as_ref(),
                &world_affine,
                socket_name,
                open_fraction,
            )?
        } else {
            fallback_interior_shelf_affine(hint, &world_affine, socket_name)?
        };
        affine_to_world_pose_and_basis(&sock_affine)
    }

    /// Evaluates `actor_world * bone_open_pose(open_fraction) * socket_local` for `socket_name`,
    /// composing full cooked 3D actor rotation/scale and `SkeletalMeshComponent` transforms when
    /// present in [`Self::cooked_transforms`], returning `(world_pos_uu, yaw_deg, pitch_deg)`.
    pub fn evaluate_socket_world_pose(
        &self,
        hint: LootContainerMeshHint,
        actor_pos_uu: [f32; 3],
        actor_yaw_rad: f32,
        socket_name: &str,
        open_fraction: f32,
    ) -> Option<([f32; 3], f32, f32)> {
        self.evaluate_socket_world_pose_with_basis(
            hint,
            actor_pos_uu,
            actor_yaw_rad,
            socket_name,
            open_fraction,
        )
        .map(|(pos, yaw, pitch, _)| (pos, yaw, pitch))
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
        let native_mesh = match lod0_to_skeletal_mesh(pkgs[pkg_idx], exp) {
            Ok(m) => m,
            Err(err) => {
                eprintln!(
                    "ow-host(loot_meshes): failed to decode {:?} SkeletalMesh export {}: {err}",
                    hint, exp
                );
                continue;
            }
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
    table.cooked_transforms = extract_cooked_container_transforms_from_packages(pkgs);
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
        if resolved.is_file() {
            match Package::load(&resolved) {
                Ok(pkg) => pkgs.push(pkg),
                Err(err) => {
                    eprintln!(
                        "ow-host(loot_meshes): failed to load socket-pose package {}: {err}",
                        resolved.display()
                    );
                }
            }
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
    /// Cooked full-3D UE3 actor transforms (`Pitch`/`Yaw`/`Roll`/`DrawScale`/`DrawScale3D` +
    /// `Base`) and per-archetype `SkeletalMeshComponent` transforms (`Translation`/`Rotation`/
    /// `Scale`/`Scale3D`) populated automatically on [`Self::ingest_loaded`] or via
    /// [`Self::register_cooked_transforms`].
    cooked_transforms: CookedContainerTransformTable,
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
            cooked_transforms: CookedContainerTransformTable::new(),
            last_skin_dispatches: 0,
            total_skin_dispatches: 0,
        }
    }

    /// Registers a map-scoped [`CookedContainerTransformTable`] supplying full UE3 3D actor
    /// rotations/scales and `SkeletalMeshComponent` sub-transforms for [`Self::prepare`] and
    /// socket evaluation.
    pub fn register_cooked_transforms(&mut self, transforms: CookedContainerTransformTable) {
        self.cooked_transforms = transforms;
    }

    /// Returns the active [`CookedContainerTransformTable`] used during container rendering and
    /// socket evaluation.
    pub fn cooked_transforms(&self) -> &CookedContainerTransformTable {
        &self.cooked_transforms
    }

    /// Resolves the exact UE3 world [`Affine`] that [`Self::prepare`] uses for a container of
    /// archetype `hint` at `(pos_uu, yaw_rad)`, including cooked 3D rotation, component offset/
    /// scale, and bounded flat-bottom `ground_lift_z_uu`.
    pub fn resolve_container_world_affine(
        &self,
        hint: LootContainerMeshHint,
        pos_uu: [f32; 3],
        yaw_rad: f32,
    ) -> Option<Affine> {
        let lift = self.template_ground_lift_z_uu(hint);
        self.cooked_transforms
            .resolve_world_affine(hint, pos_uu, yaw_rad, lift)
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
        if self.cooked_transforms.is_empty() {
            if let Some(tmpl) = self.templates.get(&hint) {
                return eval_socket_pose_on_skeleton(
                    hint,
                    &tmpl.skeleton,
                    &tmpl.sockets,
                    tmpl.open_clip.as_ref(),
                    actor_pos_uu,
                    actor_yaw_rad,
                    socket_name,
                    open_fraction,
                );
            }
            return fallback_interior_shelf_pose(hint, actor_pos_uu, actor_yaw_rad, socket_name);
        }
        let world_affine =
            self.cooked_transforms
                .resolve_world_affine(hint, actor_pos_uu, actor_yaw_rad, 0.0)?;
        if let Some(tmpl) = self.templates.get(&hint) {
            eval_socket_pose_on_skeleton_affine(
                hint,
                &tmpl.skeleton,
                &tmpl.sockets,
                tmpl.open_clip.as_ref(),
                &world_affine,
                socket_name,
                open_fraction,
            )
        } else {
            fallback_interior_shelf_pose_affine(hint, &world_affine, socket_name)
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
        table.cooked_transforms = self.cooked_transforms.clone();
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
        if let Some(cached) = take_cached_cooked_transforms(templates_content_fingerprint(&loaded)) {
            self.cooked_transforms = cached;
        }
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
        self.prepare_with_shadow(
            device,
            queue,
            encoder,
            target_format,
            shared_pipelines,
            view_projection,
            camera_eye_uu,
            lighting,
            None,
            containers,
        );
    }

    /// Updates poses & transforms for visible loot containers with optional live directional sun
    /// shadow map binding (`(view, sampler, shadow_vp, shadow_params)`) so containers under
    /// overhangs and arches receive real-time shadows matching static world geometry (**UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_shadow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_format: wgpu::TextureFormat,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        view_projection: &Mat4,
        camera_eye_uu: [f32; 3],
        lighting: &Lighting,
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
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
            (_, false) => {
                if let Some(existing) = self.shared.as_ref() {
                    Arc::clone(existing)
                } else {
                    let s = Arc::new(SkinnedSharedPipelines::new(device, target_format));
                    self.pools.clear();
                    self.shared = Some(Arc::clone(&s));
                    s
                }
            }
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
            let Some(c) = containers.get(c_idx) else {
                continue;
            };
            by_hint.entry(c.mesh_hint).or_default().push(c_idx);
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
                let Some(c) = containers.get(c_idx) else {
                    continue;
                };
                let cid = c.id;
                if let Some(slot_idx) = pool
                    .iter()
                    .enumerate()
                    .position(|(si, s)| {
                        !claimed.get(si).copied().unwrap_or(true)
                            && s.owner_container_id == Some(cid)
                    })
                {
                    if let Some(flag) = claimed.get_mut(slot_idx) {
                        *flag = true;
                    }
                    if let Some(assign) = assignments.get_mut(pos) {
                        *assign = Some(slot_idx);
                    }
                }
            }

            // Pass 2: reuse any unclaimed slot or allocate a fresh slot on demand.
            for (pos, &c_idx) in indices.iter().enumerate() {
                let Some(c) = containers.get(c_idx) else {
                    continue;
                };
                // Compose full cooked UE3 actor 3D rotation/scale + `SkeletalMeshComponent`
                // offset/scale + bounded flat-bottom floor lift (`0.0` for intentionally buried
                // skirts/posts or definitions with cooked component Z offsets).
                let Some(world_affine) = self.cooked_transforms.resolve_world_affine(
                    hint,
                    c.pos,
                    c.yaw_rad,
                    tmpl.ground_lift_z_uu,
                ) else {
                    continue;
                };
                let world_mat = world_affine.to_engine();
                if !world_mat.is_finite() {
                    continue;
                }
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
                        let (
                            Some(center),
                            Some((normal, scale_n)),
                            Some((tu, scale_u)),
                            Some((tv, scale_v)),
                        ) = (
                            transform_local_point_with_skin(&world_mat, &skin_mat, led.local_center),
                            transform_local_dir_and_scale_with_skin(&world_mat, &skin_mat, led.local_normal),
                            transform_local_dir_and_scale_with_skin(&world_mat, &skin_mat, led.local_tangent_u),
                            transform_local_dir_and_scale_with_skin(&world_mat, &skin_mat, led.local_tangent_v),
                        ) else {
                            continue;
                        };
                        if led.draw_bezel {
                            let bezel_standoff = 0.14 * scale_n;
                            let bezel_center = [
                                center[0] - normal[0] * bezel_standoff,
                                center[1] - normal[1] * bezel_standoff,
                                center[2] - normal[2] * bezel_standoff,
                            ];
                            push_overlay_quad(
                                &mut self.overlay_verts,
                                bezel_center,
                                normal,
                                tu,
                                tv,
                                led.half_u * 1.38 * scale_u,
                                led.half_v * 1.45 * scale_v,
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
                            led.half_u * scale_u,
                            led.half_v * scale_v,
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
                    if let (
                        Some(center),
                        Some((normal, _)),
                        Some((tu, scale_u)),
                        Some((tv, scale_v)),
                    ) = (
                        transform_local_point_with_skin(&world_mat, &skin_mat, cavity.center),
                        transform_local_dir_and_scale_with_skin(&world_mat, &skin_mat, [0.0, 0.0, 1.0]),
                        transform_local_dir_and_scale_with_skin(&world_mat, &skin_mat, [1.0, 0.0, 0.0]),
                        transform_local_dir_and_scale_with_skin(&world_mat, &skin_mat, [0.0, 1.0, 0.0]),
                    ) {
                        push_overlay_quad(
                            &mut self.overlay_verts,
                            center,
                            normal,
                            tu,
                            tv,
                            cavity.half_x * scale_u,
                            cavity.half_y * scale_v,
                            LOOT_CAVITY_BACKING_COLOR,
                            false,
                        );
                    }
                }

                slot.owner_container_id = Some(c.id);
                if let Some((shadow_view, shadow_sampler, shadow_vp, shadow_params)) =
                    shadow_binding
                {
                    slot.mesh
                        .set_directional_shadow_map(device, shadow_view, shadow_sampler);
                    slot.mesh.set_directional_shadow(shadow_vp, shadow_params);
                } else {
                    slot.mesh.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
                }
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

/// Computes the engine-space world placement matrix for a 3D world loot pickup at `position_uu`
/// oriented by an explicit orthonormal 3D basis `[fwd, right, up]` and uniformly scaled by `scale`
/// (preserves full cooked UE3 socket `Pitch`/`Yaw`/`Roll` and tilted container orientation with
/// zero gimbal lock; **UNVERIFIED**).
pub fn world_pickup_matrix_from_basis(
    position_uu: [f32; 3],
    basis: [[f32; 3]; 3],
    scale: f32,
) -> Option<Mat4> {
    if !position_uu.iter().all(|c| c.is_finite())
        || !basis.iter().all(|r| r.iter().all(|c| c.is_finite()))
        || !(scale.is_finite() && scale > 0.0)
    {
        return None;
    }
    if basis.iter().any(|r| {
        let len_sq = f64::from(r[0]) * f64::from(r[0])
            + f64::from(r[1]) * f64::from(r[1])
            + f64::from(r[2]) * f64::from(r[2]);
        !len_sq.is_finite() || len_sq <= 1e-12
    }) {
        return None;
    }
    let s = f64::from(scale);
    let affine = Affine {
        rows: [
            [
                f64::from(basis[0][0]) * s,
                f64::from(basis[0][1]) * s,
                f64::from(basis[0][2]) * s,
            ],
            [
                f64::from(basis[1][0]) * s,
                f64::from(basis[1][1]) * s,
                f64::from(basis[1][2]) * s,
            ],
            [
                f64::from(basis[2][0]) * s,
                f64::from(basis[2][1]) * s,
                f64::from(basis[2][2]) * s,
            ],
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
    let safe_x = if beam_pos[0].is_finite() {
        beam_pos[0]
    } else if pickup_pos[0].is_finite() {
        pickup_pos[0]
    } else {
        0.0
    };
    let safe_y = if beam_pos[1].is_finite() {
        beam_pos[1]
    } else if pickup_pos[1].is_finite() {
        pickup_pos[1]
    } else {
        0.0
    };
    let safe_pickup_z = if pickup_pos[2].is_finite() {
        pickup_pos[2]
    } else {
        0.0
    };
    let mesh_top_z = world_aabb
        .filter(|b| b.is_finite())
        .map_or(safe_pickup_z, |b| b.max[2] + PICKUP_BEAM_TOP_CLEARANCE_UU);
    let base_z = if beam_pos[2].is_finite() {
        beam_pos[2].max(mesh_top_z)
    } else {
        mesh_top_z
    };
    [safe_x, safe_y, base_z]
}

/// Ordered rarity spectacle tier for Borderlands 2 world loot beams (**UNVERIFIED** host visual
/// calibration).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum LootBeamRarityTier {
    Utility,
    Common,
    Uncommon,
    Rare,
    Eridium,
    Mission,
    Epic,
    ETech,
    Legendary,
    Seraph,
    Pearlescent,
}

/// Category-specific additive loot beam visual profile (base halo pool, outer aura / white-hot
/// core spire, upward shimmer/pulse rhythm, and optional top diamond / double-glint crown)
/// matching real Borderlands 2 pickup tiers (**UNVERIFIED** host visual calibration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LootBeamFxProfile {
    pub base_pool_radius_uu: f32,
    pub spire_half_width_uu: f32,
    pub base_pool_alpha: f32,
    pub spire_alpha: f32,
    pub emit_top_sparkle: bool,
    pub sparkle_height_frac: f32,
    pub sparkle_radius_uu: f32,
    /// Rarity-differentiated spire height multiplier applied to `LootBeamVisual::height`
    /// (**UNVERIFIED** host visual calibration).
    pub height_scale: f32,
    /// Upward shimmer ripple amplitude (`0.0..=0.35`) driven in `LOOT_BEAM_FX_SHADER`
    /// (**UNVERIFIED** host visual calibration).
    pub shimmer_intensity: f32,
    /// Smooth beacon pulse frequency in Hz (`0.0..=2.5`) driven in `LOOT_BEAM_FX_SHADER`
    /// (**UNVERIFIED** host visual calibration).
    pub pulse_freq_hz: f32,
    /// When `true`, the top crown renders a double-glint 8-point shimmering beacon star and
    /// radiant base halo ring (Legendary / Seraph / Pearlescent; **UNVERIFIED** host calibration).
    pub crown_double_glint: bool,
    /// Classified rarity/category spectacle tier (**UNVERIFIED** host calibration).
    pub rarity_tier: LootBeamRarityTier,
}

/// Classifies the razor-thin additive beam halo/aura/sparkle style for a 3D world pickup
/// (`Weapon`/`Gear`, `Eridium`, `Health`, `Cash`, `Ammo`/`Grenade`), differentiating every
/// Borderlands 2 rarity tier (`Common/White` -> `Uncommon/Green` -> `Rare/Blue` -> `Epic/Purple`
/// -> `E-Tech/Magenta` -> `Legendary/Orange` -> `Seraph/Pink` -> `Pearlescent/Cyan`) while keeping
/// the beam shaft crisp and weapon textures underneath 100% readable (**UNVERIFIED** host
/// calibration).
pub fn classify_pickup_beam_fx_profile(
    kind: &LootPickup3dKind,
    beam: &LootBeamVisual,
) -> LootBeamFxProfile {
    let raw_label = beam.rarity_label.trim();
    let label = if raw_label.is_empty() {
        match kind {
            LootPickup3dKind::Weapon { slot } => slot.rarity_name.trim().to_ascii_lowercase(),
            _ => String::new(),
        }
    } else {
        raw_label.to_ascii_lowercase()
    };
    let safe_radius = if beam.radius.is_finite() && beam.radius > 0.0 {
        beam.radius
    } else {
        crate::loot::LOOT_BEAM_PARTICLE_BASE_WIDTH_UU
    };
    let safe_height = if beam.height.is_finite() && beam.height > 0.0 {
        beam.height
    } else {
        0.0
    };
    if matches!(kind, LootPickup3dKind::Weapon { .. } | LootPickup3dKind::Gear { .. }) {
        return match label.as_str() {
            "pearlescent" | "pearl" | "cyan" | "rainbow" | "effervescent" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.84).clamp(5.30, 6.00),
                spire_half_width_uu: (safe_radius * 0.96).clamp(2.50, 3.00),
                base_pool_alpha: 0.50,
                spire_alpha: 0.98,
                emit_top_sparkle: true,
                sparkle_height_frac: 0.86,
                sparkle_radius_uu: (safe_radius * 1.15).clamp(3.10, 3.80),
                height_scale: 1.60,
                shimmer_intensity: 0.28,
                pulse_freq_hz: 1.70,
                crown_double_glint: true,
                rarity_tier: LootBeamRarityTier::Pearlescent,
            },
            "seraph" | "pink" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.80).clamp(5.15, 5.92),
                spire_half_width_uu: (safe_radius * 0.94).clamp(2.42, 2.95),
                base_pool_alpha: 0.49,
                spire_alpha: 0.95,
                emit_top_sparkle: true,
                sparkle_height_frac: 0.85,
                sparkle_radius_uu: (safe_radius * 1.12).clamp(3.00, 3.72),
                height_scale: 1.54,
                shimmer_intensity: 0.25,
                pulse_freq_hz: 1.55,
                crown_double_glint: true,
                rarity_tier: LootBeamRarityTier::Seraph,
            },
            "legendary" | "orange" | "legendaryplus" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.76).clamp(5.00, 5.85),
                spire_half_width_uu: (safe_radius * 0.92).clamp(2.35, 2.90),
                base_pool_alpha: 0.48,
                spire_alpha: 0.92,
                emit_top_sparkle: true,
                sparkle_height_frac: 0.84,
                sparkle_radius_uu: (safe_radius * 1.10).clamp(2.90, 3.65),
                height_scale: 1.48,
                shimmer_intensity: 0.22,
                pulse_freq_hz: 1.40,
                crown_double_glint: true,
                rarity_tier: LootBeamRarityTier::Legendary,
            },
            "e-tech" | "etech" | "e_tech" | "magenta" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.68).clamp(4.70, 5.60),
                spire_half_width_uu: (safe_radius * 0.88).clamp(2.20, 2.75),
                base_pool_alpha: 0.44,
                spire_alpha: 0.86,
                emit_top_sparkle: true,
                sparkle_height_frac: 0.83,
                sparkle_radius_uu: (safe_radius * 1.04).clamp(2.60, 3.45),
                height_scale: 1.34,
                shimmer_intensity: 0.18,
                pulse_freq_hz: 1.15,
                crown_double_glint: false,
                rarity_tier: LootBeamRarityTier::ETech,
            },
            "epic" | "veryrare" | "very_rare" | "purple" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.62).clamp(4.50, 5.40),
                spire_half_width_uu: (safe_radius * 0.85).clamp(2.10, 2.65),
                base_pool_alpha: 0.42,
                spire_alpha: 0.82,
                emit_top_sparkle: true,
                sparkle_height_frac: 0.82,
                sparkle_radius_uu: (safe_radius * 1.00).clamp(2.40, 3.30),
                height_scale: 1.26,
                shimmer_intensity: 0.15,
                pulse_freq_hz: 0.95,
                crown_double_glint: false,
                rarity_tier: LootBeamRarityTier::Epic,
            },
            "mission" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.65).clamp(4.40, 5.50),
                spire_half_width_uu: (safe_radius * 0.86).clamp(2.00, 2.70),
                base_pool_alpha: 0.45,
                spire_alpha: 0.84,
                emit_top_sparkle: true,
                sparkle_height_frac: 0.82,
                sparkle_radius_uu: (safe_radius * 1.05).clamp(2.40, 3.40),
                height_scale: 1.32,
                shimmer_intensity: 0.16,
                pulse_freq_hz: 1.20,
                crown_double_glint: false,
                rarity_tier: LootBeamRarityTier::Mission,
            },
            "rare" | "blue" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.52).clamp(4.20, 5.00),
                spire_half_width_uu: (safe_radius * 0.80).clamp(1.90, 2.45),
                base_pool_alpha: 0.38,
                spire_alpha: 0.74,
                emit_top_sparkle: true,
                sparkle_height_frac: 0.80,
                sparkle_radius_uu: (safe_radius * 0.88).clamp(2.00, 2.90),
                height_scale: 1.10,
                shimmer_intensity: 0.10,
                pulse_freq_hz: 0.70,
                crown_double_glint: false,
                rarity_tier: LootBeamRarityTier::Rare,
            },
            "uncommon" | "green" => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.42).clamp(3.90, 4.70),
                spire_half_width_uu: (safe_radius * 0.74).clamp(1.75, 2.25),
                base_pool_alpha: 0.34,
                spire_alpha: 0.66,
                emit_top_sparkle: false,
                sparkle_height_frac: 0.0,
                sparkle_radius_uu: 0.0,
                height_scale: 0.94,
                shimmer_intensity: 0.06,
                pulse_freq_hz: 0.45,
                crown_double_glint: false,
                rarity_tier: LootBeamRarityTier::Uncommon,
            },
            // Common / White (and unrecognized weapon/gear labels): subtle, restrained short spire.
            _ => LootBeamFxProfile {
                base_pool_radius_uu: (safe_radius * 1.30).clamp(3.60, 4.40),
                spire_half_width_uu: (safe_radius * 0.68).clamp(1.60, 2.05),
                base_pool_alpha: 0.30,
                spire_alpha: 0.58,
                emit_top_sparkle: false,
                sparkle_height_frac: 0.0,
                sparkle_radius_uu: 0.0,
                height_scale: 0.78,
                shimmer_intensity: 0.03,
                pulse_freq_hz: 0.0,
                crown_double_glint: false,
                rarity_tier: LootBeamRarityTier::Common,
            },
        };
    }
    match label.as_str() {
        // Eridium: purple-violet crystalline shimmer + top sparkle.
        "eridium" => LootBeamFxProfile {
            base_pool_radius_uu: (safe_radius * 1.65).clamp(3.8, 5.4),
            spire_half_width_uu: (safe_radius * 0.82).clamp(1.7, 2.7),
            base_pool_alpha: 0.44,
            spire_alpha: 0.74,
            emit_top_sparkle: true,
            sparkle_height_frac: 0.80,
            sparkle_radius_uu: (safe_radius * 1.05).clamp(2.0, 3.4),
            height_scale: 1.08,
            shimmer_intensity: 0.16,
            pulse_freq_hz: 1.05,
            crown_double_glint: false,
            rarity_tier: LootBeamRarityTier::Eridium,
        },
        // Health vial: crisp crimson heartbeat pulse.
        "health" => LootBeamFxProfile {
            base_pool_radius_uu: 4.2,
            spire_half_width_uu: 1.9,
            base_pool_alpha: 0.40,
            spire_alpha: 0.54,
            emit_top_sparkle: false,
            sparkle_height_frac: 0.0,
            sparkle_radius_uu: 0.0,
            height_scale: 0.92,
            shimmer_intensity: 0.08,
            pulse_freq_hz: 1.35,
            crown_double_glint: false,
            rarity_tier: LootBeamRarityTier::Utility,
        },
        // Cash stack: clean green-gold glint.
        "cash" | "money" | "credits" => LootBeamFxProfile {
            base_pool_radius_uu: 3.8,
            spire_half_width_uu: 1.7,
            base_pool_alpha: 0.36,
            spire_alpha: 0.48,
            emit_top_sparkle: false,
            sparkle_height_frac: 0.0,
            sparkle_radius_uu: 0.0,
            height_scale: 0.86,
            shimmer_intensity: 0.10,
            pulse_freq_hz: 0.85,
            crown_double_glint: false,
            rarity_tier: LootBeamRarityTier::Utility,
        },
        // Ammo / Grenade: restrained crisp utility shaft.
        "ammo" | "grenade" => LootBeamFxProfile {
            base_pool_radius_uu: 3.2,
            spire_half_width_uu: 1.45,
            base_pool_alpha: 0.30,
            spire_alpha: 0.38,
            emit_top_sparkle: false,
            sparkle_height_frac: 0.0,
            sparkle_radius_uu: 0.0,
            height_scale: 0.78,
            shimmer_intensity: 0.03,
            pulse_freq_hz: 0.0,
            crown_double_glint: false,
            rarity_tier: LootBeamRarityTier::Utility,
        },
        "mission" => LootBeamFxProfile {
            base_pool_radius_uu: (safe_radius * 1.65).clamp(4.4, 5.5),
            spire_half_width_uu: (safe_radius * 0.86).clamp(2.0, 2.7),
            base_pool_alpha: 0.45,
            spire_alpha: 0.84,
            emit_top_sparkle: true,
            sparkle_height_frac: 0.82,
            sparkle_radius_uu: (safe_radius * 1.05).clamp(2.4, 3.4),
            height_scale: 1.32,
            shimmer_intensity: 0.16,
            pulse_freq_hz: 1.20,
            crown_double_glint: false,
            rarity_tier: LootBeamRarityTier::Mission,
        },
        _ => LootBeamFxProfile {
            base_pool_radius_uu: (safe_radius * 1.60).clamp(3.5, 5.6),
            spire_half_width_uu: (safe_radius * 0.80).clamp(1.5, 2.8),
            base_pool_alpha: 0.40,
            spire_alpha: 0.52,
            emit_top_sparkle: safe_height >= 85.0,
            sparkle_height_frac: 0.82,
            sparkle_radius_uu: (safe_radius * 1.00).clamp(2.0, 3.4),
            height_scale: 1.0,
            shimmer_intensity: 0.05,
            pulse_freq_hz: 0.50,
            crown_double_glint: false,
            rarity_tier: LootBeamRarityTier::Common,
        },
    }
}

/// CPU mirror of `LOOT_BEAM_FX_SHADER` Mode 2 (4-point diamond sparkle) and Mode 3 (Legendary /
/// Seraph / Pearlescent double-glint 8-point crown) evaluated at billboard UV `(uv_x, uv_y)` in
/// `[-1.0, 1.0]^2` (**UNVERIFIED** host calibration).
pub fn eval_loot_beam_crown_mask(uv_x: f32, uv_y: f32, double_glint: bool) -> f32 {
    if !uv_x.is_finite() || !uv_y.is_finite() {
        return 0.0;
    }
    let x = f64::from(uv_x);
    let y = f64::from(uv_y);
    let r = sqrt_f64(x * x + y * y);
    if !r.is_finite() || r >= 1.0 {
        return 0.0;
    }
    let d_star = pow_f64(x.abs().max(1e-6), 0.72) + pow_f64(y.abs().max(1e-6), 0.72);
    let star = exp_f64(-d_star * 6.4);
    let center = exp_f64(-r * r * 28.0) * 0.65;
    if !double_glint {
        let cut_u = ((r - 0.45) / 0.55).clamp(0.0, 1.0);
        let outer_cut = 1.0 - cut_u * cut_u * (3.0 - 2.0 * cut_u);
        return ((star + center) * outer_cut).clamp(0.0, 1.0) as f32;
    }
    let inv_sqrt2 = 0.707_106_781_186_547_6_f64;
    let rx = x * inv_sqrt2 - y * inv_sqrt2;
    let ry = x * inv_sqrt2 + y * inv_sqrt2;
    let d_star2 = pow_f64(rx.abs().max(1e-6), 0.78) + pow_f64(ry.abs().max(1e-6), 0.78);
    let star2 = exp_f64(-d_star2 * 7.2) * 0.62;
    let ring_d = r - 0.36;
    let crown_ring = exp_f64(-ring_d * ring_d * 34.0) * 0.24;
    let cut_u = ((r - 0.42) / 0.58).clamp(0.0, 1.0);
    let outer_cut = 1.0 - cut_u * cut_u * (3.0 - 2.0 * cut_u);
    ((star + star2 + center + crown_ring) * outer_cut).clamp(0.0, 1.0) as f32
}

/// Deterministic hover-bob Z lift (uu) and continuous yaw spin offset (degrees) for floating small
/// world pickups (`Eridium`, `Health`, `Cash`, `Ammo`/`Grenade`; **UNVERIFIED** host polish).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PickupHoverSpinOffset {
    /// Non-negative sinusoidal vertical hover lift offset in Unreal Units (`>= 0.0`, finite).
    pub hover_z_uu: f32,
    /// Continuous yaw spin offset in degrees (`[0.0, 360.0)`, finite).
    pub spin_yaw_deg: f32,
}

/// Computes a deterministic, finite-guarded hover/spin offset for small world pickups (`Eridium`,
/// `Health`, `Cash`, `Ammo`/`Grenade`), while keeping grounded `Weapon` and `Gear` pickups steady
/// (`hover_z_uu = 0.0`, `spin_yaw_deg = 0.0`; **UNVERIFIED** host polish).
pub fn pickup_hover_spin_offset(
    kind: &LootPickup3dKind,
    elapsed_s: f32,
    phase_seed: u64,
) -> PickupHoverSpinOffset {
    if !elapsed_s.is_finite() {
        return PickupHoverSpinOffset {
            hover_z_uu: 0.0,
            spin_yaw_deg: 0.0,
        };
    }
    let LootPickup3dKind::StaticPickup { spec, .. } = kind else {
        return PickupHoverSpinOffset {
            hover_z_uu: 0.0,
            spin_yaw_deg: 0.0,
        };
    };
    let path_lower = spec
        .skeletal_mesh_path
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    let (amp_z_uu, bob_hz, spin_deg_per_s) = if path_lower.contains("eridium") {
        (2.6_f64, 0.85_f64, 54.0_f64)
    } else if path_lower.contains("health") {
        (2.0_f64, 1.05_f64, 42.0_f64)
    } else if path_lower.contains("cash") || path_lower.contains("money") {
        (1.6_f64, 0.95_f64, 48.0_f64)
    } else if path_lower.contains("ammo") || path_lower.contains("grenade") {
        (1.0_f64, 0.70_f64, 24.0_f64)
    } else {
        (1.4_f64, 0.80_f64, 32.0_f64)
    };

    if !elapsed_s.is_finite() {
        return PickupHoverSpinOffset {
            hover_z_uu: 0.0,
            spin_yaw_deg: 0.0,
        };
    }
    let tau = std::f64::consts::TAU;
    let phase_rad = ((phase_seed % 1024) as f64) * (tau / 1024.0);
    let t_wrapped = f64::from(elapsed_s).rem_euclid(10_000.0);
    let bob_angle = (t_wrapped * bob_hz * tau + phase_rad).rem_euclid(tau);
    let hover_raw = ((0.5 + 0.5 * sin_f64(bob_angle)) * amp_z_uu) as f32;
    let spin_seed_deg = (phase_seed % 360) as f64;
    let spin_raw = (t_wrapped * spin_deg_per_s + spin_seed_deg).rem_euclid(360.0) as f32;

    PickupHoverSpinOffset {
        hover_z_uu: if hover_raw.is_finite() {
            hover_raw.clamp(0.0, amp_z_uu as f32)
        } else {
            0.0
        },
        spin_yaw_deg: if spin_raw.is_finite() {
            spin_raw.rem_euclid(360.0)
        } else {
            0.0
        },
    }
}

/// CPU mirror of `LOOT_BEAM_FX_SHADER` Mode 1 (razor-thin vertical laser shaft) evaluated at
/// horizontal quad UV `uv_x` (`-1.0..=1.0`) and normalized height `t_h` (`0.0..=1.0`, ignoring
/// deterministic shimmer ripple; **UNVERIFIED** host calibration).
pub fn eval_loot_beam_spire_mask(uv_x: f32, t_h: f32) -> f32 {
    if !uv_x.is_finite() || !t_h.is_finite() {
        return 0.0;
    }
    let ax = uv_x.abs();
    if ax >= 1.0 {
        return 0.0;
    }
    let h = f64::from(t_h.clamp(0.0, 1.0));
    let width_scale = (1.0 + (0.32 - 1.0) * h).max(0.32);
    let x_n = f64::from(uv_x) / width_scale;
    let x2 = x_n * x_n;
    let core = exp_f64(-x2 * 22.0);
    let fringe = exp_f64(-x2 * 7.5) * 0.52;
    let aura = exp_f64(-x2 * 3.8) * 0.05;
    let base_pinch = 1.0 + exp_f64(-h * 11.0) * 0.14;
    let bottom_u = (h / 0.04).clamp(0.0, 1.0);
    let bottom_fade = bottom_u * bottom_u * (3.0 - 2.0 * bottom_u);
    let top_fade = pow_f64((1.0 - h).clamp(0.0, 1.0).max(1e-6), 1.45);
    let side_u = ((f64::from(ax) - 0.70) / 0.30).clamp(0.0, 1.0);
    let side_fade = 1.0 - side_u * side_u * (3.0 - 2.0 * side_u);
    ((core + fringe + aura) * base_pinch * bottom_fade * top_fade * side_fade).clamp(0.0, 1.0) as f32
}

/// CPU mirror of `LOOT_BEAM_FX_SHADER` Mode 0 (compact gentle base glow + subtle glint) evaluated
/// at billboard UV `(uv_x, uv_y)` in `[-1.0, 1.0]^2` (**UNVERIFIED** host calibration).
pub fn eval_loot_beam_base_pool_mask(uv_x: f32, uv_y: f32) -> f32 {
    if !uv_x.is_finite() || !uv_y.is_finite() {
        return 0.0;
    }
    let r = sqrt_f64(f64::from(uv_x) * f64::from(uv_x) + f64::from(uv_y) * f64::from(uv_y));
    if !r.is_finite() || r >= 1.0 {
        return 0.0;
    }
    let cut_u = ((r - 0.25) / 0.75).clamp(0.0, 1.0);
    let outer_cut = 1.0 - cut_u * cut_u * (3.0 - 2.0 * cut_u);
    let r2 = r * r;
    let pool = exp_f64(-r2 * 8.0) * 0.34;
    let core = exp_f64(-r2 * 38.0) * 0.66;
    let ax = f64::from(uv_x.abs());
    let ay = f64::from(uv_y.abs());
    let cross_h = exp_f64(-ay * 22.0) * exp_f64(-ax * 4.5) * 0.20;
    let cross_v = exp_f64(-ax * 22.0) * exp_f64(-ay * 5.0) * 0.14;
    ((pool + core + cross_h + cross_v) * outer_cut).clamp(0.0, 1.0) as f32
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

        if !catalog.insert_assembled(spec.clone(), assembled, materials) {
            eprintln!(
                "ow-host(loot_meshes): failed to register prewarmed static pickup mesh {:?}",
                spec.skeletal_mesh_path
            );
        }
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

const LOOT_BEAM_FX_VERTEX_BYTES: usize = 52;
const LOOT_BEAM_FX_UNIFORM_BYTES: usize = 64;
/// Worst-case additive beam FX vertices per visible world pickup: base halo pool (6 verts) +
/// tapered core/outer-aura spire (6 verts) + optional top diamond / double-glint crown (6 verts)
/// = 18 vertices.
const MAX_BEAM_FX_VERTS_PER_PICKUP: usize = 18;
/// Pre-allocated GPU vertex capacity across all [`MAX_VISIBLE_WORLD_PICKUPS`] pickups (allocated
/// ONCE per target format so per-frame updates perform zero GPU allocations).
const MAX_LOOT_BEAM_FX_VERTICES: usize = MAX_VISIBLE_WORLD_PICKUPS * MAX_BEAM_FX_VERTS_PER_PICKUP;

/// Additive Borderlands 2 rarity loot beam WGSL shader (**UNVERIFIED** host calibration).
pub const LOOT_BEAM_FX_SHADER: &str = r#"
struct BeamFxGlobals {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> globals: BeamFxGlobals;

struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color_alpha: vec4<f32>,
    // x = mode (0.0 = standard base halo pool, 0.25 = radiant Legendary+ base pool halo,
    //           1.0 = tapered core + outer aura spire,
    //           2.0 = 4-point top diamond sparkle, 3.0 = double-glint 8-point crown)
    // y = deterministic phase offset (+ optional elapsed_s)
    // z = upward shimmer intensity (0.0..=0.35; UNVERIFIED)
    // w = beacon pulse frequency in Hz (0.0..=2.5; UNVERIFIED)
    @location(2) style: vec4<f32>,
};

@vertex
fn vs_main(
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color_alpha: vec4<f32>,
    @location(3) style: vec4<f32>,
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
    let shimmer_amp = clamp(in.style.z, 0.0, 0.35);
    let pulse_hz = clamp(in.style.w, 0.0, 2.5);
    let pulse = select(1.0, 0.92 + 0.08 * sin(phase * 6.2831853 * max(pulse_hz, 0.25)), pulse_hz > 0.01);
    let uv = in.uv;
    let r = length(uv);
    let base_rgb = max(in.color_alpha.rgb, vec3<f32>(0.0));
    var rgb = base_rgb;
    var mask = 0.0;

    if (mode < 0.5) {
        // Compact gentle base glow + pinpoint BL2 glint right at the beam foot so weapon textures
        // underneath stay 100% crisp and readable (mirrors `Mat_LensFlare`; UNVERIFIED).
        // Mode >= 0.15 adds a subtle radiant halo ring for Legendary / Seraph / Pearlescent drops.
        if (r >= 1.0) {
            discard;
        }
        let outer_cut = 1.0 - smoothstep(0.25, 1.0, r);
        let pool = exp(-r * r * 8.0) * 0.34;
        let core = exp(-r * r * 38.0) * 0.66;
        let cross_h = exp(-abs(uv.y) * 22.0) * exp(-abs(uv.x) * 4.5) * 0.20;
        let cross_v = exp(-abs(uv.x) * 22.0) * exp(-abs(uv.y) * 5.0) * 0.14;
        let ring_d = r - 0.42;
        let radiant_ring = select(0.0, exp(-ring_d * ring_d * 34.0) * 0.24, mode >= 0.15);
        mask = clamp((pool + core + cross_h + cross_v + radiant_ring) * outer_cut * pulse, 0.0, 1.0);
        let core_mix = select(0.42, 0.54, mode >= 0.15);
        let tinted_core = mix(base_rgb, vec3<f32>(1.0, 0.99, 0.97), core_mix);
        rgb = mix(base_rgb * 0.96, tinted_core * 1.18, clamp(core * 0.62, 0.0, 1.0));
    } else if (mode < 1.5) {
        // Razor-thin crisp BL2 vertical rarity laser shaft: tight Gaussian core + vivid rarity
        // outer fringe + rarity-scaled upward shimmer wave & beacon pulse rhythm with restrained
        // HDR drive so bloom never blows out the weapon below
        // (mirrors cooked `Part_ItemLocatorStick` `ItemStick` `Mat_ItemStick`; UNVERIFIED).
        let t_h = clamp((uv.y + 1.0) * 0.5, 0.0, 1.0);
        let width_scale = mix(1.0, 0.32, t_h);
        let x_n = uv.x / max(width_scale, 0.32);
        let core = exp(-x_n * x_n * 22.0);
        let fringe = exp(-x_n * x_n * 7.5) * 0.52;
        let aura = exp(-x_n * x_n * 3.8) * 0.05;
        let base_pinch = 1.0 + exp(-t_h * 11.0) * 0.14;
        let bottom_fade = smoothstep(0.0, 0.04, t_h);
        let top_fade = pow(max(clamp(1.0 - t_h, 0.0, 1.0), 1e-6), 1.45);
        let side_fade = 1.0 - smoothstep(0.70, 1.0, abs(uv.x));
        let shimmer = (1.0 - shimmer_amp * 0.45) + shimmer_amp * 0.45 * sin(t_h * 20.0 - phase * 4.2);
        let dw = fract(t_h * 1.5 - phase * 0.35) - 0.5;
        let travel_band = 1.0 + exp(-dw * dw * 48.0) * shimmer_amp * 0.45;
        mask = clamp(
            (core + fringe + aura) * base_pinch * bottom_fade * top_fade * side_fade * shimmer * travel_band * pulse,
            0.0,
            1.0
        );
        let hot_core = mix(base_rgb, vec3<f32>(1.0, 0.99, 0.97), 0.56);
        rgb = mix(base_rgb * 1.32, hot_core * 1.68, clamp(core * 0.78, 0.0, 1.0));
    } else if (mode < 2.5) {
        // Delicate tiny 4-point top diamond sparkle near tapering spire tip (`Material_StickFlareFade`; UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let d_star = pow(max(abs(uv.x), 1e-6), 0.72) + pow(max(abs(uv.y), 1e-6), 0.72);
        let star = exp(-d_star * 6.4);
        let center = exp(-r * r * 28.0) * 0.65;
        let outer_cut = 1.0 - smoothstep(0.45, 1.0, r);
        mask = clamp((star + center) * outer_cut * pulse, 0.0, 1.0);
        let sparkle_core = mix(base_rgb, vec3<f32>(1.0, 0.99, 0.97), 0.65);
        rgb = mix(base_rgb * 1.12, sparkle_core * 1.28, clamp(center * 0.75, 0.0, 1.0));
    } else {
        // Iconic double-glint 8-point shimmering crown for Legendary / Seraph / Pearlescent beacons
        // (primary 4-point diamond + 45-deg rotated secondary glint + subtle halo ring; UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let d_star1 = pow(max(abs(uv.x), 1e-6), 0.72) + pow(max(abs(uv.y), 1e-6), 0.72);
        let star1 = exp(-d_star1 * 6.4);
        let uv_rot = vec2<f32>(
            uv.x * 0.70710677 - uv.y * 0.70710677,
            uv.x * 0.70710677 + uv.y * 0.70710677
        );
        let d_star2 = pow(max(abs(uv_rot.x), 1e-6), 0.78) + pow(max(abs(uv_rot.y), 1e-6), 0.78);
        let glint_wave = 0.82 + 0.18 * sin(phase * 5.2 + 1.5707963);
        let star2 = exp(-d_star2 * 7.2) * 0.62 * glint_wave;
        let center = exp(-r * r * 28.0) * 0.72;
        let ring_d = r - 0.36;
        let crown_ring = exp(-ring_d * ring_d * 34.0) * 0.24;
        let outer_cut = 1.0 - smoothstep(0.42, 1.0, r);
        mask = clamp((star1 + star2 + center + crown_ring) * outer_cut * pulse, 0.0, 1.0);
        let sparkle_core = mix(base_rgb, vec3<f32>(1.0, 0.99, 0.97), 0.72);
        rgb = mix(base_rgb * 1.18, sparkle_core * 1.38, clamp(center * 0.80, 0.0, 1.0));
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
    style: [f32; 4],
}

fn push_beam_fx_quad(
    out: &mut Vec<LootBeamFxVertex>,
    corners: [([f32; 3], [f32; 2]); 4],
    color_alpha: [f32; 4],
    style: [f32; 4],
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

#[cfg(test)]
fn emit_pickup_beam_fx_vertices(
    out: &mut Vec<LootBeamFxVertex>,
    pickup_id: u64,
    pickup_pos: [f32; 3],
    kind: &LootPickup3dKind,
    beam: &LootBeamVisual,
    world_aabb: Option<&LootLocalAabb>,
    camera_eye_uu: [f32; 3],
) {
    emit_pickup_beam_fx_vertices_at(
        out,
        pickup_id,
        pickup_pos,
        kind,
        beam,
        world_aabb,
        camera_eye_uu,
        0.0,
    );
}

#[allow(clippy::too_many_arguments)]
fn emit_pickup_beam_fx_vertices_at(
    out: &mut Vec<LootBeamFxVertex>,
    pickup_id: u64,
    pickup_pos: [f32; 3],
    kind: &LootPickup3dKind,
    beam: &LootBeamVisual,
    world_aabb: Option<&LootLocalAabb>,
    camera_eye_uu: [f32; 3],
    elapsed_s: f32,
) {
    if !beam.is_valid() || !camera_eye_uu.iter().all(|c| c.is_finite()) {
        return;
    }
    let anchor = compute_pickup_beam_anchor(pickup_pos, beam.position, world_aabb);
    if !anchor.iter().all(|c| c.is_finite()) {
        return;
    }
    let profile = classify_pickup_beam_fx_profile(kind, beam);
    if !(profile.base_pool_radius_uu.is_finite()
        && profile.base_pool_radius_uu > 0.0
        && profile.spire_half_width_uu.is_finite()
        && profile.spire_half_width_uu > 0.0)
    {
        return;
    }
    let safe_elapsed = if elapsed_s.is_finite() {
        elapsed_s.rem_euclid(3600.0)
    } else {
        0.0
    };
    let phase = ((pickup_id % 64) as f32) * 0.37 + safe_elapsed;
    let shimmer = if profile.shimmer_intensity.is_finite() {
        profile.shimmer_intensity.clamp(0.0, 0.35)
    } else {
        0.0
    };
    let pulse_hz = if profile.pulse_freq_hz.is_finite() {
        profile.pulse_freq_hz.clamp(0.0, 2.5)
    } else {
        0.0
    };
    let effective_height = if profile.height_scale.is_finite() && profile.height_scale > 0.0 {
        beam.height * profile.height_scale
    } else {
        beam.height
    };
    if !effective_height.is_finite() || effective_height <= 0.0 {
        return;
    }
    let rgb = [
        if beam.color_rgb[0].is_finite() { beam.color_rgb[0].max(0.0) } else { 0.0 },
        if beam.color_rgb[1].is_finite() { beam.color_rgb[1].max(0.0) } else { 0.0 },
        if beam.color_rgb[2].is_finite() { beam.color_rgb[2].max(0.0) } else { 0.0 },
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
    let pool_mode = if profile.crown_double_glint { 0.25 } else { 0.0 };
    push_beam_fx_quad(
        out,
        [
            (pool_corner(-1.0, -1.0), [-1.0, -1.0]),
            (pool_corner(1.0, -1.0), [1.0, -1.0]),
            (pool_corner(1.0, 1.0), [1.0, 1.0]),
            (pool_corner(-1.0, 1.0), [-1.0, 1.0]),
        ],
        [rgb[0], rgb[1], rgb[2], profile.base_pool_alpha],
        [pool_mode, phase, shimmer, pulse_hz],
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
    let top = [anchor[0], anchor[1], anchor[2] + effective_height];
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
        [1.0, phase, shimmer, pulse_hz],
    );

    // 3. Top diamond sparkle (Mode 2) or Legendary/Seraph/Pearlescent double-glint crown (Mode 3).
    if profile.emit_top_sparkle && profile.sparkle_radius_uu > 0.0 {
        let sp_center = [
            anchor[0],
            anchor[1],
            anchor[2] + effective_height * profile.sparkle_height_frac,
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
        let crown_mode = if profile.crown_double_glint { 3.0 } else { 2.0 };
        let crown_alpha = if profile.crown_double_glint { 0.68 } else { 0.48 };
        push_beam_fx_quad(
            out,
            [
                (sp_corner(-1.0, -1.0), [-1.0, -1.0]),
                (sp_corner(1.0, -1.0), [1.0, -1.0]),
                (sp_corner(1.0, 1.0), [1.0, 1.0]),
                (sp_corner(-1.0, 1.0), [-1.0, 1.0]),
            ],
            [rgb[0], rgb[1], rgb[2], crown_alpha],
            [crown_mode, phase, shimmer, pulse_hz],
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
                        3 => Float32x4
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
    beam_fx_elapsed_s: f32,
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
            beam_fx_elapsed_s: 0.0,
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

    /// True when at least one opaque 3D pickup mesh is prepared for Pass 2 (`scene`).
    pub fn has_ready_opaque_draws(&self) -> bool {
        !self.active_draws.is_empty()
    }

    /// True when at least one translucent additive Borderlands rarity loot beam is prepared for
    /// the post-fog / post-ink translucent pass (`post_ink_translucent`).
    pub fn has_ready_beam_draws(&self) -> bool {
        self.last_beam_fx_vertex_count() > 0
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

    /// Updates the continuous animation clock (seconds) used by additive loot beam shimmer and
    /// beacon pulse curves, sanitizing non-finite values to `0.0` (**UNVERIFIED** host polish).
    pub fn set_beam_fx_elapsed_s(&mut self, elapsed_s: f32) {
        self.beam_fx_elapsed_s = if elapsed_s.is_finite() {
            elapsed_s.rem_euclid(3600.0)
        } else {
            0.0
        };
    }

    /// Returns the sanitized loot beam animation clock in seconds.
    pub fn beam_fx_elapsed_s(&self) -> f32 {
        self.beam_fx_elapsed_s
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

    /// Inserts a template into `self.templates` while enforcing [`MAX_WORLD_PICKUP_TEMPLATE_CACHE`],
    /// evicting an inactive non-fallback entry (and its GPU pool) when full (**UNVERIFIED** cap).
    fn insert_template_bounded(&mut self, key: WorldPickupMeshKey, tmpl: WorldPickupTemplate) {
        if !self.templates.contains_key(&key)
            && self.templates.len() >= MAX_WORLD_PICKUP_TEMPLATE_CACHE
        {
            let evict_key = self
                .templates
                .keys()
                .find(|k| {
                    !matches!(k, WorldPickupMeshKey::FallbackBox(_))
                        && !self.active_draws.iter().any(|(ak, _)| ak == *k)
                })
                .cloned();
            if let Some(old_key) = evict_key {
                self.templates.remove(&old_key);
                self.pools.remove(&old_key);
            }
        }
        self.templates.insert(key, tmpl);
    }

    /// Memorizes a failed decode key while enforcing [`MAX_WORLD_PICKUP_FAILED_KEYS`]
    /// (**UNVERIFIED** cap).
    fn record_failed_key_bounded(&mut self, key: WorldPickupMeshKey) {
        if !self.failed_keys.contains(&key)
            && self.failed_keys.len() >= MAX_WORLD_PICKUP_FAILED_KEYS
            && let Some(old) = self.failed_keys.iter().next().cloned()
        {
            self.failed_keys.remove(&old);
        }
        self.failed_keys.insert(key);
    }

    /// Caps `self.gear_base_cache` at [`MAX_WORLD_PICKUP_GEAR_BASE_CACHE`] (**UNVERIFIED** cap).
    fn prune_gear_base_cache(&mut self) {
        while self.gear_base_cache.len() > MAX_WORLD_PICKUP_GEAR_BASE_CACHE {
            let Some(old) = self.gear_base_cache.keys().next().cloned() else {
                break;
            };
            self.gear_base_cache.remove(&old);
        }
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
            self.insert_template_bounded(key, tmpl);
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
        let mut drained: Vec<PickupDecodeResponse> = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = self.async_res_rx.as_ref() {
            loop {
                match rx.try_recv() {
                    Ok(resp) => drained.push(resp),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        let mut ingested = 0usize;
        for resp in drained {
            self.pending_async_keys.remove(&resp.key);
            if let Some(tmpl) = resp.template {
                self.failed_keys.remove(&resp.key);
                self.pools.remove(&resp.key);
                self.insert_template_bounded(resp.key, tmpl);
                ingested += 1;
            } else {
                self.record_failed_key_bounded(resp.key);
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
            if !self.templates.contains_key(&fb_key) {
                self.insert_template_bounded(fb_key.clone(), WorldPickupTemplate::fallback_box(rgb));
            }
            return fb_key;
        }

        if !self.failed_keys.contains(&primary_key) {
            let built: Option<WeaponVisualSlot> = match &pickup.kind {
                LootPickup3dKind::StaticPickup { spec, rarity_color }
                | LootPickup3dKind::Gear { spec, rarity_color, .. } => {
                    if let Some(builder) = gear_builder.as_deref_mut() {
                        let res = builder(
                            spec,
                            *rarity_color,
                            Some(WORLD_PICKUP_MIP_CAP),
                            prewarmed_startup,
                            &mut self.gear_base_cache,
                        )
                        .ok();
                        self.prune_gear_base_cache();
                        res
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
                self.insert_template_bounded(primary_key.clone(), tmpl);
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
                self.record_failed_key_bounded(primary_key);
            }
        }

        let rgb = fallback_rgb_for_pickup(&pickup.kind);
        let fb_key = WorldPickupMeshKey::FallbackBox(quantize_rgb_u8(rgb));
        if !self.templates.contains_key(&fb_key) {
            self.insert_template_bounded(fb_key.clone(), WorldPickupTemplate::fallback_box(rgb));
        }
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
            None,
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
            None,
            pickups,
            gear_builder,
            weapon_builder,
            prewarmed_startup,
            false,
        );
    }

    /// Like [`Self::prepare`], with optional live directional sun shadow map binding so world
    /// pickups inside shadowed lockers/arches receive real-time shadows (**UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_with_shadow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_format: wgpu::TextureFormat,
        shared_pipelines: Option<Arc<SkinnedSharedPipelines>>,
        view_projection: &Mat4,
        camera_eye_uu: [f32; 3],
        lighting: &Lighting,
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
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
            shadow_binding,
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
        shadow_binding: Option<(&wgpu::TextureView, &wgpu::Sampler, Mat4, [f32; 4])>,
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
            (_, false) => {
                if let Some(existing) = self.shared.as_ref() {
                    Arc::clone(existing)
                } else {
                    let s = Arc::new(SkinnedSharedPipelines::new(device, target_format));
                    self.pools.clear();
                    self.shared = Some(Arc::clone(&s));
                    s
                }
            }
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
            let Some(p) = pickups.get(p_idx) else {
                continue;
            };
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
            let world_mat = if let Some(basis) = p.orientation {
                // Socket-mounted pickup: lift along the socket's own local `+Z` normal ONLY for
                // flat/tilted shelves (`basis[2][2].abs() > 0.65`) so items on tilted lockers sit
                // flush on the shelf without drifting sideways into the walls, while leaving
                // vertical/sideways weapon & shield racks untouched (**UNVERIFIED**).
                if basis[2][2].is_finite()
                    && basis[2][2].abs() > 0.65
                    && tmpl.ground_lift_z_uu.is_finite()
                    && tmpl.ground_lift_z_uu > 0.0
                {
                    let lift = tmpl.ground_lift_z_uu * p.scale;
                    if lift.is_finite() {
                        render_pos[0] += basis[2][0] * lift;
                        render_pos[1] += basis[2][1] * lift;
                        render_pos[2] += basis[2][2] * lift;
                    }
                }
                let Some(m) = world_pickup_matrix_from_basis(render_pos, basis, p.scale) else {
                    continue;
                };
                m
            } else {
                // Lift flat/sloped-tray pickups whose cooked origin sits above their bottom face
                // (`min_z < 0`) so they sit flush ON TOP of open container trays (including tilted
                // ramps/barges up to ~35 deg) and floor surfaces without clipping, while leaving
                // vertical weapon-rack slots (`|pitch| >= 40 deg`) untouched (**UNVERIFIED**).
                if p.pitch_deg.abs() < 40.0
                    && tmpl.ground_lift_z_uu.is_finite()
                    && tmpl.ground_lift_z_uu > 0.0
                {
                    let lift = tmpl.ground_lift_z_uu * p.scale;
                    if lift.is_finite() {
                        render_pos[2] += lift;
                    }
                }
                let Some(m) = world_pickup_matrix(render_pos, p.yaw_deg, p.pitch_deg, p.scale)
                else {
                    continue;
                };
                m
            };
            if let Some(beam) = p.beam.as_ref() {
                let world_aabb = transformed_aabb_world(&tmpl.local_aabb, &world_mat);
                emit_pickup_beam_fx_vertices_at(
                    &mut self.beam_fx_verts,
                    p.id,
                    render_pos,
                    &p.kind,
                    beam,
                    world_aabb.as_ref(),
                    camera_eye_uu,
                    self.beam_fx_elapsed_s,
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
                let Some(p) = pickups.get(p_idx) else {
                    continue;
                };
                let pid = p.id;
                if let Some(slot_idx) = pool
                    .iter()
                    .enumerate()
                    .position(|(si, s)| {
                        !claimed.get(si).copied().unwrap_or(true)
                            && s.owner_pickup_id == Some(pid)
                    })
                {
                    if let Some(flag) = claimed.get_mut(slot_idx) {
                        *flag = true;
                    }
                    if let Some(assign) = assignments.get_mut(pos) {
                        *assign = Some(slot_idx);
                    }
                }
            }

            // Pass 2: reuse unclaimed slots or allocate fresh slots on demand, skipping compute
            // skinning whenever `skinned_once` is already true and the world transform is unchanged.
            for (pos, &(p_idx, world_mat)) in items.iter().enumerate() {
                let Some(p) = pickups.get(p_idx) else {
                    continue;
                };
                let pid = p.id;
                let slot_idx = if let Some(si) = assignments.get(pos).copied().flatten() {
                    si
                } else if let Some(free_si) = claimed.iter().position(|&used| !used) {
                    if let Some(flag) = claimed.get_mut(free_si) {
                        *flag = true;
                    }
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
                if let Some((shadow_view, shadow_sampler, shadow_vp, shadow_params)) =
                    shadow_binding
                {
                    slot.mesh
                        .set_directional_shadow_map(device, shadow_view, shadow_sampler);
                    slot.mesh.set_directional_shadow(shadow_vp, shadow_params);
                } else {
                    slot.mesh.set_directional_shadow(Mat4::IDENTITY, [0.0; 4]);
                }
                slot.mesh.set_view(queue, view_projection, lighting);
                self.active_draws.push((key.clone(), slot_idx));
            }
        }
    }

    /// Issues draw calls for all prepared opaque 3D world pickup static/skeletal meshes ONLY
    /// (for Pass 2 `scene` so pickup meshes write reverse-Z depth and receive directional shadows,
    /// `HeightFog`, and `#000000` comic ink outlines).
    pub fn draw_opaque_meshes(&self, pass: &mut wgpu::RenderPass<'_>) {
        for (key, slot_idx) in &self.active_draws {
            if let Some(slot) = self.pools.get(key).and_then(|p| p.get(*slot_idx)) {
                slot.mesh.draw_in(pass);
            }
        }
    }

    /// Issues draw calls for all prepared translucent additive Borderlands rarity loot beams
    /// (base halo pool, tapered core/aura spire, and top diamond sparkle) ONLY, intended for the
    /// post-fog / post-ink translucent pass (`post_ink_translucent`) with read-only reverse-Z
    /// scene depth testing (`CompareFunction::GreaterEqual`, `depth_write_enabled: false`;
    /// **UNVERIFIED** host blend/depth tuning) so beams still occlude behind opaque geometry
    /// without being crushed by background-depth height fog or receiving black Sobel ink lines.
    pub fn draw_loot_beams(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(bfx) = &self.beam_fx {
            bfx.draw_in(pass);
        }
    }

    /// Issues draw calls for all prepared 3D world pickups and their additive loot beam halo/core/
    /// aura/sparkle FX in a single render pass (kept for backward compatibility; prefer
    /// [`Self::draw_opaque_meshes`] in Pass 2 + [`Self::draw_loot_beams`] in `post_ink_translucent`).
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_opaque_meshes(pass);
        self.draw_loot_beams(pass);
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
    use crate::story_actors::story_actor_world_matrix;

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
                orientation: None,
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
                orientation: None,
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
            orientation: None,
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
        assert!(
            (4.0..=6.0).contains(&wep_prof.base_pool_radius_uu),
            "weapon base glow must stay compact (~4-6 uu) without blowing out the receiver: {:?}",
            wep_prof.base_pool_radius_uu
        );
        assert!(
            (1.6..=3.0).contains(&wep_prof.spire_half_width_uu),
            "weapon spire half-width must stay razor-thin (~1.6-3.0 uu): {:?}",
            wep_prof.spire_half_width_uu
        );
        assert!(
            wep_prof.sparkle_radius_uu <= 3.8 && wep_prof.base_pool_alpha <= 0.50,
            "delicate top sparkle and restrained base glow prevent bloom blowout: {wep_prof:?}"
        );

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
            orientation: None,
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
                orientation: None,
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

    #[test]
    fn w6_8_razor_thin_loot_beam_profile_has_sharp_core_falloff_compact_base_and_guarded_wgsl_pow() {
        use crate::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
        use crate::loot::{LOOT_BEAM_COLOR_LEGENDARY, LOOT_BEAM_COLOR_VERY_RARE, LootBeamVisual};
        use crate::weapon::WeaponStats;

        // 1. Every WGSL pow() in LOOT_BEAM_FX_SHADER guards its base with max(..., 1e-6).
        for (idx, chunk) in LOOT_BEAM_FX_SHADER.split("pow(").skip(1).enumerate() {
            assert!(
                chunk.starts_with("max(") && chunk.contains("1e-6"),
                "LOOT_BEAM_FX_SHADER pow() #{idx} must guard base with max(..., 1e-6): {chunk:?}"
            );
        }

        // 2. Razor-thin vertical laser shaft profile: bright crisp centerline dropping sharply off-axis.
        let center_mid = eval_loot_beam_spire_mask(0.0, 0.25);
        let core_edge = eval_loot_beam_spire_mask(0.25, 0.25);
        let half_quad = eval_loot_beam_spire_mask(0.50, 0.25);
        let outer_quad = eval_loot_beam_spire_mask(0.85, 0.25);
        assert!(center_mid > 0.65, "beam centerline must stay vivid: {center_mid:?}");
        assert!(
            core_edge < center_mid * 0.50,
            "tight Gaussian core must fall off crisply off-axis: center={center_mid:?} edge={core_edge:?}"
        );
        assert!(
            half_quad < 0.04 && outer_quad < 0.005,
            "razor-thin shaft must drop near zero halfway across quad (no fuzzy flare): half={half_quad:?} outer={outer_quad:?}"
        );
        // Smooth vertical taper toward tip; non-finite inputs sanitize to 0.0.
        let tip_near = eval_loot_beam_spire_mask(0.0, 0.90);
        assert!(tip_near < center_mid * 0.15, "spire tip must taper delicately: {tip_near:?}");
        assert_eq!(eval_loot_beam_spire_mask(f32::NAN, 0.5), 0.0);
        assert_eq!(eval_loot_beam_spire_mask(0.0, f32::INFINITY), 0.0);

        // 3. Compact gentle base pool: bright pinpoint center dropping cleanly before r = 0.65.
        let pool_center = eval_loot_beam_base_pool_mask(0.0, 0.0);
        let pool_mid = eval_loot_beam_base_pool_mask(0.55, 0.0);
        let pool_edge = eval_loot_beam_base_pool_mask(0.95, 0.0);
        assert!(pool_center > 0.85, "base center glint must stay defined: {pool_center:?}");
        assert!(pool_mid < 0.06, "base glow must stay compact without whitewashing gun receiver: {pool_mid:?}");
        assert!(pool_edge < 0.005 && eval_loot_beam_base_pool_mask(1.0, 0.0) == 0.0);
        assert_eq!(eval_loot_beam_base_pool_mask(f32::NAN, 0.0), 0.0);

        // 4. Headless GPU pixel readback verifying razor-thin shaft luminance drops sharply off-center.
        let Some((device, queue, errors)) = headless_gpu_for_loot_tests() else {
            return;
        };
        let (w, h) = (128u32, 128u32);
        let out_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w6-8 beam readback color"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("w6-8 beam readback depth"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let out_view = out_tex.create_view(&Default::default());
        let depth_view = depth_tex.create_view(&Default::default());

        let mut renderer = LootBeamFxRenderer::new(&device, wgpu::TextureFormat::Rgba8Unorm);
        let weapon_kind = LootPickup3dKind::Weapon {
            slot: Box::new(LoadoutSlot::new(
                "Synth Epic Launcher",
                "SynthBandit",
                WeaponFamily::Launcher,
                "Epic",
                5,
                WeaponStats::new(100.0, 0.8, Some(1.0), Some(6000.0)),
                GestaltParts::default(),
            )),
        };
        let beam = LootBeamVisual {
            position: [0.0, 0.0, 0.0],
            color_rgb: LOOT_BEAM_COLOR_VERY_RARE,
            height: 120.0,
            radius: 3.0,
            rarity_label: "Epic".into(),
        };
        // Camera looking along +X at beam centered at (0, 0, 0..120), framed tightly so shaft fills height.
        let eye = [-60.0_f32, 0.0, 50.0];
        let view = crate::frame::view_matrix(eye, ow_core::units::Rotator::default()).unwrap();
        let proj = crate::frame::perspective_reverse_z_infinite(60.0, 1.0, 2.0).unwrap();
        let vp = proj.mul(&view);

        let mut verts = Vec::new();
        emit_pickup_beam_fx_vertices(&mut verts, 7, [0.0, 0.0, 0.0], &weapon_kind, &beam, None, eye);
        assert_eq!(verts.len(), 18, "Epic weapon emits base + spire + sparkle");

        // Also check Legendary profile stays compact.
        let leg_beam = LootBeamVisual {
            position: [0.0, 0.0, 0.0],
            color_rgb: LOOT_BEAM_COLOR_LEGENDARY,
            height: 168.0,
            radius: 3.5,
            rarity_label: "Legendary".into(),
        };
        let leg_prof = classify_pickup_beam_fx_profile(&weapon_kind, &leg_beam);
        assert!(leg_prof.base_pool_radius_uu <= 6.0 && leg_prof.spire_half_width_uu <= 3.0);

        let mut v_bytes = Vec::new();
        let mut u_bytes = Vec::new();
        renderer.upload(&queue, &vp, &verts, &mut v_bytes, &mut u_bytes);

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("w6-8 beam readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w6-8 beam fx render"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &out_view,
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
            renderer.draw_in(&mut pass);
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &out_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let px = |x: u32, y: u32| -> [u8; 4] {
            let off = (y * padded + x * 4) as usize;
            [data[off], data[off + 1], data[off + 2], data[off + 3]]
        };

        // Mid-shaft row (y = 64): center column x = 63..64 is vivid violet-purple, while 8 px off-axis
        // drops to pure black (razor-thin laser shaft, zero fuzzy wide flare!).
        let center_px = px(64, 64);
        let center_peak = center_px[0].max(center_px[1]).max(center_px[2]);
        let off_axis_px = px(72, 64);
        let off_axis_peak = off_axis_px[0].max(off_axis_px[1]).max(off_axis_px[2]);
        assert!(
            center_peak >= 80 && center_px[2] > center_px[1],
            "Epic laser shaft center must glow vivid purple: {center_px:?}"
        );
        assert!(
            off_axis_peak <= 6,
            "razor-thin shaft must stay completely clean 8 px off centerline: {off_axis_px:?}"
        );

        drop(data);
        readback.unmap();
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w6_8_container_world_transform_composes_3d_rotation_component_offset_scale_and_socket_alignment()
    {
        // Synthetic unit test (AGENTS.md rule 9): invented sloped deck (~13.3 deg roll),
        // invented split-wing ammo crate + standing locker + scaled/offset component definitions.
        let deck_roll_units: i32 = 2420; // ~13.29 deg roll around +X
        let deck_rot = Rotator::new(0, 0, deck_roll_units);
        let deck_axes = ow_assets::placement::rotator_axes(deck_rot);
        let deck_origin = [500.0_f32, -250.0, 1200.0];
        let deck_normal = deck_axes[2]; // unit normal of the tilted deck plane

        // Signed height of a world point above the tilted deck plane through `deck_origin`.
        let signed_height_above_deck = |wp: [f64; 3]| -> f64 {
            (wp[0] - f64::from(deck_origin[0])) * deck_normal[0]
                + (wp[1] - f64::from(deck_origin[1])) * deck_normal[1]
                + (wp[2] - f64::from(deck_origin[2])) * deck_normal[2]
        };

        // 1. Wide ammo crate (`y in [-65, +65], z in [0, 60]`) with an unfolded right wing tray
        //    bone `TrayWing` carrying socket `AmmoWing` at local `[0, 65, 58]`.
        let crate_mesh = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
                Bone::new(
                    "TrayWing",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 65.0, 58.0]),
                ),
            ],
            vec![
                SkinVertex::new([-25.0, -65.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([25.0, -65.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([25.0, 65.0, 0.0], [1.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([-25.0, 65.0, 0.0], [0.0, 1.0], 3, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([0.0, 65.0, 58.0], [0.5, 0.5], 4, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2, 0, 2, 3, 1, 2, 4],
            vec![SkinSection::new(0, 0, 3)],
            vec!["SynthCrateMat".to_string()],
        );
        let crate_sockets = vec![SkeletalSocket::new(
            "AmmoWing",
            "TrayWing",
            [0.0, 0.0, 0.0],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        )];
        let crate_tmpl = LoadedLootContainerTemplate {
            hint: LootContainerMeshHint::HyperionAmmo,
            mesh: crate_mesh.clone(),
            normals: Vec::new(),
            material_diffuses: vec![None],
            material_normals: vec![None],
            material_emissives: vec![None],
            sockets: crate_sockets,
            open_clip: None,
        };

        let actor_tx = ContainerActorTransform {
            location: deck_origin,
            rotation: deck_rot,
            draw_scale: 1.0,
            draw_scale3d: [1.0, 1.0, 1.0],
        };
        let identity_comp = ContainerComponentTransform::default();

        // Yaw-only transform sinks > 14 uu into the 13.3 deg tilted deck at y = +/-65.
        let yaw_only = container_world_affine(deck_origin, 0.0).expect("yaw-only affine");
        let yaw_min_h = crate_mesh.vertices[..4]
            .iter()
            .map(|v| {
                let wp = yaw_only.point([
                    f64::from(v.position[0]),
                    f64::from(v.position[1]),
                    f64::from(v.position[2]),
                ]);
                signed_height_above_deck(wp)
            })
            .fold(f64::INFINITY, f64::min);
        assert!(
            yaw_min_h < -14.0,
            "yaw-only placement must reproduce severe >14 uu slope sink, got {yaw_min_h:?}"
        );

        // Full 3D UE3 transform keeps every base corner flush (0.0 uu sink) and lifts cleanly
        // along the tilted deck normal when flat-bottom `ground_lift_z_uu` is supplied.
        let full_aff = compose_container_world_affine(&actor_tx, &identity_comp, 0.15)
            .expect("full 3D affine");
        for v in &crate_mesh.vertices[..4] {
            let wp = full_aff.point([
                f64::from(v.position[0]),
                f64::from(v.position[1]),
                f64::from(v.position[2]),
            ]);
            let h = signed_height_above_deck(wp);
            assert!(
                (h - 0.15).abs() < 1e-3,
                "tilted crate corner must sit flush at +0.15 uu along deck normal, got {h:?}"
            );
        }

        // 2. Register into `CookedContainerTransformTable` together with a Z-offset component
        //    (like BullymongPile `+26.75`) and a 2.5x scaled component (like CardboardBox `2.5`),
        //    and verify BOTH `LootContainerMeshLayer` and `ContainerSocketPoseTable` agree.
        let mut cooked_table = CookedContainerTransformTable::new();
        cooked_table.insert_actor_transform(actor_tx);
        cooked_table.insert_component_transform(
            LootContainerMeshHint::BullymongPile,
            ContainerComponentTransform {
                translation: [0.0, 0.0, 26.75],
                rotation: Rotator::default(),
                scale: 1.0,
                scale3d: [1.0, 1.0, 1.0],
            },
        );
        cooked_table.insert_component_transform(
            LootContainerMeshHint::CardboardBox,
            ContainerComponentTransform {
                translation: [0.0, 0.0, 0.0],
                rotation: Rotator::default(),
                scale: 2.5,
                scale3d: [1.0, 1.0, 1.0],
            },
        );

        let mut loaded = LoadedLootContainerTemplates::new();
        loaded.insert(LootContainerMeshHint::HyperionAmmo, crate_tmpl.clone());
        let mut layer = LootContainerMeshLayer::new();
        layer.ingest_loaded(loaded);
        layer.register_cooked_transforms(cooked_table.clone());

        let socket_table = layer.socket_pose_table();
        let (sock_pos_layer, sock_yaw_layer, sock_pitch_layer) = layer
            .socket_world_pose_for_placement(
                LootContainerMeshHint::HyperionAmmo,
                deck_origin,
                0.0,
                "AmmoWing",
                1.0,
            )
            .expect("layer socket pose");
        let (sock_pos_table, sock_yaw_table, sock_pitch_table) = socket_table
            .evaluate_socket_world_pose(
                LootContainerMeshHint::HyperionAmmo,
                deck_origin,
                0.0,
                "AmmoWing",
                1.0,
            )
            .expect("table socket pose");
        assert_eq!(sock_pos_layer, sock_pos_table);
        assert_eq!(sock_yaw_layer, sock_yaw_table);
        assert_eq!(sock_pitch_layer, sock_pitch_table);

        // Socket must land dead-on the tilted wing tray vertex (`[0, 65, 58]` under `full_aff`
        // without micro-lift) — diverging by >14 uu in Z from the old yaw-only bug.
        let full_no_lift = compose_container_world_affine(&actor_tx, &identity_comp, 0.0)
            .expect("full affine no lift");
        let expected_wing = full_no_lift.point([0.0, 65.0, 58.0]);
        let dx = f64::from(sock_pos_table[0]) - expected_wing[0];
        let dy = f64::from(sock_pos_table[1]) - expected_wing[1];
        let dz = f64::from(sock_pos_table[2]) - expected_wing[2];
        let err = sqrt_f64(dx * dx + dy * dy + dz * dz);
        assert!(
            err < 1e-3,
            "tilted pickup socket must match tilted tray bone within 1e-3 uu, got err={err:?}"
        );
        let yaw_only_z = f64::from(deck_origin[2]) + 58.0;
        assert!(
            (f64::from(sock_pos_table[2]) - yaw_only_z).abs() > 12.0,
            "tilted wing socket Z ({:?}) must reflect the 13.3 deg roll vs flat {yaw_only_z:?}",
            sock_pos_table[2]
        );

        // 3. Component `Translation.Z = +26.75` must NOT double-apply `ground_lift_z_uu`.
        let pile_aff = cooked_table
            .resolve_world_affine(LootContainerMeshHint::BullymongPile, [10.0, 20.0, 100.0], 0.0, 0.5)
            .expect("pile affine");
        assert!(
            (pile_aff.translation[2] - 126.75).abs() < 1e-4,
            "explicit component Z translation must not double-lift: {:?}",
            pile_aff.translation
        );

        // 4. Component `Scale = 2.5` scales mesh local `[0, 0, 20]` to `+50 uu` above actor origin.
        let box_aff = cooked_table
            .resolve_world_affine(LootContainerMeshHint::CardboardBox, [10.0, 20.0, 100.0], 0.0, 0.0)
            .expect("cardboard affine");
        let top = box_aff.point([0.0, 0.0, 20.0]);
        assert!(
            (top[2] - 150.0).abs() < 1e-4,
            "2.5x component scale must scale 20 uu height to 50 uu: {top:?}"
        );

        // 5. `Base` attachment composition: child at relative `[0, 10, 0]` on tilted `Base` moves
        //    along the tilted base's Y axis (losing Z proportional to sin(roll)).
        let base_aff = actor_tx.to_placement().affine().expect("base affine");
        let child_rel = ContainerActorTransform {
            location: [0.0, 40.0, 0.0],
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0, 1.0, 1.0],
        };
        let attached = compose_attached_actor_affine(&child_rel, &base_aff).expect("attached");
        let expected_attached_z = f64::from(deck_origin[2]) + 40.0 * deck_axes[1][2];
        assert!(
            (attached.translation[2] - expected_attached_z).abs() < 1e-3,
            "Base-attached child must inherit base tilt: {:?} vs {expected_attached_z:?}",
            attached.translation
        );

        // 6. Invalid / zero-scale / non-finite transforms are rejected cleanly.
        assert!(
            compose_container_world_affine(
                &ContainerActorTransform {
                    draw_scale: 0.0,
                    ..actor_tx
                },
                &identity_comp,
                0.0
            )
            .is_none()
        );
        assert!(
            compose_container_world_affine(
                &actor_tx,
                &ContainerComponentTransform {
                    scale3d: [1.0, f32::NAN, 1.0],
                    ..identity_comp
                },
                0.0
            )
            .is_none()
        );
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT / OPENWILLOW_BL2)"]
    fn w6_8_real_install_glacial_container_grounding_audit() {
        use crate::interact::extract_map_loot_container_registry_from_packages;
        use ow_assets::placement::{Placement as AssetPlacement, Ue3Matrix};
        use ow_assets::scene::{MeshStatus, Pose as ScenePose, Scene, SceneAssets};
        use ow_core::PackageName;
        use ow_defs::DefStore;
        use ow_object::heap::ObjectSpace;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let pkgs: Vec<PathBuf> = ["Glacial_P.upk", "Glacial_Dynamic.upk"]
            .into_iter()
            .filter_map(|f| ow_core::install::resolve(&cooked, f).ok().flatten())
            .collect();
        assert!(!pkgs.is_empty(), "expected Glacial_P/Glacial_Dynamic packages");

        // Exercise the exact live runtime wiring for BOTH render (`LootContainerMeshLayer`) and
        // socket (`ContainerSocketPoseTable`) paths.
        let loaded = load_loot_container_templates(&cooked, &pkgs);
        let mut layer = LootContainerMeshLayer::new();
        layer.ingest_loaded(loaded);
        let socket_poses = load_container_socket_poses_for_cooked_dir(&cooked, &pkgs);
        let reg = extract_map_loot_container_registry_from_packages(&cooked, &pkgs);

        // Verify automatic cooked transform extraction populated both placed actors and
        // `InteractiveObjectDefinition` `SkeletalMeshComponent` offsets/scales.
        assert!(
            layer.cooked_transforms().actor_count() >= 20,
            "expected cooked placed container transforms in layer, got {}",
            layer.cooked_transforms().actor_count()
        );
        assert_eq!(
            layer.cooked_transforms().actor_count(),
            socket_poses.cooked_transforms().actor_count(),
            "render layer and socket pose table must load identical cooked actor counts"
        );
        let pile_comp = layer
            .cooked_transforms()
            .component_transform(LootContainerMeshHint::BullymongPile);
        assert!(
            (pile_comp.translation[2] - 26.75).abs() < 0.25,
            "expected cooked BullymongPile SkeletalMeshComponent.Translation.Z ~= +26.75, got {:?}",
            pile_comp.translation
        );
        let box_comp = layer
            .cooked_transforms()
            .component_transform(LootContainerMeshHint::CardboardBox);
        assert!(
            (box_comp.scale - 2.5).abs() < 0.05,
            "expected cooked CardboardBox SkeletalMeshComponent.Scale ~= 2.5, got {:?}",
            box_comp.scale
        );

        // Load Glacial_P Scene and locate tilted barge (`Dropship` / `DropshipLow`) triangles
        // dynamically (zero hardcoded coordinates or export indices).
        let mut defs = DefStore::open(
            cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(cooked.clone());
        let map_name = PackageName::parse("Glacial_P").expect("Glacial_P");
        let scene =
            Scene::load(&mut defs, &mut space, &assets, &map_name).expect("Scene::load Glacial_P");

        let mut barge_tris: Vec<([f32; 3], [f32; 3], [f32; 3])> = Vec::new();
        let mut barge_min = [f32::INFINITY; 3];
        let mut barge_max = [f32::NEG_INFINITY; 3];
        for pl in scene.placements.values() {
            if pl.is_hidden() {
                continue;
            }
            let mesh_short = pl.mesh.rsplit('.').next().unwrap_or(&pl.mesh);
            if !mesh_short.eq_ignore_ascii_case("Dropship")
                && !mesh_short.eq_ignore_ascii_case("DropshipLow")
            {
                continue;
            }
            let world = match pl.pose {
                ScenePose::Attached { actor, component } => {
                    let ap = AssetPlacement::new(
                        actor.location,
                        actor.rotation,
                        actor.draw_scale,
                        actor.draw_scale3d,
                    );
                    let cp = AssetPlacement::new(
                        component.translation,
                        component.rotation,
                        component.scale,
                        component.scale3d,
                    );
                    component_to_world(&cp, &ap)
                }
                ScenePose::Collection {
                    matrix,
                    scale3d,
                    scale,
                    ..
                } => {
                    let s = [scale3d[0] * scale, scale3d[1] * scale, scale3d[2] * scale];
                    let ue = Ue3Matrix {
                        x_plane: [matrix[0], matrix[1], matrix[2], matrix[3]],
                        y_plane: [matrix[4], matrix[5], matrix[6], matrix[7]],
                        z_plane: [matrix[8], matrix[9], matrix[10], matrix[11]],
                        w_plane: [matrix[12], matrix[13], matrix[14], matrix[15]],
                    };
                    Affine::from_ue3_matrix(&ue, s)
                }
            };
            let Some(world) = world else { continue };
            let Some(scene_mesh) = scene.meshes.get(&pl.mesh) else {
                continue;
            };
            let MeshStatus::Decoded(ref mesh_asset) = scene_mesh.status else {
                continue;
            };
            let Some(lod) = mesh_asset.lods.first() else {
                continue;
            };
            let mut w_verts: Vec<[f32; 3]> = Vec::with_capacity(lod.vertices.len());
            for v in &lod.vertices {
                let w = world.point([
                    f64::from(v.position[0]),
                    f64::from(v.position[1]),
                    f64::from(v.position[2]),
                ]);
                let wp = [w[0] as f32, w[1] as f32, w[2] as f32];
                for k in 0..3 {
                    barge_min[k] = barge_min[k].min(wp[k]);
                    barge_max[k] = barge_max[k].max(wp[k]);
                }
                w_verts.push(wp);
            }
            for tri in lod.indices.chunks_exact(3) {
                let (Some(&a), Some(&b), Some(&d)) = (
                    w_verts.get(tri[0] as usize),
                    w_verts.get(tri[1] as usize),
                    w_verts.get(tri[2] as usize),
                ) else {
                    continue;
                };
                barge_tris.push((a, b, d));
            }
        }
        assert!(
            !barge_tris.is_empty(),
            "expected visible Dropship/DropshipLow triangles in Glacial_P"
        );

        let floor_z_at = |x: f32, y: f32, ref_z: f32| -> Option<f32> {
            let mut best: Option<f32> = None;
            for &(a, b, d) in &barge_tris {
                let denom = (b[1] - d[1]) * (a[0] - d[0]) + (d[0] - b[0]) * (a[1] - d[1]);
                if denom.abs() < 1e-6 {
                    continue;
                }
                let u = ((b[1] - d[1]) * (x - d[0]) + (d[0] - b[0]) * (y - d[1])) / denom;
                let v = ((d[1] - a[1]) * (x - d[0]) + (a[0] - d[0]) * (y - d[1])) / denom;
                let w = 1.0 - u - v;
                if u >= -1e-4 && v >= -1e-4 && w >= -1e-4 {
                    let z = u * a[2] + v * b[2] + w * d[2];
                    if (z - ref_z).abs() < 180.0
                        && best.is_none_or(|bz| (z - ref_z).abs() < (bz - ref_z).abs())
                    {
                        best = Some(z);
                    }
                }
            }
            best
        };

        let mut barge_hyperion_checked = 0usize;
        let mut socket_checks = 0usize;
        for c in reg.containers() {
            if !matches!(
                c.mesh_hint,
                LootContainerMeshHint::HyperionAmmo
                    | LootContainerMeshHint::HyperionChest
                    | LootContainerMeshHint::HyperionMinibox
                    | LootContainerMeshHint::HyperionSmallBox
            ) {
                continue;
            }
            if c.pos[0] < barge_min[0]
                || c.pos[0] > barge_max[0]
                || c.pos[1] < barge_min[1]
                || c.pos[1] > barge_max[1]
                || floor_z_at(c.pos[0], c.pos[1], c.pos[2]).is_none()
            {
                continue;
            }
            let Some(tmpl) = layer.templates.get(&c.mesh_hint) else {
                continue;
            };
            let cooked_tx = layer
                .cooked_transforms()
                .find_actor_transform(c.pos, c.yaw_rad)
                .expect("barge container must have cooked actor transform");
            assert!(
                normalize_axis(cooked_tx.rotation.pitch) != 0
                    || normalize_axis(cooked_tx.rotation.roll) != 0,
                "barge {:?} container must preserve non-zero cooked Pitch/Roll: {:?}",
                c.mesh_hint,
                cooked_tx.rotation
            );

            let (_, m1) = evaluate_container_pose(
                &tmpl.skeleton,
                tmpl.open_clip.as_ref(),
                c.mesh_hint,
                1.0,
                0.0,
            );
            let pts1 = cpu_skin(&tmpl.mesh, &m1).expect("skin open");
            let lowest_local_z = pts1
                .iter()
                .map(|p| p[2])
                .filter(|z| z.is_finite())
                .fold(f32::INFINITY, f32::min);

            let yaw_aff = container_world_affine(c.pos, c.yaw_rad).expect("yaw affine");
            let full_aff = layer
                .resolve_container_world_affine(c.mesh_hint, c.pos, c.yaw_rad)
                .expect("full resolved affine");

            let measure_sink = |aff: &Affine| -> f32 {
                let mut worst_sink = 0.0_f32;
                for (vi, p) in pts1.iter().enumerate() {
                    if vi % 3 != 0 && p[2] > lowest_local_z + 12.0 {
                        continue;
                    }
                    let wp = aff.point([f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]);
                    if let Some(fz) = floor_z_at(wp[0] as f32, wp[1] as f32, c.pos[2]) {
                        let clearance = (wp[2] as f32) - fz;
                        if clearance < 0.0 {
                            worst_sink = worst_sink.max(-clearance);
                        }
                    }
                }
                worst_sink
            };

            let yaw_sink = measure_sink(&yaw_aff);
            let full_sink = measure_sink(&full_aff);
            eprintln!(
                "  barge {:?}: yaw_sink={:?} uu -> full_3d_sink={:?} uu (rot={:?})",
                c.mesh_hint, yaw_sink, full_sink, cooked_tx.rotation
            );
            assert!(
                full_sink <= 6.5,
                "tilted barge {:?} must not sink >6.5 uu into floor, got {full_sink:?} (yaw-only was {yaw_sink:?})",
                c.mesh_hint
            );
            if yaw_sink > 6.0 {
                assert!(
                    full_sink + 4.0 < yaw_sink,
                    "full 3D transform must eliminate slope sink on {:?}: yaw={yaw_sink:?}, full={full_sink:?}",
                    c.mesh_hint
                );
            }

            // Verify every cooked pickup socket on opened tilted barge containers matches the
            // render layer bit-for-bit AND stays aligned with its tilted unfolded tray/shelf bone.
            for sock in socket_poses.sockets(c.mesh_hint) {
                let p_table = socket_poses
                    .evaluate_socket_world_pose(c.mesh_hint, c.pos, c.yaw_rad, &sock.socket_name, 1.0)
                    .expect("socket_poses pose");
                let p_layer = layer
                    .socket_world_pose_for_placement(
                        c.mesh_hint,
                        c.pos,
                        c.yaw_rad,
                        &sock.socket_name,
                        1.0,
                    )
                    .expect("layer pose");
                for k in 0..3 {
                    assert!(
                        (p_table.0[k] - p_layer.0[k]).abs() < 1e-3,
                        "socket {:?} mismatch between table and layer: {:?} vs {:?}",
                        sock.socket_name,
                        p_table.0,
                        p_layer.0
                    );
                }
                if let Some(bone_idx) = tmpl
                    .skeleton
                    .names
                    .iter()
                    .position(|n| n.eq_ignore_ascii_case(&sock.bone_name))
                {
                    let mut bmin = [f32::INFINITY; 3];
                    let mut bmax = [f32::NEG_INFINITY; 3];
                    let mut bone_verts = 0usize;
                    for (vi, v) in tmpl.mesh.vertices.iter().enumerate() {
                        let dom = v
                            .influences
                            .iter()
                            .max_by(|a, b| a.weight.total_cmp(&b.weight))
                            .map(|inf| inf.bone);
                        if dom == Some(bone_idx) {
                            let wp = full_aff.point([
                                f64::from(pts1[vi][0]),
                                f64::from(pts1[vi][1]),
                                f64::from(pts1[vi][2]),
                            ]);
                            for k in 0..3 {
                                bmin[k] = bmin[k].min(wp[k] as f32);
                                bmax[k] = bmax[k].max(wp[k] as f32);
                            }
                            bone_verts += 1;
                        }
                    }
                    if bone_verts > 0 {
                        // Opened socket must sit within a modest 18 uu margin of its own tilted
                        // tray/shelf bone's rendered world AABB (zero off-plane/lid float).
                        let margin = 18.0_f32;
                        for k in 0..3 {
                            assert!(
                                p_table.0[k] >= bmin[k] - margin && p_table.0[k] <= bmax[k] + margin,
                                "socket {:?} on {:?} bone {:?} drifted outside tilted bone AABB: pos={:?}, aabb=[{:?}..{:?}]",
                                sock.socket_name,
                                c.mesh_hint,
                                sock.bone_name,
                                p_table.0,
                                bmin,
                                bmax
                            );
                        }
                        socket_checks += 1;
                    }
                }
            }
            barge_hyperion_checked += 1;
        }

        assert!(
            barge_hyperion_checked >= 6,
            "expected at least 6 Hyperion barge containers audited, got {barge_hyperion_checked}"
        );
        assert!(
            socket_checks >= 12,
            "expected at least 12 tilted barge tray/shelf socket checks, got {socket_checks}"
        );
    }

    #[test]
    fn locker_hinge_fallback_and_non_uniform_draw_scale3d_stay_grounded() {
        // Synthetic UE3-style locker rig (AGENTS.md rule 9): root bone rotated -90 deg around X
        // (matching 3ds Max -> UE3 Z-up rigs like Skel_StorageLocker), child `Locker_Door` bone
        // with non-identity bind rotation and offset hinge pivot, plus a non-uniform DrawScale3D.
        let s45 = std::f32::consts::FRAC_1_SQRT_2;
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new(
                    "Locker",
                    None,
                    BoneTransform::new([s45, 0.0, 0.0, -s45], [0.0, 0.0, 0.0]),
                ),
                Bone::new(
                    "Locker_Door",
                    Some(0),
                    BoneTransform::new([0.0, 0.0, 0.0, 1.0], [-20.0, -60.0, 22.0]),
                ),
            ],
            vec![
                // Body base corners on root bone (z = 0)
                SkinVertex::new([-20.0, -22.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([20.0, -22.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([20.0, 22.0, 0.0], [1.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
                SkinVertex::new([-20.0, 22.0, 0.0], [0.0, 1.0], 3, vec![Influence::new(0, 1.0)]),
                // Door panel vertices attached to Locker_Door (hinge at x=-20, y=22, z in [2..120])
                SkinVertex::new([-20.0, 22.0, 2.0], [0.0, 0.0], 4, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([20.0, 22.0, 2.0], [1.0, 0.0], 5, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([20.0, 22.0, 120.0], [1.0, 1.0], 6, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([-20.0, 22.0, 120.0], [0.0, 1.0], 7, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2, 0, 2, 3, 4, 5, 6, 4, 6, 7],
            vec![SkinSection::new(0, 0, 4)],
            vec!["SynthLockerMat".to_string()],
        );
        let skel = Skeleton::new(&mesh).expect("locker skeleton");
        let (_, mats0) =
            evaluate_container_pose(&skel, None, LootContainerMeshHint::StorageLocker, 0.0, 0.0);
        let pts0 = cpu_skin(&mesh, &mats0).expect("closed skin");
        let door_edge_closed = pts0[5];

        for frac in [0.25_f32, 0.5, 0.75, 1.0] {
            let (_, mats) = evaluate_container_pose(
                &skel,
                None,
                LootContainerMeshHint::StorageLocker,
                frac,
                frac * 1.5,
            );
            assert!(mats.iter().all(Affine::is_finite));
            let pts = cpu_skin(&mesh, &mats).expect("open skin");
            let min_z = pts.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min);
            assert!(
                min_z >= -1e-3,
                "opened locker door must pivot around vertical +Z without sinking below floor (frac={frac}, min_z={min_z:?})"
            );
            // Door bottom vertex z must remain constant (~2.0 uu), never pitching downward!
            assert!(
                (pts[5][2] - door_edge_closed[2]).abs() < 1e-2,
                "locker door bottom edge Z drifted during swing: {} vs {}",
                pts[5][2],
                door_edge_closed[2]
            );
            if frac >= 0.5 {
                let dx = f64::from(pts[5][0] - door_edge_closed[0]);
                let dy = f64::from(pts[5][1] - door_edge_closed[1]);
                let horiz_move = ow_core::num::sqrt_f64(dx * dx + dy * dy);
                assert!(
                    horiz_move > 10.0,
                    "locker door must visibly swing horizontally from its hinge, got {horiz_move:?}"
                );
            }
        }

        // Non-uniform DrawScale3D on a tilted deck must keep all base corners flush on the deck plane.
        let deck_rot = Rotator::new(900, 4096, -1200);
        let deck_axes = ow_assets::placement::rotator_axes(deck_rot);
        let deck_normal = deck_axes[2];
        let deck_origin = [250.0_f32, -120.0, 600.0];
        let actor = ContainerActorTransform {
            location: deck_origin,
            rotation: deck_rot,
            draw_scale: 1.1,
            draw_scale3d: [1.25, 0.9, 1.15],
        };
        let aff = compose_container_world_affine(&actor, &ContainerComponentTransform::default(), 0.0)
            .expect("scaled tilted affine");
        for v in &mesh.vertices[..4] {
            let wp = aff.point([
                f64::from(v.position[0]),
                f64::from(v.position[1]),
                f64::from(v.position[2]),
            ]);
            let signed_h = (wp[0] - f64::from(deck_origin[0])) * deck_normal[0]
                + (wp[1] - f64::from(deck_origin[1])) * deck_normal[1]
                + (wp[2] - f64::from(deck_origin[2])) * deck_normal[2];
            assert!(
                signed_h.abs() < 1e-3,
                "DrawScale3D tilted base corner must stay flush on sloped deck, got {signed_h:?}"
            );
        }
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT / OPENWILLOW_BL2)"]
    fn real_install_glacial_all_containers_hinges_and_cabinet_audit() {
        use crate::interact::extract_map_loot_container_registry_from_packages;
        use ow_assets::scene::{Scene, SceneAssets};
        use ow_core::PackageName;
        use ow_defs::DefStore;
        use ow_object::heap::ObjectSpace;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let pkgs: Vec<PathBuf> = ["Glacial_P.upk", "Glacial_Dynamic.upk", "Glacial_Tundra.upk"]
            .into_iter()
            .filter_map(|f| ow_core::install::resolve(&cooked, f).ok().flatten())
            .collect();
        assert!(!pkgs.is_empty(), "expected Glacial_P packages");

        let loaded = load_loot_container_templates(&cooked, &pkgs);
        let mut layer = LootContainerMeshLayer::new();
        layer.ingest_loaded(loaded);
        let reg = extract_map_loot_container_registry_from_packages(&cooked, &pkgs);

        // 1. Every placed Glacial_P container must resolve a cooked full-3D actor transform (0 unmatched).
        assert!(reg.len() >= 60, "expected >= 60 Glacial_P containers, got {}", reg.len());
        let mut unmatched = 0usize;
        for c in reg.containers() {
            if layer.cooked_transforms().find_actor_record(c.pos, c.yaw_rad).is_none() {
                unmatched += 1;
            }
            let aff = layer.resolve_container_world_affine(c.mesh_hint, c.pos, c.yaw_rad);
            assert!(aff.is_some_and(|a| a.is_finite()), "container {} non-finite affine", c.id);
        }
        assert_eq!(unmatched, 0, "every Glacial_P container must match cooked 3D actor transform");

        // 2. Skel_StorageLocker door must pivot cleanly without dipping below z = 0 across 0.0..=1.0.
        let locker = layer
            .templates
            .get(&LootContainerMeshHint::StorageLocker)
            .expect("StorageLocker template");
        let mut closed_max_y = f32::NEG_INFINITY;
        let mut open_max_y = f32::NEG_INFINITY;
        for frac in [0.0_f32, 0.25, 0.5, 0.75, 1.0] {
            let (_, mats) = evaluate_container_pose(
                &locker.skeleton,
                locker.open_clip.as_ref(),
                LootContainerMeshHint::StorageLocker,
                frac,
                0.0,
            );
            assert!(mats.iter().all(Affine::is_finite));
            let pts = cpu_skin(&locker.mesh, &mats).expect("skin StorageLocker");
            let min_z = pts.iter().map(|p| p[2]).fold(f32::INFINITY, f32::min);
            let max_y = pts.iter().map(|p| p[1]).fold(f32::NEG_INFINITY, f32::max);
            assert!(
                min_z >= -0.05,
                "Skel_StorageLocker dipped below floor at frac={frac}: min_z={min_z:?}"
            );
            if frac == 0.0 {
                closed_max_y = max_y;
            } else if frac == 1.0 {
                open_max_y = max_y;
            }
        }
        assert!(
            open_max_y > closed_max_y + 20.0,
            "Skel_StorageLocker door must swing open cleanly: closed_max_y={closed_max_y:?}, open_max_y={open_max_y:?}"
        );

        // 3. Glacial_P Ep1_WeaponLocker pistol cabinet synthesizes both swinging door panels and
        //    its finite Item1 pistol perch socket cleanly.
        let mut defs = DefStore::open(
            cooked.clone(),
            ow_defs::identity::IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(cooked.clone());
        let map_name = PackageName::parse("Glacial_P").expect("Glacial_P");
        let mut scene = Scene::load(&mut defs, &mut space, &assets, &map_name).expect("Scene");
        scene
            .synthesize_interactive_object_definition_placements(&mut defs, &mut space)
            .expect("synthesize interactive objects");
        let (item_pos, item_rot) = crate::play::extract_cabinet_item1_socket(&scene)
            .expect("Ep1_WeaponLocker Item1 socket");
        assert!(item_pos.iter().all(|c| c.is_finite()));
        let cab_doors = crate::play::extract_cabinet_door_slots(&scene, None);
        assert_eq!(cab_doors.len(), 2, "expected both cabinet door slots (L and R)");
        assert!(cab_doors.iter().all(|d| d.open_yaw_rad.abs() > 1.5 && d.rest_affine.is_finite()));
        let item_yaw = (f64::from(normalize_axis(item_rot.yaw)) * (360.0 / 65536.0)) as f32;
        let item_pitch = (f64::from(normalize_axis(item_rot.pitch)) * (360.0 / 65536.0)) as f32;
        assert!(world_pickup_matrix(item_pos, item_yaw, item_pitch, 1.0).is_some());
    }
}
