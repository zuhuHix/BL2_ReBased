//! Submodule of play::drawer. Split mechanically without logic changes
//! (AI-assisted (Antigravity / Gemini Helium Low)).

use super::*;


    #[test]
    fn dynamic_light_upload_predicate_skips_when_empty_and_stationary_and_uploads_on_move_or_transient() {
        let origin = [100.0, 200.0, 50.0];

        // 0 static lights + 0 transient lights + no prior transient -> skip completely (even on first frame).
        assert!(!should_reupload_dynamic_lights(false, false, None, false, origin));

        // First frame with static lights -> upload immediately.
        assert!(should_reupload_dynamic_lights(true, false, None, false, origin));

        // Stationary or small movement (<= 24.0 uu) with no transient lights -> skip.
        assert!(!should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            origin
        ));
        assert!(!should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 24.0, origin[1], origin[2]]
        ));
        assert!(!should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 12.0, origin[1] + 12.0, origin[2] + 12.0] // sqrt(432) ~ 20.78 <= 24.0
        ));

        // Movement > 24.0 uu -> upload immediately.
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 24.1, origin[1], origin[2]]
        ));
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [origin[0] + 15.0, origin[1] + 15.0, origin[2] + 15.0] // sqrt(675) ~ 25.98 > 24.0
        ));

        // Transient light appearing (muzzle flash / Phaselock orb) -> upload immediately even when stationary
        // and even when there are no static lights.
        assert!(should_reupload_dynamic_lights(
            true,
            true,
            Some(origin),
            false,
            origin
        ));
        assert!(should_reupload_dynamic_lights(
            false,
            true,
            Some(origin),
            false,
            origin
        ));

        // Transient light just expired (`last_had_transient == true`) -> upload immediately to clear GPU state.
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            true,
            origin
        ));
        assert!(should_reupload_dynamic_lights(
            false,
            false,
            Some(origin),
            true,
            origin
        ));

        // Non-finite camera coordinates fail safe to uploading.
        assert!(should_reupload_dynamic_lights(
            true,
            false,
            Some(origin),
            false,
            [f32::NAN, 0.0, 0.0]
        ));
    }

    #[test]
    fn resolve_effective_device_type_honors_env_overrides_and_falls_back_to_detected() {
        // Integrated overrides win over DiscreteGpu detection (case- and whitespace-insensitive).
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::DiscreteGpu, Some("integrated")),
            wgpu::DeviceType::IntegratedGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::DiscreteGpu, Some(" IGPU ")),
            wgpu::DeviceType::IntegratedGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::Other, Some("LOW")),
            wgpu::DeviceType::IntegratedGpu
        );

        // Discrete overrides win over IntegratedGpu / VirtualGpu / Cpu detection.
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::IntegratedGpu, Some("discrete")),
            wgpu::DeviceType::DiscreteGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::VirtualGpu, Some("DGPU")),
            wgpu::DeviceType::DiscreteGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::Cpu, Some(" high ")),
            wgpu::DeviceType::DiscreteGpu
        );

        // Unset, empty, or unknown overrides fall back cleanly to the detected wgpu::DeviceType.
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::IntegratedGpu, None),
            wgpu::DeviceType::IntegratedGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::DiscreteGpu, Some("")),
            wgpu::DeviceType::DiscreteGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::VirtualGpu, Some("auto")),
            wgpu::DeviceType::VirtualGpu
        );
        assert_eq!(
            resolve_effective_device_type(wgpu::DeviceType::Other, Some("unknown")),
            wgpu::DeviceType::Other
        );

        // Startup notices stay concise and clear.
        assert!(gpu_profile_startup_notice(wgpu::DeviceType::IntegratedGpu).contains("IntegratedGpu fast mode active"));
        assert!(gpu_profile_startup_notice(wgpu::DeviceType::DiscreteGpu).contains("DiscreteGpu"));
    }

    #[test]
    fn perf_log_state_emits_n6_summary_every_60_frames_with_hud_hit_rate() {
        let mut state = PlayPerfLogState::default();
        let mut hits = 0u64;
        let mut misses = 0u64;

        // First 59 frames accumulate silently without emitting a summary line (15 misses + 45 hits = 75.0%).
        for i in 0..59 {
            if i % 4 == 0 {
                misses += 1;
            } else {
                hits += 1;
            }
            let uploaded = i == 0;
            let emitted = state.record_frame(400, 600, 1.5, 0.5, 0.2, 2.25, uploaded, 128, hits, misses);
            assert!(emitted.is_none(), "frame {} should not emit early", i + 1);
        }

        // Frame 60 emits the concise N6-compliant summary line and resets the window.
        hits += 1;
        let line = state
            .record_frame(400, 600, 1.5, 0.5, 0.2, 2.25, true, 128, hits, misses)
            .expect("60th frame must emit summary");
        assert!(line.contains("[OW_PERF] 60f:"), "line={line}");
        assert!(line.contains("draws=400/1000(culled=600)"), "line={line}");
        assert!(line.contains("scene=1.50ms"), "line={line}");
        assert!(line.contains("ui=0.50ms(hud_hit=75.0%)"), "line={line}");
        assert!(line.contains("prewarm=0.20ms"), "line={line}");
        assert!(line.contains("other=0.05ms"), "line={line}");
        assert!(line.contains("lights_up=2/60(n=128)"), "line={line}");
        assert!(line.contains("total=2.25ms"), "line={line}");

        // Next frame starts a fresh 60-frame window cleanly.
        assert!(
            state
                .record_frame(400, 600, 1.0, 0.25, 0.1, 1.5, false, 128, hits, misses)
                .is_none()
        );

        // `other` clamps cleanly to 0.00ms if sub-timers slightly exceed total due to clock jitter.
        let clamped = format_perf_log_line(60, 100, 50, 2.0, 1.0, 0.5, 50.0, 1, 16, 3.0);
        assert!(clamped.contains("prewarm=0.50ms other=0.00ms"), "clamped={clamped}");
    }

    #[test]
    fn integrated_or_cpu_device_classification_and_ui_propagation_contract() {
        assert!(is_integrated_or_cpu_device(wgpu::DeviceType::IntegratedGpu));
        assert!(is_integrated_or_cpu_device(wgpu::DeviceType::Cpu));
        assert!(!is_integrated_or_cpu_device(wgpu::DeviceType::DiscreteGpu));
        assert!(!is_integrated_or_cpu_device(wgpu::DeviceType::VirtualGpu));
        assert!(!is_integrated_or_cpu_device(wgpu::DeviceType::Other));

        let mut layer = WindowedUiLayer::new();
        assert!(!layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (2560, 1440));
        layer.set_integrated_gpu(is_integrated_or_cpu_device(wgpu::DeviceType::IntegratedGpu));
        assert!(layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (1280, 720));
        layer.set_integrated_gpu(is_integrated_or_cpu_device(wgpu::DeviceType::DiscreteGpu));
        assert!(!layer.is_integrated_gpu());
        assert_eq!(layer.ui_render_size((1280, 720)), (2560, 1440));
    }

    #[test]
    fn day_night_runtime_advances_lighting_smoothly_without_panicking_on_bad_dt() {
        use crate::daynight::{ColorCurve, ColorKeyframe, DayNightCycle, FloatCurve, FloatKeyframe};
        use crate::lighting::{SceneLights, Sun};
        use ow_core::units::Rotator;

        let base_lights = SceneLights {
            sun: Some(Sun {
                path: "TheWorld.PersistentLevel.DominantDirectionalLight_0".to_string(),
                level: "Synthetic_Light".to_string(),
                rotation: Rotator { pitch: -8000, yaw: 0, roll: 0 },
                color: [1.0, 1.0, 1.0],
                brightness: 1.0,
                tags_at: 0,
                light_guid: None,
            }),
            ..SceneLights::default()
        };
        let cycle = DayNightCycle {
            duration: 60.0,
            sun_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe { time: 0.0, rgb: [0.2, 0.4, 0.8] },
                    ColorKeyframe { time: 30.0, rgb: [1.0, 0.9, 0.7] },
                    ColorKeyframe { time: 60.0, rgb: [0.2, 0.4, 0.8] },
                ],
            }),
            sun_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 0.5 },
                    FloatKeyframe { time: 30.0, value: 2.0 },
                    FloatKeyframe { time: 60.0, value: 0.5 },
                ],
            }),
            sky_upper_color: None,
            sky_upper_brightness: None,
            sky_lower_color: None,
            sky_lower_brightness: None,
            fog_color: None,
            fog_density: None,
            fog_brightness: None,
            fog_start: None,
            fog_height: None,
            sky_time_of_day: None,
        };
        let initial_lighting = Lighting::from_scene(&base_lights);
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            initial_lighting,
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_day_night(base_lights, cycle, 0.0);

        // Non-finite, zero, and negative dt must be ignored safely.
        assert!(!drawer.advance_day_night(f32::NAN));
        assert!(!drawer.advance_day_night(f32::INFINITY));
        assert!(!drawer.advance_day_night(0.0));
        assert!(!drawer.advance_day_night(-1.0));

        // Positive dt advances the cycle smoothly from cool blue toward warm sunlight.
        assert!(drawer.advance_day_night(0.25));
        let after_step1 = drawer.lighting.sun;
        for _ in 0..240 {
            assert!(drawer.advance_day_night(0.25));
        }
        let after_many = drawer.lighting.sun;
        assert!(
            after_many[0] > after_step1[0] && after_many.iter().all(|c| c.is_finite()),
            "expected sun red channel to warm across synthetic Day/Night advance: {after_step1:?} -> {after_many:?}"
        );
    }

    #[test]
    fn xp_banner_clearance_lifts_above_active_bootup_banner_and_wide_subtitles() {
        // Inactive bootup forwards subtitle clearance unchanged.
        assert_eq!(xp_banner_clearance_top_y(720, None, false), None);
        assert_eq!(xp_banner_clearance_top_y(720, Some(466.0), false), Some(466.0));

        // Active bootup (`BOOT SEQUENCE INITIATED` / `WEAPON DISPLAY MODULE`, `y ~= 445..545`)
        // always lifts `+XP` popups above `432 / 720` even when subtitles are absent or lower.
        let y_no_sub = xp_banner_clearance_top_y(720, None, true).expect("bootup clearance");
        assert!((y_no_sub - 432.0).abs() < 1e-3, "got {y_no_sub}");
        let y_with_sub = xp_banner_clearance_top_y(720, Some(466.0), true).expect("bootup clearance");
        assert!((y_with_sub - 432.0).abs() < 1e-3, "got {y_with_sub}");
        // If a subtitle sits even higher than `432 / 720`, keep the higher (smaller Y) bound.
        assert_eq!(xp_banner_clearance_top_y(720, Some(400.0), true), Some(400.0));
        // Scales proportionally at 1080p.
        let y_1080 = xp_banner_clearance_top_y(1080, Some(699.0), true).expect("1080p clearance");
        assert!((y_1080 - 648.0).abs() < 1e-3, "got {y_1080}");
    }

    #[test]
    fn title_view_frames_boss_inside_letterbox_clearance_and_guards_bad_inputs() {
        let boss = StoryActorDrawInstance {
            id: "knuckle_dragger".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger,
            feet_pos_uu: [500.0, 0.0, 100.0],
            yaw_rad: std::f32::consts::PI,
            anim_role: StoryAnimRole::TitleCard,
            anim_time_sec: crate::overlay::boss_title_pose_time(0.5),
            visible: true,
            scale_mul: 1.0,
            emissive_tint: [0.0; 3],
            matinee_driven: false,
        };
        let close_view = ViewPose {
            eye: [340.0, 0.0, 170.0],
            rotation: ow_core::units::Rotator { pitch: -4000, yaw: 0, roll: 0 },
            fly: false,
        };
        // Smooth InterpData_1 Camera2 50 -> 45 deg vertical FOV lead-in curve (~79.3 -> ~72.7 deg
        // horizontal FOV at 16:9), keeping fitted camera distance compact (~852-960 uu, strictly
        // < 1,000 uu instead of the old 1,313 uu telephoto pullback) while guaranteeing >= 30 px
        // top letterbox clearance below y = 84 (bar y = 82.8 + border) even for outstretched
        // reared claws at z + 465 uu, and centering the boss cleanly right of x_norm = 0.60.
        let fov_start = title_card_fov_deg(0.0);
        let fov_mid = title_card_fov_deg(crate::overlay::BOSS_INTRO_TITLE_IN_END * 0.5);
        let fov_hold = title_card_fov_deg(0.5);
        assert!(
            (vertical_fov_deg_for_render(fov_start) - 50.0).abs() < 1e-3,
            "lead-in starts at 50 deg vertical FOV, got vfov={}",
            vertical_fov_deg_for_render(fov_start)
        );
        assert!(
            fov_mid < fov_start && fov_mid > fov_hold,
            "lead-in FOV must tighten smoothly: start={fov_start} mid={fov_mid} hold={fov_hold}"
        );
        assert!(
            (vertical_fov_deg_for_render(fov_hold) - 45.0).abs() < 1e-3,
            "hold FOV must settle at 45 deg vertical FOV, got vfov={}",
            vertical_fov_deg_for_render(fov_hold)
        );

        let top_bar_bottom_y = 720.0 * crate::overlay::BOSS_BAR_FRACTION;
        let bottom_bar_top_y = 720.0 - top_bar_bottom_y;
        // Check lead-in start (50 deg VFOV) and hold (45 deg VFOV) from BOTH close approach (160 uu)
        // and far arena trigger distance (1,200 uu): camera must cut to ~852-960 uu (< 1,000 uu)
        // with >= 30 px top letterbox clearance for z + 465 uu reared claws and hero center
        // strictly right of x_norm = 0.60.
        let far_view = ViewPose {
            eye: [-700.0, 0.0, 170.0],
            rotation: ow_core::units::Rotator { pitch: 0, yaw: 0, roll: 0 },
            fly: false,
        };
        for &base_view in &[close_view, far_view] {
            for &fov in &[fov_start, fov_hold] {
                let framed = title_view(base_view, &boss, fov);
                let dx = f64::from(boss.feet_pos_uu[0]) - f64::from(framed.eye[0]);
                let dy = f64::from(boss.feet_pos_uu[1]) - f64::from(framed.eye[1]);
                let dist_after = sqrt_f64(dx * dx + dy * dy);
                assert!(
                    dist_after >= 820.0 && dist_after <= 980.0 && dist_after < 1000.0,
                    "boss title-card camera at fov={fov} must sit at ~852-960 uu (< 1,000 uu, not 1,313 uu), got dist={dist_after}"
                );
                let expected_h = 180.0 * TITLE_CARD_REARED_HEIGHT_MUL;
                assert!(
                    (framed.eye[2] - (100.0 + (expected_h * TITLE_CARD_EYE_HEIGHT_FRACTION) as f32)).abs() < 1e-2,
                    "camera eye Z must target {} * reared height, got {}",
                    TITLE_CARD_EYE_HEIGHT_FRACTION,
                    framed.eye[2]
                );
                assert_eq!(framed.rotation.pitch, 0, "title_view must level pitch toward boss torso");
                // +12 deg azimuth orbits camera off the approach axis (eye.y < 0 for +X approach).
                assert!(
                    framed.eye[1] < -50.0,
                    "expected +12 deg hero-left azimuth offset to shift camera off-axis, got eye={:?}",
                    framed.eye
                );

                // Project realistic foreground reared claw apex (z + 465 uu, 80 uu closer along
                // approach) onto a 1280x720 viewport and verify strictly below y = 114
                // (>= 30 px clearance below top bar border at y = 84).
                let vp = view_projection_fov_render(&framed, 1280, 720, NEAR, fov)
                    .expect("finite title_view projection");
                let claw = vp.apply([
                    boss.feet_pos_uu[0] - 80.0,
                    boss.feet_pos_uu[1],
                    boss.feet_pos_uu[2] + 465.0,
                    1.0,
                ]);
                let claw_ndc_y = claw[1] / claw[3];
                let claw_screen_y = (1.0 - claw_ndc_y) * 0.5 * 720.0;
                assert!(
                    claw_screen_y > 114.0 && claw_screen_y >= top_bar_bottom_y + 30.0,
                    "boss reared claw apex (z+465) at fov={fov} must project strictly below y=114 (>= 30 px below y=84), got y={claw_screen_y}"
                );
                // Feet (including foreground foot 80 uu closer) must stay cleanly above the bottom
                // letterbox bar (y = 637.2).
                let fg_foot = vp.apply([
                    boss.feet_pos_uu[0] - 80.0,
                    boss.feet_pos_uu[1],
                    boss.feet_pos_uu[2],
                    1.0,
                ]);
                let fg_foot_y = (1.0 - fg_foot[1] / fg_foot[3]) * 0.5 * 720.0;
                assert!(
                    fg_foot_y < bottom_bar_top_y,
                    "boss foreground feet at fov={fov} must sit above bottom letterbox bar ({bottom_bar_top_y}), got y={fg_foot_y}"
                );
                let torso = vp.apply([
                    boss.feet_pos_uu[0],
                    boss.feet_pos_uu[1],
                    boss.feet_pos_uu[2] + 150.0,
                    1.0,
                ]);
                let torso_ndc_x = torso[0] / torso[3];
                let torso_x_norm = (torso_ndc_x + 1.0) * 0.5;
                assert!(
                    torso_x_norm > 0.60 && torso_x_norm < 0.75,
                    "boss hero center at fov={fov} must sit cleanly right of x_norm=0.60 clear of left card, got x_norm={torso_x_norm} (ndc_x={torso_ndc_x})"
                );
            }
        }

        // Larger scale_mul scales the reared framing height proportionally.
        let mut scaled_boss = boss.clone();
        scaled_boss.scale_mul = 1.5;
        let framed_scaled = title_view(close_view, &scaled_boss, 90.0);
        let expected_scaled_z =
            100.0 + (180.0 * 1.5 * TITLE_CARD_REARED_HEIGHT_MUL * TITLE_CARD_EYE_HEIGHT_FRACTION) as f32;
        assert!(
            (framed_scaled.eye[2] - expected_scaled_z).abs() < 1e-2,
            "scale_mul > 1.0 must scale reared framing height, got {}",
            framed_scaled.eye[2]
        );

        // Degenerate / non-finite positions leave view untouched.
        let mut bad_boss = boss;
        bad_boss.feet_pos_uu = [f32::NAN, 0.0, 100.0];
        assert_eq!(title_view(close_view, &bad_boss, 90.0), close_view);
    }

    #[test]
    fn wake_snapshot_offsets_camera_syncs_arms_and_cancels_intro_reach_on_handoff() {
        use crate::anim::arms::{Arms, ArmsLayer, NativeFireClip, NativeHandsClips, NativeWeaponClips};
        use crate::anim::pose::Skeleton;
        use crate::anim::tree::{Child, ClipLibrary, Kind, Node, TreeDef};
        use ow_assets::animation::BoundClip;
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
        use ow_core::OrderedMap;

        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat".to_string()],
        );
        let skeleton = Skeleton::new(&mesh).expect("synthetic arms skeleton");
        let mut nodes = OrderedMap::new();
        nodes.insert(1, Node::new("Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", None)]));
        let tree = TreeDef::new("Syn.Tree", 1, nodes);
        let make_clip = |name: &str, frames: usize, hand_x: f32| {
            BoundClip::new(
                name,
                10.0,
                frames,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0; 3]); frames]),
                    Some(vec![BoneTransform::new(id, [hand_x, 0.0, 0.0]); frames]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Pistol_Idle", 4, 12.0)),
                fire: Some(NativeFireClip::Full(make_clip("Pistol_Fire", 4, 70.0))),
                reload: Some(make_clip("Pistol_Reload", 6, 85.0)),
                equip: Some(make_clip("Pistol_Draw", 4, 55.0)),
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 4, 42.0)),
            unarmed_sprint: Some(make_clip("1st_Person_Unarmed_Sprint", 4, 63.0)),
            melee: Some(make_clip("Siren_1st_Melee", 6, 99.0)),
            phaselock_cast: None,
            phaselock_miss: None,
            anim_set_count: 1,
            sequence_count: 7,
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            vec![[0.0, 0.0, 1.0]; 3],
            0,
            native_clips,
        )
        .expect("native arms");
        let arms_layer = ArmsLayer::new(arms)
            .with_unarmed_intro_clip(Some(make_clip("ClaptrapIntro", 60, 77.0)));

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_arms(Some(arms_layer));

        let base_view = ViewPose {
            eye: [0.0, 0.0, 150.0],
            rotation: ow_core::units::Rotator { pitch: 0, yaw: 0, roll: 0 },
            fly: false,
        };
        let claptrap_waking = StoryActorDrawInstance {
            id: "claptrap".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::Claptrap,
            feet_pos_uu: [330.0, 0.0, 0.0],
            yaw_rad: std::f32::consts::PI,
            anim_role: StoryAnimRole::IntroDig,
            anim_time_sec: 0.5,
            visible: true,
            scale_mul: 1.0,
            emissive_tint: [0.0; 3],
            matinee_driven: false,
        };

        // 1. Waking snapshot applies low wake-up camera offset + pitch, syncs arms_time, and
        //    starts the one-shot unarmed wake-up intro clip.
        let mut snap_wake = Snapshot::default();
        snap_wake.view = Some(base_view);
        snap_wake.sim_time = Duration::from_secs_f32(2.0);
        snap_wake.loadout_slots_sync = Some(Vec::new());
        snap_wake.story_actors = vec![claptrap_waking.clone()];
        drawer.snapshot(&snap_wake);

        let waking_view = drawer.view.expect("waking view");
        let (expected_dz, expected_pitch) = crate::early_campaign::wake_camera_offset(0.5);
        assert!((waking_view.eye[2] - (150.0 + expected_dz)).abs() < 1e-3);
        assert!(expected_pitch > 0.0 && waking_view.rotation.pitch > 0);
        assert!((drawer.arms_time.as_secs_f32() - 0.5).abs() < 1e-4);
        let arms = drawer.arms.as_ref().expect("arms");
        assert!(arms.is_unarmed());
        assert_eq!(arms.action(), ArmsAction::Equip);
        assert_eq!(arms.active_action().slot.as_deref(), Some("native_unarmed_intro"));

        // 2. Fly-cam view ignores the wake-up offset.
        let mut snap_fly = snap_wake.clone();
        snap_fly.view = Some(ViewPose { fly: true, ..base_view });
        drawer.snapshot(&snap_fly);
        assert_eq!(drawer.view.expect("fly view").eye[2], 150.0);

        // 3. Once wake-up ends (IntroDig -> Work), camera restores cleanly and the wake-up reach
        //    clip immediately cancels to Idle (no stuck wake-up hand on later unarmed scenes!).
        let mut claptrap_done = claptrap_waking;
        claptrap_done.anim_role = StoryAnimRole::Work;
        let mut snap_done = Snapshot::default();
        snap_done.view = Some(base_view);
        snap_done.sim_time = Duration::from_secs_f32(2.1);
        snap_done.loadout_slots_sync = Some(Vec::new());
        snap_done.story_actors = vec![claptrap_done.clone()];
        drawer.snapshot(&snap_done);

        assert_eq!(drawer.view.expect("restored view"), base_view);
        let arms = drawer.arms.as_ref().expect("arms");
        assert_eq!(arms.action(), ArmsAction::Idle);
        assert_eq!(arms.active_action().slot, None);

        // 4. A Melee action started on the exact handoff frame must survive (not cancelled to Idle).
        let mut snap_melee = snap_done;
        snap_melee.sim_time = Duration::from_secs_f32(2.2);
        snap_melee.arms_action = Some(ArmsAction::Melee);
        drawer.snapshot(&snap_melee);
        assert_eq!(drawer.arms.as_ref().expect("arms").action(), ArmsAction::Melee);
    }

    #[test]
    fn wake_camera_respects_intro_camera_bone_delta_and_guards_fallback_invariants() {
        use crate::anim::arms::{Arms, ArmsLayer, NativeFireClip, NativeHandsClips, NativeWeaponClips};
        use crate::anim::pose::Skeleton;
        use crate::anim::tree::{Child, ClipLibrary, Kind, Node, TreeDef};
        use ow_assets::animation::BoundClip;
        use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex, SkeletalMesh};
        use ow_core::OrderedMap;

        // 1. Pure 6-DOF helper tests: cooked full 6-DOF delta applies across the full 30.0667 s
        //    Act1SnowWake clip with yaw rotation, eye_height / 64.0 scaling, full pitch/yaw/roll,
        //    and smooth 1.0 s blend-out at clip end; fallback wake_camera_offset activates only
        //    when native arms clip delta is absent or non-finite.
        let (fb_dz, fb_pitch) = crate::early_campaign::wake_camera_offset(1.0);
        let fb_pitch_u = trunc_i32_f64(f64::from(fb_pitch) * ow_core::units::ROTATOR_UNITS_PER_DEGREE);
        assert_eq!(
            resolve_wake_camera_offset(1.0, None, None, 0, 64.0),
            ([0.0, 0.0, fb_dz], Rotator::new(fb_pitch_u, 0, 0))
        );
        assert_eq!(
            resolve_wake_camera_offset(
                1.0,
                None,
                Some(([f32::NAN, 0.0, -125.0], Rotator::new(0, 0, 0))),
                0,
                64.0,
            ),
            ([0.0, 0.0, fb_dz], Rotator::new(fb_pitch_u, 0, 0))
        );
        // Full 6-DOF cooked delta at t = 15.0 s (well past old 5.5 s cap) applies all 6 axes with
        // eye-height scaling and player yaw rotation.
        let (pos_6dof, rot_6dof) = resolve_wake_camera_offset(
            15.0,
            Some(30.0667),
            Some(([20.0, -4.0, -80.0], Rotator::new(-4364, 3416, -1159))),
            0,
            64.0,
        );
        assert!((pos_6dof[0] - 20.0).abs() < 1e-3 && (pos_6dof[1] - (-4.0)).abs() < 1e-3);
        assert!((pos_6dof[2] - (-80.0)).abs() < 1e-3, "got dz={}", pos_6dof[2]);
        assert_eq!(rot_6dof, Rotator::new(-4364, 3416, -1159));
        // Rotation blends out smoothly across `26.40..27.40 s` (halfway at `26.90 s` = 0.5x) so
        // `rot_off` is strictly zero at/after `27.40 s` (`is_opening_look_locked() == false`),
        // while position tail blend-out at `29.5667 s` scales by 0.5x and settles to zero at dur.
        let (_, rot_mid_blend) = resolve_wake_camera_offset(
            26.90,
            Some(30.0667),
            Some(([0.0, 0.0, -100.0], Rotator::new(2000, -1000, 600))),
            0,
            64.0,
        );
        assert!((rot_mid_blend.pitch - 1000).abs() <= 2);
        let (pos_tail, rot_tail) = resolve_wake_camera_offset(
            29.5667,
            Some(30.0667),
            Some(([0.0, 0.0, -100.0], Rotator::new(2000, -1000, 600))),
            0,
            64.0,
        );
        assert!((pos_tail[2] - (-50.0)).abs() < 1.0, "expected midpoint tail blend, got {}", pos_tail[2]);
        assert_eq!(rot_tail, Rotator::new(0, 0, 0), "rot_off must be zero once mouse look unlocks at 27.40 s");
        assert_eq!(
            resolve_wake_camera_offset(
                30.0667,
                Some(30.0667),
                Some(([0.0, 0.0, -100.0], Rotator::new(2000, 0, 0))),
                0,
                64.0,
            ),
            ([0.0; 3], Rotator::new(0, 0, 0))
        );

        // 2. End-to-end PlayDrawer::snapshot with a synthetic animated Camera bone (-126 uu Z -> 0 uu
        //    standing at clip end): snapshot 1 immediately syncs unarmed stance + intro time BEFORE
        //    querying active_intro_camera_delta_6dof(), eliminating 1-frame lag.
        let id = [0.0, 0.0, 0.0, 1.0];
        let mesh = SkeletalMesh::new(
            vec![
                Bone::new("Camera", None, BoneTransform::new(id, [0.0; 3])),
                Bone::new("R_Hand", Some(0), BoneTransform::new(id, [10.0, 0.0, 0.0])),
            ],
            vec![
                SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
                SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]),
            ],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec!["Mat".to_string()],
        );
        let skeleton = Skeleton::new(&mesh).expect("synthetic arms skeleton");
        let mut nodes = OrderedMap::new();
        nodes.insert(1, Node::new("Root", "Engine.AnimTree", Kind::Root, vec![Child::new("Child", None)]));
        let tree = TreeDef::new("Syn.Tree", 1, nodes);
        let make_clip = |name: &str, frames: usize, cam_z: f32| {
            BoundClip::new(
                name,
                10.0,
                frames,
                vec![
                    Some(vec![BoneTransform::new(id, [0.0, 0.0, cam_z]); frames]),
                    Some(vec![BoneTransform::new(id, [12.0, 0.0, 0.0]); frames]),
                ],
            )
        };
        let make_wake_clip = |name: &str, frames: usize, start_z: f32| {
            let mut cam_keys = vec![BoneTransform::new(id, [0.0, 0.0, start_z]); frames];
            if let Some(last) = cam_keys.last_mut() {
                *last = BoneTransform::new(id, [0.0, 0.0, 0.0]);
            }
            BoundClip::new(
                name,
                10.0,
                frames,
                vec![
                    Some(cam_keys),
                    Some(vec![BoneTransform::new(id, [12.0, 0.0, 0.0]); frames]),
                ],
            )
        };
        let mut by_family = DetMap::new();
        by_family.insert(
            WeaponFamily::Pistol,
            NativeWeaponClips {
                idle: Some(make_clip("Pistol_Idle", 4, 0.0)),
                fire: Some(NativeFireClip::Full(make_clip("Pistol_Fire", 4, 0.0))),
                reload: Some(make_clip("Pistol_Reload", 6, 0.0)),
                equip: Some(make_clip("Pistol_Draw", 4, 0.0)),
            },
        );
        let native_clips = NativeHandsClips {
            by_family,
            unarmed_idle: Some(make_clip("1st_Person_Unarmed_Idle", 4, 0.0)),
            unarmed_sprint: Some(make_clip("1st_Person_Unarmed_Sprint", 4, 0.0)),
            melee: Some(make_clip("Siren_1st_Melee", 6, 0.0)),
            phaselock_cast: None,
            phaselock_miss: None,
            anim_set_count: 1,
            sequence_count: 7,
        };
        let arms = Arms::from_native_clips(
            mesh,
            skeleton,
            tree,
            ClipLibrary::new(),
            vec![[0.0, 0.0, 1.0]; 3],
            0,
            native_clips,
        )
        .expect("native arms");
        let arms_layer = ArmsLayer::new(arms)
            .with_unarmed_intro_clip(Some(make_wake_clip("SynthIntroCamBone", 60, -126.0)));

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_arms(Some(arms_layer));
        assert!(drawer.viewmodel_depth_texture_view().is_none());

        let base_view = ViewPose {
            eye: [0.0, 0.0, 150.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        let mut snap = Snapshot::default();
        snap.view = Some(base_view);
        snap.sim_time = Duration::from_secs_f32(1.0);
        snap.down_camera.eye_height_uu = 64.0;
        snap.loadout_slots_sync = Some(Vec::new());
        snap.story_actors = vec![StoryActorDrawInstance {
            id: "claptrap".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::Claptrap,
            feet_pos_uu: [260.0, 0.0, 0.0],
            yaw_rad: std::f32::consts::PI,
            anim_role: StoryAnimRole::IntroDig,
            anim_time_sec: 1.0,
            visible: true,
            scale_mul: 1.0,
            emissive_tint: [0.0; 3],
            matinee_driven: false,
        }];
        drawer.snapshot(&snap);
        let waking_view = drawer.view.expect("waking view");
        // At eye_height_uu = 64.0 (standing eye 144.0 uu above feet), ground-clearance floor
        // clamps a -126.0 uu drop to -108.0 uu (keeping eye >= feet_z + 36.0 uu -> 150.0 - 108.0 = 42.0).
        let expected_clamped_drop =
            (PLAYER_CAPSULE_HALF_HEIGHT_UU + 64.0 - INTRO_CAMERA_MIN_FEET_CLEARANCE_UU) as f32;
        assert!(
            (waking_view.eye[2] - (150.0 - expected_clamped_drop)).abs() < 1e-2,
            "expected cooked Camera bone Z=-126 to clamp to ground-clearance floor -108 (eye Z=42), got {}",
            waking_view.eye[2]
        );

        // 3. Live Matinee director camera override takes precedence over wake/title_view when active
        //    and clears cleanly when unset.
        let mut synth_space = ow_object::heap::ObjectSpace::new();
        let cam_cls = synth_space.classes.define("Engine.CameraActor", None, Vec::new()).unwrap();
        let cam_ref = synth_space
            .alloc(cam_cls, "SynthCam", None, ow_object::heap::Origin::Runtime)
            .unwrap();
        let cam_state = crate::world::matinee::DirectorCameraState {
            view_target: cam_ref,
            camera_group: "Camera2".to_string(),
            transition_time: 0.0,
            location: [420.0, -80.0, 210.0],
            rotation: Rotator::new(100, 16384, 0),
            fov_angle_deg: Some(45.0),
            fade_alpha: Some(0.25),
            color_scale: Some([1.0, 0.9, 0.8]),
        };
        snap.matinee_director_camera = Some(cam_state);
        drawer.snapshot(&snap);
        let dir_view = drawer.view.expect("director view");
        assert_eq!(dir_view.eye, [420.0, -80.0, 210.0]);
        assert_eq!(dir_view.rotation, Rotator::new(100, 16384, 0));
        assert_eq!(drawer.title_card_fov_deg, Some(45.0));
        snap.matinee_director_camera = None;
        drawer.snapshot(&snap);
        assert!(drawer.matinee_director_camera.is_none());
        assert!(drawer.title_card_fov_deg.is_none());
    }

    #[test]
    fn viewmodel_scaled_size_matches_hdr_target_under_integrated_gpu_render_scale() {
        // Integrated GPUs (`render_scale = 0.75`) allocate `hdr_target` at `960x540` for a
        // `1280x720` swapchain; `draw_world` must pass the same scaled dimensions into
        // `encode_viewmodel_pass` so `SkinnedMesh`'s `Depth32Float` matches `hdr_target`.
        assert_eq!(crate::postprocess::scaled_size(1280, 720, 1.0), (1280, 720));
        assert_eq!(crate::postprocess::scaled_size(1280, 720, 0.75), (960, 540));
        assert_eq!(crate::postprocess::scaled_size(1920, 1080, 0.75), (1440, 810));
    }

    #[test]
    fn sync_camera_post_process_dirty_checks_and_stacks_bounded_volumes() {
        use crate::lighting::{BoundedPostProcessVolume, PostProcessSettings, SceneLights};

        let mut outdoor = PostProcessSettings::default();
        outdoor.bloom_scale = 0.25;
        outdoor.has_explicit_settings = true;
        let mut indoor = PostProcessSettings::default();
        indoor.bloom_scale = 0.85;
        indoor.priority = 10.0;
        indoor.has_explicit_settings = true;

        let mut lights = SceneLights::default();
        lights.world_info_post_process = Some(outdoor.clone());
        lights
            .bounded_post_process_volumes
            .push(BoundedPostProcessVolume::new(
                indoor,
                [100.0, 100.0, 0.0],
                [300.0, 300.0, 200.0],
                0.0,
            ));

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
        .with_scene_lights_post_process(lights);

        // First evaluation outside the bounded volume applies outdoor settings.
        assert!(drawer.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert!(
            (drawer.last_camera_post_process.as_ref().unwrap().bloom_scale - 0.25).abs() < 1e-4
        );
        // Dirty-check skips redundant rebuild when staying outside.
        assert!(!drawer.sync_camera_post_process([10.0, 0.0, 50.0]));
        // Moving inside the bounded volume applies interior bloom scale.
        assert!(drawer.sync_camera_post_process([200.0, 200.0, 100.0]));
        assert!(
            (drawer.last_camera_post_process.as_ref().unwrap().bloom_scale - 0.85).abs() < 1e-4
        );
        assert!(!drawer.sync_camera_post_process([210.0, 200.0, 100.0]));
        // Leaving restores outdoor defaults cleanly.
        assert!(drawer.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert!(
            (drawer.last_camera_post_process.as_ref().unwrap().bloom_scale - 0.25).abs() < 1e-4
        );
    }

    #[test]
    fn maya_vfx_events_dispatch_all_seven_capstone_emitters_in_drawer_snapshot() {
        use crate::sim::MayaVfxEvent;

        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        );
        let mut snap = Snapshot::default();
        snap.maya_vfx_events = vec![
            MayaVfxEvent::PhaselockCast {
                center: [120.0, 0.0, 80.0],
                radius_uu: 40.0,
            },
            MayaVfxEvent::PhaselockMiss {
                position: [50.0, 0.0, 70.0],
                forward: [1.0, 0.0, 0.0],
            },
            MayaVfxEvent::ConvergePull {
                center: [120.0, 0.0, 80.0],
                pull_radius_uu: 300.0,
                pulled_positions: vec![[240.0, 40.0, 80.0]],
            },
            MayaVfxEvent::HeliosFlare {
                center: [120.0, 0.0, 80.0],
                radius_uu: 200.0,
            },
            MayaVfxEvent::CloudKill {
                center: [150.0, 20.0, 40.0],
                radius_uu: 180.0,
                duration_sec: 5.0,
            },
            MayaVfxEvent::RuinBurst {
                center: [120.0, 0.0, 80.0],
                radius_uu: 240.0,
            },
            MayaVfxEvent::SweetReleaseOrbs {
                origin: [120.0, 0.0, 80.0],
                target: [0.0, 0.0, 60.0],
                orb_count: 3,
            },
        ];
        drawer.snapshot(&snap);
        assert!(
            !drawer.vfx_state.is_empty(),
            "all Maya capstone VFX emitters must populate VfxState"
        );
    }

    #[test]
    fn sync_camera_post_process_restores_baseline_rim_color_on_volume_exit() {
        use crate::lighting::{BoundedPostProcessVolume, PostProcessSettings, SceneLights};

        let mut outdoor = PostProcessSettings::default();
        outdoor.bloom_scale = 0.25;
        outdoor.rim_shader_color = None;
        outdoor.has_explicit_settings = true;
        let mut indoor = PostProcessSettings::default();
        indoor.bloom_scale = 0.85;
        indoor.rim_shader_color = Some([0.9, 0.45, 0.2]);
        indoor.priority = 10.0;
        indoor.has_explicit_settings = true;

        let mut lights = SceneLights::default();
        lights.world_info_post_process = Some(outdoor);
        lights
            .bounded_post_process_volumes
            .push(BoundedPostProcessVolume::new(
                indoor,
                [100.0, 100.0, 0.0],
                [300.0, 300.0, 200.0],
                0.0,
            ));

        let make_drawer = |lighting: Lighting, l: SceneLights| {
            let plan = DrawPlan {
                meshes: Vec::new(),
                slots: Vec::new(),
                lightings: Vec::new(),
                batches: Vec::new(),
                dynamic_placements: DetMap::new(),
                stats: crate::draw::PlanStats::default(),
            };
            let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
            PlayDrawer::new(
                plan,
                lighting,
                dummy_tex,
                None,
                None,
                None,
                Rc::new(RefCell::new(PlayDrawReport::default())),
            )
            .with_scene_lights_post_process(l)
        };

        // Case 1: Baseline lighting has no rim color (`None`); exiting volume must clear rim latch.
        let mut drawer_none = make_drawer(Lighting::viewer(), lights.clone());
        assert_eq!(drawer_none.lighting.rim_color(), None);
        assert!(drawer_none.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert_eq!(drawer_none.lighting.rim_color(), None);
        assert!(drawer_none.sync_camera_post_process([200.0, 200.0, 100.0]));
        assert_eq!(drawer_none.lighting.rim_color(), Some([0.9, 0.45, 0.2]));
        assert!(drawer_none.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert_eq!(
            drawer_none.lighting.rim_color(),
            None,
            "exiting bounded volume must clear latched rim color back to None"
        );

        // Case 2: Baseline lighting carries a global rim color; exiting volume restores it.
        let base_rim = [0.2, 0.35, 0.5];
        let mut drawer_base = make_drawer(Lighting::viewer().with_rim_color(Some(base_rim)), lights);
        assert_eq!(drawer_base.lighting.rim_color(), Some(base_rim));
        assert!(drawer_base.sync_camera_post_process([200.0, 200.0, 100.0]));
        assert_eq!(drawer_base.lighting.rim_color(), Some([0.9, 0.45, 0.2]));
        assert!(drawer_base.sync_camera_post_process([0.0, 0.0, 50.0]));
        assert_eq!(
            drawer_base.lighting.rim_color(),
            Some(base_rim),
            "exiting bounded volume must restore exact baseline rim color"
        );
    }

    #[test]
    fn world_discovery_timer_auto_expires_and_resets_on_new_sequence() {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        );
        drawer.world_discovery = Some(crate::hud_movie::WorldDiscoveryHudState {
            area_name: "SYNTHETIC TOWN".to_string(),
            discovered_label: None,
            is_first_discovery: true,
            sequence_id: 1,
        });

        // Initial frame initializes timer at 0.0 s (does not expire on a huge single hitch frame).
        assert!(drawer.advance_world_discovery_timer(5.0).is_some());
        assert!(drawer.active_world_discovery().is_some());

        // Advance in 0.25 s steps up to 3.25 s -> still visible.
        for _ in 0..13 {
            assert!(drawer.advance_world_discovery_timer(0.25).is_some());
        }
        // One more 0.25 s step crosses 3.5 s -> expires cleanly for both live encode and shoot().
        assert!(drawer.advance_world_discovery_timer(0.25).is_none());
        assert!(drawer.active_world_discovery().is_none());

        // New sequence_id resets the display window cleanly.
        drawer.world_discovery = Some(crate::hud_movie::WorldDiscoveryHudState {
            area_name: "SYNTHETIC CANYON".to_string(),
            discovered_label: None,
            is_first_discovery: false,
            sequence_id: 2,
        });
        assert!(drawer.advance_world_discovery_timer(0.016).is_some());
        assert!(drawer.active_world_discovery().is_some());
    }

    #[test]
    fn resolve_wake_camera_offset_enforces_snow_surface_ground_clearance_floor() {
        // 1. Standing at eye_height_uu = 64.0 (standing eye = feet_z + 80 + 64 = feet_z + 144):
        //    even an extreme -150 uu clip drop must clamp world_offset[2] to -126 uu so eye_z
        //    never drops below feet_z + INTRO_CAMERA_MIN_FEET_CLEARANCE_UU (18 uu).
        let feet_z = 250.0_f32;
        let standing_eye_64 = feet_z + (PLAYER_CAPSULE_HALF_HEIGHT_UU as f32) + 64.0;
        let (off_150, rot_150) = resolve_wake_camera_offset(
            5.0,
            Some(30.0667),
            Some(([24.0, -2.0, -150.0], Rotator::new(-4000, 1200, -500))),
            0,
            64.0,
        );
        let eye_z_150 = standing_eye_64 + off_150[2];
        assert!(
            (off_150[2] - (-126.0)).abs() < 1e-3,
            "expected -150 uu drop clamped to -126 uu at eye_height=64, got {:?}",
            off_150
        );
        assert!(
            eye_z_150 >= feet_z + (INTRO_CAMERA_MIN_FEET_CLEARANCE_UU as f32) - 1e-3,
            "eye_z ({eye_z_150:?}) must stay >= feet_z + 18 uu"
        );
        assert_eq!(rot_150, Rotator::new(-4000, 1200, -500));

        // 2. Live Maya standing eye height (STANDING_EYE_HEIGHT = 70.0 -> standing eye = feet_z + 150):
        //    a -140.7 uu drop must NOT be amplified by 70/64 (which used to push eye_z below feet_z)
        //    and must clamp cleanly to -132 uu (eye_z = feet_z + 18 uu).
        let standing_eye_70 =
            feet_z + (PLAYER_CAPSULE_HALF_HEIGHT_UU as f32) + (crate::down::STANDING_EYE_HEIGHT as f32);
        let (off_maya, _) = resolve_wake_camera_offset(
            20.0,
            Some(30.0667),
            Some(([22.1, 2.4, -140.7], Rotator::new(-320, -2016, 840))),
            0,
            crate::down::STANDING_EYE_HEIGHT as f32,
        );
        let eye_z_maya = standing_eye_70 + off_maya[2];
        assert!(
            (off_maya[0] - 22.1).abs() < 1e-2 && (off_maya[1] - 2.4).abs() < 1e-2,
            "standing eye_height=70 must not amplify horizontal displacement by 70/64, got {off_maya:?}"
        );
        assert!(
            (off_maya[2] - (-132.0)).abs() < 1e-3,
            "expected -140.7 uu drop clamped to -132 uu at eye_height=70, got {off_maya:?}"
        );
        assert!(
            eye_z_maya >= feet_z + (INTRO_CAMERA_MIN_FEET_CLEARANCE_UU as f32) - 1e-3,
            "Maya eye_z ({eye_z_maya:?}) must stay >= feet_z + 18 uu"
        );

        // 3. Extreme horizontal displacements are bounded to +/- 60 uu while safe drops and positive
        //    stand-up Z offsets pass through unmodified.
        let (off_horiz, _) = resolve_wake_camera_offset(
            10.0,
            Some(30.0667),
            Some(([-120.0, 95.0, -50.0], Rotator::new(0, 0, 0))),
            0,
            64.0,
        );
        assert!(
            (off_horiz[0] - (-60.0)).abs() < 1e-3
                && (off_horiz[1] - 60.0).abs() < 1e-3
                && (off_horiz[2] - (-50.0)).abs() < 1e-3,
            "horizontal offsets must clamp to +/-60 uu while safe -50 uu Z passes through, got {off_horiz:?}"
        );

        let (off_stand, _) = resolve_wake_camera_offset(
            27.0,
            Some(30.0667),
            Some(([21.5, 7.1, 7.8], Rotator::new(-4770, -560, 400))),
            0,
            crate::down::STANDING_EYE_HEIGHT as f32,
        );
        assert!(
            (off_stand[2] - 7.8).abs() < 1e-2,
            "positive stand-up Z offset must pass through unmodified, got {off_stand:?}"
        );
    }

    #[test]
    fn w6b_play_drawer_syncs_snapshot_matinee_director_camera_fade_and_matinee_driven_offset() {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        let mut drawer = PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        );
        let base_view = ViewPose {
            eye: [10.0, 20.0, 150.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        let mut synth_space = ow_object::heap::ObjectSpace::new();
        let cam_cls = synth_space
            .classes
            .define("Engine.CameraActor", None, Vec::new())
            .expect("define CameraActor");
        let cam_ref = synth_space
            .alloc(cam_cls, "EyeRipCam", None, ow_object::heap::Origin::Runtime)
            .expect("alloc EyeRipCam");
        let cam_state = crate::world::matinee::DirectorCameraState {
            view_target: cam_ref,
            camera_group: "Camera".to_string(),
            transition_time: 0.0,
            location: [100.0, 200.0, 900.0],
            rotation: Rotator::new(-12000, 8192, 0),
            fov_angle_deg: Some(70.0),
            fade_alpha: Some(0.6),
            color_scale: Some([1.0, 1.0, 1.0]),
        };

        let mut snap = Snapshot::default();
        snap.view = Some(base_view);
        snap.matinee_director_camera = Some(cam_state.clone());
        let mut matinee_actor = StoryActorDrawInstance::new(
            "eye_rip_knuckle_dragger_prop",
            ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger,
            [560.0, 0.0, 1280.0],
            0.5,
        );
        matinee_actor.matinee_driven = true;
        let grounded_actor = StoryActorDrawInstance::new(
            "grounded_npc",
            ow_assets::story_cast::StoryActorArchetype::Claptrap,
            [120.0, 0.0, 0.0],
            0.0,
        );
        assert_eq!(matinee_actor.effective_ground_offset_z_uu(-45.0), 0.0);
        assert_eq!(grounded_actor.effective_ground_offset_z_uu(-45.0), -45.0);
        snap.story_actors = vec![matinee_actor, grounded_actor];

        drawer.snapshot(&snap);
        let dir_view = drawer.view.expect("director view");
        assert_eq!(dir_view.eye, cam_state.location);
        assert_eq!(dir_view.rotation, cam_state.rotation);
        assert_eq!(drawer.title_card_fov_deg, Some(70.0));
        assert_eq!(
            drawer
                .matinee_director_camera
                .as_ref()
                .and_then(|c| c.fade_alpha),
            Some(0.6)
        );

        // Verify Matinee fade quad helper emits black quad for valid alpha and ignores bad inputs.
        let mut rects = Vec::new();
        append_matinee_director_fade_rect(&mut rects, (1280, 720), Some(0.6));
        assert_eq!(rects.len(), 1);
        assert_eq!(rects[0].srgb, [0, 0, 0, 153]);
        rects.clear();
        for bad in [None, Some(0.0), Some(-1.0), Some(f32::NAN), Some(f32::INFINITY)] {
            append_matinee_director_fade_rect(&mut rects, (1280, 720), bad);
        }
        assert!(
            rects.is_empty(),
            "zero/negative/non-finite fade_alpha must emit no rect"
        );

        // Clearing Snapshot::matinee_director_camera restores normal view & clears FOV override.
        snap.matinee_director_camera = None;
        drawer.snapshot(&snap);
        assert!(drawer.matinee_director_camera.is_none());
        assert!(drawer.title_card_fov_deg.is_none());
        assert_eq!(drawer.view.expect("restored base view").eye, base_view.eye);
    }

    #[test]
    fn w6b_live_audio_dialog_drives_angel_echo_and_subtitle_without_early_expiry() {
        let mut q = crate::audio::DialogQueueState::new();
        let _ = q.enqueue(
            crate::audio::DialogLineRequest {
                line_id: 1,
                speaker: "Claptrap".to_string(),
                subtitle_text: "Synthetic follow line".to_string(),
                portrait_hint: None,
                wem_source_id: None,
                ak_event_id: None,
                event_name: Some("VO_SYNTH_FOLLOW".to_string()),
                is_echo: false,
                priority: 92,
                fallback_duration_sec: 4.5,
                ..Default::default()
            },
            None,
        );
        let _ = q.enqueue(
            crate::audio::DialogLineRequest {
                line_id: 2,
                speaker: "Angel".to_string(),
                subtitle_text: "Synthetic angel echo line".to_string(),
                portrait_hint: Some("Echo-Angel".to_string()),
                wem_source_id: None,
                ak_event_id: None,
                event_name: Some("VO_SYNTH_ANGEL".to_string()),
                is_echo: true,
                priority: 90,
                fallback_duration_sec: 8.5,
                ..Default::default()
            },
            None,
        );

        // While Claptrap speaks in person (non-ECHO), ECHO banner stays hidden even if fallback says active.
        let stale_fallback = EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        };
        let (echo_0, sub_0, dur_0) = resolve_live_echo_and_subtitle(
            true,
            true,
            q.active_dialog(),
            q.pending_count() > 0,
            Some(&stale_fallback),
            Some(("Angel".to_string(), "Stale".to_string())),
        );
        assert!(echo_0.is_none(), "non-ECHO speaker must not raise Angel's ECHO banner");
        assert_eq!(sub_0, Some(("Claptrap".to_string(), "Synthetic follow line".to_string())));
        assert_eq!(dur_0, Some(4.5));

        // Advance past Claptrap's 4.5s line: Angel promotes automatically even when fallback has expired (None).
        let _ = q.advance(4.6);
        let (echo_1, sub_1, dur_1) = resolve_live_echo_and_subtitle(
            true,
            true,
            q.active_dialog(),
            q.pending_count() > 0,
            None,
            None,
        );
        let echo_1 = echo_1.expect("Angel ECHO banner must appear as soon as Angel starts on VoiceOverBus");
        assert_eq!(echo_1.caller_name, "Angel");
        assert!(echo_1.active);
        assert!(echo_1.portrait_url.as_deref().is_some_and(|u| u.ends_with(".swf")));
        assert_eq!(sub_1, Some(("Angel".to_string(), "Synthetic angel echo line".to_string())));
        assert_eq!(dur_1, Some(8.5));

        // Advance past Angel's full 8.5s clip: ECHO and subtitle BOTH clear cleanly even if a
        // stale fallback banner/subtitle still lingers (single subtitle authority).
        let _ = q.advance(9.0);
        let (echo_2, sub_2, dur_2) = resolve_live_echo_and_subtitle(
            true,
            true,
            q.active_dialog(),
            q.pending_count() > 0,
            Some(&stale_fallback),
            Some(("Angel".to_string(), "Stale fallback subtitle".to_string())),
        );
        assert!(echo_2.is_none(), "finished Wwise ECHO must not be resurrected by stale fallback");
        assert!(sub_2.is_none(), "stale fallback subtitle must never leak after audio_saw_story_dialog");
        assert!(dur_2.is_none());

        // Async decode gap (`live_line == None`, `live_pending == true`): NEVER leak fallback subtitle.
        let (echo_gap, sub_gap, dur_gap) = resolve_live_echo_and_subtitle(
            true,
            false,
            None,
            true,
            Some(&stale_fallback),
            Some(("Claptrap".to_string(), "Out-of-sync fallback".to_string())),
        );
        assert!(echo_gap.is_none());
        assert!(sub_gap.is_none(), "fallback subtitle must never leak during async decode gap");
        assert!(dur_gap.is_none());

        // Headless/no-audio fallback still works when audio_attached == false.
        let (echo_hl, sub_hl, dur_hl) = resolve_live_echo_and_subtitle(
            false,
            false,
            None,
            false,
            Some(&stale_fallback),
            Some(("Angel".to_string(), "Headless line".to_string())),
        );
        assert_eq!(echo_hl.as_ref().map(|e| e.caller_name.as_str()), Some("Angel"));
        assert_eq!(sub_hl, Some(("Angel".to_string(), "Headless line".to_string())));
        assert!(dur_hl.is_none());
    }

    #[test]
    fn wave21_25_drawer_glue_send_sync_vehicle_snapshot_and_boulder_shatter() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<super::wave21_25_drawer_glue::Wave21To25DrawerState>();

        let mut drawer = PlayDrawer::new_headless(Rc::new(RefCell::new(PlayDrawReport::default())))
            .with_map_name("Ice_P");
        let mut snap = Snapshot::default();
        snap.sim_time = Duration::from_secs_f32(0.05);
        snap.driving_vehicle_hud = Some(crate::sim::DrivingVehicleHudSnapshot {
            chassis_label: "Outrunner".to_string(),
            turret_label: "MG".to_string(),
            speed_uu: 850.0,
            boost_fuel: 0.75,
            boost_active: true,
            health: 950.0,
            max_health: 1000.0,
        });
        drawer.snapshot(&snap);
        let outrunner = drawer
            .wave24_vehicle_engine_audio()
            .expect("live Snapshot driving_vehicle_hud must drive Outrunner engine audio");
        assert!(outrunner.boost_active);
        assert!(outrunner.rpm_pitch_hz > crate::audio::OUTRUNNER_IDLE_RPM_HZ);

        snap.sim_time = Duration::from_secs_f32(0.10);
        snap.driving_vehicle_hud = Some(crate::sim::DrivingVehicleHudSnapshot {
            chassis_label: "Bandit Technical".to_string(),
            turret_label: "Barrel".to_string(),
            speed_uu: 620.0,
            boost_fuel: 1.0,
            boost_active: false,
            health: 1400.0,
            max_health: 1500.0,
        });
        drawer.snapshot(&snap);
        let tech = drawer
            .wave24_vehicle_engine_audio()
            .expect("live Snapshot driving_vehicle_hud must drive BanditTechnical engine audio");
        assert!(!tech.boost_active);
        assert!(tech.rpm_pitch_hz < outrunner.rpm_pitch_hz);

        // Exiting vehicle clears engine audio.
        snap.sim_time = Duration::from_secs_f32(0.15);
        snap.driving_vehicle_hud = None;
        drawer.snapshot(&snap);
        assert!(drawer.wave24_vehicle_engine_audio().is_none());

        // Live boulder midair shatter detection + Big Bertha mortar telegraph cadence.
        let mut w21 = super::wave21_25_drawer_glue::Wave21To25DrawerState::new();
        let mut vfx = VfxState::new();
        let shell = crate::projectiles::CannonShellVisualSample {
            id: 42,
            pos: [300.0, 0.0, 220.0],
            prev_pos: [280.0, 0.0, 240.0],
            vel: [120.0, 0.0, -180.0],
            radius_uu: 18.0,
            blast_radius_uu: 320.0,
            age_s: 0.25,
        };
        w21.step_boss_mortar_telegraphs(&mut vfx, &[shell], Some(140.0), 0.016);
        assert_eq!(w21.boss_mortar_telegraphs_spawned, 1);

        let rock = crate::projectiles::ThrownRockVisualSample {
            id: 7,
            pos: [220.0, 20.0, 140.0],
            prev_pos: [230.0, 20.0, 142.0],
            vel: [-320.0, 0.0, -25.0],
            radius_uu: 24.0,
            tumble_angles_rad: [0.2, 0.4, 0.1],
            age_s: 0.2,
            is_ice_rock: true,
            dust_trail_points: [[230.0, 20.0, 142.0]; 3],
        };
        w21.track_thrown_rocks_for_midair_shatter(&mut vfx, &[rock], false);
        assert_eq!(w21.boulder_shatters_spawned, 0);
        // Rock vanishes midair on frame player shoots -> spawns midair boulder shatter!
        w21.track_thrown_rocks_for_midair_shatter(&mut vfx, &[], true);
        assert_eq!(w21.boulder_shatters_spawned, 1);
    }
