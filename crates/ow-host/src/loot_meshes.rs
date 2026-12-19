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
use ow_assets::skeletal::SkeletalMesh;
use ow_assets::skeletal_lods::{bind_sequence_by_bone_name, lod0_to_skeletal_mesh};
use ow_assets::story_cast::{
    align_root_track_to_bind_convention, extract_material_diffuses_for_skeletal_mesh_from_packages,
    extract_material_normals_for_skeletal_mesh_from_packages,
};
use ow_core::DetMap;
use ow_package::package::Package;

use crate::anim::gpu::{
    MAX_BONES, SkinnedMaterialInput, SkinnedMaterialSpec, SkinnedMesh, SkinnedSharedPipelines,
    bind_normals,
};
use crate::anim::pose::{Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::frame::{Mat4, ToEngine};
use crate::interact::{LootContainerMeshHint, LootContainerTransformUpdate};
use crate::render::Lighting;
use crate::story_actors::{
    STORY_ACTOR_INK_STRENGTH, STORY_ACTOR_RIM_STRENGTH, STORY_ACTOR_SPECULAR_INTENSITY,
    STORY_ACTOR_SPECULAR_POWER, rgba_to_gpu_texture, story_actor_world_matrix,
};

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

/// CPU-decoded loot container mesh + cooked normals + diffuse/normal slot textures + optional opening animation clip.
#[derive(Debug, Clone)]
pub struct LoadedLootContainerTemplate {
    pub hint: LootContainerMeshHint,
    pub mesh: SkeletalMesh,
    /// Cooked smooth tangent-basis Z vertex normals parallel to `mesh.vertices` (falls back to
    /// [`bind_normals`] when empty or length-mismatched).
    pub normals: Vec<[f32; 3]>,
    pub material_diffuses: Vec<Option<(u32, u32, Vec<u8>)>>,
    pub material_normals: Vec<Option<(u32, u32, Vec<u8>)>>,
    pub open_clip: Option<(BoundClip, f32)>,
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

struct GpuLootTemplate {
    hint: LootContainerMeshHint,
    mesh: SkeletalMesh,
    skeleton: Skeleton,
    normals: Vec<[f32; 3]>,
    material_diffuses: Vec<Option<(u32, u32, Vec<u8>)>>,
    material_normals: Vec<Option<(u32, u32, Vec<u8>)>>,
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
        Some(Self {
            hint: loaded.hint,
            mesh: loaded.mesh,
            skeleton,
            normals,
            material_diffuses: loaded.material_diffuses,
            material_normals: loaded.material_normals,
            open_clip: loaded.open_clip,
        })
    }

    fn build_slot(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
    ) -> Result<SkinnedMesh, String> {
        let fallback = fallback_color_for_hint(self.hint);
        let (ink_strength, rim_strength, specular_intensity) =
            if self.hint == LootContainerMeshHint::BullymongPile {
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
        let max_section_mat = self
            .mesh
            .sections
            .iter()
            .map(|s| s.material.saturating_add(1))
            .max()
            .unwrap_or(0);
        let slot_count = max_section_mat.max(self.mesh.materials.len()).max(1);
        let mut specs = Vec::with_capacity(slot_count);
        for slot_idx in 0..slot_count {
            let dif_label = format!("loot_{:?}_{slot_idx}_dif", self.hint);
            let nrm_label = format!("loot_{:?}_{slot_idx}_nrm", self.hint);
            let gpu_diffuse = self
                .material_diffuses
                .get(slot_idx)
                .and_then(|opt| opt.as_ref())
                .and_then(|(w, h, rgba)| {
                    rgba_to_gpu_texture(&dif_label, *w, *h, rgba, LOOT_CONTAINER_MIP_CAP)
                });
            let gpu_normal = self
                .material_normals
                .get(slot_idx)
                .and_then(|opt| opt.as_ref())
                .and_then(|(w, h, rgba)| {
                    rgba_to_gpu_texture(&nrm_label, *w, *h, rgba, LOOT_CONTAINER_MIP_CAP)
                });
            specs.push(SkinnedMaterialSpec {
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
        SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            shared,
            &self.mesh,
            Some(&self.normals),
            &specs,
            Some(LOOT_CONTAINER_MIP_CAP),
        )
    }
}

/// Pooled GPU renderer for all cooked 3D skeletal loot containers in the active map.
pub struct LootContainerMeshLayer {
    templates: DetMap<LootContainerMeshHint, GpuLootTemplate>,
    pools: DetMap<LootContainerMeshHint, Vec<SkinnedMesh>>,
    active_draws: Vec<(LootContainerMeshHint, usize)>,
    shared: Option<Arc<SkinnedSharedPipelines>>,
}

impl LootContainerMeshLayer {
    pub fn new() -> Self {
        Self {
            templates: DetMap::new(),
            pools: DetMap::new(),
            active_draws: Vec::new(),
            shared: None,
        }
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

        let mut used_per_hint: DetMap<LootContainerMeshHint, usize> = DetMap::new();
        for (_, c_idx) in ranked {
            let c = &containers[c_idx];
            let Some(tmpl) = self.templates.get(&c.mesh_hint) else {
                continue;
            };
            let Some(world_mat) = story_actor_world_matrix(c.pos, c.yaw_rad, 1.0, 0.0) else {
                continue;
            };
            let affines = if let Some((clip, dur)) = &tmpl.open_clip {
                let frac = if c.lid_open_fraction.is_finite() {
                    c.lid_open_fraction.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let t = f64::from(frac) * f64::from(*dur);
                match tmpl.skeleton.sample(clip, t, Wrap::Clamp) {
                    Ok(pose) => skin_matrices(&tmpl.skeleton, &pose),
                    Err(_) => skin_matrices(&tmpl.skeleton, &tmpl.skeleton.bind_pose()),
                }
            } else {
                skin_matrices(&tmpl.skeleton, &tmpl.skeleton.bind_pose())
            };
            let palette: Vec<Mat4> = affines.iter().map(ToEngine::to_engine).collect();

            let pool = self.pools.entry(c.mesh_hint).or_default();
            let slot_idx = *used_per_hint.get(&c.mesh_hint).unwrap_or(&0);
            if slot_idx >= pool.len() {
                match tmpl.build_slot(device, queue, Arc::clone(&shared)) {
                    Ok(slot) => pool.push(slot),
                    Err(_) => continue,
                }
            }
            if let Some(slot) = pool.get(slot_idx) {
                if slot.skin(queue, encoder, &palette, &world_mat).is_err() {
                    continue;
                }
                slot.set_view(queue, view_projection, lighting);
                *used_per_hint.entry(c.mesh_hint).or_insert(0) = slot_idx + 1;
                self.active_draws.push((c.mesh_hint, slot_idx));
            }
        }
    }

    /// Issues draw calls for all prepared loot containers in the active opaque render pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for &(hint, slot_idx) in &self.active_draws {
            if let Some(slot) = self.pools.get(&hint).and_then(|p| p.get(slot_idx)) {
                slot.draw_in(pass);
            }
        }
    }
}

impl Default for LootContainerMeshLayer {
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
            open_clip: None,
        };
        let gpu_fb = GpuLootTemplate::from_loaded(fallback_tmpl).expect("fallback template");
        assert_eq!(gpu_fb.normals.len(), 3);
        assert!(gpu_fb.normals.iter().all(|n| n.iter().all(|c| c.is_finite())));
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
}
