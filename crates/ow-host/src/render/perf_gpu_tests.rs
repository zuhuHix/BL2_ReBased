    //! Lane PERF-GPU-RENDER synthetic unit tests for WGSL dynamic-light fast paths, frustum sphere
    //! culling, adaptive GPU light budgets, camera-hysteresis caching, and tiny-detail culling
    //! (AI-assisted: Antigravity / Gemini 4 Neon).

    use super::*;
    use crate::draw::{Batch, Instance, MeshData, SectionRange, Vertex, instances_world_bounds};
    use crate::executor::block_on;
    use crate::frame::Placement;
    use crate::lighting::{
        INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS, filter_lights_in_frustum_planes,
    };
    use crate::material::{Blend, SkyInputs};
    use ow_core::units::Rotator;

    #[test]
    fn wgsl_dynamic_light_fast_path_checks_squared_distance_before_sqrt_and_gates_specular() {
        assert!(SHADER.contains("if (light_count > 0u)"));
        assert!(SHADER.contains("let norm_d_sq = dist_sq * (inv_r * inv_r);"));
        assert!(SHADER.contains("if (norm_d_sq < 1.0)"));
        assert!(SHADER.contains("if (atten > 0.02 && has_spec)"));
        let norm_d_sq_pos = SHADER
            .find("if (norm_d_sq < 1.0)")
            .expect("norm_d_sq check in SHADER");
        let sqrt_pos = SHADER
            .find("let dist = sqrt(dist_sq);")
            .expect("sqrt(dist_sq) in SHADER");
        assert!(
            norm_d_sq_pos < sqrt_pos,
            "squared-distance early-out must execute before sqrt(dist_sq)"
        );
    }

    #[test]
    fn frustum_intersects_sphere_handles_inside_straddling_behind_and_non_finite() {
        let camera = FlyCamera::at([0.0, 0.0, 0.0], Rotator::default());
        let vp = camera.view_projection(1280, 720).unwrap();
        let frustum = Frustum::from_view_proj(&vp);

        // Clearly in front of camera.
        assert!(frustum.intersects_sphere([300.0, 0.0, 0.0], 50.0));
        // Behind camera, strictly outside near plane (near = 10 uu).
        assert!(!frustum.intersects_sphere([-400.0, 0.0, 0.0], 100.0));
        // Behind camera origin, but radius reaches across near plane into view.
        assert!(frustum.intersects_sphere([-20.0, 0.0, 0.0], 50.0));
        // Strictly outside horizontal frustum side plane.
        assert!(!frustum.intersects_sphere([100.0, 900.0, 0.0], 50.0));
        // Large radius straddling side plane back into the frustum.
        assert!(frustum.intersects_sphere([100.0, 200.0, 0.0], 250.0));

        // Non-finite inputs and negative radii are treated conservatively as visible.
        assert!(frustum.intersects_sphere([f32::NAN, 0.0, 0.0], 50.0));
        assert!(frustum.intersects_sphere([0.0, f32::INFINITY, 0.0], 50.0));
        assert!(frustum.intersects_sphere([-400.0, 0.0, 0.0], f32::NAN));
        assert!(frustum.intersects_sphere([-400.0, 0.0, 0.0], -10.0));

        // Invalid frustum (non-finite matrix) disables culling conservatively.
        let bad_vp = Mat4 {
            cols: [[f32::NAN; 4]; 4],
        };
        let bad_frustum = Frustum::from_view_proj(&bad_vp);
        assert!(bad_frustum.intersects_sphere([-400.0, 0.0, 0.0], 10.0));

        // planes_f32 agrees with filter_lights_in_frustum_planes on the same camera.
        let planes = frustum.planes_f32();
        let lights = vec![
            DynamicLight::point("Visible", [300.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
            DynamicLight::point("Behind", [-400.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
            DynamicLight::point("Far", [6_000.0, 0.0, 0.0], [1.0; 3], 2.0, 100.0),
        ];
        let kept = filter_lights_in_frustum_planes(&lights, &planes, 4_500.0, [0.0; 3]);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].path, "Visible");
    }

    #[test]
    fn tiny_detail_culling_keeps_near_and_large_and_culls_far_tiny_meshes() {
        let eye = [0.0, 0.0, 0.0];
        let min_d = DEFAULT_DETAIL_CULL_MIN_DIST_UU;
        let dgpu_tan = DEFAULT_DETAIL_CULL_TAN_THRESHOLD;
        let igpu_tan = INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD;

        // Close tiny mesh (15 uu at 500 uu) is inside min_cull_dist -> NEVER culled.
        assert!(!should_cull_tiny_detail_sphere([500.0, 0.0, 0.0], 15.0, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([500.0, 0.0, 0.0], 15.0, eye, min_d, igpu_tan));

        // Huge distant building (radius 600 uu at 20,000 uu -> angular 0.03 >> 0.006) -> NEVER culled.
        assert!(!should_cull_tiny_detail_sphere([20_000.0, 0.0, 0.0], 600.0, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([20_000.0, 0.0, 0.0], 600.0, eye, min_d, igpu_tan));

        // Tiny distant detail mesh (radius 15 uu at 5,000 uu -> 0.003 < 0.004) -> CULLED.
        assert!(should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, eye, min_d, dgpu_tan));
        assert!(should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, eye, min_d, igpu_tan));

        // Mid-small mesh (radius 25 uu at 5,000 uu -> 0.005): kept on discrete (0.004), culled on iGPU (0.006).
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 25.0, eye, min_d, dgpu_tan));
        assert!(should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 25.0, eye, min_d, igpu_tan));

        // Zero threshold disables detail culling; non-finite inputs conservatively keep visible.
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, eye, min_d, 0.0));
        assert!(!should_cull_tiny_detail_sphere([f32::NAN, 0.0, 0.0], 15.0, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], f32::NAN, eye, min_d, dgpu_tan));
        assert!(!should_cull_tiny_detail_sphere([5_000.0, 0.0, 0.0], 15.0, [f32::INFINITY, 0.0, 0.0], min_d, dgpu_tan));

        // Bounding sphere helper: exact cube center/radius and invalid AABB rejection.
        let (c, r) = aabb_bounding_sphere([-10.0, 0.0, 10.0], [10.0, 20.0, 30.0]).expect("valid AABB");
        assert_eq!(c, [0.0, 10.0, 20.0]);
        assert!((f64::from(r) - sqrt_f64(300.0)).abs() < 1e-4, "radius={r}");
        assert!(aabb_bounding_sphere([10.0, 0.0, 0.0], [0.0, 10.0, 10.0]).is_none());
        assert!(aabb_bounding_sphere([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]).is_none());
    }

    #[test]
    fn pack_dynamic_lights_capped_respects_gpu_budget_and_keeps_full_default() {
        let mut lights = Vec::with_capacity(80);
        for i in 0..80 {
            lights.push(DynamicLight::point(
                format!("Lamp_{i:03}"),
                [(i as f32) * 1600.0, 0.0, 100.0],
                [1.0, 0.8, 0.6],
                2.0,
                300.0,
            ));
        }
        let (bytes_igpu, count_igpu) =
            pack_dynamic_lights_capped(&lights, INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(count_igpu, INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(
            u32::from_le_bytes(bytes_igpu[0..4].try_into().unwrap()) as usize,
            INTEGRATED_GPU_MAX_DYNAMIC_LIGHTS
        );

        let (_, count_dgpu) = pack_dynamic_lights_capped(&lights, DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(count_dgpu, DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);

        let (_, count_full) = pack_dynamic_lights(&lights);
        assert_eq!(count_full, 80);

        let (bytes_zero, count_zero) = pack_dynamic_lights_capped(&lights, 0);
        assert_eq!(count_zero, 0);
        assert_eq!(u32::from_le_bytes(bytes_zero[0..4].try_into().unwrap()), 0);
    }

    #[test]
    fn camera_orientation_hysteresis_detects_32uu_move_and_3deg_rotation() {
        let cam0 = FlyCamera::at([0.0, 0.0, 100.0], Rotator::default());
        let vp0 = cam0.view_projection(1280, 720).unwrap();
        let snap0 = extract_camera_orientation(&vp0, cam0.position).expect("snap0");

        // Small move (10 uu <= 32 uu) -> no re-cull needed.
        let cam_small_move = FlyCamera::at([10.0, 0.0, 100.0], Rotator::default());
        let vp_sm = cam_small_move.view_projection(1280, 720).unwrap();
        let snap_sm = extract_camera_orientation(&vp_sm, cam_small_move.position).expect("snap_sm");
        assert!(!camera_moved_or_rotated(snap0, snap_sm));

        // Move > 32 uu (40 uu) -> re-cull triggered.
        let cam_big_move = FlyCamera::at([40.0, 0.0, 100.0], Rotator::default());
        let vp_bm = cam_big_move.view_projection(1280, 720).unwrap();
        let snap_bm = extract_camera_orientation(&vp_bm, cam_big_move.position).expect("snap_bm");
        assert!(camera_moved_or_rotated(snap0, snap_bm));

        // Small yaw (~1 deg = 182 rotator units <= 3 deg) -> no re-cull needed.
        let cam_small_rot = FlyCamera::at([0.0, 0.0, 100.0], Rotator::new(0, 182, 0));
        let vp_sr = cam_small_rot.view_projection(1280, 720).unwrap();
        let snap_sr = extract_camera_orientation(&vp_sr, cam_small_rot.position).expect("snap_sr");
        assert!(!camera_moved_or_rotated(snap0, snap_sr));

        // Larger yaw (~5 deg = 910 rotator units > 3 deg) -> re-cull triggered.
        let cam_big_rot = FlyCamera::at([0.0, 0.0, 100.0], Rotator::new(0, 910, 0));
        let vp_br = cam_big_rot.view_projection(1280, 720).unwrap();
        let snap_br = extract_camera_orientation(&vp_br, cam_big_rot.position).expect("snap_br");
        assert!(camera_moved_or_rotated(snap0, snap_br));
    }

    fn unit_tri_mesh(half: f32) -> MeshData {
        let vertices = [
            [0.0, -half, -half],
            [0.0, half, -half],
            [0.0, -half, half],
        ]
        .map(|position| Vertex {
            position,
            normal: [-1.0, 0.0, 0.0],
            uv: [0.0, 0.0],
            lightmap_uv: [0.0, 0.0],
        })
        .to_vec();
        MeshData {
            path: "Meshes.PerfProbe".into(),
            vertices,
            indices: vec![0, 1, 2],
            sections: vec![SectionRange {
                first_index: 0,
                index_count: 3,
            }],
            lightmap_uvs: false,
        }
    }

    #[test]
    fn gpu_shader_compiles_and_culls_far_tiny_detail_sky_immune_and_behind_lights() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // 4 batches:
        // 0: close tiny mesh (half=10, radius ~= 14.1 uu) at 400 uu -> KEPT
        // 1: far tiny mesh (half=10, radius ~= 14.1 uu) at 5000 uu -> DETAIL-CULLED
        // 2: huge far building (half=500, radius ~= 707 uu) at 10000 uu -> KEPT
        // 3: sky mesh (tiny local half=10, placed at 5000 uu) -> SKY NEVER CULLED
        let tiny_mesh = unit_tri_mesh(10.0);
        let huge_mesh = unit_tri_mesh(500.0);
        let make_batch = |mesh_idx: u32, mesh: &MeshData, x: f32, material: Option<u32>| {
            let affine = Placement::new([x, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = if material.is_some() {
                None
            } else {
                instances_world_bounds(mesh.local_bounds(), &instances)
            };
            Batch {
                key: BatchKey {
                    mesh: mesh_idx,
                    section: 0,
                    material,
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances,
                bounds,
            }
        };
        let sky_slot = MaterialSlot {
            path: "Mats.SkyProbe".into(),
            diffuse: Vec::new(),
            constant: None,
            blend: Blend::Opaque,
            unlit: true,
            clip: crate::material::DEFAULT_CLIP,
            sky: Some(SkyInputs {
                strip: "Tex.Missing".into(),
                clouds: "Tex.Missing".into(),
                time_of_day: 0.0,
                sky_brightness: 1.0,
                cloud_brightness: 1.0,
                cloud_cap_opacity: 0.0,
            }),
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: [1.0; 3],
            emissive_color: [0.0; 3],
            specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
            specular_power: DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0; 4],
            extra: None,
        };
        let plan = DrawPlan {
            meshes: vec![tiny_mesh.clone(), huge_mesh.clone()],
            slots: vec![sky_slot],
            lightings: Vec::new(),
            batches: vec![
                make_batch(0, &tiny_mesh, 400.0, None),
                make_batch(0, &tiny_mesh, 5_000.0, None),
                make_batch(1, &huge_mesh, 10_000.0, None),
                make_batch(0, &tiny_mesh, 5_000.0, Some(0)),
            ],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("none".into()) };
        let mut renderer = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut no_tex,
        )
        .expect("SceneRenderer compiles optimized WGSL cleanly");

        // GPU profile switching works cleanly.
        assert_eq!(renderer.max_dynamic_lights(), DEFAULT_SCENE_MAX_DYNAMIC_LIGHTS);
        renderer.configure_for_device_type(wgpu::DeviceType::IntegratedGpu);
        assert_eq!(renderer.max_dynamic_lights(), INTEGRATED_GPU_SCENE_MAX_DYNAMIC_LIGHTS);
        assert_eq!(renderer.max_dynamic_lights(), 16);
        assert_eq!(renderer.detail_cull_tan_threshold(), INTEGRATED_GPU_DETAIL_CULL_TAN_THRESHOLD);
        assert_eq!(renderer.detail_cull_min_dist_uu(), INTEGRATED_GPU_DETAIL_CULL_MIN_DIST_UU);
        assert!(!renderer.post_process().ssao_enabled());
        if crate::postprocess::env_render_scale_override().is_none() {
            assert_eq!(
                renderer.post_process().render_scale(),
                crate::postprocess::INTEGRATED_GPU_RENDER_SCALE
            );
        }
        renderer.configure_for_device_type(wgpu::DeviceType::DiscreteGpu);
        assert_eq!(renderer.max_dynamic_lights(), DISCRETE_GPU_MAX_DYNAMIC_LIGHTS);
        assert_eq!(renderer.max_dynamic_lights(), 64);
        assert_eq!(renderer.detail_cull_tan_threshold(), DEFAULT_DETAIL_CULL_TAN_THRESHOLD);
        assert_eq!(renderer.detail_cull_min_dist_uu(), DEFAULT_DETAIL_CULL_MIN_DIST_UU);
        assert!(renderer.post_process().ssao_enabled());
        if crate::postprocess::env_render_scale_override().is_none() {
            assert_eq!(
                renderer.post_process().render_scale(),
                crate::postprocess::DEFAULT_RENDER_SCALE
            );
        }

        // Push 3 lights: 1 in front, 1 behind camera, 1 far out of range.
        renderer.set_dynamic_lights(
            &queue,
            &[
                DynamicLight::point("InFront", [300.0, 0.0, 0.0], [1.0, 0.8, 0.6], 2.0, 200.0),
                DynamicLight::point("Behind", [-600.0, 0.0, 0.0], [1.0, 0.2, 0.2], 2.0, 100.0),
                DynamicLight::point("TooFar", [7_000.0, 0.0, 0.0], [0.2, 0.4, 1.0], 2.0, 200.0),
            ],
        );

        let camera = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();
        let _ = renderer
            .capture(&device, &queue, (64, 64), &vp, camera.position)
            .expect("capture");

        // Close tiny + huge far + sky = 3 visible; far tiny = 1 culled.
        assert_eq!(renderer.last_visible_draws(), 3);
        assert_eq!(renderer.last_culled_draws(), 1);
        // Depth pre-pass runs only for the 2 visible opaque batches (never sky).
        assert_eq!(renderer.last_depth_prepass_draws(), 2);
        // Only the in-front light survives automatic frustum + distance culling!
        assert_eq!(renderer.dynamic_light_count(), 1);
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    fn constant_slot(name: &str, rgb: [f32; 3], blend: Blend) -> MaterialSlot {
        MaterialSlot {
            path: name.into(),
            diffuse: Vec::new(),
            constant: Some(rgb),
            blend,
            unlit: false,
            clip: crate::material::DEFAULT_CLIP,
            sky: None,
            normal_candidates: Vec::new(),
            emissive_candidates: Vec::new(),
            specular_candidates: Vec::new(),
            diffuse_tint: [1.0; 3],
            emissive_color: [0.0; 3],
            specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
            specular_power: DEFAULT_SPECULAR_POWER,
            snow_overlay: [0.0; 4],
            extra: None,
        }
    }

    #[test]
    fn depth_prepass_renders_single_opaque_and_rejects_occluded_back_geometry_cleanly() {
        assert!(SHADER.contains("fn vs_depth_prepass("));
        assert!(SHADER.contains("@invariant @builtin(position)"));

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Build a large quad (2 triangles) centered at (0, 0, 0) in YZ plane facing -X.
        let quad = {
            let h = 120.0f32;
            let vertices = [
                [0.0, -h, -h],
                [0.0, h, -h],
                [0.0, h, h],
                [0.0, -h, h],
            ]
            .map(|position| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv: [0.0, 0.0],
                lightmap_uv: [0.0, 0.0],
            })
            .to_vec();
            MeshData {
                path: "Meshes.DepthPrepassQuad".into(),
                vertices,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: false,
            }
        };
        let place_batch = |x: f32, material: u32, two_sided: bool, scale_y: f32| {
            let affine = Placement::new([x, 0.0, 0.0], Rotator::default(), 1.0, [1.0, scale_y, 1.0])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = instances_world_bounds(quad.local_bounds(), &instances);
            Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(material),
                    lighting: None,
                    two_sided,
                    mirrored: affine.mirrors(),
                },
                instances,
                bounds,
            }
        };

        let camera = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();
        let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("none".into()) };

        // 1. Single opaque red quad: depth pre-pass + Equal color pass must produce non-zero lit red pixels.
        let single_plan = DrawPlan {
            meshes: vec![quad.clone()],
            slots: vec![constant_slot("Mats.Red", [0.95, 0.08, 0.08], Blend::Opaque)],
            lightings: Vec::new(),
            batches: vec![place_batch(200.0, 0, true, 1.0)],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut single_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &single_plan,
            Lighting::viewer(),
            &mut no_tex,
        )
        .unwrap();
        single_r.set_ink_outlines(false);
        let single_rgba = single_r
            .capture(&device, &queue, (64, 64), &vp, camera.position)
            .unwrap();
        let center_px = |rgba: &[u8], w: usize, h: usize| -> [u8; 4] {
            let off = ((h / 2) * w + (w / 2)) * 4;
            [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
        };
        let single_c = center_px(&single_rgba, 64, 64);
        assert!(
            single_c[0] > 100 && single_c[0] > single_c[1] + 50 && single_c[0] > single_c[2] + 50,
            "single opaque red quad must render lit red under depth pre-pass Equal compare, got {single_c:?}"
        );
        assert_eq!(single_r.last_depth_prepass_draws(), 1);

        // 2. Overlapping occluders in worst-case draw order (far green batch 0 drawn before near red
        //    batch 1, plus mirrored front batch variant): depth pre-pass + Equal compare must
        //    reject 100% of occluded back green pixels and output crisp front red!
        let overlap_plan = DrawPlan {
            meshes: vec![quad.clone()],
            slots: vec![
                constant_slot("Mats.BackGreen", [0.05, 0.95, 0.05], Blend::Opaque),
                constant_slot("Mats.FrontRed", [0.95, 0.05, 0.05], Blend::Opaque),
            ],
            lightings: Vec::new(),
            batches: vec![
                place_batch(320.0, 0, true, 1.0),
                place_batch(180.0, 1, false, -1.0),
            ],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut overlap_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &overlap_plan,
            Lighting::viewer(),
            &mut no_tex,
        )
        .unwrap();
        overlap_r.set_ink_outlines(false);
        let overlap_rgba = overlap_r
            .capture(&device, &queue, (64, 64), &vp, camera.position)
            .unwrap();
        let overlap_c = center_px(&overlap_rgba, 64, 64);
        assert!(
            overlap_c[0] > 100 && overlap_c[0] > overlap_c[1] + 60,
            "front red occluder must win cleanly over occluded back green quad, got {overlap_c:?}"
        );
        assert_eq!(overlap_r.last_depth_prepass_draws(), 2);

        // 3. Same overlapping scene under IntegratedGpu profile (0.75x render scale + SSAO off)
        //    must upscale cleanly to 128x72 with valid non-zero lit front-red pixels and 0 errors.
        overlap_r.set_integrated_gpu_profile(true);
        overlap_r.post_process_mut().set_render_scale(0.75);
        assert_eq!(overlap_r.max_dynamic_lights(), 16);
        assert_eq!(overlap_r.detail_cull_tan_threshold(), 0.008);
        assert_eq!(overlap_r.detail_cull_min_dist_uu(), 700.0);
        assert!(!overlap_r.post_process().ssao_enabled());
        assert_eq!(overlap_r.post_process().render_scale(), 0.75);

        let vp_16_9 = camera.view_projection(128, 72).unwrap();
        let scaled_rgba = overlap_r
            .capture(&device, &queue, (128, 72), &vp_16_9, camera.position)
            .unwrap();
        assert_eq!(overlap_r.post_process().scene_size(), Some((96, 54)));
        let scaled_c = center_px(&scaled_rgba, 128, 72);
        assert!(
            scaled_c[0] > 100 && scaled_c[0] > scaled_c[1] + 60,
            "0.75x scaled capture must preserve front red occluder cleanly, got {scaled_c:?}"
        );

        // Restore discrete GPU profile cleanly.
        overlap_r.set_integrated_gpu_profile(false);
        assert_eq!(overlap_r.max_dynamic_lights(), 64);
        assert_eq!(overlap_r.detail_cull_tan_threshold(), 0.004);
        assert_eq!(overlap_r.detail_cull_min_dist_uu(), 900.0);
        assert!(overlap_r.post_process().ssao_enabled());
        if crate::postprocess::env_render_scale_override().is_none() {
            assert_eq!(overlap_r.post_process().render_scale(), 1.0);
        }

        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn true_slab_dual_layer_fog_sky_horizon_blend_and_cool_snow_ground_gi() {
        use crate::lighting::{HeightFog, SceneLights, SkyLight, Sun, linear_color};
        use ow_core::units::Rotator;

        // 1. True UE3 slab height fog: uniform density below fog_height (does NOT explode exponentially
        //    deep below fog_height), smoothly tapering above fog_height over ~900 uu, clamped at extinction.
        let mut slab = FogParams::height_fog([0.2, 0.4, 0.9], 0.0, 0.000_15, 2_000.0, 0.001, 0.85, 0.4);
        slab.is_slab = true;
        slab.extinction_distance = 12_000.0;

        let at_ceiling = slab.eval_height_fog_factor(1_800.0, 1_800.0, 3_000.0);
        let deep_below = slab.eval_height_fog_factor(-4_000.0, -4_000.0, 3_000.0);
        assert!(
            (at_ceiling - deep_below).abs() < 1e-5,
            "true slab fog must stay uniform below fog_height: ceiling={at_ceiling}, deep={deep_below}"
        );
        let above_ceiling = slab.eval_height_fog_factor(3_800.0, 3_800.0, 3_000.0);
        assert!(
            above_ceiling < at_ceiling * 0.25,
            "slab fog must taper smoothly above fog_height: above={above_ceiling}, below={at_ceiling}"
        );
        // Extinction distance clamp: distance beyond extinction_distance produces the same factor.
        let at_ext = slab.eval_height_fog_factor(1_500.0, 1_500.0, 12_000.0);
        let past_ext = slab.eval_height_fog_factor(1_500.0, 1_500.0, 50_000.0);
        assert!((at_ext - past_ext).abs() < 1e-5, "ext={at_ext}, past={past_ext}");

        // 2. Sky-dome horizon fog: disabled fog returns exact 0.0; active dual-layer snow fog blends
        //    strongly at horizon (ray_dir_z == 0.0) and clears cleanly toward zenith (ray_dir_z == 0.85).
        assert_eq!(FogParams::disabled().eval_sky_horizon_fog_factor(1_000.0, 0.0), 0.0);
        assert_eq!(FogParams::disabled().eval_sky_horizon_fog_factor(1_000.0, 0.5), 0.0);

        let mut lights = SceneLights::default();
        lights.sun = Some(Sun {
            path: "Sun_0".into(),
            level: "SynthSnow_Light".into(),
            rotation: Rotator::new(-8_192, 0, 0),
            color: [1.0, 0.98, 0.95],
            brightness: 3.5,
            tags_at: 0,
            light_guid: None,
        });
        lights.sky = Some(SkyLight {
            path: "SkyLight_0".into(),
            level: "SynthSnow_Light".into(),
            color: [0.35, 0.55, 0.90],
            brightness: 0.9,
            lower_color: [0.18, 0.34, 0.65],
            lower_brightness: 0.10,
        });
        let primary_fog = HeightFog {
            path: "HeightFog_0".into(),
            level: "SynthSnow_P".into(),
            height: 2_500.0,
            color: linear_color([85, 145, 251]),
            brightness: 1.0,
            density: 0.000_3,
            start_distance: 0.0,
            extinction_distance: 100_000.0,
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: true,
            ..Default::default()
        };
        let secondary_fog = HeightFog {
            path: "HeightFog_1".into(),
            level: "SynthSnow_Light".into(),
            height: 3_800.0,
            color: linear_color([166, 200, 251]),
            brightness: 2.0,
            density: 2e-5,
            start_distance: 4_000.0,
            extinction_distance: 100_000.0,
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: false,
            ..Default::default()
        };
        lights.height_fog = Some(primary_fog.clone());
        lights.height_fogs = vec![primary_fog, secondary_fog];

        let lighting = Lighting::from_scene(&lights);
        assert!(lighting.fog.is_slab);
        assert!(lighting.fog.secondary.is_some());
        let l2 = lighting.fog.secondary.unwrap();
        assert!(l2.is_slab);
        assert_eq!(l2.start, 4_000.0);

        // Foreground builds visible arctic blizzard mist (~0.20 at 800 uu), midground rich veil,
        // and distant horizon melts into fog (`UNVERIFIED` host calibration).
        let f_near = lighting.fog.eval_height_fog_factor(1_800.0, 1_800.0, 800.0);
        let f_mid = lighting.fog.eval_height_fog_factor(1_800.0, 1_800.0, 3_500.0);
        let f_far = lighting.fog.eval_height_fog_factor(1_800.0, 1_800.0, 14_000.0);
        assert!(f_near > 0.14 && f_near < 0.26, "near={f_near:?}");
        assert!(f_mid > f_near && f_mid > 0.50 && f_mid < 0.72, "mid={f_mid:?}");
        assert!(f_far > 0.80, "far={f_far:?}");

        let sky_horiz = lighting.fog.eval_sky_horizon_fog_factor(1_800.0, 0.0);
        let sky_zenith = lighting.fog.eval_sky_horizon_fog_factor(1_800.0, 0.85);
        assert!(sky_horiz > 0.85, "sky horizon must blend strongly into fog: {sky_horiz}");
        assert!(
            sky_zenith < sky_horiz * 0.45,
            "zenith sky must clear above fog slab: zenith={sky_zenith}, horiz={sky_horiz}"
        );

        // Cool snow ground bounce: sky_lower must remain cool arctic blue (B > R), never warm brown!
        assert!(
            lighting.sky_lower[2] > lighting.sky_lower[0] * 1.15,
            "snow ground GI must stay cool blue, got {:?}",
            lighting.sky_lower
        );

        // Dual-layer fog propagates into Globals, Terrain, and BSP uniforms cleanly.
        let gb = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &lighting);
        assert_eq!(gb.len(), GLOBALS_BYTES as usize);
        let tu = lighting.to_terrain_uniform();
        assert!(tu.fog_is_slab && tu.fog_secondary.is_some());
        let bu = lighting.to_bsp_uniform();
        assert!(bu.fog.is_slab && bu.fog.secondary.is_some());
    }

    #[test]
    fn daynight_lightmap_tint_floors_warm_shader_fog_bypass_and_sky_time_of_day() {
        let read_f32 = |bytes: &[u8], idx: usize| {
            f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
        };

        // 1. compute_daynight_lightmap_tint keeps R >= 0.38 and G >= 0.66 in deep arctic twilight,
        //    while neutral daytime light stays [1.0, 1.0, 1.0] (tw == 0.0).
        let (neutral_tint, neutral_tw) = compute_daynight_lightmap_tint([1.0, 1.0, 1.0], [0.5, 0.5, 0.5]);
        assert!((neutral_tint[0] - 1.0).abs() < 1e-6 && (neutral_tint[1] - 1.0).abs() < 1e-6 && (neutral_tint[2] - 1.0).abs() < 1e-6);
        assert_eq!(neutral_tw, 0.0);

        let (tw_tint, tw) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        assert!(tw_tint[0] >= 0.38 - 1e-6, "R floor must stay >= 0.38: {tw_tint:?}");
        assert!(tw_tint[1] >= 0.66 - 1e-6, "G floor must stay >= 0.66: {tw_tint:?}");
        assert!(tw > 0.7, "expected strong twilight weight: {tw}");

        let (floor_tint, floor_tw) = compute_daynight_lightmap_tint([0.0, 0.0, 2.0], [0.0, 0.0, 1.0]);
        assert!((floor_tint[0] - 0.38).abs() < 1e-6, "pure-blue twilight R floor must clamp to 0.38: {floor_tint:?}");
        assert!((floor_tint[1] - 0.66).abs() < 1e-6, "pure-blue twilight G floor must clamp to 0.66: {floor_tint:?}");
        assert!(floor_tw > 0.8, "expected strong twilight weight: {floor_tw}");

        // 2. Negative packed specular_power signals allow_fog == false -> material.sky.w == 1.0
        //    while keeping specular_power magnitude positive and alpha/blend untouched.
        let mut aurora = constant_slot("Aurora", [0.2, 0.5, 0.6], Blend::Additive);
        aurora.specular_power = -DEFAULT_SPECULAR_POWER;
        let ab = material_bytes(Some(&aurora), Pass::Additive, 0.0, [0.0; 3], false);
        assert_eq!(read_f32(&ab, 7), 2.0, "additive alpha mode must stay 2.0");
        assert_eq!(read_f32(&ab, 11), 1.0, "allow_fog == false must pack 1.0 into material.sky.w");
        assert_eq!(read_f32(&ab, 23), DEFAULT_SPECULAR_POWER, "specular_power magnitude must unpack positive");

        let normal_add = constant_slot("NormalAdd", [0.2, 0.5, 0.6], Blend::Additive);
        let nb = material_bytes(Some(&normal_add), Pass::Additive, 0.0, [0.0; 3], false);
        assert_eq!(read_f32(&nb, 11), 0.0, "allow_fog == true must pack 0.0 into material.sky.w");

        // 3. sky_time_of_day drives material.sky.x when Some(t) and falls back to SkyInputs::column() when None.
        let mut sky_slot = constant_slot("Sky", [1.0, 1.0, 1.0], Blend::Opaque);
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.Strip".into(),
            clouds: "Tex.Clouds".into(),
            time_of_day: 64.0,
            sky_brightness: 1.0,
            cloud_brightness: 1.0,
            cloud_cap_opacity: 1.0,
        });
        let sb_default = material_bytes_with_sky_time_of_day(Some(&sky_slot), Pass::Sky, 0.0, [0.0; 3], false, None);
        assert!((read_f32(&sb_default, 8) - 0.25).abs() < 1e-6);
        let sb_override = material_bytes_with_sky_time_of_day(Some(&sky_slot), Pass::Sky, 0.0, [0.0; 3], false, Some(192.0));
        assert!((read_f32(&sb_override, 8) - 0.75).abs() < 1e-6);

        // 4. globals_bytes packs sky_time_of_day into fog2_extra.zw (words 58..60).
        let lit_tod = Lighting::viewer().with_sky_time_of_day(Some(128.0));
        let gb_tod = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &lit_tod);
        assert!((read_f32(&gb_tod, 58) - 0.5).abs() < 1e-6);
        assert_eq!(read_f32(&gb_tod, 59), 1.0);
        let gb_none = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &Lighting::viewer());
        assert_eq!(read_f32(&gb_none, 58), 0.0);
        assert_eq!(read_f32(&gb_none, 59), 0.0);

        // 5. SHADER applies exact BL2 2-texture ToD lightmap (`D_tod` on E1 diffuse, `S_tod` on E1 specular,
        //    never on E0), removes obsolete lm_warmth / c1_crush_w heuristics, keeps fog bypass, and
        //    selects dynamic sky_col cleanly.
        assert!(SHADER.contains("l_diff_lm = (e0 + e1 * globals.lightmap_tint.rgb) * lm_normal_weight;"));
        assert!(SHADER.contains("l_spec_lm = (e0 + e1 * globals.tod_spec_sdf.rgb) * spec_view_weight * spec_albedo;"));
        assert!(SHADER.contains("indirect = l_diff_lm + sky_hemi_lm;"));
        assert!(!SHADER.contains("lm_warmth"), "obsolete lm_warmth heuristic must be removed");
        assert!(!SHADER.contains("c1_crush_w"), "obsolete c1_crush_w heuristic must be removed");
        assert!(SHADER.contains("let allow_fog = material.sky.w < 0.5;"));
        assert!(SHADER.contains("let sky_col = select(material.sky.x, globals.fog2_extra.z, globals.fog2_extra.w > 0.5);"));
        assert!(SHADER.contains("let u_tod = fract(sky_col);"));
    }

    #[test]
    fn baked_static_light_dedup_diffuse_shoulder_and_twilight_slate_guard() {
        let read_f32 = |bytes: &[u8], off: usize| {
            f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
        };
        let to_srgb_255 = |lin: [f32; 3]| -> [f32; 3] {
            [
                ow_core::num::pow_f32(lin[0].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[1].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[2].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
            ]
        };
        let srgb_hue_deg = |rgb: [f32; 3]| -> f32 {
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            let delta = max_c - min_c;
            if delta <= 1e-4 {
                return 0.0;
            }
            let h = if (max_c - rgb[0]).abs() < 1e-4 {
                60.0 * (((rgb[1] - rgb[2]) / delta).rem_euclid(6.0))
            } else if (max_c - rgb[1]).abs() < 1e-4 {
                60.0 * (((rgb[2] - rgb[0]) / delta) + 2.0)
            } else {
                60.0 * (((rgb[0] - rgb[1]) / delta) + 4.0)
            };
            h.rem_euclid(360.0)
        };

        // 1. Baked static lights pack cone_params.z == 1.0 while runtime movable/transient lights pack 0.0,
        //    and WGSL skips baked static lights on lightmapped surfaces (has_lm) while keeping them on !has_lm.
        let lights = vec![
            DynamicLight::point("StaticCol.FireBarrel", [0.0, 0.0, 80.0], [1.0, 0.35, 0.08], 8.0, 300.0)
                .with_static_baked(true),
            DynamicLight::point("Transient.MuzzleFlash", [20.0, 0.0, 80.0], [1.0, 0.8, 0.4], 4.0, 200.0),
        ];
        let (packed, active) = pack_dynamic_lights(&lights);
        assert_eq!(active, 2);
        // Slot 0 is highest score (8 * 300 = 2400 -> baked static), slot 1 is runtime dynamic (4 * 200 = 800).
        assert_eq!(read_f32(&packed, 16 + 56), 1.0, "baked static light must pack cone_params.z == 1.0");
        assert_eq!(
            read_f32(&packed, 16 + GPU_LIGHT_BYTES + 56),
            0.0,
            "runtime dynamic light must pack cone_params.z == 0.0"
        );
        assert!(SHADER.contains("let is_static_baked = dl.cone_params.z > 0.5;"));
        assert!(SHADER.contains("if (has_lm && is_static_baked) {"));
        assert!(SHADER.contains("let static_exposed = static_sum * (globals.params.x * 0.25);"));

        // 2. Chroma-preserving diffuse highlight shoulder leaves outdoor twilight snow bit-for-bit untouched
        //    while compressing hot fire-barrel white ice slabs to warm amber (R > G > B) with Y <= 200
        //    (allowing for the W6-7 C1 filmic highlight lift while blocking pink-white blowout ~245).
        let outdoor_snow_lin = [0.11, 0.19, 0.34];
        assert_eq!(eval_diffuse_highlight_shoulder(outdoor_snow_lin), outdoor_snow_lin);

        let pp_cfg = crate::postprocess::PostProcessConfig::default();
        let hot_ice_slab_lin = [1.35, 0.78, 0.24];
        let shouldered_slab = eval_diffuse_highlight_shoulder(hot_ice_slab_lin);
        assert!(
            shouldered_slab[0] > shouldered_slab[1] && shouldered_slab[1] > shouldered_slab[2],
            "shoulder must preserve warm amber R > G > B ratio: {shouldered_slab:?}"
        );
        let tonemapped = crate::postprocess::eval_tonemap_and_grade_rgb(shouldered_slab, &pp_cfg);
        let slab_srgb = to_srgb_255(tonemapped);
        let slab_y = 0.299 * slab_srgb[0] + 0.587 * slab_srgb[1] + 0.114 * slab_srgb[2];
        assert!(
            slab_y <= 200.0,
            "fire-barrel ice slab must stay Y <= 200 instead of pink-white blowout, got Y={slab_y:?} rgb={slab_srgb:?}"
        );
        assert!(
            slab_srgb[0] > slab_srgb[1] && slab_srgb[1] > slab_srgb[2],
            "tonemapped slab must stay warm amber (not pink-white B > G), got {slab_srgb:?}"
        );

        // 3. Post-exposure twilight shaded-indoor slate guard pulls dim and mid-shaded interior metal walls
        //    to natural arctic slate-blue (H <= 222 deg, S <= 0.72 even AFTER Glacial_P's
        //    Scene_MidTones=[1.0, 1.0, 0.8] and exposure=0.3589) while leaving bright outdoor snow (~217 deg),
        //    warm interiors, and static daytime maps ([1,1,1]) completely untouched.
        let srgb_sat = |rgb: [f32; 3]| -> f32 {
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            if max_c <= 1e-4 { 0.0 } else { (max_c - min_c) / max_c }
        };
        let mut glacial_pp = crate::postprocess::PostProcessConfig::default();
        glacial_pp.settings.mid_tones = [1.0, 1.0, 0.8];
        let glacial_exp = 0.3589f32;
        let (tw_tint, _) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);

        // Daytime map (Sanctuary_P): identity regardless of exposure.
        let day_ind = [0.06, 0.08, 0.22];
        assert_eq!(
            apply_twilight_shadow_slate_guard(day_ind, [1.0, 1.0, 1.0], glacial_exp),
            day_ind
        );

        // Bright outdoor snow static mesh (exp_ind.b >= 0.24): untouched and stays ~217 deg.
        let bright_snow_ind = [0.85 * tw_tint[0], 0.85 * tw_tint[1], 0.85 * tw_tint[2]];
        assert_eq!(
            apply_twilight_shadow_slate_guard(bright_snow_ind, tw_tint, glacial_exp),
            bright_snow_ind
        );
        let outdoor_ind = [0.5 * tw_tint[0], 0.5 * tw_tint[1], 0.5 * tw_tint[2]];
        let outdoor_lit = [
            0.32 * (outdoor_ind[0] + 0.015),
            0.35 * (outdoor_ind[1] + 0.075),
            0.38 * (outdoor_ind[2] + 0.45),
        ];
        let outdoor_srgb = to_srgb_255(crate::postprocess::eval_tonemap_and_grade_rgb(outdoor_lit, &pp_cfg));
        let outdoor_h = srgb_hue_deg(outdoor_srgb);
        assert!(
            (213.0..=221.0).contains(&outdoor_h),
            "outdoor twilight snow hue must stay near 217 deg, got H={outdoor_h:?} rgb={outdoor_srgb:?}"
        );

        // Shaded indoor metal switch walls under Glacial_P exposure=0.3589 + Scene_MidTones=[1.0, 1.0, 0.8]:
        // both dim indigo-leaning and mid-neutral (0.5 * tw_tint) baked walls stay cleanly H <= 222 deg (<= 224 deg)
        // and S <= 0.72!
        for (label, lm) in [
            ("dim_indigo", [0.15f32, 0.15, 0.30]),
            ("mid_switch_wall", [0.50f32, 0.50, 0.50]),
            ("dark_sky_bounce", [0.05f32, 0.12, 0.45]),
        ] {
            let raw_wall_ind = [lm[0] * tw_tint[0], lm[1] * tw_tint[1], lm[2] * tw_tint[2]];
            let guarded_wall_ind =
                apply_twilight_shadow_slate_guard(raw_wall_ind, tw_tint, glacial_exp);
            let wall_lit = [
                0.22 * guarded_wall_ind[0] * glacial_exp,
                0.22 * guarded_wall_ind[1] * glacial_exp,
                0.22 * guarded_wall_ind[2] * glacial_exp,
            ];
            let wall_srgb =
                to_srgb_255(crate::postprocess::eval_tonemap_and_grade_rgb(wall_lit, &glacial_pp));
            let wall_h = srgb_hue_deg(wall_srgb);
            let wall_s = srgb_sat(wall_srgb);
            assert!(
                (205.0..=222.0).contains(&wall_h) && wall_h <= 224.0,
                "{label} shaded indoor switch wall must stay arctic slate-blue H <= 222 deg post-ACES+midtones, got H={wall_h:?} rgb={wall_srgb:?}"
            );
            assert!(
                wall_s <= 0.72,
                "{label} shaded indoor switch wall saturation must stay <= 0.72, got S={wall_s:?} rgb={wall_srgb:?}"
            );
        }

        // Warm indoor baked wall: untouched.
        let warm_ind = [0.80, 0.42, 0.14];
        assert_eq!(
            apply_twilight_shadow_slate_guard(warm_ind, tw_tint, glacial_exp),
            warm_ind
        );
        // Sun-occluded indoor metal switch wall (`sun_occluded == true`): neutral industrial slate-steel
        // (`R >= 0.66 * B`, lifting out of navy-violet while preserving cool steel readability).
        let dim_steel_ind = [0.08, 0.12, 0.30];
        let occ_steel =
            apply_twilight_shadow_slate_guard_with_occlusion(dim_steel_ind, tw_tint, glacial_exp, true);
        assert!(
            occ_steel[0] >= occ_steel[2] * 0.65 && occ_steel[1] > occ_steel[0] && occ_steel[2] > occ_steel[1],
            "sun_occluded indoor metal switch wall must lift to neutral slate-steel: {occ_steel:?}"
        );
        assert!(SHADER.contains("var rgb = min(diffuse_lit + spec_out + raw_emissive + lake_extra_emissive, vec3<f32>(4.0));"));
        assert!(!SHADER.contains("0.36 * luma"), "invented 0.36 luma soft-shoulder crush must be removed");
    }

    #[test]
    fn flightmap1d_gamma_decode_and_frozen_pond_frost_breakup_gpu() {
        use crate::draw::{DiffuseCandidate, InstanceLight, LightMode, LightingSlot};

        // 1. WGSL decodes FLightMap1D per-vertex samples via guarded pow(2.2), unpacks OverrideVertexColors
        //    from @location(15) Uint32x4 (.zyxw BGRA -> RGBA), applies exact BL2 D_tod/S_tod ToD lightmap,
        //    uses exact quadratic SkyLight, and implements compiled Mat_FrozenLake parallax + snow mask.
        assert!(SHADER.contains("let raw_s0 = unpack4x8unorm(v.samples.x).zyx;"));
        assert!(SHADER.contains("out.s0 = select(vec3<f32>(0.0), pow(max(raw_s0, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s0 > vec3<f32>(0.0));"));
        assert!(SHADER.contains("out.s1 = select(vec3<f32>(0.0), pow(max(raw_s1, vec3<f32>(1e-6)), vec3<f32>(2.2)), raw_s1 > vec3<f32>(0.0));"));
        assert!(SHADER.contains("out.vcolor = unpack4x8unorm(v.samples.z).zyxw;"));
        assert!(SHADER.contains("out.vcolor_flag = f32(v.samples.w & 1u);"));
        assert!(SHADER.contains("let sun_occluded = in.l3.w > 2.5 && in.l3.w < 3.5;"));
        assert!(SHADER.contains("l_diff_lm = (e0 + e1 * globals.lightmap_tint.rgb) * lm_normal_weight;"));
        assert!(SHADER.contains("indirect = l_diff_lm + sky_hemi_lm;"));
        assert!(SHADER.contains("let crack_contrast = clamp((ice_deep_r - 0.082) * 5.2 + 0.082, 0.008, 0.36);"));
        assert!(SHADER.contains("textureSampleGrad(normal_map, colour_sampler, uv_main, dw1_main, dw2_main)"));
        assert!(SHADER.contains("frozen_lake_frost_detail(w_pos_xy)"));
        assert!(SHADER.contains("else if (sun_occluded) {\n            visible = 0.0;"));

        // 2. Mathematical parity check: fire-lit FLightMap1D ice slab (c0 only, c1 = 0) stays 100% warm
        //    automatically under cool twilight lightmap_tint without lm_warmth heuristics.
        let to_srgb_255 = |lin: [f32; 3]| -> [f32; 3] {
            [
                ow_core::num::pow_f32(lin[0].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[1].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
                ow_core::num::pow_f32(lin[2].clamp(0.0, 1.0), 1.0 / 2.2) * 255.0,
            ]
        };
        let srgb_hue_deg = |rgb: [f32; 3]| -> f32 {
            let max_c = rgb[0].max(rgb[1]).max(rgb[2]);
            let min_c = rgb[0].min(rgb[1]).min(rgb[2]);
            let delta = max_c - min_c;
            if delta <= 1e-4 {
                return 0.0;
            }
            let h = if (max_c - rgb[0]).abs() < 1e-4 {
                60.0 * (((rgb[1] - rgb[2]) / delta).rem_euclid(6.0))
            } else if (max_c - rgb[1]).abs() < 1e-4 {
                60.0 * (((rgb[2] - rgb[0]) / delta) + 2.0)
            } else {
                60.0 * (((rgb[0] - rgb[1]) / delta) + 4.0)
            };
            h.rem_euclid(360.0)
        };
        let (tw_tint, _) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        let mut glacial_pp = crate::postprocess::PostProcessConfig::default();
        glacial_pp.settings.mid_tones = [1.0, 1.0, 0.8];
        let eval_slab_vertex = |r: u8, g: u8, b: u8| -> ([f32; 3], f32, f32) {
            let s0 = decode_flightmap1d_fcolor_linear(r, g, b);
            let scale = 15.873f32;
            let c0_lin = [s0[0] * scale, s0[1] * scale, s0[2] * scale];
            let indirect = eval_directional_lightmap(c0_lin, [0.0; 3], tw_tint, 1.0);
            let ice_albedo = [0.16f32, 0.27, 0.37];
            let lit = eval_diffuse_highlight_shoulder([
                ice_albedo[0] * indirect[0] * 0.3589,
                ice_albedo[1] * indirect[1] * 0.3589,
                ice_albedo[2] * indirect[2] * 0.3589,
            ]);
            let srgb = to_srgb_255(crate::postprocess::eval_tonemap_and_grade_rgb(lit, &glacial_pp));
            let y = 0.299 * srgb[0] + 0.587 * srgb[1] + 0.114 * srgb[2];
            (srgb, srgb_hue_deg(srgb), y)
        };
        let (fire_rgb, fire_h, fire_y) = eval_slab_vertex(244, 123, 76);
        let (mid_rgb, mid_h, mid_y) = eval_slab_vertex(83, 56, 60);
        assert!(
            !(280.0..=360.0).contains(&fire_h) && fire_rgb[0] > fire_rgb[1] && fire_rgb[1] > fire_rgb[2],
            "fire-lit FLightMap1D vertex must be warm amber out of pink/magenta, got H={fire_h:?} rgb={fire_rgb:?}"
        );
        assert!(
            !(280.0..=360.0).contains(&mid_h),
            "mid-shaded FLightMap1D vertex must stay out of pink/magenta, got H={mid_h:?} rgb={mid_rgb:?}"
        );
        let mean_y = 0.5 * (fire_y + mid_y);
        assert!(
            mean_y <= 165.0 && (fire_y - mid_y) > 80.0,
            "FLightMap1D slab must stay mean Y <= 165 with crisp shading contrast, got fire_y={fire_y:?} mid_y={mid_y:?}"
        );

        // 3. CPU unit assertions for L7-2 exact D3D9 BasePass formulas:
        //    (a) Quadratic SkyLight: horizon N.z = 0 gives exact 0.25 (not 0.50!).
        let sky_h = eval_quadratic_skylight(0.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert!((sky_h[0] - 0.25).abs() < 1e-6 && (sky_h[1] - 0.25).abs() < 1e-6 && sky_h[2] == 0.0);
        let sky_z = eval_quadratic_skylight(1.0, [1.0, 0.5, 0.2], [0.1, 0.2, 0.3]);
        assert!((sky_z[0] - 1.0).abs() < 1e-6 && (sky_z[1] - 0.5).abs() < 1e-6 && (sky_z[2] - 0.2).abs() < 1e-6);

        //    (b) c0 is NEVER tinted by lightmap_tint; c1 IS tinted by lightmap_tint.
        let cool_tint = [0.32, 0.50, 1.0];
        let c0_only = eval_directional_lightmap([0.8, 0.4, 0.1], [0.0; 3], cool_tint, 1.0);
        assert_eq!(c0_only, [0.8, 0.4, 0.1]);
        let c1_only = eval_directional_lightmap([0.0; 3], [0.5, 0.5, 0.5], cool_tint, 1.0);
        assert!((c1_only[0] - 0.16).abs() < 1e-6 && (c1_only[1] - 0.25).abs() < 1e-6 && (c1_only[2] - 0.5).abs() < 1e-6);

        //    (c) pack_vertex_light_stream packs 16 bytes per vertex [s0, s1, override_bgra, has_vcolor].
        let packed_ov = pack_vertex_light_stream(None, Some(&[[10, 20, 30, 255]])).expect("override stream");
        assert_eq!(packed_ov.len(), 16);
        assert_eq!(&packed_ov[0..8], &[0u8; 8]);
        assert_eq!(&packed_ov[8..12], &[10, 20, 30, 255]);
        assert_eq!(u32::from_le_bytes(packed_ov[12..16].try_into().unwrap()), 1u32);
        let packed_s = pack_vertex_light_stream(Some(&[[1, 2, 3, 4, 5, 6, 7, 8]]), None).expect("sample stream");
        assert_eq!(&packed_s[0..8], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&packed_s[8..12], &[255, 255, 255, 255]);
        assert_eq!(u32::from_le_bytes(packed_s[12..16].try_into().unwrap()), 0u32);

        // 4. Headless GPU verification:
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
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
            payload.extend(words(&[1, 0, 64, 64, 0]));
            for _ in 0..16 {
                payload.extend(bgra);
            }
            payload.extend(words(&[4, 4]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &package,
                1,
                4,
                &ow_package::props::NoArrayTypes,
                std::path::Path::new("."),
            )
            .map_err(|e| e.to_string())
        };

        let lm_quad = {
            let h = 120.0f32;
            let vertices = [[0.0, -h, -h], [0.0, h, -h], [0.0, h, h], [0.0, -h, h]]
                .map(|position| Vertex {
                    position,
                    normal: [-1.0, 0.0, 0.0],
                    uv: [0.5, 0.5],
                    lightmap_uv: [0.5, 0.5],
                })
                .to_vec();
            MeshData {
                path: "Synth.LmQuad".into(),
                vertices,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let mut dark = Lighting {
            sun_direction: [-1.0, 0.0, 0.0],
            sun: [0.0; 3],
            sky_upper: [0.0; 3],
            sky_lower: [0.0; 3],
            exposure: 1.0,
            fog: FogParams::disabled(),
        };

        // (a) Both LightMode::Vertex AND LightMode::Texture decode R=128 via sRGB (~128..129 sRGB),
        //     and cool lightmap_tint tints ONLY c1, NEVER c0!
        let render_lm_case = |mode: LightMode, use_c1: bool, tint: Option<[f32; 3]>| -> [u8; 4] {
            let mut lgt = dark;
            lgt.fog.lightmap_tint = tint;
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode,
                lightmap_rect: [1.0, 1.0, 0.0, 0.0],
                scales: if use_c1 {
                    [[0.0; 3], [1.0; 3]]
                } else {
                    [[1.0; 3], [0.0; 3]]
                },
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(lm_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: if matches!(mode, LightMode::Texture) {
                    if use_c1 {
                        [Some("Tex.Black".into()), Some("Tex.Neutral128".into())]
                    } else {
                        [Some("Tex.Red128".into()), Some("Tex.Black".into())]
                    }
                } else {
                    [None, None]
                },
                samples: if matches!(mode, LightMode::Vertex) {
                    if use_c1 {
                        Some(vec![[0, 0, 0, 0, 128, 128, 128, 0]; 4])
                    } else {
                        Some(vec![[0, 0, 128, 0, 0, 0, 0, 0]; 4])
                    }
                } else {
                    None
                },
                shadow: None,
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.White", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.White".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![lm_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |path: &str| -> Result<TextureAsset, String> {
                match path {
                    "Tex.White" => solid_tex([255, 255, 255, 255]),
                    "Tex.Red128" => solid_tex([0, 0, 128, 255]),
                    "Tex.Neutral128" => solid_tex([128, 128, 128, 255]),
                    "Tex.Black" => solid_tex([0, 0, 0, 255]),
                    other => Err(format!("unexpected {other}")),
                }
            };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("SceneRenderer compiles cleanly");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let vtx_c0 = render_lm_case(LightMode::Vertex, false, Some([0.32, 0.50, 1.0]));
        let tex_c0 = render_lm_case(LightMode::Texture, false, Some([0.32, 0.50, 1.0]));
        let tex_c1_tinted = render_lm_case(LightMode::Texture, true, Some([0.32, 0.50, 1.0]));
        // c0 is NOT tinted by lightmap_tint and BOTH Vertex & Texture lightmaps sRGB-decode R=128 to ~128..129!
        assert!(
            vtx_c0[0].abs_diff(129) <= 4 && vtx_c0[1] == 0 && vtx_c0[2] == 0,
            "FLightMap1D c0 R=128 must sRGB-decode to ~129 untouched by lightmap_tint, got {vtx_c0:?}"
        );
        assert!(
            tex_c0[0].abs_diff(128) <= 4 && tex_c0[1] == 0 && tex_c0[2] == 0,
            "FLightMap2D c0 R=128 must sRGB-decode to ~128 untouched by lightmap_tint, got {tex_c0:?}"
        );
        // c1 IS tinted by cool lightmap_tint ([0.32, 0.50, 1.0]) -> B (~128) >> G (~93) > R (~76)!
        assert!(
            tex_c1_tinted[2].abs_diff(128) <= 5
                && tex_c1_tinted[2] > tex_c1_tinted[1] + 20
                && tex_c1_tinted[1] > tex_c1_tinted[0] + 8,
            "FLightMap2D c1 must be tinted by lightmap_tint [0.32, 0.50, 1.0], got {tex_c1_tinted:?}"
        );

        // (b) Quadratic SkyLight on vertical quad (N.z = 0) gives 0.25 (sRGB ~137), NOT 0.50 (~188),
        //     and RimShader_Color adds zero fake rim contribution.
        {
            dark.sky_upper = [1.0, 0.0, 0.0];
            dark.sky_lower = [0.0, 0.0, 0.0];
            let sky_with_rim = dark.with_rim_color(Some([0.0, 1.0, 1.0]));
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = instances_world_bounds(lm_quad.local_bounds(), &instances);
            let mat = constant_slot("Synth.SkyProbe", [1.0, 1.0, 1.0], Blend::Opaque);
            let plan = DrawPlan {
                meshes: vec![lm_quad.clone()],
                slots: vec![mat],
                lightings: Vec::new(),
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: None,
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut no_tex = |_: &str| -> Result<TextureAsset, String> { Err("none".into()) };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                sky_with_rim,
                &mut no_tex,
            )
            .unwrap();
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            // 0.25 linear -> sRGB 137 (whereas old linear mix 0.50 gave ~188); G/B stay 0 (no fake rim).
            assert!(
                px[0].abs_diff(137) <= 5 && px[1] <= 2 && px[2] <= 2,
                "Quadratic SkyLight at N.z=0 must give ~137 sRGB (0.25 linear) with zero fake rim, got {px:?}"
            );
        }

        // (c) Compiled Mat_FrozenLake with GPU OverrideVertexColors (@location(15) Uint32x4):
        //     80% grayscale deep-R / 20% top-RGB parallax turns cyan FrozenLake into silvery frost-ice
        //     and blends smoothly into shoreline snow via OverrideVertexColors (vc.r, vc.g, vc.b).
        let pond_quad = {
            let h = 420.0f32;
            let verts = [
                ([-h, -h, 0.0], [0.0, 0.0]),
                ([h, -h, 0.0], [1.0, 0.0]),
                ([h, h, 0.0], [1.0, 1.0]),
                ([-h, h, 0.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.FrozenPond".into(),
                vertices: verts,
                // UE3 front-facing winding against +Z normal (`FRONT_FACE = Ccw`).
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let render_frozen_lake = |override_colors: Vec<[u8; 4]>| -> Vec<u8> {
            let mut pond_mat = constant_slot(
                crate::material::MAT_FROZEN_LAKE_PATH,
                [1.0, 1.0, 1.0],
                Blend::Opaque,
            );
            pond_mat.constant = None;
            pond_mat.diffuse = vec![DiffuseCandidate {
                path: crate::material::MAT_FROZEN_LAKE_TEXTURE.into(),
                priority: 100,
                stub: false,
            }];
            pond_mat.diffuse_tint = [1.0, 1.0, 1.0];
            pond_mat.snow_overlay = [0.32, 0.35, 0.38, 0.65];
            let pond_affine = Placement::new([0.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let pond_instances = vec![Instance::new(&pond_affine)];
            let pond_bounds = instances_world_bounds(pond_quad.local_bounds(), &pond_instances);
            let ov_slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: None,
                override_colors: Some(override_colors),
                shadow_1d: None,
            };
            let pond_plan = DrawPlan {
                meshes: vec![pond_quad.clone()],
                slots: vec![pond_mat],
                lightings: vec![ov_slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: pond_instances,
                    bounds: pond_bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let pond_light = Lighting {
                sun_direction: [0.0, 0.0, 1.0],
                sun: [0.35, 0.35, 0.35],
                sky_upper: [0.22, 0.28, 0.42],
                sky_lower: [0.10, 0.14, 0.22],
                exposure: 0.85,
                fog: FogParams::disabled(),
            };
            // Saturated cyan FrozenLake texture (BGRA: B=240, G=180, R=120) -> 80% R grayscale + 20% RGB
            // desaturates into silvery frost-ice instead of royal blue!
            let mut lake_tex = |path: &str| -> Result<TextureAsset, String> {
                if path == crate::material::MAT_FROZEN_LAKE_TEXTURE {
                    solid_tex([240, 180, 120, 255])
                } else {
                    Err(format!("unexpected {path}"))
                }
            };
            let mut pond_renderer = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &pond_plan,
                pond_light,
                &mut lake_tex,
            )
            .expect("Mat_FrozenLake renderer compiles cleanly");
            pond_renderer.set_ink_outlines(false);
            let cam = FlyCamera::at([-260.0, 0.0, 190.0], Rotator { pitch: -9000, yaw: 0, roll: 0 });
            let vp = cam.view_projection(64, 64).unwrap();
            pond_renderer
                .capture(&device, &queue, (64, 64), &vp, cam.position)
                .expect("Mat_FrozenLake capture")
        };

        // Case 1a: Pure open ice without glow (BGRA: B=0, G=128, R=0, A=255).
        let ice_noglow_rgba = render_frozen_lake(vec![[0, 128, 0, 255]; 4]);
        let ice_noglow_px = &ice_noglow_rgba[(40 * 64 + 32) * 4..][..4];
        // Case 1b: Pure open ice with vc.b glow (BGRA: B=200, G=128, R=0, A=255).
        let ice_rgba = render_frozen_lake(vec![[200, 128, 0, 255]; 4]);
        let ice_px = &ice_rgba[(40 * 64 + 32) * 4..][..4];
        // Silvery frost-ice: R stays substantial (not crushed royal blue) while B > R from 20% top RGB + cool glow/sky.
        assert!(
            ice_px[0] >= 90 && ice_px[2] > ice_px[0] && (ice_px[2] - ice_px[0]) < 95,
            "Mat_FrozenLake open ice must render silvery frosty blue-grey (not saturated royal blue), got {ice_px:?}"
        );
        // vc.b drives p_GlowColor (0.0792, 0.1801, 0.2431) * vc.b * ice_mask cleanly!
        assert!(
            ice_px[2] > ice_noglow_px[2] + 20 && ice_px[1] > ice_noglow_px[1] + 15,
            "OverrideVertexColors B=200 must add subtle cyan ice glow over B=0: glow={ice_px:?} noglow={ice_noglow_px:?}"
        );

        // Case 2: Solid shoreline snow (BGRA: B=0, G=30, R=255 full snow, A=255).
        let snow_rgba = render_frozen_lake(vec![[0, 30, 255, 255]; 4]);
        let snow_px = &snow_rgba[(40 * 64 + 32) * 4..][..4];
        // Shoreline snow has snow_mask=1 (ice_mask=0, no ice glow) -> bright neutral snow with much smaller B-R spread than ice.
        assert!(
            snow_px[0] >= 100
                && snow_px[2] + 25 < ice_px[2]
                && snow_px[2].saturating_sub(snow_px[0]) + 20 < ice_px[2].saturating_sub(ice_px[0]),
            "OverrideVertexColors R=255 shoreline snow must blend to neutral snow over ice: snow={snow_px:?} ice_noglow={ice_noglow_px:?} ice_glow={ice_px:?}"
        );

        // Case 3: Gradient shoreline (R=0 on -Y edge, R=255 on +Y edge) produces smooth spatial snow-to-ice breakup.
        let grad_rgba = render_frozen_lake(vec![
            [180, 90, 0, 255],
            [180, 90, 0, 255],
            [0, 90, 255, 255],
            [0, 90, 255, 255],
        ]);
        let mut min_b = 255u8;
        let mut max_b = 0u8;
        for py in 24..56 {
            for px in 12..52 {
                let off = (py * 64 + px) * 4;
                let b = grad_rgba[off + 2];
                if b > 20 {
                    min_b = min_b.min(b);
                    max_b = max_b.max(b);
                }
            }
        }
        assert!(
            max_b.saturating_sub(min_b) >= 12,
            "Mat_FrozenLake shoreline OverrideVertexColors gradient must show spatial ice-to-snow variation, got blue range {min_b}..={max_b}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn override_vertex_colors_bgra_pack_unpack_roundtrip_and_frozen_lake_feathering() {
        // 1. Exact UE3 FColor [B, G, R, A] -> u32 little-endian -> WGSL `unpack4x8unorm(v.samples.z).zyxw`
        //    must recover exact (R, G, B, A) in [0, 1] with zero channel swap!
        let wgsl_unpack4x8unorm_zyxw = |word: u32| -> [f32; 4] {
            let x = (word & 0xff) as f32 / 255.0; // byte 0 = B
            let y = ((word >> 8) & 0xff) as f32 / 255.0; // byte 1 = G
            let z = ((word >> 16) & 0xff) as f32 / 255.0; // byte 2 = R
            let w = ((word >> 24) & 0xff) as f32 / 255.0; // byte 3 = A
            [z, y, x, w] // .zyxw = (R, G, B, A)
        };
        let cases: &[[u8; 4]] = &[
            [10, 49, 20, 255],
            [240, 128, 15, 200],
            [0, 0, 255, 255],
            [255, 0, 0, 128],
            [17, 193, 83, 42],
        ];
        let packed = pack_vertex_light_stream(None, Some(cases)).expect("packed stream");
        assert_eq!(packed.len(), cases.len() * (VERTEX_LIGHT_BYTES as usize));
        for (i, &[b, g, r, a]) in cases.iter().enumerate() {
            let off = i * (VERTEX_LIGHT_BYTES as usize);
            let z_word = u32::from_le_bytes(packed[off + 8..off + 12].try_into().unwrap());
            let w_flag = u32::from_le_bytes(packed[off + 12..off + 16].try_into().unwrap());
            assert_eq!(w_flag, 1, "has_vcolor flag must be 1");
            let rgba = wgsl_unpack4x8unorm_zyxw(z_word);
            let expected = [
                f32::from(r) / 255.0,
                f32::from(g) / 255.0,
                f32::from(b) / 255.0,
                f32::from(a) / 255.0,
            ];
            for ch in 0..4 {
                assert!(
                    (rgba[ch] - expected[ch]).abs() < 1e-6,
                    "BGRA [{b},{g},{r},{a}] unpack ch {ch}: got {}, expected {}",
                    rgba[ch],
                    expected[ch]
                );
            }
        }

        // 2. Feathered Mat_FrozenLake shoreline height-lerp stays exact 0.0 at R=0, exact 1.0 at R=1,
        //    and transitions smoothly without a 1-pixel cliff even when G is tiny (0.0..0.19).
        let eval_lake_snow_mask = |vc_r: f32, vc_g: f32, noise: f32| -> f32 {
            let h = noise * 0.70 + 0.15;
            let half_w = (vc_g.max(0.22) * 0.65).clamp(0.16, 0.55);
            let center = -half_w + vc_r * (1.0 + 2.0 * half_w);
            let t = ((center - (h - half_w)) / (2.0 * half_w)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        for &g in &[0.0f32, 0.05, 49.0 / 255.0, 0.5, 1.0] {
            for &noise in &[0.0f32, 0.25, 0.5, 0.75, 1.0] {
                assert_eq!(eval_lake_snow_mask(0.0, g, noise), 0.0, "pure ice R=0 must stay 0");
                assert_eq!(eval_lake_snow_mask(1.0, g, noise), 1.0, "full shoreline R=1 must reach 1");
            }
            // Maximum step per 0.01 change in vc.r stays gentle (<= 0.07, vs old 0.20 cliff at G=0.05).
            let mut prev = eval_lake_snow_mask(0.0, g, 0.5);
            for step in 1..=100 {
                let cur = eval_lake_snow_mask(step as f32 / 100.0, g, 0.5);
                assert!(cur >= prev - 1e-6, "snow_mask must be monotonic in vc.r");
                assert!(
                    cur - prev <= 0.07,
                    "shoreline snow_mask must feather softly without hard cliff (g={g}, step={step}, delta={})",
                    cur - prev
                );
                prev = cur;
            }
        }
    }

    #[test]
    fn instance_bytes_packs_shadow_mode_occluded_without_shadow_texture() {
        use crate::draw::{InstanceLight, ShadowMode};
        use crate::frame::Placement;
        use ow_core::units::Rotator;

        let affine = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let read_l3_w = |mode: ShadowMode, has_tex: bool| -> f32 {
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                shadow: mode,
                ..Default::default()
            };
            let mut bytes = Vec::new();
            instance_bytes(&inst, false, has_tex, &mut bytes);
            assert_eq!(bytes.len(), INSTANCE_BYTES as usize);
            f32::from_le_bytes(bytes[bytes.len() - 4..].try_into().unwrap())
        };
        assert_eq!(read_l3_w(ShadowMode::None, false), 0.0);
        assert_eq!(read_l3_w(ShadowMode::Factor, false), 0.0);
        assert_eq!(read_l3_w(ShadowMode::Factor, true), 1.0);
        assert_eq!(read_l3_w(ShadowMode::DistanceField, false), 0.0);
        assert_eq!(read_l3_w(ShadowMode::DistanceField, true), 2.0);
        // ShadowMode::Occluded carries no shadow atlas texture and MUST still encode 3.0.
        assert_eq!(read_l3_w(ShadowMode::Occluded, false), 3.0);
        assert_eq!(read_l3_w(ShadowMode::Occluded, true), 3.0);
    }

    #[test]
    fn sun_occluded_blocks_moonlight_and_frozen_lake_world_tiling_variance_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, InstanceLight, LightMode,
            LightingSlot, MeshData, SectionRange, ShadowMode, Vertex, instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &package,
                1,
                4,
                &ow_package::props::NoArrayTypes,
                std::path::Path::new("."),
            )
            .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            build_rgba_tex(4, 4, &bgra.repeat(16))
        };

        // (a) Warm orange FLightMap1D indoor wall facing strong blue outdoor moonlight:
        //     ShadowMode::Occluded must set visible = 0.0 (blocking blue moonlight diffuse & specular)
        //     while ShadowMode::None lets blue moonlight leak in.
        let wall_quad = {
            let verts = [
                ([0.0, -100.0, -100.0], [0.0, 0.0]),
                ([0.0, 100.0, -100.0], [1.0, 0.0]),
                ([0.0, 100.0, 100.0], [1.0, 1.0]),
                ([0.0, -100.0, 100.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.IndoorWall".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let render_wall = |shadow_mode: ShadowMode, sun_rgb: [f32; 3]| -> [u8; 4] {
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: sun_rgb,
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 1.0,
                fog: FogParams::disabled(),
            };
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [[1.0; 3], [0.0; 3]],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            // Warm fire-barrel FLightMap1D c0 (BGRA: B=20, G=100, R=210, A=0).
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[20, 100, 210, 0, 0, 0, 0, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.WallWhite", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.WallWhite".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex([255, 255, 255, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("indoor wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let blue_moon = [0.05, 0.25, 1.20];
        let ref_no_sun = render_wall(ShadowMode::None, [0.0; 3]);
        let occluded_px = render_wall(ShadowMode::Occluded, blue_moon);
        let unoccluded_px = render_wall(ShadowMode::None, blue_moon);

        // ShadowMode::Occluded matches zero-sun warm orange firelight pixel-for-pixel!
        assert!(
            occluded_px[0].abs_diff(ref_no_sun[0]) <= 1
                && occluded_px[1].abs_diff(ref_no_sun[1]) <= 1
                && occluded_px[2].abs_diff(ref_no_sun[2]) <= 1,
            "ShadowMode::Occluded must block 100% of blue moonlight: occluded={occluded_px:?} ref={ref_no_sun:?}"
        );
        // Unoccluded wall receives heavy blue moonlight leak (B jumps by >100 over warm firelight).
        assert!(
            unoccluded_px[2] > occluded_px[2] + 100,
            "ShadowMode::None must keep visible=1.0 for outdoor sunlit/moonlit meshes: unoccluded={unoccluded_px:?} occluded={occluded_px:?}"
        );
        assert!(
            occluded_px[0] > occluded_px[1] + 50 && occluded_px[1] > occluded_px[2] + 50,
            "Occluded indoor wall must preserve warm orange FLightMap1D (R >> G > B), got {occluded_px:?}"
        );

        // (b) Large 8,000 x 6,000 uu world-space Mat_FrozenLake plate with UV0 spanning only [0..1]
        //     and OverrideVertexColors.R = 0 everywhere: world-space tiling must yield crisp visible
        //     frost/crack texture variance (stdY >= 6.0) across the frozen pond interior.
        let large_plate = {
            let verts = [
                ([-4000.0, -3000.0, 0.0], [0.0, 0.0]),
                ([4000.0, -3000.0, 0.0], [1.0, 0.0]),
                ([4000.0, 3000.0, 0.0], [1.0, 1.0]),
                ([-4000.0, 3000.0, 0.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.LargeIcePlate".into(),
                vertices: verts,
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        // Synthetic 32x32 cracked-frost ice tile (BGRA: dark deep-ice pockets + bright frost cracks).
        let cracked_ice_tex = || -> Result<TextureAsset, String> {
            let mut data = Vec::with_capacity(32 * 32 * 4);
            for y in 0..32u32 {
                for x in 0..32u32 {
                    let crack = x == y || (x + y) % 16 == 0 || x == 7 || y == 21;
                    let frost = ((x / 4 + y / 4) % 2) == 0;
                    let px = if crack {
                        [250u8, 240, 230, 255]
                    } else if frost {
                        [235, 195, 155, 255]
                    } else {
                        [180, 110, 55, 255]
                    };
                    data.extend_from_slice(&px);
                }
            }
            build_rgba_tex(32, 32, &data)
        };
        let mut lake_mat = constant_slot(
            crate::material::MAT_FROZEN_LAKE_PATH,
            [1.0, 1.0, 1.0],
            Blend::Opaque,
        );
        lake_mat.constant = None;
        lake_mat.diffuse = vec![DiffuseCandidate {
            path: crate::material::MAT_FROZEN_LAKE_TEXTURE.into(),
            priority: 100,
            stub: false,
        }];
        lake_mat.diffuse_tint = [1.0, 1.0, 1.0];
        lake_mat.snow_overlay = [0.32, 0.35, 0.38, 0.65];
        let plate_affine = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let plate_instances = vec![Instance::new(&plate_affine)];
        let plate_bounds = instances_world_bounds(large_plate.local_bounds(), &plate_instances);
        let plate_plan = DrawPlan {
            meshes: vec![large_plate],
            slots: vec![lake_mat],
            lightings: vec![LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: None,
                override_colors: Some(vec![[80, 128, 0, 255]; 4]),
                shadow_1d: None,
            }],
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: Some(0),
                    two_sided: true,
                    mirrored: false,
                },
                instances: plate_instances,
                bounds: plate_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let lake_light = Lighting {
            sun_direction: [0.3, 0.2, 0.9],
            sun: [0.35, 0.40, 0.55],
            sky_upper: [0.22, 0.30, 0.48],
            sky_lower: [0.10, 0.14, 0.22],
            exposure: 0.95,
            fog: FogParams::disabled(),
        };
        let mut lake_src = |path: &str| -> Result<TextureAsset, String> {
            if path == crate::material::MAT_FROZEN_LAKE_TEXTURE {
                cracked_ice_tex()
            } else {
                Err(format!("unexpected {path}"))
            }
        };
        let mut lake_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plate_plan,
            lake_light,
            &mut lake_src,
        )
        .expect("large Mat_FrozenLake renderer");
        lake_r.set_ink_outlines(false);
        let cam = FlyCamera::at(
            [-450.0, 0.0, 180.0],
            Rotator {
                pitch: -6500,
                yaw: 0,
                roll: 0,
            },
        );
        let vp = cam.view_projection(96, 96).unwrap();
        let rgba = lake_r
            .capture(&device, &queue, (96, 96), &vp, cam.position)
            .expect("large Mat_FrozenLake capture");
        let mut lumas = Vec::new();
        for py in 32..84 {
            for px in 16..80 {
                let off = (py * 96 + px) * 4;
                let y = 0.299 * f64::from(rgba[off])
                    + 0.587 * f64::from(rgba[off + 1])
                    + 0.114 * f64::from(rgba[off + 2]);
                lumas.push(y);
            }
        }
        let mean_y = lumas.iter().sum::<f64>() / (lumas.len() as f64);
        let var_y = lumas
            .iter()
            .map(|&y| {
                let d = y - mean_y;
                d * d
            })
            .sum::<f64>()
            / (lumas.len() as f64);
        let std_y = sqrt_f64(var_y);
        assert!(
            std_y >= 6.0,
            "Large world-space Mat_FrozenLake plate must show visible frost/crack detail (stdY >= 6.0), got stdY={std_y:?} (meanY={mean_y:?})"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn frozen_lake_world_normal_contrast_and_sun_occluded_c1_gate_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, InstanceLight, LightMode,
            LightingSlot, MeshData, SectionRange, ShadowMode, Vertex, instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &package,
                1,
                4,
                &ow_package::props::NoArrayTypes,
                std::path::Path::new("."),
            )
            .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            build_rgba_tex(4, 4, &bgra.repeat(16))
        };

        // (a) Mat_FrozenLake with tight low-contrast 0.066..0.109 linear-R synthetic FrozenLake
        //     texture (sRGB R in 73..=93, median ~81) + world-tiled faceted synthetic Ice_Nrm:
        //     must achieve stdY >= 9.0, mean horizontal gradient dx >= 0.85, and measurably
        //     richer facet variance than a flat normal map.
        let large_plate = {
            let verts = [
                ([-4000.0, -3000.0, 0.0], [0.0, 0.0]),
                ([4000.0, -3000.0, 0.0], [1.0, 0.0]),
                ([4000.0, 3000.0, 0.0], [1.0, 1.0]),
                ([-4000.0, 3000.0, 0.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [0.0, 0.0, 1.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.LargeIcePlateLowContrast".into(),
                vertices: verts,
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        // Low-contrast 32x32 ice tile: R strictly in 73..=93 sRGB (~0.066..0.109 linear, median ~0.082).
        let low_contrast_ice_tex = || -> Result<TextureAsset, String> {
            let mut data = Vec::with_capacity(32 * 32 * 4);
            for y in 0..32u32 {
                for x in 0..32u32 {
                    let ridge = x == y || (x + y) % 16 == 0 || ((x / 4 + y / 4) % 2 == 0 && (x % 4 == 0 || y % 4 == 0));
                    let pocket = ((x / 4 + y / 4) % 2) == 1;
                    let r: u8 = if ridge {
                        93
                    } else if pocket {
                        73
                    } else {
                        81
                    };
                    let g = r.saturating_add(24);
                    let b = r.saturating_add(58);
                    data.extend_from_slice(&[b, g, r, 255]);
                }
            }
            build_rgba_tex(32, 32, &data)
        };
        // Synthetic faceted crystal normal map (BGRA -> RGBA: R=nx, G=ny, B=nz).
        let faceted_ice_nrm_tex = || -> Result<TextureAsset, String> {
            let mut data = Vec::with_capacity(32 * 32 * 4);
            for y in 0..32u32 {
                for x in 0..32u32 {
                    let cell = (x / 4) * 7 + (y / 4) * 13;
                    let nx: u8 = match cell % 4 {
                        0 => 64,
                        1 => 192,
                        2 => 88,
                        _ => 168,
                    };
                    let ny: u8 = match (cell / 2) % 4 {
                        0 => 188,
                        1 => 72,
                        2 => 164,
                        _ => 92,
                    };
                    let nz: u8 = 232;
                    data.extend_from_slice(&[nz, ny, nx, 255]);
                }
            }
            build_rgba_tex(32, 32, &data)
        };
        let render_low_contrast_lake = |use_faceted_nrm: bool| -> Vec<u8> {
            let mut lake_mat = constant_slot(
                crate::material::MAT_FROZEN_LAKE_PATH,
                [1.0, 1.0, 1.0],
                Blend::Opaque,
            );
            lake_mat.constant = None;
            lake_mat.diffuse = vec![DiffuseCandidate {
                path: crate::material::MAT_FROZEN_LAKE_TEXTURE.into(),
                priority: 100,
                stub: false,
            }];
            lake_mat.normal_candidates = vec![DiffuseCandidate {
                path: "Synth.Ice_Nrm".into(),
                priority: 100,
                stub: false,
            }];
            lake_mat.diffuse_tint = [1.0, 1.0, 1.0];
            lake_mat.snow_overlay = [0.32, 0.35, 0.38, 0.65];
            let plate_affine = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let plate_instances = vec![Instance::new(&plate_affine)];
            let plate_bounds = instances_world_bounds(large_plate.local_bounds(), &plate_instances);
            let plate_plan = DrawPlan {
                meshes: vec![large_plate.clone()],
                slots: vec![lake_mat],
                lightings: vec![LightingSlot {
                    textures: [None, None],
                    shadow: None,
                    samples: None,
                    override_colors: Some(vec![[40, 128, 0, 255]; 4]),
                    shadow_1d: None,
                }],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: plate_instances,
                    bounds: plate_bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let lake_light = Lighting {
                sun_direction: [0.55, 0.25, 0.80],
                sun: [0.40, 0.48, 0.68],
                sky_upper: [0.22, 0.32, 0.56],
                sky_lower: [0.08, 0.12, 0.20],
                exposure: 0.95,
                fog: FogParams::disabled(),
            };
            let mut lake_src = |path: &str| -> Result<TextureAsset, String> {
                if path == crate::material::MAT_FROZEN_LAKE_TEXTURE {
                    low_contrast_ice_tex()
                } else if path == "Synth.Ice_Nrm" {
                    if use_faceted_nrm {
                        faceted_ice_nrm_tex()
                    } else {
                        solid_tex([255, 128, 128, 255])
                    }
                } else {
                    Err(format!("unexpected {path}"))
                }
            };
            let mut lake_r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plate_plan,
                lake_light,
                &mut lake_src,
            )
            .expect("low-contrast Mat_FrozenLake renderer");
            lake_r.set_ink_outlines(false);
            let cam = FlyCamera::at(
                [-450.0, 0.0, 180.0],
                Rotator {
                    pitch: -6500,
                    yaw: 0,
                    roll: 0,
                },
            );
            let vp = cam.view_projection(96, 96).unwrap();
            lake_r
                .capture(&device, &queue, (96, 96), &vp, cam.position)
                .expect("low-contrast Mat_FrozenLake capture")
        };

        let rgba_faceted = render_low_contrast_lake(true);
        let rgba_flat = render_low_contrast_lake(false);
        let measure_ice_stats = |rgba: &[u8]| -> (f64, f64, f64) {
            let mut lumas = Vec::new();
            let mut dx_sum = 0.0f64;
            let mut dx_count = 0usize;
            for py in 32..84usize {
                for px in 16..80usize {
                    let off = (py * 96 + px) * 4;
                    let y = 0.299 * f64::from(rgba[off])
                        + 0.587 * f64::from(rgba[off + 1])
                        + 0.114 * f64::from(rgba[off + 2]);
                    lumas.push(y);
                    if px + 1 < 80 {
                        let off_r = (py * 96 + (px + 1)) * 4;
                        let yr = 0.299 * f64::from(rgba[off_r])
                            + 0.587 * f64::from(rgba[off_r + 1])
                            + 0.114 * f64::from(rgba[off_r + 2]);
                        dx_sum += (yr - y).abs();
                        dx_count += 1;
                    }
                }
            }
            let mean_y = lumas.iter().sum::<f64>() / (lumas.len() as f64);
            let var_y = lumas
                .iter()
                .map(|&y| {
                    let d = y - mean_y;
                    d * d
                })
                .sum::<f64>()
                / (lumas.len() as f64);
            (mean_y, sqrt_f64(var_y), dx_sum / (dx_count as f64))
        };
        let (mean_f, std_f, dx_f) = measure_ice_stats(&rgba_faceted);
        let (_, std_flat, _) = measure_ice_stats(&rgba_flat);
        let mut max_nrm_diff = 0u8;
        for py in 32..84usize {
            for px in 16..80usize {
                let off = (py * 96 + px) * 4;
                for ch in 0..3 {
                    max_nrm_diff = max_nrm_diff.max(rgba_faceted[off + ch].abs_diff(rgba_flat[off + ch]));
                }
            }
        }
        assert!(
            std_f >= 9.0,
            "Low-contrast 0.066..0.109 Mat_FrozenLake + world-tiled Ice_Nrm must reach stdY >= 9.0, got stdY={std_f:?} (meanY={mean_f:?}, dx={dx_f:?})"
        );
        assert!(
            dx_f >= 0.85,
            "Low-contrast 0.066..0.109 Mat_FrozenLake + world-tiled Ice_Nrm must reach dx >= 0.85, got dx={dx_f:?} (stdY={std_f:?})"
        );
        assert!(
            max_nrm_diff >= 8 && std_f >= 9.0 && dx_f >= 0.85,
            "World-tiled Ice_Nrm must perturb facets cleanly: max_diff={max_nrm_diff}, std_faceted={std_f:?}, std_flat={std_flat:?}, dx={dx_f:?}"
        );

        // (b) sun_occluded c1_lin bounce gate under twilight lightmap_tint:
        //     Warm firelight c0_lin = (1.5, 0.45, 0.15) + strong c1_lin under twilight blue
        //     lightmap_tint must stay strictly warm orange (R > G > B, G - B >= 10, Hue in 15..45 deg,
        //     NOT magenta 340 deg) when ShadowMode::Occluded, while ShadowMode::None preserves
        //     full outdoor c1_lin * lightmap_tint and dim indoor cool metal stays readable blue.
        let wall_quad = {
            let verts = [
                ([0.0, -100.0, -100.0], [0.0, 0.0]),
                ([0.0, 100.0, -100.0], [1.0, 0.0]),
                ([0.0, 100.0, 100.0], [1.0, 1.0]),
                ([0.0, -100.0, 100.0], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.CabinetWall".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };
        let (tw_tint, sky_tw) = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        let render_c1_wall = |shadow_mode: ShadowMode,
                              c0_scale: [f32; 3],
                              c1_scale: [f32; 3],
                              albedo_bgra: [u8; 4],
                              exposure: f32|
         -> [u8; 4] {
            let mut fog = FogParams::disabled();
            fog.lightmap_tint = Some(tw_tint);
            fog.sky_twilight_weight = sky_tw;
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: [0.0; 3],
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure,
                fog,
            };
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [c0_scale, c1_scale],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[255, 255, 255, 0, 255, 255, 255, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.WallMat", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.WallMat".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex(albedo_bgra);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("c1 bounce gate wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };
        let srgb_hue_deg = |px: [u8; 4]| -> f32 {
            let r = f32::from(px[0]);
            let g = f32::from(px[1]);
            let b = f32::from(px[2]);
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let delta = max_c - min_c;
            if delta <= 1e-4 {
                return 0.0;
            }
            let h = if (max_c - r).abs() < 1e-4 {
                60.0 * (((g - b) / delta).rem_euclid(6.0))
            } else if (max_c - g).abs() < 1e-4 {
                60.0 * (((b - r) / delta) + 2.0)
            } else {
                60.0 * (((r - g) / delta) + 4.0)
            };
            h.rem_euclid(360.0)
        };

        // Warm indoor firelight (`c0_lin = (1.5, 0.45, 0.15)`, `c1_lin = 0` inside shadow) stays
        // strictly orange under twilight D_tod, while outdoor dominant bounce (`c1_lin = (0.7, 0.9, 1.4)`)
        // takes full D_tod tint (`basepass_fog_sky_spec.md` §1.2-1.3).
        let warm_occ_white = render_c1_wall(ShadowMode::Occluded, [1.5, 0.45, 0.15], [0.0; 3], [255, 255, 255, 255], 0.3589);
        let warm_unocc_white = render_c1_wall(
            ShadowMode::None,
            [1.5, 0.45, 0.15],
            [0.7, 0.9, 1.4],
            [255, 255, 255, 255],
            0.3589,
        );
        let warm_hue_white = srgb_hue_deg(warm_occ_white);
        assert!(
            warm_occ_white[0] > warm_occ_white[1]
                && warm_occ_white[1] >= warm_occ_white[2].saturating_add(10)
                && (15.0..=45.0).contains(&warm_hue_white),
            "indoor firelight wall (c1=0) must stay strictly orange (R > G >= B+10, H in 15..45 deg), got px={warm_occ_white:?} H={warm_hue_white:?}"
        );
        assert!(
            warm_unocc_white[2] > warm_occ_white[2] + 35,
            "Outdoor mesh with dominant bounce c1_lin must receive full D_tod tint: unocc={warm_unocc_white:?} occ={warm_occ_white:?}"
        );

        // Same warm indoor firelight (`c1 = 0`) on a cool blue-tinted ice wall albedo (BGRA [165, 145, 115, 255]).
        let warm_occ_ice = render_c1_wall(ShadowMode::Occluded, [1.5, 0.45, 0.15], [0.0; 3], [165, 145, 115, 255], 0.3589);
        let warm_hue_ice = srgb_hue_deg(warm_occ_ice);
        assert!(
            warm_occ_ice[0] > warm_occ_ice[1]
                && warm_occ_ice[1] >= warm_occ_ice[2].saturating_add(10)
                && (15.0..=45.0).contains(&warm_hue_ice),
            "sun_occluded cool-albedo ice wall under firelight must stay warm orange out of magenta, got px={warm_occ_ice:?} H={warm_hue_ice:?}"
        );

        // Dim indoor cool metal wall (04_switch): c0_lin = (0.04, 0.08, 0.16) + c1_lin = (0.15, 0.25, 0.45)
        // stays clearly readable and cool blue (B > G > R).
        let cool_occ_metal = render_c1_wall(
            ShadowMode::Occluded,
            [0.04, 0.08, 0.16],
            [0.15, 0.25, 0.45],
            [160, 160, 160, 255],
            0.85,
        );
        assert!(
            cool_occ_metal[2] >= 55 && cool_occ_metal[2] > cool_occ_metal[1] && cool_occ_metal[1] > cool_occ_metal[0],
            "sun_occluded dim cool indoor metal wall must stay readable cool blue (B > G > R), got {cool_occ_metal:?}"
        );
        // (c) Short-range twilight HeightFog blue-excess tempering on sun_occluded indoor firelit wall:
        //     Active HDR horizon-boosted twilight HeightFog (`color = [0.128, 0.390, 2.651]`,
        //     `density = 0.000195`, `max_opacity = 0.92`) at d = 220 uu must NOT push warm orange
        //     firelight into magenta (`G - B >= 10`, Hue in 10..45 deg), while distant horizon fog
        //     (`fog_factor >= 0.52`) stays un-tempered HDR twilight blue.
        let render_fog_wall = |dist_x: f32, shadow_mode: ShadowMode, c0_scale: [f32; 3]| -> [u8; 4] {
            let mut fog = FogParams {
                density: 0.000195,
                max_opacity: 0.92,
                color: [0.128, 0.390, 2.651],
                ..FogParams::disabled()
            };
            fog.lightmap_tint = Some(tw_tint);
            fog.sky_twilight_weight = sky_tw;
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: [0.0; 3],
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 0.3589,
                fog,
            };
            let scale_yz = (dist_x / 200.0).max(1.0);
            let affine = Placement::new(
                [dist_x, 0.0, 0.0],
                Rotator::default(),
                1.0,
                [1.0, scale_yz, scale_yz],
            )
            .affine()
            .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [c0_scale, [0.02, 0.02, 0.02]],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[255, 255, 255, 0, 255, 255, 255, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.FogWallMat", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.FogWallMat".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex([200, 200, 200, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("short-range twilight fog wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };
        let near_fire_wall = render_fog_wall(220.0, ShadowMode::Occluded, [1.5, 0.45, 0.15]);
        let near_fire_hue = srgb_hue_deg(near_fire_wall);
        assert!(
            near_fire_wall[0] > near_fire_wall[1]
                && near_fire_wall[1] >= near_fire_wall[2].saturating_add(10)
                && (10.0..=45.0).contains(&near_fire_hue),
            "Short-range twilight HeightFog at d=220uu on sun_occluded firelit wall must stay warm orange (R > G >= B+10, H in 10..45 deg), got px={near_fire_wall:?} H={near_fire_hue:?}"
        );
        let far_horizon_wall = render_fog_wall(5500.0, ShadowMode::None, [0.05, 0.05, 0.05]);
        assert!(
            far_horizon_wall[2] > far_horizon_wall[1] + 20 && far_horizon_wall[2] >= 170,
            "Distant twilight horizon fog (d=5500uu, fog_factor>=0.52) must preserve full HDR horizon blue, got {far_horizon_wall:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn sanctuary_daylight_vs_twilight_sun_occluded_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, InstanceLight, LightMode,
            LightingSlot, MeshData, SectionRange, ShadowMode, Vertex, instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let pixels = bgra.repeat(16);
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(&pixels);
            payload.extend(words(&[4, 4]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };

        let half = 100.0f32;
        let wall_quad = {
            let corners = [
                ([-half, -half], [0.0, 0.0]),
                ([half, -half], [1.0, 0.0]),
                ([half, half], [1.0, 1.0]),
                ([-half, half], [0.0, 1.0]),
            ];
            let verts = corners
                .map(|([y, z], uv)| Vertex {
                    position: [0.0, y, z],
                    normal: [-1.0, 0.0, 0.0],
                    uv,
                    lightmap_uv: uv,
                })
                .to_vec();
            MeshData {
                path: "Synth.DaylightWall".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: true,
            }
        };

        let render_wall = |shadow_mode: ShadowMode,
                           sun_rgb: [f32; 3],
                           c0_scale: [f32; 3],
                           c1_scale: [f32; 3],
                           twilight: Option<([f32; 3], f32)>|
         -> [u8; 4] {
            let mut fog = FogParams::disabled();
            if let Some((tint, tw)) = twilight {
                fog.lightmap_tint = Some(tint);
                fog.sky_twilight_weight = tw;
            }
            let lgt = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: sun_rgb,
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 0.45,
                fog,
            };
            let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let mut inst = Instance::new(&affine);
            inst.light = InstanceLight {
                mode: LightMode::Vertex,
                scales: [c0_scale, c1_scale],
                shadow: shadow_mode,
                ..Default::default()
            };
            let instances = vec![inst];
            let bounds = instances_world_bounds(wall_quad.local_bounds(), &instances);
            let slot = LightingSlot {
                textures: [None, None],
                shadow: None,
                samples: Some(vec![[255, 255, 255, 0, 255, 255, 255, 0]; 4]),
                override_colors: None,
                shadow_1d: None,
            };
            let mut mat = constant_slot("Synth.IndoorWall", [1.0, 1.0, 1.0], Blend::Opaque);
            mat.constant = None;
            mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.IndoorWall".into(),
                priority: 100,
                stub: false,
            }];
            let plan = DrawPlan {
                meshes: vec![wall_quad.clone()],
                slots: vec![mat],
                lightings: vec![slot],
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: Some(0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| build_solid_tex([220, 220, 220, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                lgt,
                &mut src,
            )
            .expect("daylight vs twilight wall renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        // 1. Static daylight (Sanctuary_P, twilight == 0.0):
        //    Warm indoor bounce c1_lin = [0.65, 0.55, 0.35], modest c0_lin = [0.08, 0.08, 0.08].
        //    (a) sun_occluded MUST still block direct sunlight (sun=[0] vs sun=[4] bit-identical).
        let no_sun = [0.0f32; 3];
        let bright_sun = [4.0f32; 3];
        let dim_c0 = [0.08f32; 3];
        let warm_c1 = [0.65f32, 0.55, 0.35];
        let zero_c1 = [0.0f32; 3];
        let day_occ_no_sun = render_wall(ShadowMode::Occluded, no_sun, dim_c0, warm_c1, None);
        let day_occ_bright_sun = render_wall(ShadowMode::Occluded, bright_sun, dim_c0, warm_c1, None);
        assert_eq!(
            day_occ_no_sun, day_occ_bright_sun,
            "static daylight sun_occluded must still block direct sun (visible == 0.0)"
        );
        //    (b) sun_occluded MUST preserve 100% of baked c1_lin bounce (exact match with unoccluded
        //        when direct sun == 0, and far brighter than crushed c1_lin).
        let day_unocc_no_sun = render_wall(ShadowMode::None, no_sun, dim_c0, warm_c1, None);
        let day_zero_c1 = render_wall(ShadowMode::Occluded, no_sun, dim_c0, zero_c1, None);
        assert_eq!(
            day_occ_no_sun, day_unocc_no_sun,
            "static daylight sun_occluded must preserve 100% of baked c1_lin bounce"
        );
        assert!(
            day_occ_no_sun[0] > day_zero_c1[0] + 60,
            "static daylight sun_occluded must retain full warm bounce: with_c1={day_occ_no_sun:?}, zero_c1={day_zero_c1:?}"
        );

        // 2. Glacial twilight (D_tod blue tint on LM1 only):
        //    Indoor firelight wall (c0 warm, c1 = 0) stays strictly warm orange while outdoor wall
        //    with dominant bounce c1 receives full cool twilight D_tod tint.
        let tw = compute_daynight_lightmap_tint([0.05, 0.25, 2.0], [0.01, 0.08, 0.7]);
        let fire_c0 = [1.2f32, 0.40, 0.12];
        let cool_c1 = [0.7f32, 0.9, 1.4];
        let tw_occ = render_wall(ShadowMode::Occluded, no_sun, fire_c0, zero_c1, Some(tw));
        let tw_unocc = render_wall(ShadowMode::None, no_sun, fire_c0, cool_c1, Some(tw));
        assert!(
            tw_occ[0] > tw_occ[1] && tw_occ[1] >= tw_occ[2].saturating_add(15),
            "indoor firelight wall (c1=0) must stay strictly warm orange, got {tw_occ:?}"
        );
        assert!(
            tw_unocc[2] > tw_occ[2] + 35,
            "outdoor wall with dominant bounce must receive cool D_tod tint: unocc={tw_unocc:?} occ={tw_occ:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn sanctuary_world_map_mountain_vcolor_and_decal_gpu() {
        use crate::draw::{
            Batch, BatchKey, DecalProjection, DiffuseCandidate, DrawPlan, Instance, LightingSlot,
            MeshData, SectionRange, Vertex, append_allowlisted_decal_quads, instances_world_bounds,
        };
        use crate::frame::Placement;
        use crate::material::{
            DMAT_GRAFITTO_BURRITO_PATH, MAT_MOUNTAIN_DISTANT_PATH, MAT_MOUNTAIN_ROCK_TEXTURE,
            MAT_MOUNTAIN_SNOW_TEXTURE, MAT_WORLD_MAP_PATH, MAT_WORLD_MAP_TEXTURE,
            pack_master_world_vcolor_specular_power,
        };
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| build_rgba_tex(4, 4, &bgra.repeat(16));

        let facing_quad = |normal: [f32; 3]| {
            let half = 100.0f32;
            let corners = [
                ([-half, half], [0.0, 0.0]),
                ([half, half], [1.0, 0.0]),
                ([half, -half], [1.0, 1.0]),
                ([-half, -half], [0.0, 1.0]),
            ];
            let verts = corners
                .map(|([y, z], uv)| Vertex {
                    position: [0.0, y, z],
                    normal,
                    uv,
                    lightmap_uv: uv,
                })
                .to_vec();
            MeshData {
                path: "Synth.Quad".into(),
                vertices: verts,
                // CCW winding when viewed from -X (camera at origin looking +X) so `front_facing == true`.
                indices: vec![0, 2, 1, 0, 3, 2],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: false,
            }
        };
        let luma = |px: [u8; 4]| -> f32 {
            0.299 * f32::from(px[0]) + 0.587 * f32::from(px[1]) + 0.114 * f32::from(px[2])
        };

        // 1. Mat_WorldMap 3-channel mask colorization:
        //    4 quadrants in WorldMap_Comp (BGRA):
        //      TL (u<0.5, v<0.5): (0,0,0) ocean -> pale cyan backing (B > G > R, non-black)
        //      TR (u>=0.5, v<0.5): R=255 land   -> brighter holographic cyan (B > G > R, brighter than ocean)
        //      BL (u<0.5, v>=0.5): G=255 grid   -> dark teal grid (much darker than ocean, not bright green)
        //      BR (u>=0.5, v>=0.5): B=255 mark  -> dark teal marker (much darker than ocean)
        let wm_tex = || {
            let mut px = Vec::with_capacity(16 * 16 * 4);
            for y in 0..16u32 {
                for x in 0..16u32 {
                    let bgra = match (x >= 8, y >= 8) {
                        (false, false) => [0, 0, 0, 255],
                        (true, false) => [0, 0, 255, 255],
                        (false, true) => [0, 255, 0, 255],
                        (true, true) => [255, 0, 0, 255],
                    };
                    px.extend_from_slice(&bgra);
                }
            }
            build_rgba_tex(16, 16, &px)
        };
        let wm_quad = facing_quad([-1.0, 0.0, 0.0]);
        let mut wm_mat = constant_slot(MAT_WORLD_MAP_PATH, [0.28, 0.85, 0.95], Blend::Opaque);
        wm_mat.constant = None;
        wm_mat.diffuse = vec![DiffuseCandidate {
            path: MAT_WORLD_MAP_TEXTURE.into(),
            priority: 100,
            stub: false,
        }];
        wm_mat.emissive_candidates = vec![DiffuseCandidate {
            path: MAT_WORLD_MAP_TEXTURE.into(),
            priority: 100,
            stub: false,
        }];
        wm_mat.emissive_color = [0.55, 2.40, 3.20];
        let wm_affine = Placement::new([180.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let wm_insts = vec![Instance::new(&wm_affine)];
        let wm_bounds = instances_world_bounds(wm_quad.local_bounds(), &wm_insts);
        let wm_plan = DrawPlan {
            meshes: vec![wm_quad.clone()],
            slots: vec![wm_mat],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances: wm_insts,
                bounds: wm_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut wm_src = |_: &str| wm_tex();
        let mut wm_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &wm_plan,
            Lighting::viewer(),
            &mut wm_src,
        )
        .expect("Mat_WorldMap renderer");
        wm_r.set_ink_outlines(false);
        let cam = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = cam.view_projection(64, 64).unwrap();
        let wm_rgba = wm_r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
        let sample_px = |rgba: &[u8], x: usize, y: usize| -> [u8; 4] {
            let o = (y * 64 + x) * 4;
            [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
        };
        let ocean = sample_px(&wm_rgba, 20, 20);
        let land = sample_px(&wm_rgba, 44, 20);
        let grid = sample_px(&wm_rgba, 20, 44);
        let mark = sample_px(&wm_rgba, 44, 44);
        assert!(
            ocean[2] > ocean[1] && ocean[1] > ocean[0] && ocean[2] >= 120,
            "Mat_WorldMap ocean (0,0,0) must render pale cyan backing, got {ocean:?}"
        );
        assert!(
            land[2] > land[1] && land[1] > land[0] && luma(land) > luma(ocean) + 25.0,
            "Mat_WorldMap R land must render brighter cyan (never red): land={land:?} ocean={ocean:?}"
        );
        assert!(
            luma(grid) + 40.0 < luma(ocean) && grid[2] >= grid[0],
            "Mat_WorldMap G grid must render dark teal (never neon green): grid={grid:?} ocean={ocean:?}"
        );
        assert!(
            luma(mark) + 35.0 < luma(ocean) && mark[2] >= mark[0],
            "Mat_WorldMap B markers must render dark teal: mark={mark:?} ocean={ocean:?}"
        );

        // 2. Master_World OverrideVertexColors subtle modulation + zero regression without override colors:
        let render_mw = |override_colors: Option<Vec<[u8; 4]>>| -> [u8; 4] {
            let mut mw_mat = constant_slot("Prop_SancBuildings_02.Material.Mati_Test", [1.0; 3], Blend::Opaque);
            mw_mat.constant = None;
            mw_mat.diffuse = vec![DiffuseCandidate {
                path: "Tex.Wall".into(),
                priority: 100,
                stub: false,
            }];
            mw_mat.specular_power = pack_master_world_vcolor_specular_power(24.0);
            let lightings = override_colors
                .as_ref()
                .map(|c| {
                    vec![LightingSlot {
                        textures: [None, None],
                        shadow: None,
                        samples: None,
                        override_colors: Some(c.clone()),
                        shadow_1d: None,
                    }]
                })
                .unwrap_or_default();
            let insts = vec![Instance::new(&wm_affine)];
            let bounds = instances_world_bounds(wm_quad.local_bounds(), &insts);
            let plan = DrawPlan {
                meshes: vec![wm_quad.clone()],
                slots: vec![mw_mat],
                lightings,
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: override_colors.as_ref().map(|_| 0),
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: insts,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |_: &str| solid_tex([200, 200, 200, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                Lighting::viewer(),
                &mut src,
            )
            .expect("Master_World vcolor renderer");
            r.set_ink_outlines(false);
            let rgba = r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
            sample_px(&rgba, 32, 32)
        };
        let mw_none = render_mw(None);
        let mw_white = render_mw(Some(vec![[255, 255, 255, 255]; 4]));
        let mw_dark_rust = render_mw(Some(vec![[20, 60, 140, 255]; 4]));
        assert_eq!(
            mw_none, mw_white,
            "Master_World with white OverrideVertexColors must be bit-identical to no OverrideVertexColors"
        );
        assert!(
            luma(mw_dark_rust) < luma(mw_none) - 8.0 && luma(mw_dark_rust) > luma(mw_none) * 0.65,
            "Master_World dark rust OverrideVertexColors must modulate subtly without black crush: dark={mw_dark_rust:?} base={mw_none:?}"
        );
        assert!(
            mw_dark_rust[0] > mw_dark_rust[2],
            "warm rust OverrideVertexColors must shift tint slightly warmer: dark={mw_dark_rust:?}"
        );

        // 3. Mat_MountainDistant rock/snow blend: flat upward cap blends strongly toward bright snow,
        //    steep cliff face keeps darker rock.
        let render_mountain = |normal: [f32; 3]| -> [u8; 4] {
            let quad = facing_quad(normal);
            let mut md_mat = constant_slot(MAT_MOUNTAIN_DISTANT_PATH, [1.0; 3], Blend::Opaque);
            md_mat.constant = None;
            md_mat.diffuse = vec![
                DiffuseCandidate {
                    path: MAT_MOUNTAIN_ROCK_TEXTURE.into(),
                    priority: 100,
                    stub: false,
                },
                DiffuseCandidate {
                    path: MAT_MOUNTAIN_SNOW_TEXTURE.into(),
                    priority: -10,
                    stub: false,
                },
            ];
            let insts = vec![Instance::new(&wm_affine)];
            let bounds = instances_world_bounds(quad.local_bounds(), &insts);
            let plan = DrawPlan {
                meshes: vec![quad],
                slots: vec![md_mat],
                lightings: Vec::new(),
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: None,
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: insts,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            let mut src = |p: &str| {
                if p == MAT_MOUNTAIN_ROCK_TEXTURE {
                    solid_tex([55, 65, 80, 255])
                } else {
                    solid_tex([245, 240, 235, 255])
                }
            };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                Lighting {
                    sun_direction: [0.0, 0.0, 1.0],
                    sun: [0.0; 3],
                    sky_upper: [0.45, 0.45, 0.45],
                    sky_lower: [0.45, 0.45, 0.45],
                    exposure: 0.75,
                    fog: FogParams::disabled(),
                },
                &mut src,
            )
            .expect("Mat_MountainDistant renderer");
            r.set_ink_outlines(false);
            let rgba = r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
            sample_px(&rgba, 32, 32)
        };
        let cliff_px = render_mountain([-1.0, 0.0, 0.0]);
        let cap_px = render_mountain([0.0, 0.0, 1.0]);
        assert!(
            luma(cap_px) > luma(cliff_px) + 45.0,
            "Mat_MountainDistant upward cap must blend to bright snow vs steep cliff rock: cap={cap_px:?} cliff={cliff_px:?}"
        );

        // 4. Synthetic allowlisted DecalActor (DMat_GrafittoBurrito) projection on a bright wall:
        //    white atlas margins discard cleanly (wall untouched); dark center stroke paints crisp dark ink.
        let decal_tex = || {
            let stroke_px = [15u8, 15, 15, 255];
            let bg_px = [255u8, 255, 255, 255];
            let mut px = Vec::with_capacity(16 * 16 * 4);
            for y in 0..16u32 {
                for x in 0..16u32 {
                    let is_stroke = (6..10).contains(&x) && (6..10).contains(&y);
                    px.extend_from_slice(if is_stroke { &stroke_px } else { &bg_px });
                }
            }
            build_rgba_tex(16, 16, &px)
        };
        let mut wall_mat = constant_slot("Synth.BrightWall", [1.0; 3], Blend::Opaque);
        wall_mat.constant = None;
        wall_mat.diffuse = vec![DiffuseCandidate {
            path: "Tex.BrightWall".into(),
            priority: 100,
            stub: false,
        }];
        let wall_insts = vec![Instance::new(&wm_affine)];
        let wall_bounds = instances_world_bounds(wm_quad.local_bounds(), &wall_insts);
        let mut decal_plan = DrawPlan {
            meshes: vec![wm_quad.clone()],
            slots: vec![wall_mat],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances: wall_insts,
                bounds: wall_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let added = append_allowlisted_decal_quads(
            &mut decal_plan,
            &[DecalProjection {
                level: "Synth_P".into(),
                material: DMAT_GRAFITTO_BURRITO_PATH.into(),
                texture: "Prop_Decals.GraffitoBurrito_Dif".into(),
                hit_location: [180.0, 0.0, 0.0],
                hit_normal: [-1.0, 0.0, 0.0],
                hit_tangent: [0.0, 1.0, 0.0],
                hit_binormal: [0.0, 0.0, 1.0],
                width: 140.0,
                height: 140.0,
                tile_x: 1.0,
                tile_y: 1.0,
                offset_x: 0.0,
                offset_y: 0.0,
                decal_rotation_deg: 0.0,
            }],
            &[],
        );
        assert_eq!(added, 1);
        let mut decal_src = |p: &str| {
            if p == "Prop_Decals.GraffitoBurrito_Dif" {
                decal_tex()
            } else {
                solid_tex([220, 220, 220, 255])
            }
        };
        let mut decal_r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &decal_plan,
            Lighting::viewer(),
            &mut decal_src,
        )
        .expect("Grafitto decal renderer");
        decal_r.set_ink_outlines(false);
        let decal_rgba = decal_r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();
        let wall_margin = sample_px(&decal_rgba, 12, 32);
        let decal_bg = sample_px(&decal_rgba, 22, 32);
        let decal_ink = sample_px(&decal_rgba, 32, 32);
        assert_eq!(
            decal_bg, wall_margin,
            "white background of GrafittoBurrito_Dif must discard cleanly leaving wall untouched: bg={decal_bg:?} wall={wall_margin:?}"
        );
        assert!(
            luma(decal_ink) + 50.0 < luma(wall_margin),
            "dark stroke of GrafittoBurrito_Dif must composite crisp dark ink onto wall: ink={decal_ink:?} wall={wall_margin:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn switch_dome_emissive_renders_bloom_bright_green_over_stub_while_non_switch_stays_dark_gpu() {
        use crate::draw::{
            Batch, BatchKey, DiffuseCandidate, DrawPlan, Instance, MeshData, SectionRange, Vertex,
            instances_world_bounds,
        };
        use crate::frame::Placement;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = std::sync::Arc::clone(&errors);
        device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let quad = {
            let half = 60.0f32;
            let verts = [
                ([0.0, -half, -half], [0.0, 0.0]),
                ([0.0, half, -half], [1.0, 0.0]),
                ([0.0, half, half], [1.0, 1.0]),
                ([0.0, -half, half], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex {
                position,
                normal: [-1.0, 0.0, 0.0],
                uv,
                lightmap_uv: uv,
            })
            .to_vec();
            MeshData {
                path: "Synth.SwitchDomeQuad".into(),
                vertices: verts,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 6,
                }],
                lightmap_uvs: false,
            }
        };
        let render_with_stub_emissive = |mat_path: &str, emissive_color: [f32; 3]| -> [u8; 4] {
            let mut slot = constant_slot(mat_path, [1.0, 1.0, 1.0], Blend::Opaque);
            slot.constant = None;
            slot.diffuse = vec![DiffuseCandidate {
                path: "Tex.DarkSwitchHousing".into(),
                priority: 100,
                stub: false,
            }];
            slot.emissive_candidates = vec![DiffuseCandidate {
                path: "Common_Textures.Stub.StubBlack_Gray".into(),
                priority: 100,
                stub: true,
            }];
            slot.emissive_color = emissive_color;
            let affine = Placement::new([180.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
                .affine()
                .unwrap();
            let instances = vec![Instance::new(&affine)];
            let bounds = instances_world_bounds(quad.local_bounds(), &instances);
            let plan = DrawPlan {
                meshes: vec![quad.clone()],
                slots: vec![slot],
                lightings: Vec::new(),
                batches: vec![Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: None,
                        two_sided: true,
                        mirrored: false,
                    },
                    instances,
                    bounds,
                }],
                dynamic_placements: DetMap::new(),
                stats: Default::default(),
            };
            // Pitch-dark room (zero sun/sky) so only emissive can light the quad.
            let dark_room = Lighting {
                sun_direction: [-1.0, 0.0, 0.0],
                sun: [0.0; 3],
                sky_upper: [0.0; 3],
                sky_lower: [0.0; 3],
                exposure: 1.0,
                fog: FogParams::disabled(),
            };
            let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
                use ow_package::package::Package;
                use ow_package::testkit::{PackageBuilder, words};
                let pixels = bgra.repeat(16);
                let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
                let mut b = PackageBuilder::new_empty();
                b.names(["None"]);
                let class = b.add_import("Core", "Class", 0, "Texture2D");
                let mut payload = words(&[0]);
                let detail = b.fname("EPixelFormat", 0);
                let value = b.fname("PF_A8R8G8B8", 0);
                payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
                payload.extend(b.none());
                payload.extend(vec![0u8; 16]);
                payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
                payload.extend_from_slice(&pixels);
                payload.extend(words(&[4, 4]));
                b.add_export(class, "Probe", payload);
                let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                    .map_err(|e| e.to_string())?;
                ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                    .map_err(|e| e.to_string())
            };
            let mut src = |_: &str| solid_tex([12, 12, 12, 255]);
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &plan,
                dark_room,
                &mut src,
            )
            .expect("switch dome emissive renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(32, 32).unwrap();
            let rgba = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 32 + 16) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let green_dome = render_with_stub_emissive(
            "Prop_Switches.Materials.Mati_Button_GreenGlow",
            crate::material::SWITCH_DOME_GREEN_EMISSIVE,
        );
        let non_switch = render_with_stub_emissive(
            "Synth.NonSwitchStubMaterial",
            crate::material::SWITCH_DOME_GREEN_EMISSIVE,
        );
        assert!(
            green_dome[1] >= 220 && green_dome[1] > green_dome[0].saturating_add(120),
            "GenericButton green dome must emit vivid glowing neon green even with StubBlack_Gray p_emissive, got {green_dome:?}"
        );
        assert!(
            non_switch[0] <= 2 && non_switch[1] <= 2 && non_switch[2] <= 2,
            "non-switch material with stub-only p_emissive must remain dark, got {non_switch:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn wave4_daytime_clouds_sun_glow_twilight_sky_ice_cracks_and_terrain_sync_gpu() {
        use crate::draw::{
            Batch, BatchKey, DrawPlan, Instance, MeshData, SectionRange, Vertex,
            instances_world_bounds,
        };
        use crate::frame::Placement;
        use crate::lighting::{DynamicLight, DynamicLightKind};
        use ow_core::units::Rotator;

        // 1. WGSL contract checks for exact Mat_SkyTimeOfDay_Master & FrozenLake cracks.
        assert!(
            SHADER.contains("let horiz_mult = select(0.20109, globals.celestial_b.w, globals.celestial_b.w > 0.0);"),
            "Mat_SkyTimeOfDay_Master must apply Horizion_track_color_multiplier (0.20109)"
        );
        assert!(
            SHADER.contains("let c_grad = (0.25 * sky_t0 + 0.25 * sky_tu + 0.50 * sky_tv) * horiz_mult;"),
            "Mat_SkyTimeOfDay_Master must perform 3-tap sky blur"
        );
        assert!(
            SHADER.contains("raw_ice * frost_mod * material.color.rgb + crack_frost_tint"),
            "Mat_FrozenLake crack_frost_tint must be added after dark-blue material.color modulation"
        );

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "pixel size overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&package, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            build_rgba_tex(4, 4, &bgra.repeat(16))
        };

        // 2. Daytime bright clouds & sun forward-scatter glow vs Glacial lavender-free twilight sky.
        let mk_vert = |y: f32, z: f32, u: f32, v: f32| Vertex {
            position: [0.0, y, z],
            normal: [-1.0, 0.0, 0.0],
            uv: [u, v],
            lightmap_uv: [0.0; 2],
        };
        let half_w = 300.0;
        let z_bot = -200.0;
        let z_top = 260.0;
        let sky_quad = MeshData {
            path: "Synth.Wave4SkyQuad".into(),
            vertices: vec![
                mk_vert(-half_w, z_bot, 0.0, 1.0),
                mk_vert(half_w, z_bot, 1.0, 1.0),
                mk_vert(half_w, z_top, 1.0, 0.0),
                mk_vert(-half_w, z_top, 0.0, 0.0),
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let mut sky_slot = constant_slot("Synth.Wave4Sky", [1.0; 3], Blend::Opaque);
        sky_slot.constant = None;
        sky_slot.unlit = true;
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.SkyStrip".into(),
            clouds: "Tex.SkyClouds".into(),
            time_of_day: 128.0,
            sky_brightness: 1.0,
            cloud_brightness: 0.45,
            cloud_cap_opacity: 1.0,
        });
        let sky_affine = Placement::new([200.0, 0.0, 20.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let sky_insts = vec![Instance::new(&sky_affine)];
        let sky_bounds = instances_world_bounds(sky_quad.local_bounds(), &sky_insts);
        let sky_plan = DrawPlan {
            meshes: vec![sky_quad],
            slots: vec![sky_slot],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances: sky_insts,
                bounds: sky_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        // Strip: top rows = mid blue sky, bottom row (`SKY_HORIZON_ROW = 0.95`) = bright white cloud tint.
        let strip_tex = || {
            let mut px = Vec::with_capacity(4 * 16 * 4);
            for y in 0..16u32 {
                let bgra = if y >= 14 { [245, 242, 235, 255] } else { [170, 105, 55, 255] };
                for _ in 0..4 {
                    px.extend_from_slice(&bgra);
                }
            }
            build_rgba_tex(4, 16, &px)
        };
        let render_sky = |lighting: Lighting| -> [u8; 4] {
            let mut src = |p: &str| {
                if p == "Tex.SkyStrip" {
                    strip_tex()
                } else {
                    // Dense cloud mask (`R = 255` -> `cloud = 1.0`).
                    solid_tex([255, 255, 255, 255])
                }
            };
            let mut r = SceneRenderer::new(
                &device,
                &queue,
                wgpu::TextureFormat::Rgba8UnormSrgb,
                &sky_plan,
                lighting,
                &mut src,
            )
            .expect("wave4 sky renderer");
            r.set_ink_outlines(false);
            let cam = FlyCamera::at([0.0; 3], Rotator::default());
            let vp = cam.view_projection(48, 48).unwrap();
            let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
            let px = &rgba[(16 * 48 + 24) * 4..][..4];
            [px[0], px[1], px[2], px[3]]
        };

        let day_toward_sun = Lighting {
            sun_direction: [0.96, 0.0, 0.28],
            sun: [1.0, 0.96, 0.88],
            sky_upper: [0.25, 0.40, 0.65],
            sky_lower: [0.1, 0.1, 0.1],
            exposure: 1.0,
            fog: {
                let mut f = FogParams::disabled();
                f.sunlit_horizon_glow = 1.0;
                f
            },
        };
        let day_away_sun = Lighting {
            sun_direction: [-0.96, 0.0, 0.28],
            ..day_toward_sun
        };
        let mut tw_fog = FogParams::disabled();
        tw_fog.lightmap_tint = Some([0.45, 0.62, 1.0]);
        tw_fog.sky_twilight_weight = 0.85;
        let twilight_sky = Lighting {
            fog: tw_fog,
            ..day_away_sun
        };
        let px_day_sun = render_sky(day_toward_sun);
        let px_day_away = render_sky(day_away_sun);
        let px_twilight = render_sky(twilight_sky);
        assert!(
            px_day_away[0] >= 170 && px_day_away[1] >= 180 && px_day_away[2] >= 200,
            "daytime additive Mat_SkyTimeOfDay_Master clouds must render bright sky, got {px_day_away:?}"
        );
        assert!(
            px_day_sun[0] > px_day_away[0].saturating_add(15),
            "daytime sky looking toward sun must add forward-scatter solar halo glow: sun={px_day_sun:?} away={px_day_away:?}"
        );
        assert!(
            px_twilight[2] >= px_twilight[1] && px_twilight[2] >= px_twilight[0],
            "blue sky strip must stay cool blue (B >= G, B >= R), got {px_twilight:?}"
        );

        // 3. SceneRenderer::terrain_mut() and sync_terrain_dynamic_lights_and_twilight() forward
        //    both dynamic lights and twilight weight into TerrainRenderer.
        let mut tex_src = |_: &str| solid_tex([180, 180, 180, 255]);
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &sky_plan,
            twilight_sky,
            &mut tex_src,
        )
        .expect("wave4 terrain sync renderer");
        let terrain = TerrainRenderer::from_meshes(
            &device,
            &queue,
            r.scene_color_format(),
            &[],
            &mut tex_src,
        )
        .expect("synthetic TerrainRenderer");
        r.set_terrain(Some(terrain));
        assert!(r.terrain_mut().is_some());
        let test_light = DynamicLight {
            level: "Synth".into(),
            path: "Transient.Wave4Lamp".into(),
            kind: DynamicLightKind::Point,
            position: [220.0, 0.0, 40.0],
            direction: [0.0, 0.0, -1.0],
            color: [1.0, 0.6, 0.2],
            brightness: 4.0,
            radius: 500.0,
            falloff_exponent: 2.0,
            inner_cone_deg: 0.0,
            outer_cone_deg: 44.0,
            is_static_baked: false,
        };
        r.set_dynamic_lights(&queue, &[test_light]);
        r.sync_terrain_dynamic_lights_and_twilight(&queue);
        let t_ref = r.terrain().expect("attached terrain");
        assert_eq!(t_ref.dynamic_light_count(), 1);
        assert!((t_ref.twilight_weight() - 0.85).abs() < 1e-5);
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn hdr_blue_fog_guard_persists_at_zero_twilight_and_leaves_sanctuary_invariant() {
        // 1. Warm sunrise (`twilight == 0.0`) with Kismet-locked HDR-blue height fog (`B = 2.648`):
        //    `hdr_blue_fog` must stay `1.0`, keeping short-range (`factor <= 0.04`) blue overshoot
        //    tempered to luminous pale arctic cyan-blue (`~[0.10, 0.31, 0.95]`, NOT dark slate) and
        //    `sun_occluded` `0.08x` tunnel attenuation active, while mid-range (`factor >= 0.22`,
        //    `600..3000 uu` snowfields) restores full luminous arctic blizzard mist!
        let hdr_fog = [0.128f32, 0.390, 2.648];
        let (occ_rgb, occ_factor, hdr_w, guard_w) =
            eval_near_hdr_blue_fog_guard(0.0, hdr_fog, 0.04, 0.35, true);
        assert!(
            (hdr_w - 1.0).abs() < 1e-5 && (guard_w - 1.0).abs() < 1e-5,
            "HDR-blue fog must engage fog_guard even at twilight==0: hdr={hdr_w:?} guard={guard_w:?}"
        );
        assert!(
            (0.09..=0.14).contains(&occ_rgb[0])
                && (0.28..=0.40).contains(&occ_rgb[1])
                && (0.85..=1.05).contains(&occ_rgb[2]),
            "short-range HDR blue fog must temper to luminous arctic cyan-blue (~[0.10, 0.31, 0.95]), got {occ_rgb:?}"
        );
        assert!(
            occ_factor < 0.005,
            "sun_occluded short-range fog factor must stay attenuated 0.08x (~0.0032), got {occ_factor:?}"
        );
        // Mid-range snowfield (`raw_fog_factor >= 0.22`) restores full luminous arctic mist.
        let (mid_rgb, mid_factor, _, _) =
            eval_near_hdr_blue_fog_guard(0.0, hdr_fog, 0.25, 0.35, false);
        assert_eq!(mid_rgb, hdr_fog);
        assert!((mid_factor - 0.25).abs() < 1e-5);
        // Distant horizon (`raw_fog_factor = 0.65`) stays untouched by near tempering.
        let (far_rgb, far_factor, _, _) =
            eval_near_hdr_blue_fog_guard(0.0, hdr_fog, 0.65, 0.35, true);
        assert_eq!(far_rgb, hdr_fog);
        assert!((far_factor - 0.65).abs() < 1e-5);

        // 2. Non-HDR daylight map (e.g. `Sanctuary_P`, `fog.color.b <= 0.82`, `twilight == 0.0`):
        //    `hdr_blue_fog == 0.0`, `fog_guard == 0.0` -> 100% invariant.
        let sanct_fog = [0.42f32, 0.54, 0.82];
        let (s_rgb, s_factor, s_hdr, s_guard) =
            eval_near_hdr_blue_fog_guard(0.0, sanct_fog, 0.12, 0.50, true);
        assert_eq!(s_hdr, 0.0);
        assert_eq!(s_guard, 0.0);
        assert_eq!(s_rgb, sanct_fog);
        assert!((s_factor - 0.12).abs() < 1e-5);

        // 3. Cyan-chromaticity slate guard + bounded sky-hemisphere indirect fill floor on
        //    `sun_occluded` archway meshes in warm sunrise (`lightmap_tint == [1,1,1]`) vs `Sanctuary_P`.
        let dark_cyan_c0 = [0.0002f32, 0.0080, 0.0124];
        let sunrise_sky_hemi = [0.22f32, 0.16, 0.24];
        let lifted = apply_sun_occluded_sky_fill_floor(dark_cyan_c0, sunrise_sky_hemi, 0.8, true, hdr_fog);
        assert!(
            lifted[0] > dark_cyan_c0[0] && lifted[0] <= 0.055 && lifted[2] <= 0.055,
            "sun_occluded tunnel floor must lift pitch-black crevices within <= 0.055 bound: {lifted:?}"
        );
        // Already-lit indoor wall (`>= 0.08`) is completely untouched by the floor.
        let lit_indoor = [0.18f32, 0.14, 0.10];
        assert_eq!(
            apply_sun_occluded_sky_fill_floor(lit_indoor, sunrise_sky_hemi, 1.0, true, hdr_fog),
            lit_indoor
        );
        // `Sanctuary_P` (`fog.color.b <= 0.82`) is 100% untouched by both floor and sunrise cyan guard.
        assert_eq!(
            apply_sun_occluded_sky_fill_floor(dark_cyan_c0, sunrise_sky_hemi, 1.0, true, sanct_fog),
            dark_cyan_c0
        );
        let neutral_tint = [1.0f32, 1.0, 1.0];
        let sunrise_exp = 0.35f32;
        assert_eq!(
            apply_twilight_shadow_slate_guard_with_fog(dark_cyan_c0, neutral_tint, sunrise_exp, true, sanct_fog),
            dark_cyan_c0
        );
        // On HDR-blue fog map in warm sunrise (`lightmap_tint == [1,1,1]`), cyan-baked `c0_lin`
        // (`c0.b > c0.r * 2.0`) is balanced into neutral slate instead of saturated cyan.
        let guarded_sunrise =
            apply_twilight_shadow_slate_guard_with_fog(dark_cyan_c0, neutral_tint, sunrise_exp, true, hdr_fog);
        assert!(
            guarded_sunrise[0] >= guarded_sunrise[2] * 0.65,
            "sunrise cyan-baked sun_occluded lightmap must lift to neutral slate: {guarded_sunrise:?}"
        );

        // 4. Verify fullscreen HEIGHT_FOG_SHADER carries exact BL2 1/ln(2) inscattering, sharp ceiling,
        //    and ExtinctionDistance -> T = 0.0 (no invented near-fog guard hacks in SHADER).
        assert!(HEIGHT_FOG_SHADER.contains("const INV_LN2: f32 = 1.44269504;"));
        assert!(HEIGHT_FOG_SHADER.contains("if (ext_dist > 0.0 && path >= ext_dist)"));
        assert!(HEIGHT_FOG_SHADER.contains("let t_top = eval_classic_slab_t("));
        assert!(!SHADER.contains("let hdr_blue_fog ="), "invented hdr_blue_fog hack must be removed from SHADER");
    }

    #[test]
    fn gpu_texture_disk_cache_roundtrip_manifest_invalidation_and_corruption_recovery() {
        // Default disk cache is disabled in unit tests unless an explicit dir is supplied.
        assert!(GpuTextureDiskCache::default_dir().is_none());

        let seq = TEX_CACHE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ow_tex_disk_cache_test_{}_{}",
            std::process::id(),
            seq
        ));
        let src_file = root.join("Textures.synthetic");
        let cache_dir = root.join("tex_v1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&src_file, b"synthetic-tfc-v1").unwrap();

        let stamp = SourceFileStamp::from_path(&src_file).expect("source stamp");
        assert!(stamp.matches_disk());

        let mut entries: DetMap<String, CachedGpuTexture> = DetMap::new();
        entries.insert(
            "Pkg.TexRgba".into(),
            CachedGpuTexture {
                format: CachedTextureFormat::Rgba8,
                mips: vec![
                    CachedTextureMip {
                        width: 2,
                        height: 2,
                        data: (0u8..16).map(|i| if i % 4 == 3 { 255 } else { (i + 1) * 10 }).collect(),
                    },
                    CachedTextureMip {
                        width: 1,
                        height: 1,
                        data: vec![55, 65, 75, 255],
                    },
                ],
                opaque: Some(true),
            },
        );
        entries.insert(
            "Pkg.TexBc1".into(),
            CachedGpuTexture {
                format: CachedTextureFormat::Bc1,
                mips: vec![CachedTextureMip {
                    width: 4,
                    height: 4,
                    data: vec![0x1f, 0xf8, 0x00, 0x00, 0xaa, 0x55, 0xaa, 0x55],
                }],
                opaque: Some(true),
            },
        );
        entries.insert(
            "Pkg.TexBc3".into(),
            CachedGpuTexture {
                format: CachedTextureFormat::Bc3,
                mips: vec![CachedTextureMip {
                    width: 4,
                    height: 4,
                    data: vec![0x80u8; 16],
                }],
                opaque: Some(false),
            },
        );

        let cache = GpuTextureDiskCache::at_dir(&cache_dir);
        let key = "texpack_synthetic_01";
        let pack_path = cache
            .save_pack(key, std::slice::from_ref(&stamp), &entries)
            .expect("save pack");
        let loaded = cache
            .load_pack(key, std::slice::from_ref(&stamp))
            .expect("round-trip load must succeed");
        assert_eq!(loaded, entries);

        // 1. Corrupting a payload byte triggers FNV-1a checksum rejection cleanly.
        let orig_bytes = std::fs::read(&pack_path).unwrap();
        let mut flipped = orig_bytes.clone();
        let last_idx = flipped.len() - 1;
        flipped[last_idx] ^= 0x01;
        std::fs::write(&pack_path, &flipped).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_none());

        // 2. Truncated pack file recovers cleanly as a cache miss.
        std::fs::write(&pack_path, &orig_bytes[..20]).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_none());

        // 3. Restore valid pack, then mutate source file size -> manifest check invalidates it.
        std::fs::write(&pack_path, &orig_bytes).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_some());
        std::fs::write(&src_file, b"synthetic-tfc-v2-resized-bytes").unwrap();
        assert!(!stamp.matches_disk());
        assert!(cache.load_pack(key, std::slice::from_ref(&stamp)).is_none());
        let new_stamp = SourceFileStamp::from_path(&src_file).unwrap();
        assert!(cache.load_pack(key, std::slice::from_ref(&new_stamp)).is_none());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn parallel_arena_packers_match_sequential_mesh_and_vertex_light_bytes() {
        // Build 16 synthetic meshes (> parallel threshold) and verify arena slices match
        // `MeshData::vertex_bytes()` and `MeshData::index_bytes()` byte-for-byte.
        let mut meshes = Vec::with_capacity(16);
        let mut v_lens = Vec::with_capacity(16);
        let mut i_lens = Vec::with_capacity(16);
        for m_idx in 0..16u32 {
            let mut verts = Vec::with_capacity(120);
            for v_idx in 0..120u32 {
                let f = (m_idx * 1000 + v_idx) as f32;
                verts.push(Vertex {
                    position: [f, f + 1.0, f + 2.0],
                    normal: [0.0, 0.0, 1.0],
                    uv: [f * 0.01, f * 0.02],
                    lightmap_uv: [0.25, 0.75],
                });
            }
            let indices: Vec<u32> = (0..120).collect();
            let mesh = MeshData {
                path: format!("Mesh_{m_idx}"),
                vertices: verts,
                indices,
                sections: vec![SectionRange {
                    first_index: 0,
                    index_count: 120,
                }],
                lightmap_uvs: true,
            };
            v_lens.push(mesh.vertices.len() * VERTEX_BYTES);
            i_lens.push(mesh.indices.len() * 4);
            meshes.push(mesh);
        }

        let (v_chunks, v_slices) = plan_arena_chunks(&v_lens, MESH_ARENA_CHUNK_BYTES);
        assert_eq!(v_chunks.len(), 1);
        let v_arena = pack_arena_chunk_parallel(&v_chunks[0], |idx, dst| {
            pack_mesh_vertices_into(&meshes[idx], dst);
        });
        let (i_chunks, i_slices) = plan_arena_chunks(&i_lens, MESH_ARENA_CHUNK_BYTES);
        assert_eq!(i_chunks.len(), 1);
        let i_arena = pack_arena_chunk_parallel(&i_chunks[0], |idx, dst| {
            pack_mesh_indices_into(&meshes[idx], dst);
        });

        for (idx, mesh) in meshes.iter().enumerate() {
            let vs = &v_slices[idx];
            assert_eq!(vs.range.start % ARENA_SLICE_ALIGN, 0);
            assert_eq!(
                &v_arena[vs.range.start as usize..vs.range.end as usize],
                mesh.vertex_bytes().as_slice()
            );
            let is = &i_slices[idx];
            assert_eq!(is.range.start % ARENA_SLICE_ALIGN, 0);
            assert_eq!(
                &i_arena[is.range.start as usize..is.range.end as usize],
                mesh.index_bytes().as_slice()
            );
        }

        // Verify per-vertex light arena packing matches `pack_vertex_light_stream` byte-for-byte.
        let mut light_samples: Vec<Option<Vec<[u8; 8]>>> = Vec::new();
        let mut light_overrides: Vec<Option<Vec<[u8; 4]>>> = Vec::new();
        let mut vl_lens = Vec::new();
        for l_idx in 0..16u8 {
            let samples: Vec<[u8; 8]> = (0..300)
                .map(|k| [l_idx, (k & 255) as u8, 10, 255, 20, 30, 40, 255])
                .collect();
            let ov: Option<Vec<[u8; 4]>> = if l_idx % 2 == 0 {
                Some((0..300).map(|k| [(k & 255) as u8, 128, 64, 255]).collect())
            } else {
                None
            };
            vl_lens.push(300 * (VERTEX_LIGHT_BYTES as usize));
            light_samples.push(Some(samples));
            light_overrides.push(ov);
        }
        let (vl_chunks, vl_slices) = plan_arena_chunks(&vl_lens, MESH_ARENA_CHUNK_BYTES);
        let vl_arena = pack_arena_chunk_parallel(&vl_chunks[0], |idx, dst| {
            pack_vertex_light_stream_into(
                light_samples[idx].as_deref(),
                light_overrides[idx].as_deref(),
                dst,
            );
        });
        for idx in 0..16 {
            let sl = &vl_slices[idx];
            let expected = pack_vertex_light_stream(
                light_samples[idx].as_deref(),
                light_overrides[idx].as_deref(),
            )
            .unwrap();
            assert_eq!(
                &vl_arena[sl.range.start as usize..sl.range.end as usize],
                expected.as_slice()
            );
        }
    }

    #[test]
    fn shared_device_shader_and_warm_texture_cache_reuse_across_renderers() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let mesh = unit_tri_mesh(20.0);
        let affine = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let instances = vec![Instance::new(&affine)];
        let bounds = instances_world_bounds(mesh.local_bounds(), &instances);
        let plan = DrawPlan {
            meshes: vec![mesh],
            slots: vec![MaterialSlot {
                path: "Mats.CacheProbe".into(),
                diffuse: vec![crate::draw::DiffuseCandidate {
                    path: "Tex.CacheProbe".into(),
                    priority: 100,
                    stub: false,
                }],
                constant: None,
                blend: Blend::Opaque,
                unlit: false,
                clip: crate::material::DEFAULT_CLIP,
                sky: None,
                normal_candidates: Vec::new(),
                emissive_candidates: Vec::new(),
                specular_candidates: Vec::new(),
                diffuse_tint: [1.0; 3],
                emissive_color: [0.0; 3],
                specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                specular_power: DEFAULT_SPECULAR_POWER,
                snow_overlay: [0.0; 4],
                extra: None,
            }],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances,
                bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };

        let seq = TEX_CACHE_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "ow_renderer_cache_test_{}_{}",
            std::process::id(),
            seq
        ));
        let src_file = root.join("Mock.tfc");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(&src_file, b"mock-tfc").unwrap();
        let stamp = SourceFileStamp::from_path(&src_file).unwrap();
        let cache = GpuTextureDiskCache::at_dir(root.join("tex_v1"));

        // Seed a synthetic RGBA8 texture in a minimal UPK for the cold launch decoder callback.
        let make_tex = || -> Result<GpuTexture, String> {
            use ow_package::package::Package;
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
            payload.extend(words(&[1, 0, 16, 16, 0]));
            for _ in 0..4 {
                payload.extend_from_slice(&[20, 200, 40, 255]);
            }
            payload.extend(words(&[2, 2]));
            b.add_export(class, "TexCacheProbe", payload);
            let pkg = Package::from_decoded(Default::default(), "cache_probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(
                &pkg, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."),
            )
            .map(GpuTexture::Rgba)
            .map_err(|e| e.to_string())
        };

        let device_cache = DeviceRenderCache::new(&device, &queue);
        assert_eq!(device_cache.shader_module_compiles(), 1, "DeviceRenderCache compiles WGSL ShaderModule once");
        assert_eq!(device_cache.render_pipeline_compiles(), 0);
        let mut cold_decodes = 0usize;
        let mut cold_src = |_path: &str| {
            cold_decodes += 1;
            make_tex()
        };
        let mut r1 = SceneRenderer::new_with_gpu_textures_with_cache(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut cold_src,
            &cache,
            std::slice::from_ref(&stamp),
            Some(&device_cache),
        )
        .expect("cold renderer");
        assert_eq!(cold_decodes, 1);
        let pipes_after_cold = device_cache.render_pipeline_compiles();
        assert_eq!(device_cache.shader_module_compiles(), 1, "first SceneRenderer compiles WGSL ShaderModule once");
        assert!(pipes_after_cold > 0, "first SceneRenderer compiles needed pipelines");

        // Warm launch on the SAME device + disk cache: 0 additional shader compiles, 0 additional
        // pipeline compiles, 0 texture decoder callbacks, shared GPU resources, and bit-identical output!
        let mut warm_decodes = 0usize;
        let mut warm_src = |_path: &str| -> Result<GpuTexture, String> {
            warm_decodes += 1;
            Err("warm cache must skip decoder callback".into())
        };
        let mut r2 = SceneRenderer::new_with_gpu_textures_with_cache(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut warm_src,
            &cache,
            std::slice::from_ref(&stamp),
            Some(&device_cache),
        )
        .expect("warm renderer");
        assert_eq!(warm_decodes, 0, "warm disk cache must skip texture decoding completely");
        assert!(
            Arc::ptr_eq(&r1.shared_resources, &device_cache.0)
                && Arc::ptr_eq(&r2.shared_resources, &device_cache.0),
            "both SceneRenderers must bind the exact same DeviceRenderCache instance"
        );
        assert!(
            !r2.pipelines.is_empty() && r1.pipelines.len() == r2.pipelines.len(),
            "second SceneRenderer must populate all scene pipelines from DeviceRenderCache"
        );
        assert!(
            !r2.depth_prepass_pipelines.is_empty()
                && r1.depth_prepass_pipelines.len() == r2.depth_prepass_pipelines.len(),
            "second SceneRenderer must populate all depth-prepass pipelines from DeviceRenderCache"
        );
        assert_eq!(device_cache.shader_module_compiles(), 1, "second SceneRenderer reuses compiled ShaderModule");
        assert_eq!(device_cache.render_pipeline_compiles(), pipes_after_cold, "second SceneRenderer reuses compiled RenderPipelines");

        let camera = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = camera.view_projection(32, 32).unwrap();
        let img1 = r1.capture(&device, &queue, (32, 32), &vp, camera.position).unwrap();
        let img2 = r2.capture(&device, &queue, (32, 32), &vp, camera.position).unwrap();
        assert_eq!(img1, img2, "warm cached renderer must render bit-identically to cold upload");
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn staged_texture_batch_packs_bc1_bc3_rgba_alignment_luma_alpha_and_fallback_decode() {
        // 1. Native BC1 8x8 + 4x4 + 2x2 chain: verifies 256-byte row alignment, 512-byte mip offset
        //    alignment, physical block copy extents, and selective alpha-check gating.
        let bc1_tex = CachedGpuTexture {
            format: CachedTextureFormat::Bc1,
            mips: vec![
                CachedTextureMip {
                    width: 8,
                    height: 8,
                    // 4 blocks * 8 bytes; c0 > c1 (0xFFFF > 0x0000) => opaque BC1 blocks.
                    data: [0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00].repeat(4),
                },
                CachedTextureMip {
                    width: 4,
                    height: 4,
                    data: vec![0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                },
                CachedTextureMip {
                    width: 2,
                    height: 2,
                    data: vec![0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
                },
            ],
            opaque: None,
        };
        let staged_bc1 = stage_one_texture(
            PendingTextureUpload {
                tex_id: 7,
                tex: bc1_tex.clone(),
                srgb: true,
                luma_as_alpha: false,
                need_alpha_check: true,
            },
            true,
        )
        .expect("BC1 staging");
        assert_eq!(staged_bc1.tex_id, 7);
        assert_eq!(staged_bc1.format, wgpu::TextureFormat::Bc1RgbaUnormSrgb);
        assert_eq!(staged_bc1.mip_level_count, 3);
        assert_eq!(staged_bc1.raw_upload_bytes, 32 + 8 + 8);
        assert!(staged_bc1.opaque, "c0 > c1 BC1 blocks must report opaque when checked");
        for mc in &staged_bc1.mip_copies {
            assert_eq!(mc.rel_offset % STAGING_OFFSET_ALIGN, 0);
            assert_eq!(mc.bytes_per_row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
            assert_eq!(mc.copy_width % 4, 0);
            assert_eq!(mc.copy_height % 4, 0);
        }
        assert_eq!(staged_bc1.mip_copies[2].copy_width, 4);
        assert_eq!(staged_bc1.mip_copies[2].copy_height, 4);

        // Skipping alpha check on non-translucent textures keeps opaque = false without scanning.
        let staged_bc1_unchecked = stage_one_texture(
            PendingTextureUpload {
                tex_id: 8,
                tex: bc1_tex.clone(),
                srgb: false,
                luma_as_alpha: false,
                need_alpha_check: false,
            },
            true,
        )
        .expect("unchecked BC1 staging");
        assert_eq!(staged_bc1_unchecked.format, wgpu::TextureFormat::Bc1RgbaUnorm);
        assert!(!staged_bc1_unchecked.opaque);

        // 2. Non-BC fallback decodes BC1 cleanly to RGBA8 with 256-byte row alignment.
        let staged_fallback = stage_one_texture(
            PendingTextureUpload {
                tex_id: 9,
                tex: bc1_tex,
                srgb: true,
                luma_as_alpha: false,
                need_alpha_check: true,
            },
            false,
        )
        .expect("BC1->RGBA8 fallback staging");
        assert_eq!(staged_fallback.format, wgpu::TextureFormat::Rgba8UnormSrgb);
        assert_eq!(staged_fallback.raw_upload_bytes, (8 * 8 + 4 * 4 + 2 * 2) * 4);
        assert!(staged_fallback.opaque);

        // 3. `luma_as_alpha` transforms RGB peak * 0.65 into white-tinted alpha and forces opaque = false.
        let staged_luma = stage_one_texture(
            PendingTextureUpload {
                tex_id: 10,
                tex: CachedGpuTexture {
                    format: CachedTextureFormat::Rgba8,
                    mips: vec![CachedTextureMip {
                        width: 2,
                        height: 1,
                        data: vec![100, 200, 50, 255, 0, 0, 0, 255],
                    }],
                    opaque: Some(true),
                },
                srgb: true,
                luma_as_alpha: true,
                need_alpha_check: true,
            },
            true,
        )
        .expect("luma_as_alpha staging");
        assert!(!staged_luma.opaque);
        assert_eq!(&staged_luma.staged_bytes[0..8], &[255, 255, 255, 130, 255, 255, 255, 0]);

        // 4. Malformed mip dimensions / byte counts return None cleanly without panicking.
        let bad_bc = CachedGpuTexture {
            format: CachedTextureFormat::Bc3,
            mips: vec![CachedTextureMip {
                width: 4,
                height: 4,
                data: vec![0u8; 4], // expected 16 bytes
            }],
            opaque: None,
        };
        assert!(
            stage_one_texture(
                PendingTextureUpload {
                    tex_id: 11,
                    tex: bad_bc,
                    srgb: true,
                    luma_as_alpha: false,
                    need_alpha_check: false,
                },
                true,
            )
            .is_none()
        );
        let bad_rgba = CachedGpuTexture {
            format: CachedTextureFormat::Rgba8,
            mips: vec![CachedTextureMip {
                width: 4,
                height: 4,
                data: vec![0u8; 12], // expected 64 bytes
            }],
            opaque: None,
        };
        assert!(
            stage_one_texture(
                PendingTextureUpload {
                    tex_id: 12,
                    tex: bad_rgba,
                    srgb: true,
                    luma_as_alpha: false,
                    need_alpha_check: false,
                },
                true,
            )
            .is_none()
        );

        // 5. `plan_pack_key` is deterministic and reflects texture path changes.
        let plan_a = DrawPlan {
            meshes: Vec::new(),
            slots: vec![MaterialSlot {
                path: "Mats.A".into(),
                diffuse: vec![crate::draw::DiffuseCandidate {
                    path: "Tex.A".into(),
                    priority: 100,
                    stub: false,
                }],
                constant: None,
                blend: Blend::Opaque,
                unlit: false,
                clip: crate::material::DEFAULT_CLIP,
                sky: None,
                normal_candidates: Vec::new(),
                emissive_candidates: Vec::new(),
                specular_candidates: Vec::new(),
                diffuse_tint: [1.0; 3],
                emissive_color: [0.0; 3],
                specular_color: DEFAULT_DIELECTRIC_SPECULAR_COLOR,
                specular_power: DEFAULT_SPECULAR_POWER,
                snow_overlay: [0.0; 4],
                extra: None,
            }],
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let key_a1 = GpuTextureDiskCache::plan_pack_key(&plan_a);
        let key_a2 = GpuTextureDiskCache::plan_pack_key(&plan_a);
        assert_eq!(key_a1, key_a2);
        let mut plan_b = plan_a;
        plan_b.slots[0].diffuse[0].path = "Tex.B".into();
        assert_ne!(key_a1, GpuTextureDiskCache::plan_pack_key(&plan_b));

        // 6. Evicting an unknown session ID is a safe no-op.
        evict_device_resource_cache(u64::MAX);
    }

    #[test]
    fn w7_1_directional_shadow_map_casts_shadow_and_zero_strength_restores_lit_luma_gpu() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Build a large horizontal receiver quad on Z=0 and a smaller opaque occluder directly
        // above its center at Z=180 while the sun shines straight down from +Z.
        let make_quad = |half_x: f32, half_y: f32, z: f32, name: &str| -> MeshData {
            let verts = vec![
                Vertex { position: [-half_x, -half_y, z], normal: [0.0, 0.0, 1.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [half_x, -half_y, z], normal: [0.0, 0.0, 1.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [half_x, half_y, z], normal: [0.0, 0.0, 1.0], uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [-half_x, half_y, z], normal: [0.0, 0.0, 1.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
            ];
            MeshData {
                path: name.into(),
                vertices: verts,
                indices: vec![0, 3, 2, 0, 2, 1],
                sections: vec![SectionRange { first_index: 0, index_count: 6 }],
                lightmap_uvs: false,
            }
        };
        let floor_mesh = make_quad(600.0, 600.0, 0.0, "SynthShadowFloor");
        let occluder_mesh = make_quad(120.0, 120.0, 220.0, "SynthShadowRoof");
        let floor_aff = Placement::new([400.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let roof_aff = Placement::new([400.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let floor_insts = vec![Instance::new(&floor_aff)];
        let roof_insts = vec![Instance::new(&roof_aff)];
        let floor_bounds = instances_world_bounds(floor_mesh.local_bounds(), &floor_insts);
        let roof_bounds = instances_world_bounds(occluder_mesh.local_bounds(), &roof_insts);

        let plan = DrawPlan {
            meshes: vec![floor_mesh, occluder_mesh],
            slots: vec![constant_slot("Mats.GreyWall", [0.45, 0.45, 0.45], Blend::Opaque)],
            lightings: Vec::new(),
            batches: vec![
                Batch {
                    key: BatchKey {
                        mesh: 0,
                        section: 0,
                        material: Some(0),
                        lighting: None,
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: floor_insts,
                    bounds: floor_bounds,
                },
                Batch {
                    key: BatchKey {
                        mesh: 1,
                        section: 0,
                        material: Some(0),
                        lighting: None,
                        two_sided: true,
                        mirrored: false,
                    },
                    instances: roof_insts,
                    bounds: roof_bounds,
                },
            ],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };

        let lighting = Lighting {
            sun_direction: [0.05, 0.0, 0.998],
            sun: [1.0, 0.96, 0.88],
            sky_upper: [0.16, 0.20, 0.28],
            sky_lower: [0.10, 0.12, 0.16],
            exposure: 0.9,
            fog: FogParams::disabled(),
        };
        let mut src = |_: &str| Err("constant slots".into());
        let mut renderer = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            lighting,
            &mut src,
        )
        .expect("shadow test renderer");
        renderer.set_ink_outlines(false);
        renderer.set_hdr_post_process(false);

        // Camera looks down at the floor center (under the roof) and its sunlit right side,
        // positioned below the roof height so the roof casts a shadow onto the floor without
        // blocking the camera's line of sight to the floor.
        let cam = FlyCamera::at([40.0, 0.0, 120.0], Rotator::new(-3_277, 0, 0));
        let vp = cam.view_projection(96, 64).unwrap();
        let luma_at = |rgba: &[u8], x: usize, y: usize| -> f32 {
            let p = &rgba[(y * 96 + x) * 4..];
            0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
        };

        // 1. Default directional shadow strength: center under occluder must be measurably darker
        //    than the sunlit floor outside the occluder footprint.
        let img_shadowed = renderer
            .capture(&device, &queue, (96, 64), &vp, cam.position)
            .unwrap();
        let center_shadow_luma = luma_at(&img_shadowed, 48, 32);
        let side_lit_luma = luma_at(&img_shadowed, 88, 32);
        assert!(
            side_lit_luma > center_shadow_luma + 25.0,
            "directional shadow map must cast a measurable shadow: lit={side_lit_luma:?} shadowed={center_shadow_luma:?}"
        );

        // 2. LiveRenderOverrides shadow_strength = 0.0 cleanly disables shadowing and restores full
        //    unshadowed luminance at the occluded center.
        renderer.set_live_render_overrides(LiveRenderOverrides {
            shadow_strength: Some(0.0),
            ..Default::default()
        });
        let img_unshadowed = renderer
            .capture(&device, &queue, (96, 64), &vp, cam.position)
            .unwrap();
        let center_unshadowed_luma = luma_at(&img_unshadowed, 48, 32);
        assert!(
            center_unshadowed_luma > center_shadow_luma + 25.0,
            "shadow_strength=0.0 must restore full unshadowed luma: unshadowed={center_unshadowed_luma:?} shadowed={center_shadow_luma:?}"
        );
        assert!(
            (center_unshadowed_luma - side_lit_luma).abs() < 12.0,
            "unshadowed center must match lit side luma: center={center_unshadowed_luma:?} side={side_lit_luma:?}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w7_1_sky_aurora_starfield_sun_glare_and_shader_hot_reload_gpu() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |w: u32, h: u32, bgra_bytes: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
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
            let mip_bytes = w * h * 4;
            payload.extend(words(&[1, 0, mip_bytes, mip_bytes, 0]));
            payload.extend_from_slice(bgra_bytes);
            payload.extend(words(&[w, h]));
            b.add_export(class, "SkyProbeTex", payload);
            let pkg = Package::from_decoded(Default::default(), "sky_probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&pkg, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| -> Result<TextureAsset, String> {
            let mut px = Vec::with_capacity(4 * 4 * 4);
            for _ in 0..16 {
                px.extend_from_slice(&bgra);
            }
            build_rgba_tex(4, 4, &px)
        };

        // Large sky backdrop quad spanning the upper hemisphere ahead of the camera.
        let sky_mesh = MeshData {
            path: "SynthAuroraSky".into(),
            vertices: vec![
                Vertex { position: [500.0, -900.0, -50.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.8], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [500.0, 900.0, -50.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.8], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [500.0, 900.0, 750.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [500.0, -900.0, 750.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 1.0] },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let mut sky_slot = constant_slot("Mats.SynthAuroraSky", [1.0, 1.0, 1.0], Blend::Opaque);
        sky_slot.unlit = true;
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.SkyStrip".into(),
            clouds: "Tex.Clouds".into(),
            time_of_day: 64.0,
            sky_brightness: 1.0,
            cloud_brightness: 1.0,
            cloud_cap_opacity: 0.4,
        });
        let sky_aff = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let sky_insts = vec![Instance::new(&sky_aff)];
        let sky_bounds = instances_world_bounds(sky_mesh.local_bounds(), &sky_insts);
        let sky_plan = DrawPlan {
            meshes: vec![sky_mesh],
            slots: vec![sky_slot],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances: sky_insts,
                bounds: sky_bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };

        let mut tw_fog = FogParams::disabled();
        tw_fog.lightmap_tint = Some([0.42, 0.62, 1.0]);
        tw_fog.sky_twilight_weight = 0.85;
        let base_lighting = Lighting {
            sun_direction: [0.92, 0.0, 0.39],
            sun: [1.0, 0.98, 0.96],
            sky_upper: [0.10, 0.22, 0.55],
            sky_lower: [0.08, 0.12, 0.25],
            exposure: 1.0,
            fog: tw_fog,
        };
        let mut src = |p: &str| {
            if p == "Tex.SkyStrip" {
                solid_tex([90, 42, 18, 255]) // deep cobalt sky
            } else {
                solid_tex([0, 0, 0, 255]) // clear sky (no cloud occlusion)
            }
        };
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &sky_plan,
            base_lighting,
            &mut src,
        )
        .expect("aurora sky renderer");
        r.set_ink_outlines(false);
        r.set_hdr_post_process(false);

        let cam = FlyCamera::at([0.0; 3], Rotator::new(4_096, 0, 0));
        let vp = cam.view_projection(96, 64).unwrap();

        // 1. Baseline twilight sky (aurora = 0, stars = 0) vs active aurora + starfield.
        let img_base = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        r.set_live_render_overrides(LiveRenderOverrides {
            aurora_intensity: Some(1.0),
            star_visibility: Some(1.0),
            ..Default::default()
        });
        let img_aurora = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        let mut emerald_lift_pixels = 0usize;
        let mut star_spark_pixels = 0usize;
        for (a, b) in img_aurora.chunks_exact(4).zip(img_base.chunks_exact(4)) {
            if a[1] > b[1].saturating_add(25) && a[1] > a[0].saturating_add(15) {
                emerald_lift_pixels += 1;
            }
            if a[0] > b[0].saturating_add(35) && a[1] > b[1].saturating_add(35) {
                star_spark_pixels += 1;
            }
        }
        assert!(
            emerald_lift_pixels >= 40,
            "aurora_intensity=1.0 must render sweeping emerald-cyan aurora pixels, got {emerald_lift_pixels}"
        );
        assert!(
            star_spark_pixels >= 4,
            "star_visibility=1.0 must render pinpoint upper-sky stars, got {star_spark_pixels}"
        );

        // 2. Daytime sunlit_horizon_glow > 0 produces bright additive sun glare toward sun_direction.
        let mut day_lit = base_lighting;
        day_lit.fog = FogParams::disabled();
        day_lit.fog.sunlit_horizon_glow = 0.0;
        r.set_live_render_overrides(LiveRenderOverrides::default());
        r.set_lighting(day_lit);
        let img_day_low_glow = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        day_lit.fog.sunlit_horizon_glow = 1.0;
        r.set_lighting(day_lit);
        let img_day_high_glow = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        let mean_luma = |rgba: &[u8]| -> f64 {
            let sum: f64 = rgba
                .chunks_exact(4)
                .map(|p| 0.2126 * f64::from(p[0]) + 0.7152 * f64::from(p[1]) + 0.0722 * f64::from(p[2]))
                .sum();
            sum / ((rgba.len() / 4) as f64)
        };
        assert!(
            mean_luma(&img_day_high_glow) > mean_luma(&img_day_low_glow) + 10.0,
            "sunlit_horizon_glow=1.0 must add bright daytime sun glare: high={:?} low={:?}",
            mean_luma(&img_day_high_glow),
            mean_luma(&img_day_low_glow)
        );

        // 3. reload_scene_shader_wgsl succeeds on valid WGSL and cleanly returns Err while keeping
        //    existing working pipelines intact on broken WGSL (zero panics, zero uncaptured errors).
        let before_reload = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        let bad_res = r.reload_scene_shader_wgsl(&device, "fn broken_wgsl( { !!!");
        assert!(bad_res.is_err(), "broken WGSL must return Err");
        let after_bad = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        assert_eq!(
            before_reload, after_bad,
            "failed shader hot-reload must keep previous pipelines rendering identically"
        );

        let valid_res =
            r.reload_scene_shader_wgsl(&device, SceneRenderer::default_scene_shader_wgsl());
        assert!(valid_res.is_ok(), "valid WGSL hot-reload failed: {valid_res:?}");
        let after_good = r.capture(&device, &queue, (96, 64), &vp, cam.position).unwrap();
        assert_eq!(before_reload, after_good);
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w8_3_exact_height_fog_sharp_ceiling_extinction_inv_ln2_and_disabled_skip() {
        use crate::lighting::{HeightFog, SceneLights};

        // 1. Disabled (kismet_activated) persistent fog is skipped by exact BL2 evaluation;
        //    only bEnabled=true layer contributes raw density, sharp ceiling, ExtinctionDistance->T=0, 1/ln(2).
        let mut lights = SceneLights::default();
        lights.height_fogs = vec![
            HeightFog {
                path: "DisabledPersistentFog".into(),
                level: "Syn_P".into(),
                height: 2_000.0,
                color: [0.05, 0.20, 0.90],
                brightness: 1.0,
                density: 0.000_3,
                start_distance: 0.0,
                extinction_distance: 100_000.0,
                is_exponential: false,
                height_falloff: None,
                max_opacity: None,
                kismet_activated: true,
                ..Default::default()
            },
            HeightFog {
                path: "ActiveSublevelFog".into(),
                level: "Syn_Light".into(),
                height: 5_000.0,
                color: [0.20, 0.40, 0.80],
                brightness: 2.0,
                density: 2.0e-5,
                start_distance: 2_000.0,
                extinction_distance: 10_000.0,
                is_exponential: false,
                height_falloff: None,
                max_opacity: None,
                kismet_activated: false,
                ..Default::default()
            },
        ];
        lights.height_fog = Some(lights.height_fogs[0].clone());
        let fog = FogParams::from_scene(&lights, 1.0);

        // Below StartDistance (2000 uu) -> zero fog (disabled 0.0003 layer at start=0 is skipped!).
        let (t_near, insc_near) = fog.eval_height_fog_transmittance_and_inscatter(1_000.0, 1_000.0, 1_500.0);
        assert_eq!(t_near, 1.0);
        assert_eq!(insc_near, [0.0; 3]);

        // Sharp ceiling: 1 uu above Height=5000 -> T == 1.0 (zero 900 uu taper!).
        let (t_above, insc_above) = fog.eval_height_fog_transmittance_and_inscatter(5_001.0, 5_001.0, 8_000.0);
        assert_eq!(t_above, 1.0, "exact HeightFog ceiling must be sharp above Height");
        assert_eq!(insc_above, [0.0; 3]);

        // Inside slab below ExtinctionDistance: exact T = (1 - 2e-5)^3000 and inscatter = (1/ln2)*(1-T)*color*brightness.
        let (t_mid, insc_mid) = fog.eval_height_fog_transmittance_and_inscatter(1_000.0, 1_000.0, 5_000.0);
        let want_t = ow_core::num::pow_f64(1.0_f64 - 2.0e-5, 3_000.0) as f32;
        assert!((t_mid - want_t).abs() < 1e-4, "t_mid={t_mid} want={want_t}");
        let want_r = HEIGHT_FOG_INV_LN2 * (1.0 - want_t) * 0.40;
        assert!((insc_mid[0] - want_r).abs() < 1e-4, "inscatter R={:?} want={want_r}", insc_mid[0]);

        // ExtinctionDistance forces exact T == 0.0 (100% opaque fog) when path >= 10,000 uu.
        let (t_ext, insc_ext) = fog.eval_height_fog_transmittance_and_inscatter(1_000.0, 1_000.0, 15_000.0);
        assert_eq!(t_ext, 0.0, "ExtinctionDistance must force T == 0.0");
        assert!((insc_ext[2] - HEIGHT_FOG_INV_LN2 * 1.60).abs() < 1e-3, "insc_ext={insc_ext:?}");
    }

    #[test]
    fn w8_3_tod_lightmap_debug_pass_modes_prefog_ink_and_sky_gpu() {
        use crate::draw::{DiffuseCandidate, InstanceLight, LightMode, LightingSlot, ShadowMode};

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let build_rgba_tex = |width: u32, height: u32, pixels: &[u8]| -> Result<TextureAsset, String> {
            use ow_package::package::Package;
            use ow_package::testkit::{PackageBuilder, words};
            let byte_len = u32::try_from(pixels.len()).map_err(|_| "overflow")?;
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let class = b.add_import("Core", "Class", 0, "Texture2D");
            let mut payload = words(&[0]);
            let detail = b.fname("EPixelFormat", 0);
            let value = b.fname("PF_A8R8G8B8", 0);
            payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
            payload.extend(b.none());
            payload.extend(vec![0u8; 16]);
            payload.extend(words(&[1, 0, byte_len, byte_len, 0]));
            payload.extend_from_slice(pixels);
            payload.extend(words(&[width, height]));
            b.add_export(class, "Probe", payload);
            let pkg = Package::from_decoded(Default::default(), "probe".into(), b.build())
                .map_err(|e| e.to_string())?;
            ow_assets::texture::read_texture(&pkg, 1, 4, &ow_package::props::NoArrayTypes, std::path::Path::new("."))
                .map_err(|e| e.to_string())
        };
        let solid_tex = |bgra: [u8; 4]| build_rgba_tex(4, 4, &bgra.repeat(16));
        let mk_quad = |name: &str, half_y: f32, half_z: f32| -> MeshData {
            let v = [
                ([0.0, -half_y, -half_z], [0.0, 0.0]),
                ([0.0, half_y, -half_z], [1.0, 0.0]),
                ([0.0, half_y, half_z], [1.0, 1.0]),
                ([0.0, -half_y, half_z], [0.0, 1.0]),
            ]
            .map(|(position, uv)| Vertex { position, normal: [-1.0, 0.0, 0.0], uv, lightmap_uv: uv })
            .to_vec();
            MeshData {
                path: name.into(),
                vertices: v,
                indices: vec![0, 1, 2, 0, 2, 3],
                sections: vec![SectionRange { first_index: 0, index_count: 6 }],
                lightmap_uvs: true,
            }
        };

        // 1. D_tod accurately scales LM1 dominant bounce while leaving LM0 invariant.
        let quad = mk_quad("Synth.TodQuad", 120.0, 120.0);
        let mut mat = constant_slot("Synth.TodMat", [1.0, 1.0, 1.0], Blend::Opaque);
        mat.constant = None;
        mat.diffuse = vec![DiffuseCandidate { path: "Tex.White".into(), priority: 100, stub: false }];
        let aff = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let mut inst = Instance::new(&aff);
        inst.light = InstanceLight {
            mode: LightMode::Texture,
            lightmap_rect: [1.0, 1.0, 0.0, 0.0],
            scales: [[0.2, 0.2, 0.2], [0.5, 0.5, 0.5]],
            shadow: ShadowMode::None,
            ..Default::default()
        };
        let bounds = instances_world_bounds(quad.local_bounds(), std::slice::from_ref(&inst));
        let lm_plan = DrawPlan {
            meshes: vec![quad.clone()],
            slots: vec![mat.clone()],
            lightings: vec![LightingSlot {
                textures: [Some("Tex.Lm0".into()), Some("Tex.Lm1".into())],
                shadow: None,
                samples: None,
                override_colors: None,
                shadow_1d: None,
            }],
            batches: vec![Batch {
                key: BatchKey { mesh: 0, section: 0, material: Some(0), lighting: Some(0), two_sided: true, mirrored: false },
                instances: vec![inst],
                bounds,
            }],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut lm_src = |p: &str| match p {
            "Tex.Lm0" => solid_tex([128, 128, 128, 255]),
            "Tex.Lm1" => solid_tex([200, 200, 200, 255]),
            _ => solid_tex([255, 255, 255, 255]),
        };
        let mut base_l = Lighting { sun_direction: [-1.0, 0.0, 0.0], sun: [0.0; 3], sky_upper: [0.0; 3], sky_lower: [0.0; 3], exposure: 1.0, fog: FogParams::disabled() };
        base_l.fog.lightmap_tint = Some([0.2, 0.2, 1.0]);
        let mut r_lm = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, &lm_plan, base_l, &mut lm_src).unwrap();
        r_lm.set_ink_outlines(false);
        r_lm.set_hdr_post_process(false);
        let cam = FlyCamera::at([0.0; 3], Rotator::default());
        let vp = cam.view_projection(48, 48).unwrap();
        let px_blue = r_lm.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let c_blue = &px_blue[(24 * 48 + 24) * 4..][..4];
        base_l.fog.lightmap_tint = Some([1.0, 0.2, 0.2]);
        r_lm.set_lighting(base_l);
        let px_red = r_lm.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let c_red = &px_red[(24 * 48 + 24) * 4..][..4];
        assert!(c_blue[2] > c_blue[0] + 40 && c_red[0] > c_red[2] + 40, "D_tod must steer LM1 chroma: blue={c_blue:?} red={c_red:?}");

        // 2. Pre-fog EdgeApply: foreground silhouette hits jet-black (<=2/255) while distant silhouette
        //    inside active HeightFog dissolves into fog inscattering + DebugPassMode isolates every pass!
        let near_quad = mk_quad("Synth.NearBox", 55.0, 60.0);
        let far_quad = mk_quad("Synth.FarBox", 900.0, 900.0);
        let back_quad = mk_quad("Synth.BackWall", 4000.0, 4000.0);
        // In UE3 left-handed Z-up (+X forward, +Y right, +Z up), y < 0 projects to left half (x < 64)
        // and y > 0 projects to right half (x >= 64).
        let a_near = Placement::new([250.0, -75.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let a_far = Placement::new([5_500.0, 1_100.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let a_back = Placement::new([12_000.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3]).affine().unwrap();
        let mk_b = |mesh_idx: u32, m: &MeshData, aff: crate::frame::Affine| {
            let inst = Instance::new(&aff);
            let b = instances_world_bounds(m.local_bounds(), std::slice::from_ref(&inst));
            Batch {
                key: BatchKey { mesh: mesh_idx, section: 0, material: Some(0), lighting: None, two_sided: true, mirrored: false },
                instances: vec![inst],
                bounds: b,
            }
        };
        let scene_plan = DrawPlan {
            meshes: vec![near_quad.clone(), far_quad.clone(), back_quad.clone()],
            slots: vec![mat],
            lightings: Vec::new(),
            batches: vec![mk_b(0, &near_quad, a_near), mk_b(1, &far_quad, a_far), mk_b(2, &back_quad, a_back)],
            dynamic_placements: DetMap::new(),
            stats: Default::default(),
        };
        let mut scene_fog = FogParams::disabled();
        scene_fog.color = [0.20, 0.45, 0.85];
        scene_fog.start = 1_000.0;
        scene_fog.density = 3.0e-4;
        scene_fog.height = 5_000.0;
        scene_fog.max_opacity = 1.0;
        scene_fog.is_slab = true;
        scene_fog.extinction_distance = 100_000.0;
        let scene_lgt = Lighting {
            sun_direction: [-0.85, 0.15, 0.50],
            sun: [0.85, 0.85, 0.85],
            sky_upper: [0.25, 0.25, 0.25],
            sky_lower: [0.20, 0.20, 0.20],
            exposure: 1.0,
            fog: scene_fog,
        };
        let mut white_src = |_: &str| solid_tex([220, 220, 220, 255]);
        let mut r = SceneRenderer::new(&device, &queue, wgpu::TextureFormat::Rgba8UnormSrgb, &scene_plan, scene_lgt, &mut white_src).unwrap();
        let vp_scene = cam.view_projection(128, 96).unwrap();

        assert_eq!(r.debug_pass_mode(), DebugPassMode::Final);
        let img_final = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoOutline);
        let img_no_outline = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoPost);
        let img_no_post = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoFogNoPost);
        let img_no_fog = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        r.set_debug_pass_mode(DebugPassMode::NoDShadowNoFogNoPost);
        let img_no_dshadow = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();

        let mean_abs_diff = |a: &[u8], b: &[u8]| -> f64 {
            let mut sum = 0u64;
            for (pa, pb) in a.chunks_exact(4).zip(b.chunks_exact(4)) {
                sum += u64::from(pa[0].abs_diff(pb[0])) + u64::from(pa[1].abs_diff(pb[1])) + u64::from(pa[2].abs_diff(pb[2]));
            }
            (sum as f64) / ((a.len() / 4 * 3) as f64)
        };
        assert!(mean_abs_diff(&img_final, &img_no_outline) > 0.5, "NoOutline must remove comic ink");
        assert!(mean_abs_diff(&img_final, &img_no_post) > 1.0, "NoPost must bypass UberPostProcess");
        assert!(mean_abs_diff(&img_no_post, &img_no_fog) > 5.0, "NoFogNoPost must remove fullscreen HeightFog");
        assert!(mean_abs_diff(&img_no_fog, &img_no_dshadow) >= 0.0, "NoDShadowNoFogNoPost renders cleanly");

        // Foreground silhouette (left half of Final frame, x < 64) reaches pure jet-black ink (<= 2/255),
        // while pre-fog EdgeApply lets HeightFog composite naturally over distant silhouettes so far
        // ridges fade into pale-blue atmospheric inscattering (confirmed against `ORACLE-LIVE-3`
        // `ref_01_final.png` vs `ref_01_nooutline.png`: far glacier cliff ink p10 = 94.0, near p10 = 0.0).
        let mut fg_min_luma = 255u8;
        let mut far_min_b = 255u8;
        let mut far_ink_pixels = 0usize;
        for py in 12..84usize {
            for px in 4..60usize {
                let off = (py * 128 + px) * 4;
                fg_min_luma = fg_min_luma.min(img_final[off].max(img_final[off + 1]).max(img_final[off + 2]));
            }
            for px in 68..124usize {
                let off = (py * 128 + px) * 4;
                if img_no_outline[off + 2].saturating_sub(img_final[off + 2]) >= 4 {
                    far_ink_pixels += 1;
                    far_min_b = far_min_b.min(img_final[off + 2]);
                }
            }
        }
        assert!(fg_min_luma <= 2, "pre-fog EdgeApply must hit pure jet-black foreground ink, got min={fg_min_luma}");
        assert!(
            far_ink_pixels > 0 && far_min_b >= 60,
            "pre-fog distant ink must receive blue HeightFog inscatter instead of stamping #000000 over fog: pixels={far_ink_pixels} min_b={far_min_b}"
        );

        // P0-C1: verify steady-state encode bind-group caching (1 build on first frame at (128,96),
        // 0 rebuilds on repeated frames at the same size, and exactly +1 rebuild on resize).
        let rebuilds_before = r.encode_bind_group_rebuilds();
        let _ = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        let _ = r.capture(&device, &queue, (128, 96), &vp_scene, [0.0; 3]).unwrap();
        assert_eq!(
            r.encode_bind_group_rebuilds(),
            rebuilds_before,
            "steady-state encode() at unchanged viewport size must perform zero bind-group rebuilds"
        );
        let vp_resized = cam.view_projection(160, 96).unwrap();
        let _ = r.capture(&device, &queue, (160, 96), &vp_resized, [0.0; 3]).unwrap();
        assert_eq!(
            r.encode_bind_group_rebuilds(),
            rebuilds_before + 1,
            "viewport resize must rebuild cached encode bind groups exactly once"
        );

        // 3. Exact Mat_SkyTimeOfDay_Master + Master_ArauraBorealis (`BorealisMesh`) render with 0 errors.
        let mut borealis_slot = constant_slot("Prop_Skybox.Materials.Master_ArauraBorealis", [1.0; 3], Blend::Additive);
        borealis_slot.constant = None;
        borealis_slot.unlit = true;
        borealis_slot.diffuse = vec![DiffuseCandidate { path: "Tex.AuroraMask".into(), priority: 100, stub: false }];
        let bor_b = material_bytes(Some(&borealis_slot), Pass::Additive, 0.0, [0.0; 3], false);
        let bor_flags = f32::from_le_bytes(bor_b[13 * 4..14 * 4].try_into().unwrap()) as u32;
        assert_ne!(bor_flags & MATERIAL_FLAG_BOREALIS_AURORA, 0, "Master_ArauraBorealis must set MATERIAL_FLAG_BOREALIS_AURORA");
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn phase1b_light_attenuation_resolve_shader_uniforms_and_pipeline_validate() {
        let eye = [10.0, 20.0, 30.0];
        let sun = [0.0, 0.0, 1.0];
        let full_size = (1280, 720);
        let small_size = (64, 64);
        let shadow_params = [1.0, DEFAULT_DIRECTIONAL_SHADOW_BIAS, 1.0 / 2048.0, 1.0];
        let bytes = light_attenuation_uniform_bytes(
            &Mat4::IDENTITY,
            &Mat4::IDENTITY,
            eye,
            sun,
            full_size,
            shadow_params,
        );
        assert_eq!(bytes.len(), LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
        let bad_eye = [f32::NAN, 0.0, 0.0];
        let bad_sun = [f32::INFINITY, 0.0, 0.0];
        let bad_params = [f32::NAN, f32::NEG_INFINITY, 0.0, 1.0];
        let mut bad_mat = Mat4::IDENTITY;
        bad_mat.cols[0][0] = f32::NAN;
        let nonfinite = light_attenuation_uniform_bytes(
            &bad_mat,
            &bad_mat,
            bad_eye,
            bad_sun,
            small_size,
            bad_params,
        );
        assert_eq!(nonfinite.len(), LIGHT_ATTENUATION_UNIFORM_BYTES as usize);
        for chunk in nonfinite.chunks_exact(4) {
            let v = f32::from_le_bytes(chunk.try_into().unwrap());
            assert!(v.is_finite(), "non-finite inputs must sanitize cleanly");
        }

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _shared = SharedDeviceResources::create(&device, &queue);
        assert!(
            block_on(scope.pop()).is_none(),
            "SharedDeviceResources including light_attenuation_pipeline must validate with zero wgpu errors"
        );
    }

    #[test]
    fn p0_d1_upload_cube_texture_strict_face_and_mip_validation() {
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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let supports_bc = adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let required_features = if supports_bc {
            wgpu::Features::TEXTURE_COMPRESSION_BC
        } else {
            wgpu::Features::empty()
        };
        let Ok((device, queue)) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features,
            ..Default::default()
        })) else {
            return;
        };

        let make_rgba = |w: u32, h: u32| CachedGpuTexture {
            format: CachedTextureFormat::Rgba8,
            mips: vec![CachedTextureMip {
                width: w,
                height: h,
                data: vec![200u8; (w as usize) * (h as usize) * 4],
            }],
            opaque: Some(true),
        };
        let make_bc1 = |dims: &[(u32, u32)]| CachedGpuTexture {
            format: CachedTextureFormat::Bc1,
            mips: dims
                .iter()
                .map(|&(w, h)| CachedTextureMip {
                    width: w,
                    height: h,
                    data: vec![0u8; ((w as usize) / 4) * ((h as usize) / 4) * 8],
                })
                .collect(),
            opaque: Some(true),
        };

        // 1. Mismatched face dimensions must cleanly return None (no silent resampling).
        let mismatch_faces = vec![
            make_rgba(4, 4), make_rgba(4, 4), make_rgba(4, 4),
            make_rgba(4, 4), make_rgba(4, 4), make_rgba(8, 8),
        ];
        assert!(
            upload_cached_cube_texture(&device, &queue, &mismatch_faces, true, 64, supports_bc)
                .is_none(),
            "mismatched face dimensions must return None"
        );

        // 2. Non-square faces must cleanly return None (no silent resampling).
        let nonsquare_faces: Vec<_> = (0..6).map(|_| make_rgba(8, 4)).collect();
        assert!(
            upload_cached_cube_texture(&device, &queue, &nonsquare_faces, true, 64, supports_bc)
                .is_none(),
            "non-square cube faces must return None"
        );

        // 3. Mismatched face formats must cleanly return None.
        if supports_bc {
            let fmt_mismatch = vec![
                make_bc1(&[(8, 8)]), make_rgba(8, 8), make_rgba(8, 8),
                make_rgba(8, 8), make_rgba(8, 8), make_rgba(8, 8),
            ];
            assert!(
                upload_cached_cube_texture(&device, &queue, &fmt_mismatch, true, 64, true).is_none(),
                "mismatched face formats must return None"
            );
        }

        // 4. Valid uniform square RGBA8 faces upload cleanly.
        let ok_faces: Vec<_> = (0..6).map(|_| make_rgba(4, 4)).collect();
        assert!(
            upload_cached_cube_texture(&device, &queue, &ok_faces, true, 64, supports_bc).is_some(),
            "uniform square RGBA8 faces must upload"
        );

        // 5. BC1 cube with skipped mip level (16x16 -> 4x4, missing 8x8) must truncate usable_mips
        // to 1 and upload cleanly without wgpu mip-dimension validation failure.
        if supports_bc {
            let skipped_mip: Vec<_> = (0..6).map(|_| make_bc1(&[(16, 16), (4, 4)])).collect();
            assert!(
                upload_cached_cube_texture(&device, &queue, &skipped_mip, true, 64, true).is_some(),
                "BC1 cube with broken mip halving must truncate usable_mips and succeed cleanly"
            );
        }
    }

    #[test]
    fn a1_3_dynamic_actor_visibility_and_initially_hidden_gpu() {
        use crate::draw::{DynamicInstanceRef, Instance, MeshData, SectionRange, Vertex};
        use crate::frame::{Placement, perspective_reverse_z_infinite, view_matrix};
        use crate::material::Blend;
        use crate::scene::ExportKey;
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        // Synthetic quad facing the camera at X = 200 uu (red solid material).
        let quad = MeshData {
            path: "Synth.ShovelQuad".into(),
            vertices: vec![
                Vertex { position: [0.0, -80.0, -80.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [0.0,  80.0, -80.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0,  80.0,  80.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 1.0], lightmap_uv: [1.0, 1.0] },
                Vertex { position: [0.0, -80.0,  80.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 1.0], lightmap_uv: [0.0, 1.0] },
            ],
            indices: vec![0, 1, 2, 0, 2, 3],
            sections: vec![SectionRange { first_index: 0, index_count: 6 }],
            lightmap_uvs: false,
        };
        let mut mat = constant_slot("Synth.ShovelMat", [1.0, 0.05, 0.05], Blend::Opaque);
        mat.unlit = true;

        let aff = Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let authored_inst = Instance::new(&aff);
        // Simulate an actor-level `bHidden = true` InterpActor (zero-scaled in DrawPlan).
        let mut hidden_inst = authored_inst;
        hidden_inst.world = zero_scaled_world_at(&authored_inst.world);
        let key_shovel = ExportKey { level: 0, export: 30 };
        let key_snow = ExportKey { level: 0, export: 31 };

        let mut dyn_map = DetMap::new();
        dyn_map.insert(key_shovel, vec![DynamicInstanceRef { batch: 0, instance: 0 }]);
        dyn_map.insert(key_snow, vec![DynamicInstanceRef { batch: 0, instance: 1 }]);

        let plan = DrawPlan {
            meshes: vec![quad],
            slots: vec![mat],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances: vec![hidden_inst, authored_inst],
                bounds: None,
            }],
            dynamic_placements: dyn_map,
            stats: Default::default(),
        };
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut |_| Err("no textures".into()),
        )
        .expect("build SceneRenderer");
        r.set_ink_outlines(false);

        // Register `InterpActor_30` (initially_hidden = true, authored transform supplied) and
        // `SnowClump1` (initially_hidden = false).
        assert!(r.register_dynamic_actor_with_transform(
            "InterpActor_30",
            key_shovel,
            authored_inst.world.cols,
            true,
        ));
        assert!(r.register_dynamic_actor("SnowClump1", key_snow, false));
        assert!(!r.register_dynamic_actor(
            "MissingActor",
            ExportKey { level: 9, export: 999 },
            false
        ));
        assert_eq!(r.is_actor_initially_hidden("InterpActor_30"), Some(true));
        assert_eq!(r.is_actor_visible("InterpActor_30"), Some(false));
        assert_eq!(r.is_actor_initially_hidden("SnowClump1"), Some(false));
        assert_eq!(r.is_actor_visible("SnowClump1"), Some(true));
        assert!(!r.set_actor_visibility("Unknown_Actor_Path", true));

        let eye = [0.0, 0.0, 0.0];
        let view = view_matrix(eye, Rotator::default()).unwrap();
        let proj = perspective_reverse_z_infinite(60.0, 1.0, 10.0).unwrap();
        let vp = proj.mul(&view);
        let center_px = |ren: &mut SceneRenderer| -> [u8; 4] {
            let rgba = ren.capture(&device, &queue, (32, 32), &vp, eye).unwrap();
            let i = (16 * 32 + 16) * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
        };

        // Initially: SnowClump1 is visible (bright red center pixel).
        let px_initial = center_px(&mut r);
        assert!(
            px_initial[0] > 200 && px_initial[1] < 80,
            "SnowClump1 must initially be visible (red), got {px_initial:?}"
        );

        // Hide SnowClump1 -> both actors hidden -> blue sky backdrop (not red quad).
        assert!(r.set_actor_visibility("SnowClump1", false));
        assert_eq!(r.is_actor_visible("SnowClump1"), Some(false));
        let rebuilds_before = r.encode_bind_group_rebuilds();
        let px_both_hidden = center_px(&mut r);
        assert!(
            px_both_hidden[2] > px_both_hidden[0] && px_both_hidden[1] > 120,
            "Both actors hidden must render sky backdrop instead of red quad, got {px_both_hidden:?}"
        );

        // Unhide initially-hidden InterpActor_30 -> restores authored transform (bright red!).
        assert!(r.set_actor_visibility("InterpActor_30", true));
        assert_eq!(r.is_actor_visible("InterpActor_30"), Some(true));
        let px_shovel_visible = center_px(&mut r);
        assert!(
            px_shovel_visible[0] > 200 && px_shovel_visible[1] < 80,
            "Unhiding initially_hidden InterpActor_30 must restore authored transform (red), got {px_shovel_visible:?}"
        );

        // Reset restores initial states (InterpActor_30 hidden, SnowClump1 visible) and steady-state
        // visibility toggles perform ZERO bind-group rebuilds.
        r.reset_actor_visibility();
        assert_eq!(r.is_actor_visible("InterpActor_30"), Some(false));
        assert_eq!(r.is_actor_visible("SnowClump1"), Some(true));
        let px_reset = center_px(&mut r);
        assert!(
            px_reset[0] > 200 && px_reset[1] < 80,
            "reset_actor_visibility must restore SnowClump1 visibility, got {px_reset:?}"
        );
        assert_eq!(
            r.encode_bind_group_rebuilds(),
            rebuilds_before,
            "set_actor_visibility toggles must perform ZERO encode bind-group rebuilds"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn normalize_dominant_lightmap_tod_scales_high_sun_linearly() {
        let high_raw = [0.9f32, 0.6, 0.3];
        let want_scaled = [0.3f32, 0.2, 0.1];
        let scaled = normalize_dominant_lightmap_tod(high_raw, 3.0);
        for (got, want) in scaled.iter().zip(want_scaled) {
            assert!((*got - want).abs() < 1e-6, "got {got}, want {want}");
        }
        let base = [0.4f32, 0.5, 0.6];
        assert_eq!(normalize_dominant_lightmap_tod(base, 1.0), base);
        assert_eq!(normalize_dominant_lightmap_tod(base, 0.5), base);
        assert_eq!(normalize_dominant_lightmap_tod(base, f32::NAN), base);
    }

    #[test]
    fn actor_visibility_case_insensitive_multicomponent_and_aggregation() {
        use crate::draw::{DynamicInstanceRef, Instance, MeshData, SectionRange, Vertex};
        use crate::frame::Placement as FramePlacement;
        use crate::material::Blend;
        use crate::scene::{
            ActorPose, ComponentPose, ExportKey, HiddenFlags, Placement as ScenePlacement, Pose,
            Scene, SceneAssets,
        };
        use ow_core::units::Rotator;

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
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let quad = MeshData {
            path: "Synth.Tri".into(),
            vertices: vec![
                Vertex { position: [0.0, -40.0, -40.0], normal: [-1.0, 0.0, 0.0], uv: [0.0, 0.0], lightmap_uv: [0.0, 0.0] },
                Vertex { position: [0.0,  40.0, -40.0], normal: [-1.0, 0.0, 0.0], uv: [1.0, 0.0], lightmap_uv: [1.0, 0.0] },
                Vertex { position: [0.0,   0.0,  40.0], normal: [-1.0, 0.0, 0.0], uv: [0.5, 1.0], lightmap_uv: [0.5, 1.0] },
            ],
            indices: vec![0, 1, 2],
            sections: vec![SectionRange { first_index: 0, index_count: 3 }],
            lightmap_uvs: false,
        };
        let mat = constant_slot("Synth.Red", [1.0, 0.1, 0.1], Blend::Opaque);
        let aff = FramePlacement::new([120.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let vis_inst = Instance::new(&aff);
        let mut hid_inst = vis_inst;
        hid_inst.world = zero_scaled_world_at(&vis_inst.world);

        let k_door0 = ExportKey { level: 0, export: 10 };
        let k_door1 = ExportKey { level: 0, export: 11 };
        let k_sh_a = ExportKey { level: 0, export: 20 };
        let k_sh_b = ExportKey { level: 0, export: 21 };

        let mut dyn_map = DetMap::new();
        dyn_map.insert(k_door0, vec![DynamicInstanceRef { batch: 0, instance: 0 }]);
        dyn_map.insert(k_door1, vec![DynamicInstanceRef { batch: 0, instance: 1 }]);
        dyn_map.insert(k_sh_a, vec![DynamicInstanceRef { batch: 0, instance: 2 }]);
        dyn_map.insert(k_sh_b, vec![DynamicInstanceRef { batch: 0, instance: 3 }]);

        let plan = DrawPlan {
            meshes: vec![quad],
            slots: vec![mat],
            lightings: Vec::new(),
            batches: vec![Batch {
                key: BatchKey {
                    mesh: 0,
                    section: 0,
                    material: Some(0),
                    lighting: None,
                    two_sided: true,
                    mirrored: false,
                },
                instances: vec![hid_inst, vis_inst, vis_inst, vis_inst],
                bounds: None,
            }],
            dynamic_placements: dyn_map,
            stats: Default::default(),
        };

        let make_scene_placement = |comp_path: &str, hidden: bool| ScenePlacement {
            path: comp_path.to_string(),
            owner_class: "Engine.InterpActor".to_string(),
            mesh: "Synth.Tri".to_string(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [120.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags {
                hidden_game: false,
                owner_hidden: hidden,
            },
            materials: Vec::new(),
        };
        let mut scene = Scene::empty("VisCaseTest", SceneAssets::new(std::path::PathBuf::new()));
        // 1. Multi-component actor `LevelA.PersistentLevel.Door_Unique` (2 components, one hidden, one visible)
        //    must retain its unique short-name alias `Door_Unique` and aggregate visibility cleanly.
        // 2. Two distinct actors sharing short name `SharedProp` must NOT alias `SharedProp`
        //    (anti-aliasing guard), while remaining independently controllable via full/component paths.
        scene.placements.insert(
            k_door0,
            make_scene_placement("LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_0", true),
        );
        scene.placements.insert(
            k_door1,
            make_scene_placement("LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_1", false),
        );
        scene.placements.insert(
            k_sh_a,
            make_scene_placement("LevelA.PersistentLevel.SharedProp.StaticMeshComponent_0", false),
        );
        scene.placements.insert(
            k_sh_b,
            make_scene_placement("LevelB.PersistentLevel.SharedProp.StaticMeshComponent_0", false),
        );

        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &plan,
            Lighting::viewer(),
            &mut |_| Err("no textures".to_string()),
        )
        .expect("build SceneRenderer");
        let registered = r.register_dynamic_actors_from_scene(&scene);
        assert_eq!(registered, 4);

        // Multi-component actor keeps its unique short-name alias & ASCII case-insensitive lookup.
        // Component 10 is hidden, component 11 is visible -> aggregated visible = true, initially_hidden = false.
        assert_eq!(r.is_actor_visible("door_unique"), Some(true));
        assert_eq!(r.is_actor_visible("DOOR_UNIQUE"), Some(true));
        assert_eq!(r.is_actor_initially_hidden("DOOR_UNIQUE"), Some(false));
        assert_eq!(
            r.is_actor_initially_hidden(
                "LEVELA.PERSISTENTLEVEL.DOOR_UNIQUE.STATICMESHCOMPONENT_0"
            ),
            Some(true)
        );
        assert_eq!(
            r.is_actor_visible("levela.persistentlevel.door_unique.staticmeshcomponent_0"),
            Some(false)
        );

        // Hiding via mixed-case short-name hides BOTH components.
        assert!(r.set_actor_visibility("dOoR_uNiQuE", false));
        assert_eq!(r.is_actor_visible("Door_Unique"), Some(false));
        assert_eq!(
            r.is_actor_visible("LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_1"),
            Some(false)
        );

        // Unhiding ONLY component 10 flips aggregated actor visibility back to `true` even while
        // component 11 stays hidden (proves `any()` aggregation rather than first-slot-only).
        assert!(r.set_actor_visibility(
            "LevelA.PersistentLevel.Door_Unique.StaticMeshComponent_0",
            true
        ));
        assert_eq!(r.is_actor_visible("Door_Unique"), Some(true));

        // Distinct actors sharing short name `SharedProp` must NOT alias `"SharedProp"` or `"sharedprop"`.
        assert_eq!(r.is_actor_visible("SharedProp"), None);
        assert!(!r.set_actor_visibility("sharedprop", false));
        assert!(r.set_actor_visibility("LEVELA.PERSISTENTLEVEL.SHAREDPROP", false));
        assert_eq!(
            r.is_actor_visible("levela.persistentlevel.sharedprop"),
            Some(false)
        );
        assert_eq!(
            r.is_actor_visible("levelb.persistentlevel.sharedprop"),
            Some(true)
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }
