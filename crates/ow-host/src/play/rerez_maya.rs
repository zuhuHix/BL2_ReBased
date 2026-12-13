//! 3rd-person Vault Hunter podium / New-U re-materialization skeletal renderer (`RerezMayaRenderer`).
//! Extracted from `play.rs` without behaviour change and upgraded in lane WF2 to support all 6
//! Borderlands 2 Vault Hunters lazily on the live `Menumap` podium (`UNVERIFIED` host presentation;
//! AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

/// Strictly lazy in-world 3rd-person Vault Hunter skeletal mesh + GPU buffers used for both
/// `RespawnStage::ReMaterializing` (`Player_ReRez`, hologram mode) and the live `Menumap`
/// Front-End 6-class podium (`!hologram`, animated in `Idle_Inventory`; Wave 2 + lane WF2,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub(super) struct LoadedRerezMaya {
    pub(super) body_skeleton: Skeleton,
    pub(super) body_palette: Vec<Mat4>,
    pub(super) body_gpu: SkinnedMesh,
    pub(super) head: Option<(Skeleton, Vec<Mat4>, SkinnedMesh)>,
    /// Bound `Idle_Inventory` (or fallback idle) clip for live podium animation (`None` for
    /// hologram mode or when no clip bound).
    pub(super) idle_clip: Option<ow_assets::animation::BoundClip>,
    /// Master-pose bone-name transfer map from `head` skeleton bones to `body_skeleton` bones.
    pub(super) head_master_map: Vec<Option<usize>>,
    /// Wall-clock start instant driving looping `Idle_Inventory` podium playback.
    pub(super) anim_origin: Instant,
}

impl LoadedRerezMaya {
    /// Advances the bound `Idle_Inventory` clip to `elapsed_secs` (looping) and refreshes the body
    /// and master-pose head skin palettes (`UNVERIFIED` host presentation). No-op when no idle clip
    /// is bound (preserves precomputed bind-pose palettes).
    pub(super) fn update_pose_at(&mut self, elapsed_secs: f64) {
        let Some(ref clip) = self.idle_clip else {
            return;
        };
        let t = if elapsed_secs.is_finite() && elapsed_secs >= 0.0 {
            elapsed_secs
        } else {
            0.0
        };
        let Ok(body_pose) = self
            .body_skeleton
            .sample(clip, t, crate::anim::pose::Wrap::Loop)
        else {
            return;
        };
        self.body_palette = skin_matrices(&self.body_skeleton, &body_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();
        if let Some((head_skel, head_palette, _)) = self.head.as_mut() {
            let head_pose = crate::inventory_scene::evaluate_master_pose(
                head_skel,
                &self.head_master_map,
                &body_pose,
            );
            *head_palette = skin_matrices(head_skel, &head_pose)
                .iter()
                .map(Affine::to_engine)
                .collect();
        }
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

pub(super) fn maya_renderer_style(hologram: bool) -> MayaRendererStyle {
    if hologram {
        MayaRendererStyle {
            emissive_color: [0.06, 0.38, 0.58],
            ink_strength: 0.62,
            specular_intensity: 0.24,
            specular_power: 24.0,
            metallic: 0.12,
            rim_strength: 0.85,
        }
    } else {
        MayaRendererStyle {
            emissive_color: [0.0, 0.0, 0.0],
            ink_strength: 0.72,
            specular_intensity: 0.18,
            specular_power: 24.0,
            metallic: 0.06,
            rim_strength: 0.22,
        }
    }
}

/// Confirmed in running `Borderlands2.exe` (2026-12-13 `bl-sdk` live probe on `Menumap`):
/// `PlayerStandIn_2.SkeletalMeshComponent.Translation = [0.0, 0.0, -86.0]` (`Location.Z = 24272.836`,
/// `feet_z_from_bounds = 24187.246`).
pub(super) const MAYA_STANDIN_MESH_OFFSET_Z: f32 = 86.0;

/// Converts a UE3 pawn capsule center (`Pawn.Location`, e.g. New-U re-rez) to grounded
/// world-space feet coordinates by subtracting Maya's 80 UU capsule half-height (`UNVERIFIED`
/// host stand-in; matches `ow-assets/src/movement/mover.rs:90`).
pub(super) fn maya_grounded_feet_pos(capsule_center: [f32; 3]) -> [f32; 3] {
    [capsule_center[0], capsule_center[1], capsule_center[2] - 80.0]
}

/// Converts a `Menumap` `PlayerStandIn` actor location to grounded 3rd-person Vault Hunter feet
/// coordinates using the live-confirmed `-86.0 UU` `SkeletalMeshComponent.Translation.Z` offset.
pub(super) fn maya_standin_feet_pos(stand_in_loc: [f32; 3]) -> [f32; 3] {
    [
        stand_in_loc[0],
        stand_in_loc[1],
        stand_in_loc[2] - MAYA_STANDIN_MESH_OFFSET_Z,
    ]
}

pub(super) struct RerezMayaRenderer {
    /// Hologram (`RespawnStage::ReMaterializing`) Maya state, preserved for 100% backwards
    /// compatibility with the New-U re-materialization path.
    pub(super) state: RerezMayaState,
    /// Lazy per-Vault-Hunter GPU mesh/texture cache for `Menumap` podium rendering (`!hologram`).
    pub(super) podium_cache: BTreeMap<VaultHunterId, RerezMayaState>,
    /// Active Vault Hunter class selected for `Menumap` podium mode (defaults to `Siren`).
    pub(super) active_class: VaultHunterClass,
    /// Which prepared cache slot [`Self::draw`] should submit for the current frame.
    pub(super) active_draw_target: Option<ActiveDrawTarget>,
    pub(super) ready_to_draw: bool,
}

impl RerezMayaRenderer {
    pub(super) fn new() -> Self {
        Self {
            state: RerezMayaState::Uninitialized,
            podium_cache: BTreeMap::new(),
            active_class: VaultHunterClass::Siren,
            active_draw_target: None,
            ready_to_draw: false,
        }
    }

    /// Selects the active Vault Hunter class for `Menumap` podium rendering (`!hologram`).
    /// Does not perform any disk or GPU work eagerly; the selected class is loaded lazily on the
    /// next [`Self::prepare_at_feet`] call.
    #[allow(dead_code)]
    pub(super) fn set_active_vault_hunter(&mut self, class: VaultHunterClass) {
        if self.active_class != class {
            self.active_class = class;
            if matches!(self.active_draw_target, Some(ActiveDrawTarget::Podium(_))) {
                self.ready_to_draw = false;
                self.active_draw_target = None;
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

    /// CPU-side lazy podium asset loader with missing-DLC caching: returns the decoded
    /// [`ow_assets::skeletal_lods::LoadedVaultHunterPodiumMesh`] on success, or records
    /// [`RerezMayaState::Unavailable`] for `class` in [`Self::podium_cache`] without panicking
    /// when `cooked` is absent or the optional DLC package (`Tulip` / `Lilac`) is not installed.
    pub(super) fn load_podium_cpu_or_mark_unavailable(
        &mut self,
        class: VaultHunterClass,
        cooked: Option<&Path>,
    ) -> Result<ow_assets::skeletal_lods::LoadedVaultHunterPodiumMesh, String> {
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

    /// Uploads a CPU-decoded [`ow_assets::skeletal_lods::LoadedVaultHunterPodiumMesh`] (body +
    /// optional head + diffuse/normal textures + `Idle_Inventory` clip) into GPU buffers with
    /// [`maya_renderer_style`].
    pub(super) fn upload_podium_mesh(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_format: wgpu::TextureFormat,
        podium: ow_assets::skeletal_lods::LoadedVaultHunterPodiumMesh,
        hologram: bool,
    ) -> Result<LoadedRerezMaya, String> {
        let body_skeleton = Skeleton::new(&podium.body_mesh.mesh)
            .map_err(|e| format!("building {:?} body skeleton: {e}", podium.id))?;
        let body_normals = bind_normals(&podium.body_mesh.mesh);
        let style = maya_renderer_style(hologram);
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
        let shared = Arc::new(SkinnedSharedPipelines::new(device, scene_format));
        let make_specs = |count: usize,
                          diffuse: Option<ow_assets::texture::GpuTexture>,
                          normal: Option<ow_assets::texture::GpuTexture>|
         -> Vec<SkinnedMaterialSpec> {
            (0..count.max(1))
                .map(|_| SkinnedMaterialSpec {
                    base: crate::anim::gpu::SkinnedMaterialInput {
                        color_fallback: fallback_color,
                        emissive_color: style.emissive_color,
                        ..crate::anim::gpu::SkinnedMaterialInput::default()
                    },
                    gpu_diffuse: diffuse.clone(),
                    gpu_normal: normal.clone(),
                    ink_strength: style.ink_strength,
                    specular_intensity: style.specular_intensity,
                    specular_power: style.specular_power,
                    metallic: style.metallic,
                    rim_strength: style.rim_strength,
                    ..SkinnedMaterialSpec::default()
                })
                .collect()
        };

        let body_specs = make_specs(
            podium.body_mesh.mesh.materials.len(),
            podium.body_diffuse,
            podium.body_normal,
        );
        let body_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&shared),
            &podium.body_mesh.mesh,
            Some(&body_normals),
            &body_specs,
            Some(1024),
        )
        .map_err(|e| format!("uploading {:?} body mesh: {e}", podium.id))?;

        let idle_clip = if !hologram { podium.idle_clip } else { None };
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
        let head = podium.head_mesh.and_then(|head_native| {
            let head_skel = Skeleton::new(&head_native.mesh).ok()?;
            let head_normals = bind_normals(&head_native.mesh);
            let head_specs = make_specs(
                head_native.mesh.materials.len(),
                podium.head_diffuse,
                podium.head_normal,
            );
            let head_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
                device,
                queue,
                shared,
                &head_native.mesh,
                Some(&head_normals),
                &head_specs,
                Some(1024),
            )
            .ok()?;
            let bone_map =
                crate::inventory_scene::build_master_pose_map(&body_skeleton, &head_skel);
            let head_pose = if !hologram {
                crate::inventory_scene::evaluate_master_pose(&head_skel, &bone_map, &body_pose)
            } else {
                head_skel.bind_pose()
            };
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
        Self::upload_podium_mesh(device, queue, scene_format, podium, hologram)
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
        self.active_draw_target = None;
        let Some(vis) = visual else {
            return;
        };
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
        let _ = &loaded.body_skeleton;
        let yaw_ru = frame::normalize_axis(
            (f64::from(vis.yaw_rad) * (65536.0 / std::f64::consts::TAU)).round() as i32,
        );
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
        let world_mat = world_affine.to_engine();
        if loaded
            .body_gpu
            .skin(queue, encoder, &loaded.body_palette, &world_mat)
            .is_err()
        {
            return;
        }
        let mut rerez_lighting = *lighting;
        rerez_lighting.sky_upper = [
            (rerez_lighting.sky_upper[0] * 0.5 + 0.18).min(1.5),
            (rerez_lighting.sky_upper[1] * 0.5 + 0.85).min(1.5),
            (rerez_lighting.sky_upper[2] * 0.5 + 1.10).min(1.5),
        ];
        loaded.body_gpu.set_view(queue, vp, &rerez_lighting);
        if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
            && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
        {
            head_gpu.set_view(queue, vp, &rerez_lighting);
        }
        self.active_draw_target = Some(ActiveDrawTarget::Hologram);
        self.ready_to_draw = true;
    }

    /// Skins the active Vault Hunter's 3rd-person body + head at a `PlayerStandIn` actor location
    /// `feet_pos` (subtracting the live-confirmed `86.0 UU` `SkeletalMeshComponent.Translation.Z`
    /// offset so boots ground cleanly on the Pandora dirt) facing `rotation.yaw` under natural
    /// scene `lighting`, animated in `Idle_Inventory` when `!hologram`, used for the live
    /// `Menumap.upk` Front-End podium (`PlayerStandIn`; lane WE-INT / WE3 / WE-POLISH / WF2;
    /// AI-assisted (Antigravity / Gemini 4 Neon)).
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
        self.ready_to_draw = false;
        self.active_draw_target = None;
        if !feet_pos.iter().all(|c| c.is_finite()) {
            return;
        }
        let yaw_ru = frame::normalize_axis(rotation.yaw);
        let grounded_pos = maya_standin_feet_pos(feet_pos);
        let Some(world_affine) = Placement::new(
            grounded_pos,
            Rotator::new(0, yaw_ru, 0),
            1.0,
            [1.0, 1.0, 1.0],
        )
        .affine() else {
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
            if loaded
                .body_gpu
                .skin(queue, encoder, &loaded.body_palette, &world_mat)
                .is_err()
            {
                return;
            }
            loaded.body_gpu.set_view(queue, vp, lighting);
            if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
                && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
            {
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
                match Self::upload_podium_mesh(device, queue, scene_format, cpu_mesh, false) {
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
        let elapsed_secs = loaded.anim_origin.elapsed().as_secs_f64();
        loaded.update_pose_at(elapsed_secs);
        if loaded
            .body_gpu
            .skin(queue, encoder, &loaded.body_palette, &world_mat)
            .is_err()
        {
            return;
        }
        loaded.body_gpu.set_view(queue, vp, lighting);
        if let Some((_, head_palette, head_gpu)) = loaded.head.as_mut()
            && head_gpu.skin(queue, encoder, head_palette, &world_mat).is_ok()
        {
            head_gpu.set_view(queue, vp, lighting);
        }
        self.active_draw_target = Some(ActiveDrawTarget::Podium(active_id));
        self.ready_to_draw = true;
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.ready_to_draw {
            return;
        }
        let target_state = match self.active_draw_target {
            Some(ActiveDrawTarget::Hologram) => Some(&self.state),
            Some(ActiveDrawTarget::Podium(id)) => self.podium_cache.get(&id),
            None => None,
        };
        if let Some(RerezMayaState::Ready(loaded)) = target_state {
            loaded.body_gpu.draw_in(pass);
            if let Some((_, _, head_gpu)) = loaded.head.as_ref() {
                head_gpu.draw_in(pass);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_renderer_starts_lazy_with_siren_active() {
        let renderer = RerezMayaRenderer::new();
        assert_eq!(renderer.active_vault_hunter(), VaultHunterClass::Siren);
        assert_eq!(renderer.cached_podium_count(), 0);
        assert!(!renderer.ready_to_draw);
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

        // Missing cooked dir also falls back cleanly.
        let err_none = renderer
            .load_podium_cpu_or_mark_unavailable(VaultHunterClass::Commando, None)
            .unwrap_err();
        assert!(err_none.contains("no cooked directory"));
        assert!(matches!(
            renderer.cached_podium_state(VaultHunterClass::Commando),
            Some(RerezMayaState::Unavailable)
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hologram_and_podium_styles_and_feet_offsets_remain_backwards_compatible() {
        let holo = maya_renderer_style(true);
        assert_eq!(holo.emissive_color, [0.06, 0.38, 0.58]);
        assert!((holo.rim_strength - 0.85).abs() < 1e-6);

        let podium = maya_renderer_style(false);
        assert_eq!(podium.emissive_color, [0.0, 0.0, 0.0]);
        assert!((podium.rim_strength - 0.22).abs() < 1e-6);

        assert_eq!(maya_grounded_feet_pos([10.0, 20.0, 180.0]), [10.0, 20.0, 100.0]);
        assert_eq!(maya_standin_feet_pos([10.0, 20.0, 186.0]), [10.0, 20.0, 100.0]);
    }
}

