//! 3rd-person Vault Hunter podium / New-U re-materialization skeletal renderer (`RerezMayaRenderer`).
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

/// Strictly lazy in-world 3rd-person Maya skeletal mesh renderer used ONLY during
/// `RespawnStage::ReMaterializing` (`Player_ReRez`), depth-tested inside Sanctuary's rotunda in
/// front of `FastTravelStation_0` (`14_real_rerez_at_station.png` & `14b_real_rerez_late.png`;
/// Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host presentation).
pub(super) struct LoadedRerezMaya {
    pub(super) body_skeleton: Skeleton,
    pub(super) body_palette: Vec<Mat4>,
    pub(super) body_gpu: SkinnedMesh,
    pub(super) head: Option<(Skeleton, Vec<Mat4>, SkinnedMesh)>,
}

pub(super) enum RerezMayaState {
    Uninitialized,
    Ready(Box<LoadedRerezMaya>),
    Unavailable,
}

/// Material parameters for [`RerezMayaRenderer::load_with_style`] distinguishing the cyan
/// New-U Re-Rez hologram (`hologram == true`) from the natural BL2 cel-shaded `Menumap` Front-End
/// podium Maya (`hologram == false`; lane WE-POLISH; AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED** host presentation).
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

/// Converts a `Menumap` `PlayerStandIn` actor location to grounded `Skel_SirenBody` feet coordinates
/// using the live-confirmed `-86.0 UU` `SkeletalMeshComponent.Translation.Z` offset.
pub(super) fn maya_standin_feet_pos(stand_in_loc: [f32; 3]) -> [f32; 3] {
    [
        stand_in_loc[0],
        stand_in_loc[1],
        stand_in_loc[2] - MAYA_STANDIN_MESH_OFFSET_Z,
    ]
}

pub(super) struct RerezMayaRenderer {
    pub(super) state: RerezMayaState,
    pub(super) ready_to_draw: bool,
}

impl RerezMayaRenderer {
    pub(super) fn new() -> Self {
        Self {
            state: RerezMayaState::Uninitialized,
            ready_to_draw: false,
        }
    }

    pub(super) fn load_with_style(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_format: wgpu::TextureFormat,
        cooked: &Path,
        hologram: bool,
    ) -> Result<LoadedRerezMaya, String> {
        let siren_path = ow_core::install::resolve(cooked, crate::inventory_scene::SIREN_STREAMING_PACKAGE)
            .ok()
            .flatten()
            .ok_or_else(|| "GD_Siren_Streaming_SF.upk not found".to_string())?;
        let siren_pkg = Package::load(&siren_path).map_err(|e| e.to_string())?;
        let find_skel = |pkg: &Package, full_path: &str| -> Option<i32> {
            for idx in 1..=pkg.exports.len() {
                let Ok(exp) = i32::try_from(idx) else { break };
                let Ok(obj) = pkg.object(exp) else { continue };
                if obj.class == 0 {
                    continue;
                }
                let Ok(cls) = pkg.path_of(obj.class) else { continue };
                if !cls.ends_with("SkeletalMesh") {
                    continue;
                }
                if pkg
                    .path_of(exp)
                    .is_ok_and(|p| p.eq_ignore_ascii_case(full_path))
                {
                    return Some(exp);
                }
            }
            None
        };
        let body_exp = find_skel(&siren_pkg, crate::inventory_scene::MAYA_BODY_MESH_PATH)
            .ok_or_else(|| "Skel_SirenBody export not found".to_string())?;
        let body_native = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&siren_pkg, body_exp)
            .map_err(|e| format!("decoding Skel_SirenBody: {e}"))?;
        let body_skeleton = Skeleton::new(&body_native.mesh)
            .map_err(|e| format!("building Skel_SirenBody skeleton: {e}"))?;
        let body_normals = bind_normals(&body_native.mesh);

        let style = maya_renderer_style(hologram);
        let shared = Arc::new(SkinnedSharedPipelines::new(device, scene_format));
        let make_specs = |count: usize, diffuse: Option<ow_assets::texture::GpuTexture>, normal: Option<ow_assets::texture::GpuTexture>| -> Vec<SkinnedMaterialSpec> {
            (0..count.max(1))
                .map(|_| SkinnedMaterialSpec {
                    base: crate::anim::gpu::SkinnedMaterialInput {
                        color_fallback: crate::anim::gpu::SKIN_COLOR,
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
        let load_tex = |pkg: &Package, needle: &str| -> Option<ow_assets::texture::GpuTexture> {
            let mut found = None;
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
                if pkg
                    .path_of(exp)
                    .is_ok_and(|p| p.to_ascii_lowercase().contains(needle))
                {
                    found = Some(exp);
                    break;
                }
            }
            let exp_idx = found?;
            ow_assets::texture::read_texture_for_gpu(
                pkg,
                exp_idx,
                4,
                &ow_package::props::NoArrayTypes,
                cooked,
            )
            .ok()
        };

        let body_diff = load_tex(&siren_pkg, "sirenbody_dif");
        let body_nrm = load_tex(&siren_pkg, "sirenbody_nrm");
        let body_specs = make_specs(body_native.mesh.materials.len(), body_diff, body_nrm);
        let body_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&shared),
            &body_native.mesh,
            Some(&body_normals),
            &body_specs,
            Some(1024),
        )
        .map_err(|e| format!("uploading rerez Maya body: {e}"))?;
        // For the natural `Menumap` podium (`hologram == false`), sample Maya's relaxed Siren idle
        // pose from `MAYA_INVENTORY_POSE_CANDIDATES` so she stands naturally instead of T-posing,
        // falling back cleanly to bind pose when no clip is available (`UNVERIFIED`).
        let body_pose = if !hologram {
            crate::inventory_scene::MAYA_INVENTORY_POSE_CANDIDATES
                .iter()
                .find_map(|&(set_path, seq_name)| {
                    let anim_set = ow_assets::anim_seq::load_anim_set(&siren_pkg, set_path).ok()?;
                    let seq_idx = anim_set
                        .sequences
                        .iter()
                        .position(|s| s.name.eq_ignore_ascii_case(seq_name))?;
                    let bound = anim_set.bind(seq_idx, &body_native.mesh).ok()?;
                    body_skeleton
                        .sample(&bound, 0.0, crate::anim::pose::Wrap::Loop)
                        .ok()
                })
                .unwrap_or_else(|| body_skeleton.bind_pose())
        } else {
            body_skeleton.bind_pose()
        };
        let body_palette: Vec<Mat4> = skin_matrices(&body_skeleton, &body_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();

        let head = ow_core::install::resolve(cooked, crate::inventory_scene::SIREN_HEAD_DEFAULT_PACKAGE)
            .ok()
            .flatten()
            .and_then(|p| Package::load(&p).ok())
            .and_then(|head_pkg| {
                let exp = find_skel(&head_pkg, crate::inventory_scene::MAYA_HEAD_MESH_PATH)?;
                let head_native = ow_assets::skeletal_lods::lod0_to_skeletal_mesh(&head_pkg, exp).ok()?;
                let head_skel = Skeleton::new(&head_native.mesh).ok()?;
                let head_normals = bind_normals(&head_native.mesh);
                let head_diff = load_tex(&head_pkg, "sirenhead_dif");
                let head_nrm = load_tex(&head_pkg, "sirenhead_nrm");
                let head_specs = make_specs(head_native.mesh.materials.len(), head_diff, head_nrm);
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
                let head_pose = if !hologram {
                    let bone_map =
                        crate::inventory_scene::build_master_pose_map(&body_skeleton, &head_skel);
                    crate::inventory_scene::evaluate_master_pose(&head_skel, &bone_map, &body_pose)
                } else {
                    head_skel.bind_pose()
                };
                let head_palette: Vec<Mat4> = skin_matrices(&head_skel, &head_pose)
                    .iter()
                    .map(Affine::to_engine)
                    .collect();
                Some((head_skel, head_palette, head_gpu))
            });

        Ok(LoadedRerezMaya {
            body_skeleton,
            body_palette,
            body_gpu,
            head,
        })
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
        self.ready_to_draw = true;
    }

    /// Skins Maya's 3rd-person body + head at a `PlayerStandIn` actor location `feet_pos` (subtracting
    /// the live-confirmed `86.0 UU` `SkeletalMeshComponent.Translation.Z` offset so her boots ground
    /// cleanly on the Pandora dirt) facing `rotation.yaw` under natural scene `lighting`, used for the
    /// live `Menumap.upk` Front-End podium (`PlayerStandIn`; lane WE-INT / WE3 / WE-POLISH; AI-assisted
    /// (Antigravity / Gemini 4 Neon)).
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
        if !feet_pos.iter().all(|c| c.is_finite()) {
            return;
        }
        if matches!(self.state, RerezMayaState::Uninitialized) {
            if let Some(dir) = cooked {
                match Self::load_with_style(device, queue, scene_format, dir, hologram) {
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
        self.ready_to_draw = true;
    }

    pub(super) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if !self.ready_to_draw {
            return;
        }
        if let RerezMayaState::Ready(loaded) = &self.state {
            loaded.body_gpu.draw_in(pass);
            if let Some((_, _, head_gpu)) = loaded.head.as_ref() {
                head_gpu.draw_in(pass);
            }
        }
    }
}

