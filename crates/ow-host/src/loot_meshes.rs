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
use ow_package::props::NoArrayTypes;

use crate::anim::gpu::{
    DEFAULT_WEAPON_INK_STRENGTH, DEFAULT_WEAPON_RIM_STRENGTH, MAX_BONES, SkinnedMaterialInput,
    SkinnedMaterialSpec, SkinnedMesh, SkinnedSharedPipelines, bind_normals, socket_world_affine,
};
use crate::anim::pose::{Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::frame::{Affine, Mat4, Placement, ToEngine};
use crate::gear_visuals::{
    AMMO_PICKUP_DIFFUSE_TEXTURE, CASH_PICKUP_FALLBACK_MESH, CASH_PICKUP_MESH,
    ERIDIUM_PICKUP_DIFFUSE_TEXTURE, GearVisualSpec, HEALTH_VIAL_DIFFUSE_TEXTURE,
    native_skeletal_to_assembled, static_mesh_to_assembled,
};
use crate::interact::{LootContainerMeshHint, LootContainerTransformUpdate};
use crate::loadout::{LoadoutSlot, WeaponFamily};
use crate::loot::{LootPickup3dKind, LootPickup3dVisual};
use crate::material::cap_texture_asset_mips;
use crate::play::{GearSlotBuilder, WeaponSlotBuilder};
use crate::render::Lighting;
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

/// CPU-decoded loot container mesh + cooked normals + diffuse/normal slot textures + cooked
/// `SkeletalMeshSocket` table + optional opening animation clip.
#[derive(Debug, Clone)]
pub struct LoadedLootContainerTemplate {
    pub hint: LootContainerMeshHint,
    pub mesh: SkeletalMesh,
    /// Cooked smooth tangent-basis Z vertex normals parallel to `mesh.vertices` (falls back to
    /// [`bind_normals`] when empty or length-mismatched).
    pub normals: Vec<[f32; 3]>,
    pub material_diffuses: Vec<Option<(u32, u32, Vec<u8>)>>,
    pub material_normals: Vec<Option<(u32, u32, Vec<u8>)>>,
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
        let open_clip = find_open_clip(pkgs, &native_mesh.mesh, hint.anim_set_leaves());
        out.insert(
            hint,
            LoadedLootContainerTemplate {
                hint,
                mesh: native_mesh.mesh,
                normals: native_mesh.normals,
                material_diffuses,
                material_normals,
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

struct GpuLootTemplate {
    mesh: SkeletalMesh,
    skeleton: Skeleton,
    normals: Vec<[f32; 3]>,
    /// Pre-downscaled & mip-chained per-section material specs prepared ONCE when the template is
    /// ingested so [`Self::build_slot`] never re-runs CPU `rgba_to_gpu_texture` mip generation.
    prepared_materials: Vec<SkinnedMaterialSpec>,
    sockets: Vec<SkeletalSocket>,
    open_clip: Option<(BoundClip, f32)>,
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
            prepared_materials.push(SkinnedMaterialSpec {
                base: SkinnedMaterialInput {
                    color_fallback: fallback,
                    alpha_clip: None,
                    ..SkinnedMaterialInput::default()
                },
                gpu_diffuse,
                gpu_normal,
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
    last_world_mat: Option<Mat4>,
    owner_container_id: Option<u32>,
}

/// Pooled GPU renderer for all cooked 3D skeletal loot containers in the active map.
pub struct LootContainerMeshLayer {
    templates: DetMap<LootContainerMeshHint, GpuLootTemplate>,
    pools: DetMap<LootContainerMeshHint, Vec<ContainerPoolSlot>>,
    active_draws: Vec<(LootContainerMeshHint, usize)>,
    shared: Option<Arc<SkinnedSharedPipelines>>,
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
                let Some(world_mat) = story_actor_world_matrix(c.pos, c.yaw_rad, 1.0, 0.0) else {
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
                                last_world_mat: None,
                                owner_container_id: None,
                            });
                            claimed.push(true);
                            new_idx
                        }
                        Err(_) => continue,
                    }
                };

                let open_fraction = if c.lid_open_fraction.is_finite() {
                    c.lid_open_fraction.clamp(0.0, 1.0)
                } else {
                    0.0
                };

                let Some(slot) = pool.get_mut(slot_idx) else {
                    continue;
                };
                let open_unchanged = slot.skinned_once
                    && (open_fraction - slot.last_skinned_open_fraction).abs() < 1e-4;
                let world_unchanged = slot
                    .last_world_mat
                    .is_some_and(|prev| mat4_approx_eq(&prev, &world_mat, 1e-5));
                if !open_unchanged || !world_unchanged {
                    let affines = if let Some((clip, dur)) = &tmpl.open_clip {
                        let t = f64::from(open_fraction) * f64::from(*dur);
                        match tmpl.skeleton.sample(clip, t, Wrap::Clamp) {
                            Ok(pose) => skin_matrices(&tmpl.skeleton, &pose),
                            Err(_) => skin_matrices(&tmpl.skeleton, &tmpl.skeleton.bind_pose()),
                        }
                    } else {
                        skin_matrices(&tmpl.skeleton, &tmpl.skeleton.bind_pose())
                    };
                    let palette: Vec<Mat4> = affines.iter().map(ToEngine::to_engine).collect();
                    if slot.mesh.skin(queue, encoder, &palette, &world_mat).is_err() {
                        continue;
                    }
                    slot.skinned_once = true;
                    slot.last_skinned_open_fraction = open_fraction;
                    slot.last_world_mat = Some(world_mat);
                    self.last_skin_dispatches += 1;
                    self.total_skin_dispatches = self.total_skin_dispatches.saturating_add(1);
                }
                slot.owner_container_id = Some(c.id);
                slot.mesh.set_view(queue, view_projection, lighting);
                self.active_draws.push((hint, slot_idx));
            }
        }
    }

    /// Issues draw calls for all prepared loot containers in the active opaque render pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for &(hint, slot_idx) in &self.active_draws {
            if let Some(slot) = self.pools.get(&hint).and_then(|p| p.get(slot_idx)) {
                slot.mesh.draw_in(pass);
            }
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

#[derive(Debug, Clone)]
struct WorldPickupTemplate {
    mesh: SkeletalMesh,
    normals: Vec<[f32; 3]>,
    materials: Vec<SkinnedMaterialSpec>,
    bind_palette: Vec<Mat4>,
    ground_lift_z_uu: f32,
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

/// Pooled 3D GPU mesh renderer for world-space loot pickups (`CashPickup`, `AmmoPickup`,
/// `HealthVial`, `EridiumBar`, `EridiumContainer`, shields, grenade mods, class mods, relics, and
/// rolled weapons) rendered alongside [`LootContainerMeshLayer`] in `PlayDrawer` (**UNVERIFIED**).
///
/// Supports prewarmed static pickup catalogs ([`Self::ingest_prewarmed_catalog`]) and an optional
/// non-blocking background decode worker ([`Self::attach_async_decoder`] / [`Self::attach_async_channel`])
/// so dynamically rolled pickups render a tinted 3D fallback box at `0.0 ms` while decoding off the
/// render thread without ever stalling the main loop.
pub struct WorldPickupMeshLayer {
    templates: DetMap<WorldPickupMeshKey, WorldPickupTemplate>,
    failed_keys: DetSet<WorldPickupMeshKey>,
    pending_async_keys: DetSet<WorldPickupMeshKey>,
    pools: DetMap<WorldPickupMeshKey, Vec<PickupPoolSlot>>,
    active_draws: Vec<(WorldPickupMeshKey, usize)>,
    shared: Option<Arc<SkinnedSharedPipelines>>,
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
        let _ = self.drain_async_results();
        if pickups.is_empty() || !camera_eye_uu.iter().all(|c| c.is_finite()) {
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
            by_key.entry(key).or_default().push((p_idx, world_mat));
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

    /// Issues draw calls for all prepared 3D world pickups in the active opaque world pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for (key, slot_idx) in &self.active_draws {
            if let Some(slot) = self.pools.get(key).and_then(|p| p.get(*slot_idx)) {
                slot.mesh.draw_in(pass);
            }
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
}
