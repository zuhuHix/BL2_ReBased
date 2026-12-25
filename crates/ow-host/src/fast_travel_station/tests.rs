    use super::*;
    use crate::draw::PlanStats;
    use ow_assets::animation::BoundClip;
    use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkinSection, SkinVertex};
    use ow_assets::skeletal_lods::SkeletalSocket;

    fn sample_exits() -> Vec<StationExitPoint> {
        vec![
            StationExitPoint::new("Exit_0", [100.0, 200.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_1", [270.0, 200.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_2", [20.0, 280.0, 50.0], Rotator::new(0, 16384, 0)),
            StationExitPoint::new("Exit_3", [360.0, 280.0, 50.0], Rotator::new(0, 16384, 0)),
        ]
    }

    /// Builds a clean-room synthetic 3-bone skeletal mesh (`Root`, `R_TopArm02`, `Antenna3`) with
    /// real socket definitions and matching open/closed [`BoundClip`] poses.
    fn synthetic_rigged_station() -> (NativeSkeletalMesh, Skeleton, Pose, Pose) {
        let root = Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3]));
        let arm = Bone::new(
            "R_TopArm02",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [10.0, 5.0, 80.0]),
        );
        let antenna = Bone::new(
            "Antenna3",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [12.0, 0.0, 130.0]),
        );

        let v0 = SkinVertex::new([10.0, 5.0, 80.0], [0.0, 0.0], 0, vec![Influence::new(1, 1.0)]);
        let v1 = SkinVertex::new([20.0, 5.0, 80.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]);
        let v2 = SkinVertex::new([10.0, 5.0, 90.0], [0.0, 1.0], 2, vec![Influence::new(1, 1.0)]);

        let skel_mesh = SkeletalMesh::new(
            vec![root, arm, antenna],
            vec![v0, v1, v2],
            vec![0, 1, 2],
            vec![SkinSection::new(0, 0, 1)],
            vec![FAST_TRAVEL_MATERIAL_PATH.to_string()],
        );
        // Bind normals point along +X (will rotate to +Y under +90 deg Z rotation).
        let normals = vec![[1.0, 0.0, 0.0]; 3];
        let sockets = vec![
            SkeletalSocket::new(
                "FX_Player1Projector",
                "R_TopArm02",
                [0.0, 20.0, -8.0],
                Rotator::default(),
                [1.0, 1.0, 1.0],
            ),
            SkeletalSocket::new(
                "FX_DataOrb",
                "Antenna3",
                [0.0, 0.0, 14.0],
                Rotator::default(),
                [1.0, 1.0, 1.0],
            ),
        ];
        let native = NativeSkeletalMesh::new(
            skel_mesh,
            normals,
            vec![FAST_TRAVEL_MATERIAL_PATH.to_string()],
            sockets,
            [10.0, 5.0, 80.0],
            [20.0, 20.0, 80.0],
        );
        let skel = Skeleton::new(&native.mesh).expect("synthetic skeleton");

        // +90 deg Z rotation in BoneTransform space: q = [0, 0, sin(45), cos(45)].
        let s45 = sqrt_f64(0.5) as f32;
        let open_clip = BoundClip::new(
            FAST_TRAVEL_OPEN_SEQUENCE,
            30.0,
            1,
            vec![
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3])]),
                Some(vec![BoneTransform::new([0.0, 0.0, s45, s45], [15.0, 35.0, 150.0])]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [12.0, 0.0, 240.0])]),
            ],
        );
        let closed_clip = BoundClip::new(
            FAST_TRAVEL_CLOSED_SEQUENCE,
            30.0,
            1,
            vec![
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0; 3])]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [10.0, 5.0, 80.0])]),
                Some(vec![BoneTransform::new([0.0, 0.0, 0.0, 1.0], [12.0, 0.0, 130.0])]),
            ],
        );
        let open_pose = skel.sample(&open_clip, 0.0, Wrap::Loop).expect("open pose");
        let closed_pose = skel.sample(&closed_clip, 0.0, Wrap::Loop).expect("closed pose");
        (native, skel, open_pose, closed_pose)
    }

    #[test]
    fn deployed_open_pose_skinning_rotates_normals_and_extracts_posed_sockets() {
        let (native, skel, open_pose, closed_pose) = synthetic_rigged_station();
        let (open_mesh, open_positions, _) =
            build_posed_mesh("Synth:Open", &native, Some(&skel), Some(&open_pose)).expect("open");
        let (closed_mesh, _, _) =
            build_posed_mesh("Synth:Closed", &native, Some(&skel), Some(&closed_pose)).expect("closed");
        let anchors = extract_station_anchors(&native, &skel, &open_pose, &open_positions);

        // Open pose translated R_TopArm02 from [10,5,80] to [15,35,150] and rotated +90 deg around Z.
        // Vertex 1 had bind offset [+10, 0, 0] from R_TopArm02 -> rotated to [0, +10, 0] -> [15, 45, 150].
        let v1_open = open_mesh.vertices[1].position;
        assert!((v1_open[0] - 15.0).abs() < 1e-3, "open v1.x={}", v1_open[0]);
        assert!((v1_open[1] - 45.0).abs() < 1e-3, "open v1.y={}", v1_open[1]);
        assert!((v1_open[2] - 150.0).abs() < 1e-3, "open v1.z={}", v1_open[2]);

        // Bind normal [+1, 0, 0] rotated +90 deg around Z -> [0, +1, 0].
        let n1_open = open_mesh.vertices[1].normal;
        assert!(n1_open[0].abs() < 1e-3, "open n1.x={}", n1_open[0]);
        assert!((n1_open[1] - 1.0).abs() < 1e-3, "open n1.y={}", n1_open[1]);
        assert!(n1_open[2].abs() < 1e-3, "open n1.z={}", n1_open[2]);

        // Closed pose keeps the folded position [20, 5, 80] and bind normal [+1, 0, 0].
        let v1_closed = closed_mesh.vertices[1].position;
        assert!((v1_closed[0] - 20.0).abs() < 1e-3);
        assert!((v1_closed[1] - 5.0).abs() < 1e-3);
        assert!((v1_closed[2] - 80.0).abs() < 1e-3);
        assert!((closed_mesh.vertices[1].normal[0] - 1.0).abs() < 1e-3);

        // Posed socket `FX_Player1Projector`: invented rel [0, 20, -8] rotated +90 deg Z -> [-20, 0, -8]
        // plus bone [15, 35, 150] + 0.6 X proud offset -> [-4.4, 35.0, 142.0].
        let p0 = anchors.projectors[0];
        assert!((p0[0] - (-4.4)).abs() < 1e-2, "p0={p0:?}");
        assert!((p0[1] - 35.0).abs() < 1e-2, "p0={p0:?}");
        assert!((p0[2] - 142.0).abs() < 1e-2, "p0={p0:?}");

        // Posed socket `FX_DataOrb`: Antenna3 [12, 0, 240] + [0, 0, 14] -> [12, 0, 254.0].
        let orb = anchors.data_orb;
        assert!((orb[0] - 12.0).abs() < 1e-2);
        assert!((orb[2] - 254.0).abs() < 1e-2);

        // Without EyeLid bone, floating banner falls back to Antenna3 + [0, 0, 28] -> Z = 268.
        assert!((anchors.holo_banner[2] - 268.0).abs() < 1e-2);
    }

    #[test]
    fn mati_three_stop_paint_and_comp_mask_composite_distinct_zones() {
        let make_vec_entry = |name: &str, rgb: [f32; 3]| PropValue::Struct {
            ty: "VectorParameterValue".to_string(),
            start: 0,
            fields: vec![
                PropEntry::new("ParameterName", 0, PropValue::Name(name.to_string()), None),
                PropEntry::new(
                    "ParameterValue",
                    0,
                    PropValue::Struct {
                        ty: "LinearColor".to_string(),
                        start: 0,
                        fields: vec![
                            PropEntry::new("R", 0, PropValue::Float(rgb[0]), None),
                            PropEntry::new("G", 0, PropValue::Float(rgb[1]), None),
                            PropEntry::new("B", 0, PropValue::Float(rgb[2]), None),
                            PropEntry::new("A", 0, PropValue::Float(1.0), None),
                        ],
                    },
                    None,
                ),
            ],
        };

        let entries = vec![PropEntry::new(
            "VectorParameterValues",
            0,
            PropValue::Array(vec![
                make_vec_entry("p_AColorShadow", [0.10, 0.15, 0.30]),
                make_vec_entry("p_AColorMidtone", [1.20, 0.90, 0.10]),
                make_vec_entry("p_AColorHilight", [2.20, 1.50, 0.20]),
                make_vec_entry("p_BColorShadow", [0.30, 0.30, 0.35]),
                make_vec_entry("p_BColorMidtone", [0.80, 0.85, 0.95]),
                make_vec_entry("p_BColorHilight", [1.40, 1.45, 1.55]),
            ]),
            None,
        )];
        let params = parse_station_paint_params(&entries).expect("must parse 6 vector params");
        assert!((params.zone_a.hilight[0] - 2.20).abs() < 1e-4, "must preserve HDR > 1.0 paint");

        // 4x1 synthetic diffuse (mid-grey [140, 140, 140]) + 4x1 two-half comp:
        // Left half (x=0,1): light map -> pixel 0 has high=255, pixel 1 has low=0.
        // Right half (x=2,3): zone masks -> x=0,1 map to zone pixel 2 (Zone A=255), x=2,3 map to zone pixel 3 (Zone B=255 or unmasked).
        let mut diff = rgba_texture_asset(
            "synth_diff",
            4,
            1,
            vec![
                140, 140, 140, 255, // x=0 -> light x=0 (high=255), zone x=2 (Zone A)
                140, 140, 140, 255, // x=1 -> light x=0 (high=255), zone x=2 (Zone A)
                140, 140, 140, 255, // x=2 -> light x=1 (neutral), zone x=3 (unmasked)
                140, 140, 140, 255, // x=3 -> light x=1 (neutral), zone x=3 (unmasked)
            ],
        );
        let comp = rgba_texture_asset(
            "synth_comp",
            4,
            1,
            vec![
                255, 0, 0, 255, // light x=0: full highlight, zero shadow
                0, 0, 0, 255,   // light x=1: midtone
                255, 0, 0, 255, // zone x=2: Zone A = 1.0 (yellow)
                0, 0, 0, 255,   // zone x=3: unmasked (stays raw grey 140)
            ],
        );

        composite_station_paint(&mut diff, &comp, &params);
        let px = &diff.mips[0].rgba;
        // Pixel 0 (Zone A yellow highlight): R > G >> B!
        assert!(px[0] > px[1] && px[1] > px[2] + 60, "Zone A must turn Hyperion yellow: {:?}", &px[0..4]);
        // Pixel 2 (unmasked): untouched grey [140, 140, 140].
        assert_eq!(&px[8..11], &[140, 140, 140], "unmasked steel pixel must stay untouched");

        // Mismatched/empty dimension-matched comp mip must fall back cleanly to valid best_mip(comp),
        // and 0x0 diffuse mips must not panic.
        let mut diff_fb = rgba_texture_asset("synth_diff_fb", 4, 1, vec![140, 140, 140, 255].repeat(4));
        let mut zero_mip = diff_fb.mips[0].clone();
        zero_mip.width = 0;
        zero_mip.height = 0;
        zero_mip.rgba.clear();
        diff_fb.mips.push(zero_mip);

        let mut comp_fb = rgba_texture_asset("synth_comp_fb", 4, 1, Vec::new());
        let valid_small = rgba_texture_asset(
            "synth_comp_small",
            2,
            1,
            vec![255, 0, 0, 255, 255, 0, 0, 255],
        );
        comp_fb.mips.push(valid_small.mips[0].clone());
        composite_station_paint(&mut diff_fb, &comp_fb, &params);
        let fb_px = &diff_fb.mips[0].rgba;
        assert!(fb_px[0] > fb_px[1] && fb_px[1] > fb_px[2] + 60, "empty matching mip must fall back to best_mip: {:?}", &fb_px[0..4]);
    }

    #[test]
    fn procedural_hologram_sign_and_lens_textures_have_clean_alpha() {
        assert_eq!(map_display_name("AlphaOutpost_P"), "Alpha Outpost");
        assert_eq!(map_display_name("BetaRidge_Dynamic"), "Beta Ridge");
        assert_eq!(map_display_name("TestTown_P"), "Test Town");
        assert_eq!(map_display_name("Synthetic"), "Synthetic");
        // Multi-byte UTF-8, empty, underscore-only, and long (>24 chars) names must never panic.
        assert!(!map_display_name("日本語").is_empty());
        assert_eq!(map_display_name(""), "Fast Travel");
        assert_eq!(map_display_name("___  ---"), "Fast Travel");
        let long_label = map_display_name("VeryLongSyntheticOutpostRegionName_P");
        assert!(!long_label.is_empty());
        let long_sign = rasterize_holo_banner_texture("test_long_sign", &long_label);
        assert_eq!(best_mip(&long_sign).map(|m| (m.width, m.height)), Some((512, 128)));
        // NaN banner width must produce finite geometry.
        let nan_banner = build_holo_banner_mesh(&StationVisualAnchors::default(), f32::NAN);
        assert!(nan_banner.vertices.iter().all(|v| v.position.iter().all(|c| c.is_finite())));

        let sign = rasterize_holo_banner_texture("test_sign", "TestTown");
        let mip = best_mip(&sign).expect("sign mip");
        assert_eq!((mip.width, mip.height), (512, 128));
        let alphas: Vec<u8> = mip.rgba.chunks_exact(4).map(|c| c[3]).collect();
        let transparent_px = alphas.iter().filter(|&&a| a == 0).count();
        let lit_px = alphas.iter().filter(|&&a| a > 180).count();
        assert!(transparent_px > alphas.len() / 2, "sign background must be transparent (no opaque box)");
        assert!(lit_px > 500, "sign lettering must rasterize crisp glowing pixels, got {lit_px}");
        // Corner pixel must be fully transparent so renderer's opaque-translucent skip never triggers.
        assert_eq!(mip.rgba[3], 0);

        let lens = build_projector_lens_texture("test_lens");
        let lmip = best_mip(&lens).unwrap();
        assert_eq!(lmip.rgba[3], 0, "lens corner must be transparent");
        let center_off = ((32 * 64 + 32) * 4) as usize;
        assert!(lmip.rgba[center_off + 3] > 200, "lens center must glow brightly");

        let beam = build_data_beam_texture("test_beam");
        let bmip = best_mip(&beam).unwrap();
        assert!(bmip.rgba[3] < 10, "beam top must fade cleanly to transparent");

        let pad = build_console_pad_texture("test_pad");
        let pmip = best_mip(&pad).unwrap();
        assert_eq!(pmip.rgba[3], 0, "console pad corner must be transparent");
        let pcenter = ((64 * 128 + 64) * 4) as usize;
        assert!(pmip.rgba[pcenter + 1] > pmip.rgba[pcenter], "console pad must glow green");
    }

    #[test]
    fn round_robin_exit_points_starts_at_exit_1_and_wraps() {
        let station = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.SynthFastTravel_0",
            TravelStationKind::FastTravel,
            [180.0, 120.0, 0.0],
            Rotator::new(0, 16384, 0),
            sample_exits(),
        )
        .unwrap();
        let mut state = FastTravelStationsState::from_stations(vec![station]);

        assert_eq!(
            state.initial_spawn_exit_point(),
            Some(([100.0, 200.0, 50.0], 90.0))
        );
        assert_eq!(state.respawn_exit_cursor(), 1);

        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([270.0, 200.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([20.0, 280.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([360.0, 280.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([100.0, 200.0, 50.0], 90.0))
        );
        assert_eq!(
            state.next_respawn_exit_point(),
            Some(([270.0, 200.0, 50.0], 90.0))
        );
    }

    #[test]
    fn round_robin_handles_single_or_empty_exit_points() {
        let single = PlacedTravelStation::synthetic(
            "Single_0",
            TravelStationKind::FastTravel,
            [0.0, 0.0, 0.0],
            Rotator::default(),
            vec![StationExitPoint::new(
                "OnlyExit",
                [10.0, 20.0, 30.0],
                Rotator::new(0, 0, 0),
            )],
        )
        .unwrap();
        let mut s1 = FastTravelStationsState::from_stations(vec![single]);
        assert_eq!(s1.respawn_exit_cursor(), 0);
        assert_eq!(
            s1.next_respawn_exit_point(),
            Some(([10.0, 20.0, 30.0], 0.0))
        );
        assert_eq!(
            s1.next_respawn_exit_point(),
            Some(([10.0, 20.0, 30.0], 0.0))
        );

        let mut empty = FastTravelStationsState::empty();
        assert_eq!(empty.next_respawn_exit_point(), None);
        assert_eq!(empty.initial_spawn_exit_point(), None);
    }

    #[test]
    fn aimed_station_checks_range_direction_kind_and_non_finite_guards() {
        let ft = PlacedTravelStation::synthetic(
            "FastTravel_0",
            TravelStationKind::FastTravel,
            [500.0, 0.0, 0.0],
            Rotator::default(),
            sample_exits(),
        )
        .unwrap();
        let cp = PlacedTravelStation::synthetic(
            "Checkpoint_0",
            TravelStationKind::ResurrectCheckpoint,
            [350.0, 0.0, 0.0],
            Rotator::default(),
            Vec::new(),
        )
        .unwrap();
        let state = FastTravelStationsState::from_stations(vec![cp, ft]);

        assert_eq!(
            state.primary_fast_travel().map(|s| s.path.as_str()),
            Some("FastTravel_0")
        );

        let aimed = state
            .aimed_station([300.0, 0.0, 100.0], [1.0, 0.0, 0.0])
            .expect("should aim at FastTravel_0");
        assert_eq!(aimed.path, "FastTravel_0");
        assert_eq!(aimed.prompt_text(), FAST_TRAVEL_PROMPT);

        assert!(state.aimed_station([300.0, 0.0, 100.0], [-1.0, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([-100.0, 0.0, 100.0], [1.0, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([300.0, 0.0, 100.0], [f32::INFINITY, 0.0, 0.0]).is_none());
        assert!(state.aimed_station([300.0, 0.0, 100.0], [0.0, 0.0, 0.0]).is_none());
    }

    #[test]
    fn append_to_draw_plan_distinct_poses_materials_translucent_holos_and_brushes() {
        let ft = PlacedTravelStation::synthetic(
            "FastTravel_0",
            TravelStationKind::FastTravel,
            [1000.0, 500.0, 100.0],
            Rotator::new(0, 16384, 0),
            sample_exits(),
        )
        .unwrap();
        let cp = PlacedTravelStation::synthetic(
            "Checkpoint_0",
            TravelStationKind::ResurrectCheckpoint,
            [-200.0, -300.0, 0.0],
            Rotator::default(),
            Vec::new(),
        )
        .unwrap();

        let (native, skel, open_pose, closed_pose) = synthetic_rigged_station();
        let (open_mesh, open_positions, section_slots) =
            build_posed_mesh("Synth:Open", &native, Some(&skel), Some(&open_pose)).expect("open");
        let (closed_mesh, _, _) =
            build_posed_mesh("Synth:Closed", &native, Some(&skel), Some(&closed_pose)).expect("closed");
        let anchors = extract_station_anchors(&native, &skel, &open_pose, &open_positions);

        let mut texs = DetMap::new();
        texs.insert(
            FastTravelStationsState::fast_travel_diffuse_key(),
            rgba_texture_asset("ft", 2, 2, [220u8, 180, 40, 255].repeat(4)),
        );
        texs.insert(
            FastTravelStationsState::checkpoint_diffuse_key(),
            rgba_texture_asset("cp", 2, 2, [200u8, 100, 30, 255].repeat(4)),
        );
        let stations = vec![ft, cp];
        populate_procedural_hologram_textures(&stations, &mut texs);

        let mut state = FastTravelStationsState::from_stations(stations)
            .with_mesh_and_textures(open_mesh, section_slots, texs);
        state.checkpoint_mesh = Some(closed_mesh);
        state.anchors = anchors;
        state.has_distinct_checkpoint_material = true;

        // 2 stations, 3 verts, 1 tri, 6 textures (ft_diff, cp_diff, lens, beam, pad, holo_sign_synthetic).
        assert_eq!(state.counts(), (2, 3, 1, 6));
        assert_eq!(state.rgba_textures().len(), 6);

        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        state.append_to_draw_plan(&mut plan);

        // 4 meshes: open pedestal, closed checkpoint pedestal, 3-section holo mesh, banner mesh.
        assert_eq!(plan.meshes.len(), 4);
        // 6 slots: FastTravel, Checkpoint, lens, beam, console pad, banner.
        assert_eq!(plan.slots.len(), 6);
        // 6 batches: 2 opaque pedestals + 3 holo sections + 1 banner quad (all translucent).
        assert_eq!(plan.batches.len(), 6);
        assert_eq!(plan.stats.blend_count(Blend::Opaque), 2);
        assert_eq!(plan.stats.blend_count(Blend::Translucent), 4);
        assert_eq!(plan.stats.blend_count(Blend::Additive), 0);

        // FastTravel and Checkpoint must use distinct mesh indices AND distinct material slots/textures.
        assert_ne!(plan.batches[0].key.mesh, plan.batches[1].key.mesh);
        assert_ne!(plan.batches[0].key.material, plan.batches[1].key.material);
        assert_eq!(
            plan.slots[0].diffuse[0].path,
            FastTravelStationsState::fast_travel_diffuse_key()
        );
        assert_eq!(
            plan.slots[1].diffuse[0].path,
            FastTravelStationsState::checkpoint_diffuse_key()
        );

        // Hologram markers: 4 projectors + 1 eye + 1 data orb + 1 data beam + 1 console pad + 1 banner = 9.
        let m0 = state.hologram_markers(0.0);
        let m1 = state.hologram_markers(1.0);
        let m_nan = state.hologram_markers(f32::NAN);
        assert_eq!(m0.len(), 9);
        assert_eq!(m1.len(), 9);
        assert_eq!(m_nan.len(), 9);
        assert!(m_nan.iter().all(|m| m.position.iter().all(|c| c.is_finite())));
        assert!(m0.iter().all(|m| !matches!(
            m.kind,
            HologramPartKind::PlanetOrb | HologramPartKind::OrbitingMoon | HologramPartKind::HoloRing
        )));
        assert_ne!(
            m0.last().unwrap().position,
            m1.last().unwrap().position,
            "floating banner must gently bob over time"
        );

        // Collision brushes: 1 triangle * 2 stations = 2 brushes.
        let brushes = state.collision_brushes(99);
        assert_eq!(brushes.len(), 2);
        assert!(brushes.iter().all(|b| b.source == 99));
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Sanctuary_P.upk packages"]
    fn real_install_loads_sanctuary_fast_travel_station_and_checkpoints() {
        use std::path::PathBuf;
        use ow_assets::movement::sanctuary;

        let cooked = std::env::var_os("OPENWILLOW_BL2")
            .map(|r| PathBuf::from(r).join("WillowGame").join("CookedPCConsole"))
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 CookedPCConsole not found");

        let mut loaded = sanctuary::load_for_play_at(&cooked, "Sanctuary_P", None).unwrap();
        let mut state = FastTravelStationsState::load_from_scene(
            &loaded.scene,
            &mut loaded.defs,
            &mut loaded.space,
        )
        .expect("FastTravelStationsState::load_from_scene must succeed on Sanctuary_P");

        let ft = state
            .primary_fast_travel()
            .expect("Sanctuary_P must contain FastTravelStation_0");
        assert_eq!(ft.path, "TheWorld.PersistentLevel.FastTravelStation_0");
        assert_eq!(ft.rotation.yaw, 16384);
        assert_eq!(ft.exit_points.len(), 4, "FastTravelStation_0 must have 4 exit points");
        assert_eq!(ft.prompt_text(), FAST_TRAVEL_PROMPT);
        let ft_loc = ft.location;

        assert!(
            state
                .stations()
                .iter()
                .any(|s| s.path == "TheWorld.PersistentLevel.ResurrectTravelStation_0"),
            "Sanctuary_P must contain ResurrectTravelStation_0"
        );

        // Open FastTravel mesh must be deployed much wider and taller than the closed checkpoint mesh.
        let open_mesh = state.mesh().expect("open Skel_FastTravel mesh must decode");
        let closed_mesh = state
            .checkpoint_mesh()
            .expect("closed Skel_FastTravel mesh must decode");
        let open_aabb = Aabb::from_points(
            &open_mesh.vertices.iter().map(|v| v.position).collect::<Vec<_>>(),
        )
        .unwrap();
        let closed_aabb = Aabb::from_points(
            &closed_mesh.vertices.iter().map(|v| v.position).collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(
            (open_aabb.max[1] - open_aabb.min[1]) > (closed_aabb.max[1] - closed_aabb.min[1]) * 2.0,
            "open pose wings must splay >2x wider than closed pose: open={open_aabb:?} closed={closed_aabb:?}"
        );
        assert!(
            open_aabb.max[2] > closed_aabb.max[2] + 100.0,
            "open pose must extend taller than closed pose"
        );

        // Distinct painted textures + procedural hologram textures must be loaded.
        let ft_key = FastTravelStationsState::fast_travel_diffuse_key();
        let cp_key = FastTravelStationsState::checkpoint_diffuse_key();
        let sign_key = FastTravelStationsState::holo_sign_texture_key("Sanctuary");
        let ft_tex = state.textures().get(&ft_key).expect("Mati_FastTravel texture");
        let cp_tex = state.textures().get(&cp_key).expect("Mati_Checkpoint texture");
        assert_ne!(
            ft_tex.mips[0].rgba, cp_tex.mips[0].rgba,
            "FastTravel yellow/steel paint and Checkpoint orange/bronze paint must differ"
        );
        assert!(state.textures().contains_key(&sign_key), "Sanctuary holo banner must exist");

        // Verify round-robin exit points and aim targeting.
        let (init_loc, init_yaw) = state.initial_spawn_exit_point().unwrap();
        let (r1_loc, r1_yaw) = state.next_respawn_exit_point().unwrap();
        assert!((init_yaw - 90.0).abs() < 0.5);
        assert!((r1_yaw - 90.0).abs() < 0.5);
        assert!((r1_loc[0] - init_loc[0]).abs() > 100.0);

        let eye = [ft_loc[0], ft_loc[1] + 157.0, ft_loc[2] + 82.0];
        let aimed = state
            .aimed_station(eye, [0.0, -1.0, 0.0])
            .expect("aiming at FastTravelStation_0 from front must hit");
        assert_eq!(aimed.path, "TheWorld.PersistentLevel.FastTravelStation_0");

        let mut plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: PlanStats::default(),
        };
        state.append_to_draw_plan(&mut plan);
        assert_eq!(plan.meshes.len(), 4);
        assert!(!plan.batches.is_empty());
        assert!(!state.collision_brushes(0).is_empty());
    }

    fn make_synthetic_travel_defs_package() -> Vec<u8> {
        use ow_package::testkit::{Export, PackageBuilder};

        let mut b = PackageBuilder::new_empty();
        let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
        let ft_def_cls = b.add_import("Core", "Class", core_pkg, "FastTravelStationDefinition");
        let pkg_cls = b.add_import("Core", "Class", 0, "Package");
        let root_group = b.add_export(pkg_cls, "SynthFastTravel", vec![0u8; 4]);

        // Export 1: real-style StationLevelName (NameProperty) + StationDisplayName + bInitiallyActive=true.
        let mut p1 = vec![0u8; 4];
        p1.extend_from_slice(&b.name_tag("StationLevelName", "alphaoutpost_p"));
        p1.extend_from_slice(&b.str_tag("StationDisplayName", "Alpha Outpost"));
        p1.extend_from_slice(&b.bool_tag("bInitiallyActive", true));
        p1.extend_from_slice(&b.none());
        let mut e1 = Export::new(ft_def_cls, "AlphaStation", p1);
        e1.outer = root_group;
        b.add_export_with(e1);

        // Export 2: LevelName (StrProperty) + OutpostDisplayName + bInitiallyActive=false.
        let mut p2 = vec![0u8; 4];
        p2.extend_from_slice(&b.str_tag("LevelName", "BetaRidge_P.upk"));
        p2.extend_from_slice(&b.str_tag("OutpostDisplayName", "Beta Ridge"));
        p2.extend_from_slice(&b.bool_tag("bInitiallyActive", false));
        p2.extend_from_slice(&b.none());
        let mut e2 = Export::new(ft_def_cls, "BetaStation", p2);
        e2.outer = root_group;
        b.add_export_with(e2);

        // Export 3: send-only station (extracted with send_only=true, excluded from normal destination discovery).
        let mut p3 = vec![0u8; 4];
        p3.extend_from_slice(&b.name_tag("StationLevelName", "GammaExit_P"));
        p3.extend_from_slice(&b.str_tag("StationDisplayName", "Gamma Exit"));
        p3.extend_from_slice(&b.bool_tag("bSendOnly", true));
        p3.extend_from_slice(&b.none());
        let mut e3 = Export::new(ft_def_cls, "GammaOneWay", p3);
        e3.outer = root_group;
        b.add_export_with(e3);

        // Export 4: unsafe traversal LevelName must be skipped cleanly.
        let mut p4 = vec![0u8; 4];
        p4.extend_from_slice(&b.str_tag("LevelName", "../EvilMap_P"));
        p4.extend_from_slice(&b.str_tag("StationDisplayName", "Evil"));
        p4.extend_from_slice(&b.none());
        let mut e4 = Export::new(ft_def_cls, "BadStation", p4);
        e4.outer = root_group;
        b.add_export_with(e4);

        b.build()
    }

    #[test]
    fn extract_travel_definitions_from_synthetic_package_reads_props_and_filters_unsafe() {
        let bytes = make_synthetic_travel_defs_package();
        let pkg = Package::from_decoded(PathBuf::new(), "SynthStartup".to_string(), bytes)
            .expect("synthetic travel-def package must parse");

        let defs = extract_travel_definitions_from_package(&pkg);
        assert_eq!(defs.len(), 3, "unsafe traversal export must be skipped");

        assert_eq!(defs[0].station_id, "AlphaStation");
        assert_eq!(defs[0].export_path, "SynthFastTravel.AlphaStation");
        assert_eq!(defs[0].level_name, "alphaoutpost_P");
        assert_eq!(defs[0].display_name, "Alpha Outpost");
        assert!(defs[0].initially_active);
        assert!(!defs[0].send_only);

        assert_eq!(defs[1].station_id, "BetaStation");
        assert_eq!(defs[1].level_name, "BetaRidge_P");
        assert_eq!(defs[1].display_name, "Beta Ridge");
        assert!(!defs[1].initially_active);
        assert!(!defs[1].send_only);

        assert_eq!(defs[2].station_id, "GammaOneWay");
        assert_eq!(defs[2].level_name, "GammaExit_P");
        assert_eq!(defs[2].display_name, "Gamma Exit");
        assert!(defs[2].send_only);
    }

    #[test]
    fn resolve_and_plan_fast_travel_handles_same_map_cross_map_missing_traversal_and_utf8() {
        let uniq = format!(
            "ow_fast_travel_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&dir).expect("create synthetic cooked_dir");

        // Write synthetic Startup.upk + synthetic installed map .upk files.
        std::fs::write(dir.join("Startup.upk"), make_synthetic_travel_defs_package())
            .expect("write Startup.upk");
        for map_file in [
            "Sanctuary_P.upk",
            "SouthernShelf_P.upk",
            "Ice_P.upk",
            "Glacial_P.upk",
            "AlphaOutpost_P.upk",
            "GammaExit_P.upk",
            "DeltaExtra_P.upk",
        ] {
            std::fs::write(dir.join(map_file), b"SYNTH_UPK").expect("write synth map");
        }

        // 1. Normalization & case-insensitive _P / .upk handling (with and without cooked_dir).
        let norm_sanc = resolve_travel_map_package("sanctuary_p.UPK", "", Some(&dir))
            .expect("sanctuary_p.UPK must resolve");
        assert_eq!(norm_sanc.map_package_name, "Sanctuary_P");
        assert_eq!(norm_sanc.station_id, "sanctuary");
        assert!(norm_sanc.installed);
        assert_eq!(norm_sanc.upk_path, Some(dir.join("Sanctuary_P.upk")));

        let norm_none = resolve_travel_map_package("GD_FastTravelStations.ThreeHornsDivide", "ThreeHornsDivide", None)
            .expect("ThreeHornsDivide alias must resolve without cooked_dir");
        assert_eq!(norm_none.map_package_name, "Ice_P");
        assert_eq!(norm_none.station_id, "ThreeHornsDivide");
        assert!(!norm_none.installed);
        assert!(norm_none.upk_path.is_none());

        let norm_ws = resolve_travel_map_package("WindshearWaste", "WindshearWaste", Some(&dir))
            .expect("WindshearWaste must resolve to Glacial_P");
        assert_eq!(norm_ws.map_package_name, "Glacial_P");
        assert!(norm_ws.installed);

        // Explicit `_P` stem not in the alias map keeps its explicit stem without rewriting.
        let explicit = resolve_travel_map_package("IceEast_P", "", None).expect("IceEast_P");
        assert_eq!(explicit.map_package_name, "IceEast_P");

        // Multi-byte UTF-8 and empty inputs must never panic and must reject cleanly.
        assert!(resolve_travel_map_package("日本語", "日本語", Some(&dir)).is_none());
        assert!(resolve_travel_map_package("日本語_P.upk", "", None).is_none());
        assert!(resolve_travel_map_package("", "", Some(&dir)).is_none());

        // 2. Same-map warp plan (preserves in-Sanctuary fast travel).
        let same = plan_fast_travel_transition(
            "Sanctuary_P",
            "GD_FastTravelStations.Sanctuary",
            "Sanctuary",
            &dir,
        )
        .expect("same-map Sanctuary transition must succeed");
        assert!(same.is_same_map);
        assert_eq!(same.target_map_name, "Sanctuary_P");
        assert_eq!(same.target_station_id, "Sanctuary");

        // 3. Valid installed cross-map plan.
        let cross = plan_fast_travel_transition(
            "Sanctuary",
            "GD_FastTravelStations.SouthernShelf",
            "SouthernShelf",
            &dir,
        )
        .expect("installed SouthernShelf_P transition must succeed");
        assert!(!cross.is_same_map);
        assert_eq!(cross.target_map_name, "SouthernShelf_P");
        assert_eq!(cross.target_station_id, "SouthernShelf");
        assert_eq!(cross.target_display_name, "Southern Shelf");
        assert_eq!(cross.target_upk_path, dir.join("SouthernShelf_P.upk"));

        // 4. Missing .upk refusal.
        let missing = plan_fast_travel_transition(
            "Sanctuary_P",
            "GD_FastTravelStations.TundraExpress",
            "TundraExpress",
            &dir,
        );
        assert!(
            missing.is_err(),
            "missing TundraExpress_P.upk must be refused: {missing:?}"
        );

        // 5. Strict path-traversal & unsafe character rejection.
        for bad in [
            "../evil",
            "..\\evil",
            "sub/Sanctuary_P",
            "sub\\Sanctuary_P",
            "Sanctuary\0_P",
            "C:Sanctuary_P",
            "..",
            "",
        ] {
            assert!(
                resolve_travel_map_package(bad, "", Some(&dir)).is_none(),
                "resolve must reject unsafe location_id={bad:?}"
            );
            assert!(
                plan_fast_travel_transition("Sanctuary_P", bad, "", &dir).is_err(),
                "plan must reject unsafe location_id={bad:?}"
            );
            assert!(
                plan_fast_travel_transition("Sanctuary_P", "Sanctuary", bad, &dir).is_err()
                    || bad.is_empty(),
                "plan must reject unsafe outpost_name={bad:?}"
            );
            assert!(
                plan_fast_travel_transition(bad, "Sanctuary", "Sanctuary", &dir).is_err(),
                "plan must reject unsafe current_map={bad:?}"
            );
        }

        // 6. Deterministic discovery combines Startup.upk definitions + remaining *_P.upk files,
        //    excludes send_only stations (`GammaOneWay`) and missing maps (`BetaRidge_P`), and
        //    marks `current_map` accurately.
        let discovered_a = discover_installed_travel_destinations(&dir, "Sanctuary_P");
        let discovered_b = discover_installed_travel_destinations(&dir, "sanctuary");
        assert_eq!(discovered_a, discovered_b, "discovery must be 100% deterministic");

        // AlphaStation from Startup.upk resolved case-insensitively to AlphaOutpost_P.upk.
        let alpha = discovered_a
            .iter()
            .find(|d| d.station_id == "AlphaStation")
            .expect("AlphaStation from Startup.upk must be discovered");
        assert_eq!(alpha.display_name, "Alpha Outpost");
        assert_eq!(alpha.map_package_name, "AlphaOutpost_P");
        assert!(alpha.installed);
        assert!(!alpha.is_current_map);

        // BetaStation has no BetaRidge_P.upk on disk -> excluded.
        assert!(
            discovered_a.iter().all(|d| d.station_id != "BetaStation"),
            "uninstalled map must not be reported as installed"
        );
        // GammaOneWay is bSendOnly=true -> excluded as a Startup def, though GammaExit_P.upk exists as raw *_P.
        assert!(
            discovered_a.iter().all(|d| d.station_id != "GammaOneWay"),
            "send_only Startup definition must be excluded"
        );
        // Sanctuary_P is marked is_current_map=true; DeltaExtra_P is discovered from disk scan.
        let sanc = discovered_a
            .iter()
            .find(|d| d.map_package_name == "Sanctuary_P")
            .expect("Sanctuary_P must be discovered");
        assert!(sanc.is_current_map);
        assert!(
            discovered_a
                .iter()
                .any(|d| d.map_package_name == "DeltaExtra_P" && d.display_name == "Delta Extra")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn map_zone_profiles_cover_major_bl2_maps_case_insensitively_with_safe_fallback() {
        let cases: &[(&str, &str, &str, MapBiomeKind, bool, bool)] = &[
            ("Glacial_P", "Glacial_P", "Windshear Waste", MapBiomeKind::GlacialSnow, false, true),
            ("glacial_p.upk", "Glacial_P", "Windshear Waste", MapBiomeKind::GlacialSnow, false, true),
            ("SouthernShelf_P", "SouthernShelf_P", "Southern Shelf", MapBiomeKind::GlacialSnow, false, true),
            ("Cove_P", "Cove_P", "Southern Shelf Bay", MapBiomeKind::GlacialSnow, false, true),
            ("IceEast_P", "Ice_P", "Three Horns Divide", MapBiomeKind::GlacialSnow, false, true),
            ("Ice_P", "Ice_P", "Three Horns Divide", MapBiomeKind::GlacialSnow, false, true),
            ("IceWest_P", "Frost_P", "Three Horns Valley", MapBiomeKind::GlacialSnow, false, true),
            ("Frost_P", "Frost_P", "Three Horns Valley", MapBiomeKind::GlacialSnow, false, true),
            ("IceCanyon_P", "IceCanyon_P", "Frostburn Canyon", MapBiomeKind::CaveFacility, false, true),
            ("Dam_P", "Dam_P", "Bloodshot Stronghold", MapBiomeKind::Industrial, false, true),
            ("TundraExpress_P", "TundraExpress_P", "Tundra Express", MapBiomeKind::Tundra, false, true),
            ("Interlude_P", "Interlude_P", "The Dust", MapBiomeKind::AridBadlands, false, true),
            ("Sanctuary_P", "Sanctuary_P", "Sanctuary", MapBiomeKind::SanctuaryHub, true, false),
            ("GD_FastTravelStations.sanctuary", "Sanctuary_P", "Sanctuary", MapBiomeKind::SanctuaryHub, true, false),
            ("Menumap", "Menumap", "Main Menu", MapBiomeKind::FrontEnd, true, false),
            ("MENUMAP.UPK", "Menumap", "Main Menu", MapBiomeKind::FrontEnd, true, false),
            ("FakeEntry", "Menumap", "Main Menu", MapBiomeKind::FrontEnd, true, false),
        ];

        for &(input, exp_stem, exp_display, exp_biome, exp_safe, exp_has_enemy) in cases {
            let profile = map_zone_profile_for(input);
            assert_eq!(profile.map_stem, exp_stem, "input={input}");
            assert_eq!(profile.display_name, exp_display, "input={input}");
            assert_eq!(profile.biome, exp_biome, "input={input}");
            assert_eq!(profile.is_safe_hub, exp_safe, "input={input}");
            assert_eq!(
                profile.default_enemy_archetype_hint.is_some(),
                exp_has_enemy,
                "input={input}"
            );
            assert!(!profile.default_music_track_hint.is_empty(), "input={input}");
            assert!(profile.recommended_level >= 1, "input={input}");
            assert!(is_known_map_zone(input), "expected known map zone for {input}");
        }

        // Subtitles format cleanly for safe hub, menu, and combat maps.
        assert!(map_zone_profile_for("Sanctuary_P").subtitle().contains("Safe Hub"));
        assert!(map_zone_profile_for("Menumap").subtitle().contains("Menu"));
        assert!(map_zone_profile_for("SouthernShelf_P").subtitle().contains("Lv."));

        // Story order ranks earlier campaign maps before later ones.
        assert!(map_story_order_rank("Glacial_P") < map_story_order_rank("SouthernShelf_P"));
        assert!(map_story_order_rank("SouthernShelf_P") < map_story_order_rank("Sanctuary_P"));
        assert!(map_story_order_rank("Sanctuary_P") < map_story_order_rank("Dam_P"));
        assert!(map_story_order_rank("Dam_P") < map_story_order_rank("Interlude_P"));
        assert_eq!(map_story_order_rank("SynthUnknown_P"), u16::MAX);

        // Safe generic fallback on unknown, empty, whitespace, and UTF-8 inputs.
        let custom = map_zone_profile_for("SynthValley_P");
        assert!(!is_known_map_zone("SynthValley_P"));
        assert_eq!(custom.map_stem, "SynthValley_P");
        assert_eq!(custom.display_name, "Synth Valley");
        assert!(!custom.is_safe_hub);
        assert!(custom.default_enemy_archetype_hint.is_some());

        let empty = map_zone_profile_for("   ");
        assert_eq!(empty.map_stem, "Unknown");
        assert_eq!(empty.display_name, "Unknown Zone");

        let utf8 = map_zone_profile_for("日本語マップ");
        assert_eq!(utf8.map_stem, "Unknown");
        assert!(!utf8.display_name.is_empty());

        // Non-playable menu map detection.
        assert!(is_non_playable_menu_map("Menumap"));
        assert!(is_non_playable_menu_map("menumap_p.upk"));
        assert!(is_non_playable_menu_map("FakeEntry"));
        assert!(is_non_playable_menu_map("FAKEENTRY_P"));
        assert!(!is_non_playable_menu_map("Sanctuary_P"));
        assert!(!is_non_playable_menu_map(""));
    }

    #[test]
    fn fast_travel_warp_state_transitions_alphas_and_nan_guards() {
        let req = MapTransitionRequest {
            target_map_name: "SouthernShelf_P".to_string(),
            target_station_id: "SouthernShelf".to_string(),
            target_display_name: "Southern Shelf".to_string(),
            target_upk_path: PathBuf::from("SouthernShelf_P.upk"),
            is_same_map: false,
        };

        let mut warp = FastTravelWarpState::default();
        assert!(warp.is_idle());
        assert!(!warp.is_active());
        assert!(!warp.is_ready_to_load());
        assert_eq!(warp.tunnel_alpha(), 0.0);
        assert_eq!(warp.arrival_flash_alpha(), 0.0);
        assert!(warp.pending_request().is_none());
        assert!(warp.take_ready_request().is_none());

        // Start warp with 1.0 s duration -> ramps monotonically 0.0 -> 0.5 -> ReadyToLoad (1.0).
        warp.start_warp(req.clone(), 1.0);
        assert!(!warp.is_idle());
        assert!(warp.is_active());
        assert_eq!(warp.tunnel_alpha(), 0.0);
        assert_eq!(warp.arrival_flash_alpha(), 0.0);
        assert_eq!(warp.pending_request(), Some(&req));

        // Non-finite / non-positive dt_s must be ignored cleanly.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.5] {
            warp.advance(bad_dt);
            assert_eq!(warp.tunnel_alpha(), 0.0, "bad dt={bad_dt:?} must not alter warp");
        }

        warp.advance(0.5);
        assert!((warp.tunnel_alpha() - 0.5).abs() < 1e-5);
        assert!(!warp.is_ready_to_load());
        assert!(warp.take_ready_request().is_none());

        // Advance past completion -> ReadyToLoad with clamped alpha 1.0.
        warp.advance(0.6);
        assert!(warp.is_ready_to_load());
        assert_eq!(warp.tunnel_alpha(), 1.0);
        assert_eq!(warp.arrival_flash_alpha(), 0.0);
        assert_eq!(warp.ready_request(), Some(&req));

        // Further advance while ReadyToLoad preserves ReadyToLoad until consumed.
        warp.advance(1.0);
        assert!(warp.is_ready_to_load());
        assert_eq!(warp.take_ready_request(), Some(req.clone()));
        assert!(warp.is_idle());

        // Arrival flash fades smoothly from 1.0 -> 0.5 -> Idle (0.0).
        warp.begin_arrival_flash(0.5);
        assert!(warp.is_active());
        assert_eq!(warp.tunnel_alpha(), 0.0);
        assert!((warp.arrival_flash_alpha() - 1.0).abs() < 1e-5);

        warp.advance(0.25);
        assert!((warp.arrival_flash_alpha() - 0.5).abs() < 1e-5);

        warp.advance(0.25);
        assert!(warp.is_idle());
        assert_eq!(warp.arrival_flash_alpha(), 0.0);

        // Non-finite or non-positive durations fall back to finite defaults cleanly.
        warp.start_warp(req.clone(), f32::NAN);
        assert_eq!(warp.tunnel_alpha(), 0.0);
        warp.advance(DEFAULT_WARP_TUNNEL_IN_SECS * 0.5);
        assert!((warp.tunnel_alpha() - 0.5).abs() < 1e-4);
        warp.cancel();
        assert!(warp.is_idle());

        warp.begin_arrival_flash(-2.0);
        assert!((warp.arrival_flash_alpha() - 1.0).abs() < 1e-5);
        warp.advance(DEFAULT_WARP_ARRIVAL_FLASH_SECS);
        assert!(warp.is_idle());

        // Manually constructed NaN / zero-duration states never return NaN or out-of-range alphas.
        let corrupt_tunnel = FastTravelWarpState::WarpTunnelIn {
            elapsed_s: f32::NAN,
            duration_s: 0.0,
            request: req.clone(),
        };
        assert_eq!(corrupt_tunnel.tunnel_alpha(), 0.0);
        assert!(corrupt_tunnel.tunnel_alpha().is_finite());

        let corrupt_flash = FastTravelWarpState::ArrivalFlash {
            elapsed_s: f32::INFINITY,
            duration_s: f32::NAN,
        };
        assert_eq!(corrupt_flash.arrival_flash_alpha(), 0.0);
        assert!(corrupt_flash.arrival_flash_alpha().is_finite());
    }

    #[test]
    fn discover_installed_travel_destinations_sorted_places_sanctuary_first_and_filters_menus() {
        let uniq = format!(
            "ow_fast_travel_sorted_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let dir = std::env::temp_dir().join(uniq);
        std::fs::create_dir_all(&dir).expect("create synthetic cooked_dir");

        for map_file in [
            "ZebraRidge_P.upk",
            "AlphaBasin_P.upk",
            "Sanctuary_P.upk",
            "Menumap.upk",
            "Menumap_P.upk",
            "FakeEntry.upk",
            "FakeEntry_P.upk",
            "SouthernShelf_P.upk",
            "Glacial_P.upk",
        ] {
            std::fs::write(dir.join(map_file), b"SYNTH_UPK").expect("write synth map");
        }

        let sorted_a = discover_installed_travel_destinations_sorted(&dir);
        let sorted_b = discover_installed_travel_destinations_sorted(&dir);
        assert_eq!(sorted_a, sorted_b, "sorted discovery must be deterministic");

        // Menumap / FakeEntry must be filtered out completely.
        for d in &sorted_a {
            assert!(
                !is_non_playable_menu_map(&d.map_package_name),
                "menu map should have been filtered: {d:?}"
            );
            assert!(
                !is_non_playable_menu_map(&d.station_id),
                "menu station should have been filtered: {d:?}"
            );
        }

        let names: Vec<&str> = sorted_a.iter().map(|d| d.display_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "Sanctuary",
                "Alpha Basin",
                "Glacial",
                "Southern Shelf",
                "Zebra Ridge",
            ],
            "Sanctuary must sort strictly first, followed alphabetically by display name"
        );

        // Missing directory returns empty without panicking.
        let missing = dir.join("does_not_exist");
        assert!(discover_installed_travel_destinations_sorted(&missing).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_discovers_installed_fast_travel_destinations() {
        let cooked = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(|r| PathBuf::from(r).join("WillowGame").join("CookedPCConsole"))
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 CookedPCConsole not found");

        let destinations = discover_installed_travel_destinations(&cooked, "Sanctuary_P");
        let destinations_repeat = discover_installed_travel_destinations(&cooked, "sanctuary_p.upk");
        assert_eq!(
            destinations, destinations_repeat,
            "real-install discovery must be deterministic"
        );

        println!(
            "real_install_discovers_installed_fast_travel_destinations: resolved {} destinations from {}",
            destinations.len(),
            cooked.display()
        );
        for d in &destinations {
            assert!(d.installed, "discovered destination must be installed: {d:?}");
            let upk = d.upk_path.as_ref().expect("upk_path must be Some");
            assert!(upk.is_file(), "upk_path must exist on disk: {}", upk.display());
            println!(
                "  station_id={:<22} display={:<36} map={:<22} current={}",
                d.station_id, d.display_name, d.map_package_name, d.is_current_map
            );
        }

        // Must discover multiple installed base-game maps (Startup.upk + *_P.upk).
        assert!(
            destinations.len() >= 20,
            "expected at least 20 installed destinations, got {}",
            destinations.len()
        );

        // Verify Sanctuary, Southern Shelf, Three Horns Divide, and Windshear Waste (Glacial_P).
        let sanctuary = destinations
            .iter()
            .find(|d| d.map_package_name.eq_ignore_ascii_case("Sanctuary_P"))
            .expect("Sanctuary_P must be discovered");
        assert!(sanctuary.is_current_map, "Sanctuary_P must be marked is_current_map");

        let southern_shelf = destinations
            .iter()
            .find(|d| d.map_package_name.eq_ignore_ascii_case("SouthernShelf_P"))
            .expect("SouthernShelf_P must be discovered");
        assert!(!southern_shelf.is_current_map);

        let three_horns_divide = destinations
            .iter()
            .find(|d| {
                d.map_package_name.eq_ignore_ascii_case("Ice_P")
                    || d.display_name.eq_ignore_ascii_case("Three Horns Divide")
            })
            .expect("Three Horns Divide (Ice_P) must be discovered");
        assert_eq!(three_horns_divide.map_package_name, "Ice_P");

        let windshear_waste = destinations
            .iter()
            .find(|d| d.map_package_name.eq_ignore_ascii_case("Glacial_P"))
            .expect("Windshear Waste / Claptrap's Place (Glacial_P) must be discovered");
        assert_eq!(windshear_waste.map_package_name, "Glacial_P");

        // Verify resolve_travel_map_package & plan_fast_travel_transition on all 4 core destinations.
        let plan_same = plan_fast_travel_transition(
            "Sanctuary_P",
            "GD_FastTravelStations.Sanctuary",
            "Sanctuary",
            &cooked,
        )
        .expect("Sanctuary same-map plan");
        assert!(plan_same.is_same_map);
        assert_eq!(plan_same.target_map_name, "Sanctuary_P");

        for (loc_id, outpost, expected_map) in [
            ("GD_FastTravelStations.SouthernShelf", "SouthernShelf", "SouthernShelf_P"),
            ("GD_FastTravelStations.ThreeHornsDivide", "ThreeHornsDivide", "Ice_P"),
            ("GD_FastTravelStations.WindshearWaste", "WindshearWaste", "Glacial_P"),
        ] {
            let plan = plan_fast_travel_transition("Sanctuary_P", loc_id, outpost, &cooked)
                .unwrap_or_else(|e| panic!("plan for {loc_id} failed: {e}"));
            assert!(!plan.is_same_map);
            assert_eq!(plan.target_map_name, expected_map);
            assert!(plan.target_upk_path.is_file());
        }
    }

    #[test]
    fn opening_campaign_zones_progression_chain_and_invariants() {
        assert_eq!(OPENING_CAMPAIGN_ZONES.len(), 4);

        let winds = &OPENING_CAMPAIGN_ZONES[0];
        let shelf = &OPENING_CAMPAIGN_ZONES[1];
        let divide = &OPENING_CAMPAIGN_ZONES[2];
        let sanctuary = &OPENING_CAMPAIGN_ZONES[3];

        assert_eq!(winds.map_name, "Glacial_P");
        assert_eq!(winds.display_name, "Windshear Waste");
        assert_eq!(winds.recommended_level, 1);
        assert!(winds.is_combat_zone);
        assert!(!winds.supports_vehicles);
        assert!(!winds.has_catch_a_ride());
        assert_eq!(winds.prev_campaign_map, None);
        assert_eq!(winds.next_campaign_map, Some("SouthernShelf_P"));
        assert_eq!(winds.next_zone(), Some(shelf));
        assert_eq!(winds.prev_zone(), None);
        assert!(winds.linked_travel_maps.contains(&"SouthernShelf_P"));

        assert_eq!(shelf.map_name, "SouthernShelf_P");
        assert_eq!(shelf.display_name, "Southern Shelf");
        assert_eq!(shelf.recommended_level, 4);
        assert!(shelf.is_combat_zone);
        assert!(!shelf.supports_vehicles);
        assert_eq!(shelf.prev_campaign_map, Some("Glacial_P"));
        assert_eq!(shelf.next_campaign_map, Some("Ice_P"));
        assert_eq!(shelf.prev_zone(), Some(winds));
        assert_eq!(shelf.next_zone(), Some(divide));
        assert!(shelf.linked_travel_maps.contains(&"Glacial_P"));
        assert!(shelf.linked_travel_maps.contains(&"Ice_P"));
        assert!(shelf.linked_travel_maps.contains(&"Sanctuary_P"));

        assert_eq!(divide.map_name, "Ice_P");
        assert_eq!(divide.display_name, "Three Horns - Divide");
        assert_eq!(divide.recommended_level, 7);
        assert!(divide.is_combat_zone);
        assert!(divide.supports_vehicles);
        assert!(divide.has_catch_a_ride());
        assert_eq!(divide.prev_campaign_map, Some("SouthernShelf_P"));
        assert_eq!(divide.next_campaign_map, Some("Sanctuary_P"));
        assert_eq!(divide.prev_zone(), Some(shelf));
        assert_eq!(divide.next_zone(), Some(sanctuary));
        assert!(divide.linked_travel_maps.contains(&"SouthernShelf_P"));
        assert!(divide.linked_travel_maps.contains(&"Sanctuary_P"));

        assert_eq!(sanctuary.map_name, "Sanctuary_P");
        assert_eq!(sanctuary.display_name, "Sanctuary");
        assert!(!sanctuary.is_combat_zone);
        assert!(!sanctuary.supports_vehicles);
        assert_eq!(sanctuary.prev_campaign_map, Some("Ice_P"));
        assert_eq!(sanctuary.next_campaign_map, None);
        assert_eq!(sanctuary.prev_zone(), Some(divide));
        assert_eq!(sanctuary.next_zone(), None);
        assert!(sanctuary.linked_travel_maps.contains(&"Ice_P"));
        assert!(sanctuary.linked_travel_maps.contains(&"SouthernShelf_P"));
        assert!(sanctuary.linked_travel_maps.contains(&"Glacial_P"));

        // Walk the full chain starting from Windshear Waste to Sanctuary.
        let mut walked = Vec::new();
        let mut cur = campaign_zone_for_map("GlacialIntro_P");
        while let Some(node) = cur {
            walked.push(node.map_name);
            cur = node.next_zone();
        }
        assert_eq!(
            walked,
            vec!["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"]
        );

        // Verify structural invariants on every node.
        let mut seen = DetMap::new();
        for node in OPENING_CAMPAIGN_ZONES {
            assert!(!node.map_name.is_empty());
            assert!(!node.display_name.is_empty());
            assert!(node.recommended_level >= 1);
            assert!(
                node.fallback_spawn_uu.iter().all(|v| v.is_finite()),
                "fallback_spawn_uu must be finite for {}",
                node.map_name
            );
            assert!(
                seen.insert(node.map_name, ()).is_none(),
                "duplicate campaign map_name: {}",
                node.map_name
            );
            for &linked in node.linked_travel_maps {
                assert!(
                    campaign_zone_for_map(linked).is_some(),
                    "linked map '{linked}' on {} must resolve to an opening campaign node",
                    node.map_name
                );
                assert!(is_known_map_zone(linked));
            }
            let atm = node.atmosphere_hint();
            for c in atm
                .ambient_tint
                .into_iter()
                .chain(atm.sun_tint)
                .chain(atm.fog_tint)
                .chain([atm.fog_density, atm.snowfall_intensity])
            {
                assert!(c.is_finite() && (0.0..=1.0).contains(&c));
            }
        }
    }

    #[test]
    fn campaign_zone_for_map_normalizes_case_suffix_and_aliases() {
        let cases: &[(&str, &str)] = &[
            ("Glacial_P", "Glacial_P"),
            ("glacial_p", "Glacial_P"),
            ("GLACIAL_P.UPK", "Glacial_P"),
            ("glacial", "Glacial_P"),
            ("GlacialIntro_P", "Glacial_P"),
            ("glacialintro_p.upk", "Glacial_P"),
            ("GlacialIntro", "Glacial_P"),
            ("WindshearWaste", "Glacial_P"),
            ("WindshearWaste_P", "Glacial_P"),
            ("Windshear Waste", "Glacial_P"),
            ("SouthernShelf_P", "SouthernShelf_P"),
            ("southernshelf", "SouthernShelf_P"),
            ("southernshelf_p.upk", "SouthernShelf_P"),
            ("GD_FastTravelStations.SouthernShelf", "SouthernShelf_P"),
            ("LiarsBerg", "SouthernShelf_P"),
            ("Liar's Berg", "SouthernShelf_P"),
            ("ThreeHornsDivide_P", "Ice_P"),
            ("threehornsdivide", "Ice_P"),
            ("ThreeHornsDivide_p.UPK", "Ice_P"),
            ("Three Horns - Divide", "Ice_P"),
            ("Ice_P", "Ice_P"),
            ("ice", "Ice_P"),
            ("IceEast_P", "Ice_P"),
            ("Sanctuary_P", "Sanctuary_P"),
            ("sanctuary", "Sanctuary_P"),
            ("SANCTUARY_P.UPK", "Sanctuary_P"),
            ("Sanctuary_P.UMAP", "Sanctuary_P"),
            ("Glacial_P.umap", "Glacial_P"),
            ("SouthernShelf_P.umap", "SouthernShelf_P"),
            ("SanctuaryAir", "Sanctuary_P"),
        ];

        for &(input, expected_map) in cases {
            let node = campaign_zone_for_map(input)
                .unwrap_or_else(|| panic!("expected campaign zone for '{input}'"));
            assert_eq!(node.map_name, expected_map, "input={input}");
        }

        // Unknown, empty, suffix-only, and non-ASCII inputs return None cleanly.
        for unknown in ["", "   ", "_P", ".upk", ".umap", "Dam_P", "Menumap", "SynthMap_P", "日本語_P"] {
            assert!(
                campaign_zone_for_map(unknown).is_none(),
                "expected None for '{unknown}'"
            );
        }
    }

    #[test]
    fn resolve_opening_combat_map_probes_temp_dir_case_insensitively() {
        let uniq = format!(
            "ow_opening_combat_map_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        );
        let root = std::env::temp_dir().join(uniq);
        let _ = std::fs::remove_dir_all(&root);

        // Missing directory returns None safely.
        assert_eq!(resolve_opening_combat_map(&root.join("missing")), None);
        assert_eq!(resolve_opening_intro_map(&root.join("missing")), None);

        // Empty directory returns None.
        let dir_empty = root.join("empty");
        std::fs::create_dir_all(&dir_empty).expect("create empty dir");
        assert_eq!(resolve_opening_combat_map(&dir_empty), None);
        assert_eq!(resolve_opening_intro_map(&dir_empty), None);

        // Lowercase glacial_p.upk resolves case-insensitively to "Glacial_P".
        let dir_glacial = root.join("glacial_only");
        std::fs::create_dir_all(&dir_glacial).expect("create glacial dir");
        std::fs::write(dir_glacial.join("glacial_p.upk"), b"SYNTH").expect("write glacial_p.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_glacial).as_deref(),
            Some("Glacial_P")
        );
        assert_eq!(
            resolve_opening_intro_map(&dir_glacial).as_deref(),
            Some("Glacial_P")
        );

        // GlacialIntro_P.upk takes priority over Glacial_P.upk when SouthernShelf_P.upk is absent.
        let dir_intro = root.join("intro_and_glacial");
        std::fs::create_dir_all(&dir_intro).expect("create intro dir");
        std::fs::write(dir_intro.join("Glacial_P.upk"), b"SYNTH").expect("write Glacial_P.upk");
        std::fs::write(dir_intro.join("glacialintro_p.upk"), b"SYNTH")
            .expect("write glacialintro_p.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_intro).as_deref(),
            Some("GlacialIntro_P")
        );
        assert_eq!(
            resolve_opening_intro_map(&dir_intro).as_deref(),
            Some("GlacialIntro_P")
        );

        // When SouthernShelf_P.upk and Glacial_P.upk both exist:
        // - resolve_opening_combat_map picks "SouthernShelf_P"
        // - resolve_opening_intro_map picks "Glacial_P"
        let dir_both = root.join("both");
        std::fs::create_dir_all(&dir_both).expect("create both dir");
        std::fs::write(dir_both.join("southernshelf_p.upk"), b"SYNTH")
            .expect("write southernshelf_p.upk");
        std::fs::write(dir_both.join("Glacial_P.upk"), b"SYNTH").expect("write Glacial_P.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_both).as_deref(),
            Some("SouthernShelf_P")
        );
        assert_eq!(
            resolve_opening_intro_map(&dir_both).as_deref(),
            Some("Glacial_P")
        );

        // A subdirectory mistakenly named SouthernShelf_P.upk is ignored in favor of real file Glacial_P.upk.
        let dir_subdir = root.join("subdir_guard");
        std::fs::create_dir_all(dir_subdir.join("SouthernShelf_P.upk")).expect("create fake dir");
        std::fs::write(dir_subdir.join("Glacial_P.upk"), b"SYNTH").expect("write Glacial_P.upk");
        assert_eq!(
            resolve_opening_combat_map(&dir_subdir).as_deref(),
            Some("Glacial_P")
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn map_zone_profile_invariants_across_opening_zones_and_all_biomes() {
        // Opening zone alias parity on MapZoneProfile.
        let glacial_intro = map_zone_profile_for("GlacialIntro_P");
        assert_eq!(glacial_intro.map_stem, "Glacial_P");
        assert_eq!(glacial_intro.display_name, "Windshear Waste");
        assert_eq!(glacial_intro.biome, MapBiomeKind::GlacialSnow);
        assert!(!glacial_intro.is_safe_hub);
        assert!(!glacial_intro.supports_vehicles);
        assert!(glacial_intro
            .linked_travel_maps
            .iter()
            .any(|m| m == "SouthernShelf_P"));

        let shelf = map_zone_profile_for("SouthernShelf_P");
        assert_eq!(shelf.biome, MapBiomeKind::GlacialSnow);
        assert!(!shelf.supports_vehicles);
        assert!(shelf.linked_travel_maps.iter().any(|m| m == "Glacial_P"));
        assert!(shelf.linked_travel_maps.iter().any(|m| m == "Ice_P"));
        assert!(shelf.linked_travel_maps.iter().any(|m| m == "Sanctuary_P"));

        let divide = map_zone_profile_for("ThreeHornsDivide_P");
        assert_eq!(divide.map_stem, "Ice_P");
        assert!(divide.supports_vehicles);
        assert!(divide.linked_travel_maps.iter().any(|m| m == "SouthernShelf_P"));
        assert!(divide.linked_travel_maps.iter().any(|m| m == "Sanctuary_P"));

        let sanctuary = map_zone_profile_for("Sanctuary_P");
        assert!(sanctuary.is_safe_hub);
        assert!(!sanctuary.supports_vehicles);
        assert!(sanctuary.linked_travel_maps.iter().any(|m| m == "Ice_P"));
        assert!(sanctuary
            .linked_travel_maps
            .iter()
            .any(|m| m == "SouthernShelf_P"));
        assert!(sanctuary.linked_travel_maps.iter().any(|m| m == "Glacial_P"));

        // Every MapBiomeKind has valid labels and bounded linear atmosphere hints.
        for biome in [
            MapBiomeKind::SanctuaryHub,
            MapBiomeKind::GlacialSnow,
            MapBiomeKind::Tundra,
            MapBiomeKind::AridBadlands,
            MapBiomeKind::Industrial,
            MapBiomeKind::CaveFacility,
            MapBiomeKind::FrontEnd,
        ] {
            assert!(!biome.label().is_empty());
            let atm = biome.atmosphere_hint();
            for c in atm
                .ambient_tint
                .into_iter()
                .chain(atm.sun_tint)
                .chain(atm.fog_tint)
                .chain([atm.fog_density, atm.snowfall_intensity])
            {
                assert!(
                    c.is_finite() && (0.0..=1.0).contains(&c),
                    "biome {biome:?} atmosphere value out of [0,1]: {c}"
                );
            }
        }
        assert!(MapBiomeKind::GlacialSnow.atmosphere_hint().snowfall_intensity > 0.0);
        assert_eq!(
            MapBiomeKind::SanctuaryHub.atmosphere_hint().snowfall_intensity,
            0.0
        );

        // Every spec in KNOWN_MAP_ZONE_SPECS satisfies profile invariants.
        for spec in KNOWN_MAP_ZONE_SPECS {
            let profile = map_zone_profile_for(spec.map_stem);
            assert_eq!(profile.map_stem, spec.map_stem);
            assert!(!profile.display_name.is_empty());
            assert!(profile.recommended_level >= 1);
            assert!(!profile.default_music_track_hint.is_empty());
            assert_eq!(
                profile.is_safe_hub,
                profile.default_enemy_archetype_hint.is_none(),
                "safe hubs must have no enemy hint and combat maps must have one: {}",
                profile.map_stem
            );
            for linked in &profile.linked_travel_maps {
                assert!(
                    is_known_map_zone(linked),
                    "linked map '{linked}' in {} must be a known zone",
                    profile.map_stem
                );
            }
        }
    }

    #[test]
    #[ignore = "needs installed Borderlands 2 CookedPCConsole"]
    fn opening_combat_maps_load_cleanly_on_installed_bl2() {
        use crate::lighting::SceneLights;
        use crate::material::MaterialLibrary;
        use crate::movement::mover::{MoveInput, Physics};
        use crate::movement::sanctuary;
        use ow_assets::scene::{Scene as AssetsScene, SceneAssets};
        use ow_core::{PackageName, ParityMode};
        use ow_defs::identity::IdentityPolicy;

        let Some(cooked) = ["BL2_DIR", "OW_BL2_ROOT", "OPENWILLOW_BL2"]
            .into_iter()
            .filter_map(std::env::var_os)
            .find_map(|r| ow_core::install::cooked_folder(Path::new(&r)).ok().flatten())
            .or_else(|| {
                [
                    r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
                    r"D:\SteamLibrary\steamapps\common\Borderlands 2",
                    r"C:\SteamLibrary\steamapps\common\Borderlands 2",
                ]
                .into_iter()
                .find_map(|root| ow_core::install::cooked_folder(Path::new(root)).ok().flatten())
            })
        else {
            eprintln!("skipping opening_combat_maps_load_cleanly_on_installed_bl2: no BL2 CookedPCConsole found");
            return;
        };

        let resolved_combat = resolve_opening_combat_map(&cooked)
            .expect("resolve_opening_combat_map must find an installed opening combat map");
        let resolved_intro = resolve_opening_intro_map(&cooked)
            .expect("resolve_opening_intro_map must find an installed opening intro map");
        println!(
            "# PHASE-B1-OPENING-MAPS real-install audit (cooked: {})",
            cooked.display()
        );
        println!(
            "  resolve_opening_combat_map='{}', resolve_opening_intro_map='{}'",
            resolved_combat, resolved_intro
        );

        let glacial_map = ["GlacialIntro_P", "Glacial_P"]
            .into_iter()
            .find_map(|stem| {
                ow_core::install::resolve(&cooked, &format!("{stem}.upk"))
                    .ok()
                    .flatten()
                    .filter(|p| p.is_file())
                    .map(|p| (stem.to_string(), p))
            })
            .expect("neither GlacialIntro_P.upk nor Glacial_P.upk found in CookedPCConsole");

        let shelf_path = ow_core::install::resolve(&cooked, "SouthernShelf_P.upk")
            .ok()
            .flatten()
            .filter(|p| p.is_file())
            .expect("SouthernShelf_P.upk not found in CookedPCConsole");
        let shelf_map = ("SouthernShelf_P".to_string(), shelf_path);

        for (map_name, upk_path) in [glacial_map, shelf_map] {
            let zone = campaign_zone_for_map(&map_name)
                .unwrap_or_else(|| panic!("{map_name}: missing CampaignZoneNode"));
            assert!(zone.is_combat_zone, "{map_name}: expected combat zone");
            let profile = map_zone_profile_for(&map_name);
            assert!(!profile.is_safe_hub, "{map_name}: expected non-safe-hub");
            assert_eq!(profile.biome, MapBiomeKind::GlacialSnow);

            // 1. Direct load through ow_assets::scene::Scene::load.
            let direct_placements = {
                let mut defs = DefStore::open(
                    cooked.clone(),
                    IdentityPolicy::FirstInScanOrder,
                    ParityMode::Off,
                )
                .unwrap_or_else(|e| panic!("{map_name}: DefStore::open failed: {e}"));
                let mut space = ObjectSpace::new();
                let assets = SceneAssets::new(cooked.clone());
                let pkg_name = PackageName::parse(&map_name)
                    .unwrap_or_else(|e| panic!("{map_name}: PackageName::parse failed: {e:?}"));
                let direct_scene = AssetsScene::load(&mut defs, &mut space, &assets, &pkg_name)
                    .unwrap_or_else(|e| panic!("{map_name}: Scene::load failed: {e}"));
                assert!(
                    !direct_scene.placements.is_empty(),
                    "{map_name}: Scene::load produced 0 placements"
                );
                direct_scene.placements.len()
            };

            // 2. Full play load (scene + collision) through movement::sanctuary::load_for_play_at.
            let loaded = sanctuary::load_for_play_at(&cooked, &map_name, Some(&upk_path))
                .unwrap_or_else(|e| panic!("{map_name}: load_for_play_at failed: {e}"));
            let sanctuary::Loaded {
                scene,
                mut defs,
                mut space,
                collision,
                ..
            } = loaded;

            let summary = scene.summary();
            assert!(
                summary.placements > 0,
                "{map_name}: expected > 0 placements, got 0"
            );
            let non_synthesized_placements = scene
                .placements
                .keys()
                .filter(|k| k.export > 0)
                .count();
            assert_eq!(
                non_synthesized_placements,
                direct_placements,
                "{map_name}: Scene::load and load_for_play_at non-synthesized placement counts must match"
            );
            assert!(
                scene.placements.len() >= direct_placements,
                "{map_name}: load_for_play_at must not drop Scene::load placements"
            );

            // 3. Collision brushes & walkable spawn via sanctuary::spawn (plus Fast Travel exit check).
            let brushes = collision.world.brushes();
            let brush_count = brushes.len();
            assert!(
                brush_count > 0,
                "{map_name}: expected > 0 collision brushes, got 0"
            );
            let mut col_min_z = f64::INFINITY;
            let mut col_max_z = f64::NEG_INFINITY;
            for b in brushes {
                col_min_z = col_min_z.min(b.lo[2]);
                col_max_z = col_max_z.max(b.hi[2]);
            }
            let mut spawn_log = String::new();
            let mut mover = sanctuary::spawn(&scene, &collision.world, &mut spawn_log)
                .unwrap_or_else(|e| panic!("{map_name}: sanctuary::spawn failed: {e}"));
            assert!(
                mover.location.iter().all(|v| v.is_finite()),
                "{map_name}: non-finite spawn location {:?}",
                mover.location
            );
            let initial_spawn = mover.location;
            assert!(
                initial_spawn[2] >= col_min_z - 2048.0 && initial_spawn[2] <= col_max_z + 2048.0,
                "{map_name}: spawn Z {} outside collision Z [{}, {}]",
                initial_spawn[2],
                col_min_z,
                col_max_z
            );
            let dt = sanctuary::walk_dt();
            let idle = MoveInput::default();
            let mut settled_tick: Option<u32> = None;
            for tick in 1..=180u32 {
                let _ = mover.tick(&collision.world, &idle, dt);
                assert!(
                    mover.location.iter().all(|v| v.is_finite()),
                    "{map_name}: mover became non-finite on tick {tick}"
                );
                if mover.physics == Physics::Walking && settled_tick.is_none() {
                    settled_tick = Some(tick);
                    break;
                }
            }

            // 4. Materials & SceneLights.
            let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
            assert!(
                !library.materials.is_empty(),
                "{map_name}: expected > 0 materials, got 0"
            );
            let lights = SceneLights::read(&mut defs, &mut space, &scene);
            let total_lights = usize::from(lights.sun.is_some())
                + usize::from(lights.sky.is_some())
                + lights.dynamic_lights.len();
            assert!(
                total_lights > 0,
                "{map_name}: expected > 0 lights (sun/sky/dynamic), got 0"
            );

            // 5. Fast Travel & New-U checkpoint stations + Fast Travel exit walkable settle check.
            let ft_state = FastTravelStationsState::load_from_scene(&scene, &mut defs, &mut space)
                .unwrap_or_else(|e| panic!("{map_name}: FastTravelStationsState failed: {e}"));
            let ft_interactive = ft_state
                .stations()
                .iter()
                .filter(|s| s.kind == TravelStationKind::FastTravel)
                .count();
            let ft_checkpoints = ft_state
                .stations()
                .iter()
                .filter(|s| s.kind == TravelStationKind::ResurrectCheckpoint)
                .count();
            let ft_exits: usize = ft_state
                .stations()
                .iter()
                .map(|s| s.exit_points.len())
                .sum();

            let mut ft_exit_settled_tick: Option<u32> = None;
            if let Some((exit_loc, exit_yaw_deg)) = ft_state.initial_spawn_exit_point() {
                use crate::movement::mover::{MovementParams, Mover};
                let yaw_units = trunc_i32_f64((f64::from(exit_yaw_deg) / 360.0) * 65536.0);
                let mut ft_mover = Mover::spawn(
                    MovementParams::maya(),
                    [
                        f64::from(exit_loc[0]),
                        f64::from(exit_loc[1]),
                        f64::from(exit_loc[2]),
                    ],
                    Rotator {
                        pitch: 0,
                        yaw: yaw_units,
                        roll: 0,
                    },
                );
                let _ = ft_mover.lift_out_of_solid(&collision.world);
                for tick in 1..=180u32 {
                    let _ = ft_mover.tick(&collision.world, &idle, dt);
                    assert!(
                        ft_mover.location.iter().all(|v| v.is_finite()),
                        "{map_name}: Fast Travel exit mover became non-finite on tick {tick}"
                    );
                    if ft_mover.physics == Physics::Walking && ft_exit_settled_tick.is_none() {
                        ft_exit_settled_tick = Some(tick);
                        break;
                    }
                }
            }
            assert!(
                settled_tick.is_some() || ft_exit_settled_tick.is_some(),
                "{map_name}: neither PlayerStart nor FastTravelStation exit settled onto a walkable surface within 180 ticks"
            );

            println!(
                "  map={map_name} ({}) | levels={} | placements={} (drawn={}, hidden={}) | meshes={} (decoded={}) | player_starts={} | collision_brushes={} (hulls={}, per_poly={}, bsp={}, terrain={}) | spawn=[{}, {}, {}] settled_tick={:?} final_z={} ft_exit_settled_tick={:?} | materials={} | lights={} (sun={}, sky={}, dynamic={}) | fast_travel={} (interactive={}, checkpoints={}, exits={})",
                zone.display_name,
                scene.levels.len(),
                summary.placements,
                summary.placements - summary.hidden,
                summary.hidden,
                summary.meshes,
                summary.meshes_decoded,
                scene.player_starts.len(),
                brush_count,
                collision.census.body_hulls,
                collision.census.per_poly_brushes,
                collision.census.bsp_brushes,
                collision.census.terrain_brushes,
                ow_core::fmt::fmt_f(initial_spawn[0], 1),
                ow_core::fmt::fmt_f(initial_spawn[1], 1),
                ow_core::fmt::fmt_f(initial_spawn[2], 1),
                settled_tick,
                ow_core::fmt::fmt_f(mover.location[2], 1),
                ft_exit_settled_tick,
                library.materials.len(),
                total_lights,
                lights.sun.is_some(),
                lights.sky.is_some(),
                lights.dynamic_lights.len(),
                ft_state.stations().len(),
                ft_interactive,
                ft_checkpoints,
                ft_exits,
            );
        }

        // Verify opening campaign Fast Travel transition chain on installed CookedPCConsole.
        for (from_map, to_loc, to_outpost, expected_target) in [
            ("Glacial_P", "GD_FastTravelStations.SouthernShelf", "SouthernShelf", "SouthernShelf_P"),
            ("SouthernShelf_P", "GD_FastTravelStations.ThreeHornsDivide", "ThreeHornsDivide", "Ice_P"),
            ("Ice_P", "GD_FastTravelStations.Sanctuary", "Sanctuary", "Sanctuary_P"),
        ] {
            let plan = plan_fast_travel_transition(from_map, to_loc, to_outpost, &cooked)
                .unwrap_or_else(|e| panic!("transition {from_map} -> {expected_target} failed: {e}"));
            assert!(!plan.is_same_map);
            assert_eq!(plan.target_map_name, expected_target);
            assert!(plan.target_upk_path.is_file());
        }
    }

    #[test]
    #[ignore = "heavy: sweeps all installed Borderlands 2 maps"]
    fn audit_all_installed_bl2_maps_breadth() {
        use std::collections::BTreeMap;
        use std::panic::{AssertUnwindSafe, catch_unwind};
        use std::time::Instant;

        use crate::lighting::SceneLights;
        use crate::material::MaterialLibrary;
        use crate::movement::level::{self, CollisionOptions};
        use crate::movement::mover::{MoveInput, MovementParams, Mover, Physics};
        use crate::movement::sanctuary;
        use ow_assets::scene::{Scene as AssetsScene, SceneAssets};
        use ow_core::{PackageName, ParityMode};
        use ow_defs::identity::IdentityPolicy;
        use ow_package::store::PackageStore;

        #[derive(Debug, Clone)]
        struct DiscoveredMap {
            category: String,
            is_dlc: bool,
            is_special_menu_entry: bool,
            stem: String,
            upk_path: PathBuf,
        }

        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        enum WalkableSpawn {
            PlayerStart,
            FastTravelExit,
            Falling,
            NoSpawn,
        }

        impl WalkableSpawn {
            const fn label(self) -> &'static str {
                match self {
                    WalkableSpawn::PlayerStart => "PlayerStart",
                    WalkableSpawn::FastTravelExit => "FastTravelExit",
                    WalkableSpawn::Falling => "Falling",
                    WalkableSpawn::NoSpawn => "NoSpawn",
                }
            }
        }

        #[derive(Debug, Clone)]
        enum LoadOutcome {
            Ok(Box<MapMetrics>),
            Err(String),
            Panic(String),
        }

        #[derive(Debug, Clone)]
        struct MapMetrics {
            levels: usize,
            placements: usize,
            hidden: usize,
            meshes_total: usize,
            meshes_decoded: usize,
            meshes_not_yet: usize,
            meshes_refused: usize,
            player_starts: usize,
            brushes: usize,
            body_hulls: usize,
            per_poly_brushes: usize,
            bsp_brushes: usize,
            terrain_brushes: usize,
            walkable_spawn: WalkableSpawn,
            ps_settled_tick: Option<u32>,
            ft_settled_tick: Option<u32>,
            materials: usize,
            material_errors: usize,
            textures_total: usize,
            textures_missing_holder: usize,
            has_sun: bool,
            has_sky: bool,
            dynamic_lights: usize,
            ft_interactive: usize,
            ft_checkpoints: usize,
            ft_exits: usize,
            ft_error: Option<String>,
            is_known_zone: bool,
            biome_label: &'static str,
            gaps: BTreeMap<(String, String), usize>,
        }

        #[derive(Debug, Clone)]
        struct AuditRow {
            entry: DiscoveredMap,
            elapsed_ms: u128,
            outcome: LoadOutcome,
        }

        fn is_upk_or_umap(path: &Path) -> bool {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("upk") || ext.eq_ignore_ascii_case("umap"))
        }

        fn is_special_menu_entry_name(file_name: &str) -> bool {
            file_name.eq_ignore_ascii_case("Menumap.upk")
                || file_name.eq_ignore_ascii_case("FakeEntry.upk")
                || file_name.eq_ignore_ascii_case("ExampleEntry.upk")
        }

        fn is_persistent_map_name(file_name: &str) -> bool {
            let lower = file_name.to_ascii_lowercase();
            lower.ends_with("_p.upk") || lower.ends_with("_p.umap")
        }

        fn collect_dlc_files(
            dir: &Path,
            category: &str,
            total_packages: &mut usize,
            maps: &mut Vec<DiscoveredMap>,
        ) {
            let Ok(entries) = std::fs::read_dir(dir) else {
                return;
            };
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort_by(|a, b| {
                a.to_string_lossy()
                    .to_ascii_lowercase()
                    .cmp(&b.to_string_lossy().to_ascii_lowercase())
            });
            for path in paths {
                if path.is_dir() {
                    collect_dlc_files(&path, category, total_packages, maps);
                } else if path.is_file() && is_upk_or_umap(&path) {
                    *total_packages += 1;
                    let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    if is_persistent_map_name(file_name) {
                        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                            continue;
                        };
                        maps.push(DiscoveredMap {
                            category: category.to_string(),
                            is_dlc: true,
                            is_special_menu_entry: false,
                            stem: stem.to_string(),
                            upk_path: path,
                        });
                    }
                }
            }
        }

        fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
            if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "non-string panic payload".to_string()
            }
        }

        let Some(cooked) = ["BL2_DIR", "OW_BL2_ROOT", "OPENWILLOW_BL2"]
            .into_iter()
            .filter_map(std::env::var_os)
            .find_map(|r| ow_core::install::cooked_folder(Path::new(&r)).ok().flatten())
            .or_else(|| {
                [
                    r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
                    r"D:\SteamLibrary\steamapps\common\Borderlands 2",
                    r"C:\SteamLibrary\steamapps\common\Borderlands 2",
                ]
                .into_iter()
                .find_map(|root| ow_core::install::cooked_folder(Path::new(root)).ok().flatten())
            })
        else {
            eprintln!("skipping audit_all_installed_bl2_maps_breadth: no BL2 CookedPCConsole found");
            return;
        };

        let bl2_root = cooked.parent().and_then(Path::parent).map(Path::to_path_buf);

        // 1. Discover base CookedPCConsole persistent + menu/entry maps and count skipped non-map packages.
        let mut base_total_packages = 0usize;
        let mut base_maps: Vec<DiscoveredMap> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&cooked) {
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort_by(|a, b| {
                a.to_string_lossy()
                    .to_ascii_lowercase()
                    .cmp(&b.to_string_lossy().to_ascii_lowercase())
            });
            for path in paths {
                if !path.is_file() || !is_upk_or_umap(&path) {
                    continue;
                }
                base_total_packages += 1;
                let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                    continue;
                };
                let special = is_special_menu_entry_name(file_name);
                if is_persistent_map_name(file_name) || special {
                    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    base_maps.push(DiscoveredMap {
                        category: "Base".to_string(),
                        is_dlc: false,
                        is_special_menu_entry: special,
                        stem: stem.to_string(),
                        upk_path: path,
                    });
                }
            }
        }
        base_maps.sort_by(|a, b| {
            a.stem
                .to_ascii_lowercase()
                .cmp(&b.stem.to_ascii_lowercase())
                .then_with(|| a.stem.cmp(&b.stem))
        });
        let base_skipped_non_map = base_total_packages.saturating_sub(base_maps.len());

        // 2. Discover DLC persistent maps under `<BL2_ROOT>/DLC/<DlcName>/**` if present.
        let mut dlc_total_packages = 0usize;
        let mut dlc_maps: Vec<DiscoveredMap> = Vec::new();
        let mut dlc_packs_with_maps: BTreeMap<String, usize> = BTreeMap::new();
        if let Some(root) = bl2_root.as_ref() {
            let dlc_dir = root.join("DLC");
            if dlc_dir.is_dir()
                && let Ok(entries) = std::fs::read_dir(&dlc_dir)
            {
                let mut pack_dirs: Vec<PathBuf> = entries
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_dir())
                    .collect();
                pack_dirs.sort_by(|a, b| {
                    a.file_name()
                        .map(|n| n.to_string_lossy().to_ascii_lowercase())
                        .cmp(&b.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()))
                });
                for pack_dir in pack_dirs {
                    let Some(pack_name) = pack_dir.file_name().and_then(|n| n.to_str()) else {
                        continue;
                    };
                    let category = format!("DLC/{pack_name}");
                    let before = dlc_maps.len();
                    collect_dlc_files(&pack_dir, &category, &mut dlc_total_packages, &mut dlc_maps);
                    let found = dlc_maps.len().saturating_sub(before);
                    if found > 0 {
                        dlc_packs_with_maps.insert(category, found);
                    }
                }
            }
        }
        dlc_maps.sort_by(|a, b| {
            a.category
                .to_ascii_lowercase()
                .cmp(&b.category.to_ascii_lowercase())
                .then_with(|| a.stem.to_ascii_lowercase().cmp(&b.stem.to_ascii_lowercase()))
                .then_with(|| a.stem.cmp(&b.stem))
        });
        let dlc_skipped_non_map = dlc_total_packages.saturating_sub(dlc_maps.len());

        let mut all_maps = Vec::with_capacity(base_maps.len() + dlc_maps.len());
        all_maps.extend(base_maps);
        all_maps.extend(dlc_maps);

        let sweep_start = Instant::now();

        // 3. Build warm PackageStore templates (zero loaded Arc<Package> buffers; global index warmed once).
        let base_warm_start = Instant::now();
        let mut base_store_template =
            PackageStore::open(cooked.clone()).expect("open base CookedPCConsole PackageStore");
        let _ = base_store_template.global_candidates("Engine.Object");
        let base_warm_ms = base_warm_start.elapsed().as_millis();
        assert_eq!(
            base_store_template.loaded_count(),
            0,
            "base PackageStore template must retain 0 loaded packages after global index warmup"
        );

        let (dlc_store_template, dlc_warm_ms) = if all_maps.iter().any(|m| m.is_dlc) {
            if let Some(root) = bl2_root.as_ref() {
                let start = Instant::now();
                let mut store =
                    PackageStore::open(root.clone()).expect("open BL2 root PackageStore for DLC maps");
                let _ = store.global_candidates("Engine.Object");
                let ms = start.elapsed().as_millis();
                assert_eq!(
                    store.loaded_count(),
                    0,
                    "DLC PackageStore template must retain 0 loaded packages after global index warmup"
                );
                (Some(store), ms)
            } else {
                (None, 0)
            }
        } else {
            (None, 0)
        };

        println!("# PHASE-5-80-MAP-AUDIT: Automated Breadth Audit Across Installed Borderlands 2 Maps");
        println!(
            "  packages_scanned: base={} (maps={}, skipped_non_map={}) | dlc={} (maps={}, skipped_non_map={}) | total_maps={}",
            base_total_packages,
            all_maps.iter().filter(|m| !m.is_dlc).count(),
            base_skipped_non_map,
            dlc_total_packages,
            all_maps.iter().filter(|m| m.is_dlc).count(),
            dlc_skipped_non_map,
            all_maps.len()
        );
        println!(
            "  store_warmup_ms: base_cooked={} (indexed={}), dlc_root={} (indexed={})",
            base_warm_ms,
            base_store_template.indexed_package_count(),
            dlc_warm_ms,
            dlc_store_template
                .as_ref()
                .map_or(0, PackageStore::indexed_package_count)
        );
        println!(
            "{:<14} | {:<26} | {:<5} | {:>6} | {:>3} | {:>6} | {:>7} | {:>2} | {:>6} | {:<14} | {:>4} | {:>4} | {:<10} | {:<7} | {:<5}",
            "Category",
            "Map",
            "Load",
            "ms",
            "Lvl",
            "Places",
            "MeshDec",
            "PS",
            "Brush",
            "WalkableSpawn",
            "Mats",
            "TexM",
            "Lights",
            "FT(I/C)",
            "Known"
        );

        let mut rows: Vec<AuditRow> = Vec::with_capacity(all_maps.len());
        let dt = sanctuary::walk_dt();
        let idle = MoveInput::default();

        for entry in all_maps {
            let map_start = Instant::now();
            let store = if entry.is_dlc {
                dlc_store_template
                    .as_ref()
                    .unwrap_or(&base_store_template)
                    .preview_clone()
            } else {
                base_store_template.preview_clone()
            };
            let cooked_for_assets = cooked.clone();
            let stem_for_run = entry.stem.clone();
            let upk_for_run = entry.upk_path.clone();

            let caught = catch_unwind(AssertUnwindSafe(move || -> Result<MapMetrics, String> {
                let mut defs = DefStore::new(store, IdentityPolicy::FirstInScanOrder, ParityMode::Off);
                let mut space = ObjectSpace::new();
                let assets = SceneAssets::new(cooked_for_assets);
                let pkg_name = PackageName::parse(&stem_for_run)
                    .map_err(|e| format!("PackageName::parse: {e:?}"))?;

                let scene = AssetsScene::load_at(
                    &mut defs,
                    &mut space,
                    &assets,
                    &pkg_name,
                    Some(&upk_for_run),
                )
                .map_err(|e| e.to_string())?;

                let summary = scene.summary();
                let col_opts = CollisionOptions::full_play(sanctuary::landed_excluded_levels(&stem_for_run));
                let collision = level::build_with_options(&scene, &mut defs, &mut space, &col_opts);
                let brushes = collision.world.brushes().len();

                let library = MaterialLibrary::read(&mut defs, &mut space, &scene);
                let materials = library.materials.len();
                let material_errors = library.materials.values().filter(|m| m.error.is_some()).count();
                let mut tex_holders: BTreeMap<String, bool> = BTreeMap::new();
                for (path, tex) in scene.textures.iter() {
                    tex_holders.insert(path.clone(), tex.holder.is_some());
                }
                for (path, tex) in library.textures.iter() {
                    tex_holders
                        .entry(path.clone())
                        .and_modify(|has| *has |= tex.holder.is_some())
                        .or_insert(tex.holder.is_some());
                }
                let textures_total = tex_holders.len();
                let textures_missing_holder = tex_holders.values().filter(|&&has| !has).count();

                let lights = SceneLights::read(&mut defs, &mut space, &scene);
                let has_sun = lights.sun.is_some();
                let has_sky = lights.sky.is_some();
                let dynamic_lights = lights.dynamic_lights.len();

                let (ft_interactive, ft_checkpoints, ft_exits, ft_exit_point, ft_error) =
                    match FastTravelStationsState::load_from_scene(&scene, &mut defs, &mut space) {
                        Ok(ft) => {
                            let interactive = ft
                                .stations()
                                .iter()
                                .filter(|s| s.kind == TravelStationKind::FastTravel)
                                .count();
                            let checkpoints = ft
                                .stations()
                                .iter()
                                .filter(|s| s.kind == TravelStationKind::ResurrectCheckpoint)
                                .count();
                            let exits: usize = ft.stations().iter().map(|s| s.exit_points.len()).sum();
                            let exit_pt = ft.initial_spawn_exit_point();
                            (interactive, checkpoints, exits, exit_pt, None)
                        }
                        Err(e) => (0, 0, 0, None, Some(e.to_string())),
                    };

                // Test PlayerStart spawn settlement within 180 ticks.
                let mut spawn_log = String::new();
                let mut ps_settled_tick: Option<u32> = None;
                if let Ok(mut mover) = sanctuary::spawn(&scene, &collision.world, &mut spawn_log)
                    && mover.location.iter().all(|v| v.is_finite())
                {
                    for tick in 1..=180u32 {
                        let _ = mover.tick(&collision.world, &idle, dt);
                        if !mover.location.iter().all(|v| v.is_finite()) {
                            break;
                        }
                        if mover.physics == Physics::Walking {
                            ps_settled_tick = Some(tick);
                            break;
                        }
                    }
                }

                // Test Fast Travel exit spawn settlement within 180 ticks.
                let mut ft_settled_tick: Option<u32> = None;
                if let Some((exit_loc, exit_yaw_deg)) = ft_exit_point
                    && exit_loc.iter().all(|v| v.is_finite())
                {
                    let yaw_units = trunc_i32_f64((f64::from(exit_yaw_deg) / 360.0) * 65536.0);
                    let mut ft_mover = Mover::spawn(
                        MovementParams::maya(),
                        [
                            f64::from(exit_loc[0]),
                            f64::from(exit_loc[1]),
                            f64::from(exit_loc[2]),
                        ],
                        Rotator {
                            pitch: 0,
                            yaw: yaw_units,
                            roll: 0,
                        },
                    );
                    let _ = ft_mover.lift_out_of_solid(&collision.world);
                    for tick in 1..=180u32 {
                        let _ = ft_mover.tick(&collision.world, &idle, dt);
                        if !ft_mover.location.iter().all(|v| v.is_finite()) {
                            break;
                        }
                        if ft_mover.physics == Physics::Walking {
                            ft_settled_tick = Some(tick);
                            break;
                        }
                    }
                }

                let walkable_spawn = if ps_settled_tick.is_some() {
                    WalkableSpawn::PlayerStart
                } else if ft_settled_tick.is_some() {
                    WalkableSpawn::FastTravelExit
                } else if !scene.player_starts.is_empty() || ft_exit_point.is_some() {
                    WalkableSpawn::Falling
                } else {
                    WalkableSpawn::NoSpawn
                };

                let is_known_zone = is_known_map_zone(&stem_for_run);
                let profile = map_zone_profile_for(&stem_for_run);

                let mut gaps = BTreeMap::new();
                for ((part, reason), count) in summary.gaps.iter() {
                    gaps.insert((format!("{part:?}"), reason.clone()), *count);
                }

                Ok(MapMetrics {
                    levels: scene.levels.len(),
                    placements: summary.placements,
                    hidden: summary.hidden,
                    meshes_total: summary.meshes,
                    meshes_decoded: summary.meshes_decoded,
                    meshes_not_yet: summary.meshes_not_yet,
                    meshes_refused: summary.meshes_refused,
                    player_starts: scene.player_starts.len(),
                    brushes,
                    body_hulls: collision.census.body_hulls,
                    per_poly_brushes: collision.census.per_poly_brushes,
                    bsp_brushes: collision.census.bsp_brushes,
                    terrain_brushes: collision.census.terrain_brushes,
                    walkable_spawn,
                    ps_settled_tick,
                    ft_settled_tick,
                    materials,
                    material_errors,
                    textures_total,
                    textures_missing_holder,
                    has_sun,
                    has_sky,
                    dynamic_lights,
                    ft_interactive,
                    ft_checkpoints,
                    ft_exits,
                    ft_error,
                    is_known_zone,
                    biome_label: profile.biome.label(),
                    gaps,
                })
            }));

            let elapsed_ms = map_start.elapsed().as_millis();
            let outcome = match caught {
                Ok(Ok(m)) => LoadOutcome::Ok(Box::new(m)),
                Ok(Err(e)) => LoadOutcome::Err(e),
                Err(payload) => LoadOutcome::Panic(panic_message(payload)),
            };

            match &outcome {
                LoadOutcome::Ok(m) => {
                    let mesh_col = format!("{}/{}", m.meshes_decoded, m.meshes_total);
                    let lights_col = format!(
                        "{}/{}/{}",
                        usize::from(m.has_sun),
                        usize::from(m.has_sky),
                        m.dynamic_lights
                    );
                    let ft_col = format!("{}/{}", m.ft_interactive, m.ft_checkpoints);
                    println!(
                        "{:<14} | {:<26} | {:<5} | {:>6} | {:>3} | {:>6} | {:>7} | {:>2} | {:>6} | {:<14} | {:>4} | {:>4} | {:<10} | {:<7} | {:<5}",
                        entry.category,
                        entry.stem,
                        "Ok",
                        elapsed_ms,
                        m.levels,
                        m.placements,
                        mesh_col,
                        m.player_starts,
                        m.brushes,
                        m.walkable_spawn.label(),
                        m.materials,
                        m.textures_missing_holder,
                        lights_col,
                        ft_col,
                        if m.is_known_zone { "yes" } else { "no" },
                    );
                }
                LoadOutcome::Err(err) => {
                    println!(
                        "{:<14} | {:<26} | {:<5} | {:>6} | ERR: {}",
                        entry.category, entry.stem, "Err", elapsed_ms, err
                    );
                }
                LoadOutcome::Panic(msg) => {
                    println!(
                        "{:<14} | {:<26} | {:<5} | {:>6} | PANIC: {}",
                        entry.category, entry.stem, "Panic", elapsed_ms, msg
                    );
                }
            }

            rows.push(AuditRow {
                entry,
                elapsed_ms,
                outcome,
            });
        }

        let total_elapsed_ms = sweep_start.elapsed().as_millis();

        // 4. Compute deterministic aggregate summaries.
        let mut ok_base_playable = 0usize;
        let mut ok_base_special = 0usize;
        let mut ok_dlc = 0usize;
        let mut err_count = 0usize;
        let mut panic_count = 0usize;

        let mut spawn_counts_all: BTreeMap<WalkableSpawn, usize> = BTreeMap::new();
        let mut spawn_counts_base_playable: BTreeMap<WalkableSpawn, usize> = BTreeMap::new();
        let mut spawn_counts_dlc: BTreeMap<WalkableSpawn, usize> = BTreeMap::new();

        let mut total_levels = 0usize;
        let mut total_placements = 0usize;
        let mut total_hidden = 0usize;
        let mut total_meshes = 0usize;
        let mut total_meshes_decoded = 0usize;
        let mut total_meshes_not_yet = 0usize;
        let mut total_meshes_refused = 0usize;
        let mut total_brushes = 0usize;
        let mut total_body_hulls = 0usize;
        let mut total_per_poly = 0usize;
        let mut total_bsp = 0usize;
        let mut total_terrain = 0usize;
        let mut total_materials = 0usize;
        let mut total_material_errors = 0usize;
        let mut total_textures = 0usize;
        let mut total_textures_missing_holder = 0usize;
        let mut maps_with_sun = 0usize;
        let mut maps_with_sky = 0usize;
        let mut total_dynamic_lights = 0usize;
        let mut total_ft_interactive = 0usize;
        let mut total_ft_checkpoints = 0usize;
        let mut total_ft_exits = 0usize;
        let mut maps_with_ft = 0usize;
        let mut maps_known_zone = 0usize;
        let mut zero_mesh_maps: Vec<String> = Vec::new();
        let mut falling_maps: Vec<String> = Vec::new();
        let mut no_spawn_maps: Vec<String> = Vec::new();
        let mut ft_errors: Vec<(String, String)> = Vec::new();
        let mut load_failures: Vec<(String, String, String)> = Vec::new();
        let mut aggregate_gaps: BTreeMap<(String, String), usize> = BTreeMap::new();
        let mut biome_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
        let mut sanctuary_ok = false;

        for row in &rows {
            match &row.outcome {
                LoadOutcome::Ok(m) => {
                    if row.entry.is_dlc {
                        ok_dlc += 1;
                    } else if row.entry.is_special_menu_entry {
                        ok_base_special += 1;
                    } else {
                        ok_base_playable += 1;
                    }
                    *spawn_counts_all.entry(m.walkable_spawn).or_insert(0) += 1;
                    if row.entry.is_dlc {
                        *spawn_counts_dlc.entry(m.walkable_spawn).or_insert(0) += 1;
                    } else if !row.entry.is_special_menu_entry {
                        *spawn_counts_base_playable.entry(m.walkable_spawn).or_insert(0) += 1;
                    }
                    total_levels += m.levels;
                    total_placements += m.placements;
                    total_hidden += m.hidden;
                    total_meshes += m.meshes_total;
                    total_meshes_decoded += m.meshes_decoded;
                    total_meshes_not_yet += m.meshes_not_yet;
                    total_meshes_refused += m.meshes_refused;
                    total_brushes += m.brushes;
                    total_body_hulls += m.body_hulls;
                    total_per_poly += m.per_poly_brushes;
                    total_bsp += m.bsp_brushes;
                    total_terrain += m.terrain_brushes;
                    total_materials += m.materials;
                    total_material_errors += m.material_errors;
                    total_textures += m.textures_total;
                    total_textures_missing_holder += m.textures_missing_holder;
                    if m.has_sun {
                        maps_with_sun += 1;
                    }
                    if m.has_sky {
                        maps_with_sky += 1;
                    }
                    total_dynamic_lights += m.dynamic_lights;
                    total_ft_interactive += m.ft_interactive;
                    total_ft_checkpoints += m.ft_checkpoints;
                    total_ft_exits += m.ft_exits;
                    if m.ft_interactive > 0 {
                        maps_with_ft += 1;
                    }
                    if m.is_known_zone {
                        maps_known_zone += 1;
                    }
                    *biome_counts.entry(m.biome_label).or_insert(0) += 1;
                    if m.meshes_decoded == 0 {
                        zero_mesh_maps.push(format!("{} ({})", row.entry.stem, row.entry.category));
                    }
                    if m.walkable_spawn == WalkableSpawn::Falling {
                        falling_maps.push(format!(
                            "{} ({}, ps={}, ft_i={}, brushes={}, ps_tick={:?}, ft_tick={:?})",
                            row.entry.stem,
                            row.entry.category,
                            m.player_starts,
                            m.ft_interactive,
                            m.brushes,
                            m.ps_settled_tick,
                            m.ft_settled_tick,
                        ));
                    }
                    if m.walkable_spawn == WalkableSpawn::NoSpawn {
                        no_spawn_maps.push(format!("{} ({})", row.entry.stem, row.entry.category));
                    }
                    if let Some(err) = &m.ft_error {
                        ft_errors.push((row.entry.stem.clone(), err.clone()));
                    }
                    for ((part, reason), count) in &m.gaps {
                        *aggregate_gaps
                            .entry((part.clone(), reason.clone()))
                            .or_insert(0) += count;
                    }
                    if row.entry.stem.eq_ignore_ascii_case("Sanctuary_P")
                        && matches!(
                            m.walkable_spawn,
                            WalkableSpawn::PlayerStart | WalkableSpawn::FastTravelExit
                        )
                    {
                        sanctuary_ok = true;
                    }
                }
                LoadOutcome::Err(err) => {
                    err_count += 1;
                    load_failures.push((row.entry.category.clone(), row.entry.stem.clone(), format!("Err: {err}")));
                }
                LoadOutcome::Panic(msg) => {
                    panic_count += 1;
                    load_failures.push((row.entry.category.clone(), row.entry.stem.clone(), format!("Panic: {msg}")));
                }
            }
        }

        let ok_total = ok_base_playable + ok_base_special + ok_dlc;
        let walkable_total = spawn_counts_all.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0)
            + spawn_counts_all.get(&WalkableSpawn::FastTravelExit).copied().unwrap_or(0);
        let walkable_base_playable = spawn_counts_base_playable
            .get(&WalkableSpawn::PlayerStart)
            .copied()
            .unwrap_or(0)
            + spawn_counts_base_playable
                .get(&WalkableSpawn::FastTravelExit)
                .copied()
                .unwrap_or(0);
        let walkable_dlc = spawn_counts_dlc.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0)
            + spawn_counts_dlc
                .get(&WalkableSpawn::FastTravelExit)
                .copied()
                .unwrap_or(0);

        println!("\n=== SUMMARY TOTALS ===");
        println!("total_elapsed_ms: {total_elapsed_ms}");
        println!(
            "discovered: total={} (base_playable_P={}, base_menu_entry={}, dlc_P={})",
            rows.len(),
            rows.iter().filter(|r| !r.entry.is_dlc && !r.entry.is_special_menu_entry).count(),
            rows.iter().filter(|r| !r.entry.is_dlc && r.entry.is_special_menu_entry).count(),
            rows.iter().filter(|r| r.entry.is_dlc).count(),
        );
        println!(
            "skipped_non_map_packages: total={} (base={}, dlc={})",
            base_skipped_non_map + dlc_skipped_non_map,
            base_skipped_non_map,
            dlc_skipped_non_map
        );
        println!(
            "dlc_packs_with_maps ({}): {:?}",
            dlc_packs_with_maps.len(),
            dlc_packs_with_maps
        );
        println!(
            "scene_load: ok={} (base_playable={}, base_menu_entry={}, dlc={}), err={}, panic={}",
            ok_total, ok_base_playable, ok_base_special, ok_dlc, err_count, panic_count
        );
        println!(
            "walkable_spawn_all: walkable={}/{} (PlayerStart={}, FastTravelExit={}, Falling={}, NoSpawn={})",
            walkable_total,
            ok_total,
            spawn_counts_all.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0),
            spawn_counts_all.get(&WalkableSpawn::FastTravelExit).copied().unwrap_or(0),
            spawn_counts_all.get(&WalkableSpawn::Falling).copied().unwrap_or(0),
            spawn_counts_all.get(&WalkableSpawn::NoSpawn).copied().unwrap_or(0),
        );
        println!(
            "walkable_spawn_base_playable: walkable={}/{} (PlayerStart={}, FastTravelExit={}, Falling={}, NoSpawn={})",
            walkable_base_playable,
            ok_base_playable,
            spawn_counts_base_playable
                .get(&WalkableSpawn::PlayerStart)
                .copied()
                .unwrap_or(0),
            spawn_counts_base_playable
                .get(&WalkableSpawn::FastTravelExit)
                .copied()
                .unwrap_or(0),
            spawn_counts_base_playable
                .get(&WalkableSpawn::Falling)
                .copied()
                .unwrap_or(0),
            spawn_counts_base_playable
                .get(&WalkableSpawn::NoSpawn)
                .copied()
                .unwrap_or(0),
        );
        println!(
            "walkable_spawn_dlc: walkable={}/{} (PlayerStart={}, FastTravelExit={}, Falling={}, NoSpawn={})",
            walkable_dlc,
            ok_dlc,
            spawn_counts_dlc.get(&WalkableSpawn::PlayerStart).copied().unwrap_or(0),
            spawn_counts_dlc.get(&WalkableSpawn::FastTravelExit).copied().unwrap_or(0),
            spawn_counts_dlc.get(&WalkableSpawn::Falling).copied().unwrap_or(0),
            spawn_counts_dlc.get(&WalkableSpawn::NoSpawn).copied().unwrap_or(0),
        );
        println!(
            "geometry: levels={}, placements={} (hidden={}), meshes={} (decoded={}, not_yet={}, refused={})",
            total_levels,
            total_placements,
            total_hidden,
            total_meshes,
            total_meshes_decoded,
            total_meshes_not_yet,
            total_meshes_refused
        );
        println!(
            "collision: brushes={} (body_hulls={}, per_poly={}, bsp={}, terrain={})",
            total_brushes, total_body_hulls, total_per_poly, total_bsp, total_terrain
        );
        println!(
            "materials_and_textures: materials={} (read_errors={}), textures_referenced={} (missing_holder={})",
            total_materials, total_material_errors, total_textures, total_textures_missing_holder
        );
        println!(
            "lights: maps_with_sun={}, maps_with_sky={}, total_dynamic_lights={}",
            maps_with_sun, maps_with_sky, total_dynamic_lights
        );
        println!(
            "fast_travel: maps_with_interactive={}, total_interactive={}, total_checkpoints={}, total_exits={}, ft_errors={}",
            maps_with_ft, total_ft_interactive, total_ft_checkpoints, total_ft_exits, ft_errors.len()
        );
        println!(
            "zone_profiles: is_known_map_zone={}/{}, biomes={:?}",
            maps_known_zone, ok_total, biome_counts
        );
        println!("zero_mesh_maps ({}): {:?}", zero_mesh_maps.len(), zero_mesh_maps);
        println!("falling_maps ({}): {:?}", falling_maps.len(), falling_maps);
        println!("no_spawn_maps ({}): {:?}", no_spawn_maps.len(), no_spawn_maps);
        if !ft_errors.is_empty() {
            println!("fast_travel_errors ({}): {:?}", ft_errors.len(), ft_errors);
        }
        if !load_failures.is_empty() {
            println!("load_failures ({}):", load_failures.len());
            for (cat, stem, msg) in &load_failures {
                println!("  {cat} / {stem}: {msg}");
            }
        }
        if !aggregate_gaps.is_empty() {
            println!("scene_gaps_by_category ({}):", aggregate_gaps.len());
            for ((part, reason), count) in &aggregate_gaps {
                println!("  {part} | {reason}: {count}");
            }
        }

        // Elapsed time stats.
        let mut sorted_ms: Vec<u128> = rows.iter().map(|r| r.elapsed_ms).collect();
        sorted_ms.sort();
        if !sorted_ms.is_empty() {
            let median_ms = sorted_ms[sorted_ms.len() / 2];
            let max_ms = *sorted_ms.last().unwrap_or(&0);
            let min_ms = *sorted_ms.first().unwrap_or(&0);
            let sum_ms: u128 = sorted_ms.iter().sum();
            println!(
                "timing_ms: min={}, median={}, max={}, sum={}",
                min_ms, median_ms, max_ms, sum_ms
            );
        }

        assert!(
            rows.len() >= 35,
            "expected at least 35 installed maps, found {}",
            rows.len()
        );
        assert_eq!(panic_count, 0, "no map load may panic");
        assert!(
            sanctuary_ok,
            "Sanctuary_P must load and settle onto a walkable surface"
        );
    }

    // -------------------------------------------------------------------------------------------- lane STORY-B3: physical level travel portals & campaign carryover unit tests

    fn make_synthetic_level_travel_package() -> Vec<u8> {
        use ow_package::testkit::{Export, PackageBuilder};

        fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
            let mut buf = [0u8; 12];
            buf[0..4].copy_from_slice(&x.to_le_bytes());
            buf[4..8].copy_from_slice(&y.to_le_bytes());
            buf[8..12].copy_from_slice(&z.to_le_bytes());
            buf
        }

        let mut b = PackageBuilder::new_empty();
        let pkg_core = b.add_import("Core", "Package", 0, "Core");
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_lt_defs = b.add_import("Core", "Package", 0, "SynthLevelTravel");
        let _cls_pkg = b.add_import("Core", "Class", pkg_core, "Package");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_lt_station = b.add_import("Core", "Class", pkg_willow, "LevelTravelStation");
        let cls_lt_trigger = b.add_import("Core", "Class", pkg_willow, "LevelTravelTrigger");
        let cls_lt_def = b.add_import("Core", "Class", pkg_willow, "LevelTravelStationDefinition");

        let def_glacial_to_shelf = b.add_import(
            "WillowGame",
            "LevelTravelStationDefinition",
            pkg_lt_defs,
            "GlacialToSouthernShelf",
        );

        let world_exp = b.add_export(cls_world, "TheWorld", vec![0u8; 4]);
        let mut level_e = Export::new(cls_level, "PersistentLevel", vec![0u8; 4]);
        level_e.outer = world_exp;
        let level_exp = b.add_export_with(level_e);

        // 1. Valid placed LevelTravelStation with TravelDefinition (`GlacialToSouthernShelf`).
        let mut p1 = vec![0u8; 4];
        p1.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(1250.0, -400.0, 96.0)));
        p1.extend_from_slice(&b.object_tag("TravelDefinition", def_glacial_to_shelf));
        p1.extend_from_slice(&b.float_tag("StationTouchRadius", 310.0));
        p1.extend_from_slice(&b.bool_tag("bInteractRequired", true));
        p1.extend_from_slice(&b.none());
        let mut e1 = Export::new(cls_lt_station, "LevelTravelStation_0", p1);
        e1.outer = level_exp;
        b.add_export_with(e1);

        // 2. Valid placed LevelTravelTrigger (walk-in, explicit DestinationMap + DestinationSpawnTag).
        let mut p2 = vec![0u8; 4];
        p2.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(-900.0, 320.0, 64.0)));
        p2.extend_from_slice(&b.str_tag("DestinationMap", "Ice_P"));
        p2.extend_from_slice(&b.str_tag("DestinationSpawnTag", "IceFromSynthDock"));
        p2.extend_from_slice(&b.str_tag("PortalLabel", "Board Ship to Three Horns Divide"));
        p2.extend_from_slice(&b.float_tag("TriggerRadius", 260.0));
        p2.extend_from_slice(&b.bool_tag("bInteractRequired", false));
        p2.extend_from_slice(&b.none());
        let mut e2 = Export::new(cls_lt_trigger, "LevelTravelTrigger_0", p2);
        e2.outer = level_exp;
        b.add_export_with(e2);

        // 3. Default__ template export must be skipped cleanly.
        let mut p3 = vec![0u8; 4];
        p3.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(0.0, 0.0, 0.0)));
        p3.extend_from_slice(&b.str_tag("DestinationMap", "Sanctuary_P"));
        p3.extend_from_slice(&b.none());
        let mut e3 = Export::new(cls_lt_station, "Default__LevelTravelStation", p3);
        e3.outer = level_exp;
        b.add_export_with(e3);

        // 4. Unsafe path-traversal DestinationMap must be rejected cleanly.
        let mut p4 = vec![0u8; 4];
        p4.extend_from_slice(&b.struct_tag("Location", "Vector", &vec3_bytes(400.0, 400.0, 50.0)));
        p4.extend_from_slice(&b.str_tag("DestinationMap", "../EvilMap_P"));
        p4.extend_from_slice(&b.none());
        let mut e4 = Export::new(cls_lt_station, "LevelTravelStation_Bad", p4);
        e4.outer = level_exp;
        b.add_export_with(e4);

        // Unused import reference kept for clarity of synthetic schema.
        let _ = cls_lt_def;

        b.build()
    }

    #[test]
    fn level_travel_portals_early_game_routes_and_story_locks_unlock_cleanly() {
        // Alias normalization: GlacialIntro_P and Glacial_P produce the same Windshear Waste portal.
        let glacial_intro = early_game_level_portals_for_map("GlacialIntro_P");
        let glacial = early_game_level_portals_for_map("glacial_p.upk");
        assert_eq!(glacial_intro, glacial);
        assert_eq!(glacial.len(), 1);
        assert_eq!(glacial[0].destination_map, "SouthernShelf_P");
        assert_eq!(
            glacial[0].locked_by_story_flag.as_deref(),
            Some(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED)
        );

        let shelf = early_game_level_portals_for_map("SouthernShelf_P");
        assert!(shelf.iter().any(|p| p.destination_map == "Glacial_P" && p.locked_by_story_flag.is_none()));
        assert!(shelf.iter().any(|p| {
            p.destination_map == "Ice_P"
                && p.locked_by_story_flag.as_deref() == Some(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED)
        }));
        assert!(shelf.iter().any(|p| p.destination_map == "Frost_P"));

        let ice = early_game_level_portals_for_map("Ice_P");
        assert!(ice.iter().any(|p| {
            p.destination_map == "Sanctuary_P"
                && p.locked_by_story_flag.as_deref()
                    == Some(STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED)
        }));
        assert!(ice.iter().any(|p| p.destination_map == "SouthernShelf_P"));

        let sanctuary = early_game_level_portals_for_map("Sanctuary_P");
        assert!(sanctuary.iter().any(|p| p.destination_map == "Ice_P" && p.locked_by_story_flag.is_none()));

        assert!(early_game_level_portals_for_map("UnknownSynthMap_P").is_empty());

        // Interactive lock -> unlock -> trigger flow on Windshear Waste exit gate.
        let mut set = LevelTravelPortalSet::for_map_builtin("Glacial_P");
        let gate_pos = set.portals()[0].position;
        let far_pos = [gate_pos[0] - 2000.0, gate_pos[1], gate_pos[2]];

        // Far away: no prompt, no request.
        let empty_flags: &[&str] = &[];
        let far = set.update(far_pos, true, empty_flags);
        assert_eq!(far, LevelTravelTrigger::empty());

        // Inside range but missing Knuckle Dragger story flag -> LOCKED prompt & refusal even with [E].
        let locked = set.update(gate_pos, true, empty_flags);
        assert!(locked.locked);
        assert!(!locked.debounced);
        assert_eq!(locked.prompt.as_deref(), Some("LOCKED: Defeat Knuckle Dragger"));
        assert!(locked.request.is_none());

        // Once Knuckle Dragger flag is present, prompt switches to `[E] Travel to Southern Shelf`.
        let flags = vec![STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string()];
        let ready = set.update(gate_pos, false, &flags);
        assert!(!ready.locked);
        assert!(!ready.debounced);
        assert_eq!(ready.prompt.as_deref(), Some("[E] Travel to Southern Shelf"));
        assert!(ready.request.is_none());

        // Pressing [E] emits the exact LevelTravelRequest.
        let triggered = set.update(gate_pos, true, &flags);
        assert!(!triggered.locked);
        assert!(!triggered.debounced);
        assert_eq!(triggered.prompt.as_deref(), Some("[E] Travel to Southern Shelf"));
        let req = triggered
            .request
            .expect("unlocked portal must emit LevelTravelRequest on [E]");
        assert_eq!(req.destination_map, "SouthernShelf_P");
        assert_eq!(req.destination_spawn_tag, "SouthernShelfFromGlacial");
        assert_eq!(req.portal_id, "glacial_to_southern_shelf");
        assert_eq!(req.portal_label, "Travel to Southern Shelf");

        // Immediate repeat [E] press on the next frame is debounced so it never double-triggers.
        let repeat = set.update(gate_pos, true, &flags);
        assert!(repeat.debounced);
        assert!(repeat.request.is_none());
    }

    #[test]
    fn level_travel_portal_arrival_debounce_and_walkin_latch_prevent_bounce_back() {
        let interact_portal = LevelTravelPortal::new(
            "gate_interact",
            "Travel to Windshear Waste",
            "SouthernShelf_P",
            "Glacial_P",
            "GlacialFromSouthernShelf",
            [100.0, 0.0, 0.0],
            200.0,
            true,
            None,
        );
        let walkin_portal = LevelTravelPortal::new(
            "gate_walkin",
            "Enter Three Horns Divide",
            "SouthernShelf_P",
            "Ice_P",
            "IceFromSouthernShelf",
            [2000.0, 0.0, 0.0],
            200.0,
            false,
            None,
        );

        let mut set = LevelTravelPortalSet::new(vec![interact_portal, walkin_portal]);
        let no_flags: &[&str] = &[];

        // 1. Arrive inside the walk-in portal with 2.0s arrival debounce.
        set.mark_arrived_at([2000.0, 0.0, 0.0], 2.0);
        assert_eq!(set.cooldown_remaining_s(), 2.0);

        // Non-finite and negative dt_s ticks must be ignored cleanly.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
            set.tick(bad_dt);
            assert_eq!(set.cooldown_remaining_s(), 2.0);
        }

        // During cooldown while standing inside the walk-in arrival portal, it may not fire.
        let blocked_walkin = set.update([2000.0, 0.0, 0.0], false, no_flags);
        assert!(blocked_walkin.debounced);
        assert!(blocked_walkin.request.is_none());

        // Advance past cooldown while still standing inside the walk-in spawn zone:
        // spatial arrival latch STILL prevents automatic bounce-back until the player exits.
        set.tick(2.5);
        assert_eq!(set.cooldown_remaining_s(), 0.0);
        let still_latched = set.update([2000.0, 0.0, 0.0], false, no_flags);
        assert!(still_latched.debounced);
        assert!(still_latched.request.is_none());

        // Step well outside walk-in radius (beyond 200 * 1.15 = 230 uu) -> latch releases.
        let outside = set.update([2400.0, 0.0, 0.0], false, no_flags);
        assert_eq!(outside, LevelTravelTrigger::empty());

        // Walk back into walk-in portal -> triggers cleanly without needing [E].
        let entered = set.update([2050.0, 0.0, 0.0], false, no_flags);
        assert!(!entered.debounced);
        let req = entered
            .request
            .expect("walk-in portal must trigger once player exits and re-enters after debounce");
        assert_eq!(req.destination_map, "Ice_P");
        assert_eq!(req.portal_id, "gate_walkin");

        // While post-trigger cooldown is active, interact portal at [100, 0, 0] is debounced too.
        let blocked_interact = set.update([100.0, 0.0, 0.0], true, no_flags);
        assert!(blocked_interact.debounced);
        assert!(blocked_interact.request.is_none());

        // After trigger cooldown expires, interact portal at [100, 0, 0] triggers on [E].
        set.tick(2.0);
        let fired_interact = set.update([100.0, 0.0, 0.0], true, no_flags);
        let req2 = fired_interact
            .request
            .expect("interact portal must fire on [E] after cooldown expires");
        assert_eq!(req2.destination_map, "Glacial_P");
        assert_eq!(req2.portal_id, "gate_interact");
    }

    #[test]
    fn level_travel_portal_nan_inf_player_position_and_invalid_portals_handled_safely() {
        let valid = LevelTravelPortal::new(
            "valid_gate",
            "Travel to Sanctuary",
            "Ice_P",
            "Sanctuary_P",
            "SanctuaryFromIce",
            [500.0, 500.0, 0.0],
            250.0,
            false,
            None,
        );
        let nan_pos = LevelTravelPortal::new(
            "bad_nan",
            "Bad NaN",
            "Ice_P",
            "Sanctuary_P",
            "Bad",
            [f32::NAN, 0.0, 0.0],
            250.0,
            false,
            None,
        );
        let zero_rad = LevelTravelPortal::new(
            "bad_radius",
            "Bad Radius",
            "Ice_P",
            "Sanctuary_P",
            "Bad",
            [0.0, 0.0, 0.0],
            0.0,
            false,
            None,
        );
        let traversal = LevelTravelPortal::new(
            "bad_dest",
            "Bad Dest",
            "Ice_P",
            "../Evil_P",
            "Bad",
            [0.0, 0.0, 0.0],
            250.0,
            false,
            None,
        );

        let mut set = LevelTravelPortalSet::new(vec![valid, nan_pos, zero_rad, traversal]);
        assert_eq!(set.portals().len(), 1, "only valid portal may be retained");
        assert_eq!(set.portals()[0].id, "valid_gate");

        let no_flags: &[&str] = &[];
        for bad_pos in [
            [f32::NAN, 500.0, 0.0],
            [500.0, f32::INFINITY, 0.0],
            [500.0, 500.0, f32::NEG_INFINITY],
            [f32::NAN, f32::NAN, f32::NAN],
        ] {
            let res = set.update(bad_pos, true, no_flags);
            assert_eq!(res, LevelTravelTrigger::empty(), "bad pos {bad_pos:?} must be ignored");
            assert!(set.portals()[0].distance_to(bad_pos).is_none());
        }
    }

    #[test]
    fn extract_level_travel_portals_from_synthetic_package_and_builtin_fallback() {
        let bytes = make_synthetic_level_travel_package();
        let pkg = Package::from_decoded(PathBuf::new(), "Glacial_P".to_string(), bytes)
            .expect("synthetic level-travel package must parse");

        let portals = extract_level_travel_portals_from_package(&pkg, "Glacial_P");
        assert_eq!(
            portals.len(),
            2,
            "Default__ template and ../EvilMap_P traversal must be skipped: {portals:?}"
        );

        let station = portals
            .iter()
            .find(|p| p.destination_map == "SouthernShelf_P")
            .expect("LevelTravelStation_0 must decode to SouthernShelf_P");
        assert!(station.from_cooked_package);
        assert_eq!(station.position, [1250.0, -400.0, 96.0]);
        assert_eq!(station.trigger_radius_uu, 310.0);
        assert!(station.interact_required);
        assert_eq!(station.destination_spawn_tag, "GlacialToSouthernShelf");
        assert_eq!(
            station.source_export_path.as_deref(),
            Some("TheWorld.PersistentLevel.LevelTravelStation_0")
        );

        let trigger = portals
            .iter()
            .find(|p| p.destination_map == "Ice_P")
            .expect("LevelTravelTrigger_0 must decode to Ice_P");
        assert!(trigger.from_cooked_package);
        assert_eq!(trigger.position, [-900.0, 320.0, 64.0]);
        assert_eq!(trigger.trigger_radius_uu, 260.0);
        assert!(!trigger.interact_required);
        assert_eq!(trigger.destination_spawn_tag, "IceFromSynthDock");
        assert_eq!(trigger.label, "Board Ship to Three Horns Divide");

        // `from_package_or_builtin` inherits early-game story-lock metadata for matching cooked routes.
        let mut set = LevelTravelPortalSet::from_package_or_builtin(Some(&pkg), "Glacial_P");
        let cooked_shelf_gate = set
            .portals()
            .iter()
            .find(|p| p.destination_map == "SouthernShelf_P")
            .expect("cooked SouthernShelf_P portal must remain present");
        assert_eq!(
            cooked_shelf_gate.locked_by_story_flag.as_deref(),
            Some(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED)
        );
        let locked_res = set.update([1250.0, -400.0, 96.0], true, &[] as &[&str]);
        assert!(locked_res.locked);
        assert_eq!(locked_res.prompt.as_deref(), Some("LOCKED: Defeat Knuckle Dragger"));

        // `from_package_or_builtin(None, ...)` cleanly falls back to built-in portals.
        let fallback = LevelTravelPortalSet::from_package_or_builtin(None, "Sanctuary_P");
        assert_eq!(fallback.portals().len(), 1);
        assert!(!fallback.portals()[0].from_cooked_package);
        assert_eq!(fallback.portals()[0].destination_map, "Ice_P");

        // Destination inference handles BL2 internal `Waterfront` alias and trailing numeric suffixes.
        assert_eq!(
            infer_portal_destination_map(None, None, Some("GD_LevelTravel.GlacialToWaterfront"), "LT_0", "Glacial_P")
                .as_deref(),
            Some("SouthernShelf_P")
        );
        assert_eq!(
            infer_portal_destination_map(None, None, Some("GD_LevelTravel.IceToFrost2"), "LT_1", "Ice_P")
                .as_deref(),
            Some("Frost_P")
        );
    }

    #[test]
    fn campaign_travel_carryover_kv_round_trip_preserves_all_fields() {
        let mut ammo = DetMap::new();
        ammo.insert("Pistol".to_string(), 144);
        ammo.insert("SMG".to_string(), 320);
        ammo.insert("Shotgun".to_string(), 48);

        let mut bundle = CampaignTravelCarryover {
            vault_hunter_class: "Siren".to_string(),
            player_name: "Maya | Siren \\ One".to_string(),
            level: 9,
            xp: 18_450,
            skill_points: 2,
            allocated_skill_ranks: vec![
                ("Wreck".to_string(), 3),
                ("Accelerate".to_string(), 5),
            ],
            health: 245.5,
            max_health: 310.25,
            shield: 120.75,
            max_shield: 190.5,
            money: 4_820,
            eridium: 14,
            grenades: 4,
            max_grenades: 6,
            ammo_reserves: ammo,
            equipped_weapon_slot: 1,
            equipped_weapon_ids: vec![
                "wpn_synth_pistol_01".to_string(),
                "wpn_synth_smg_02".to_string(),
                "wpn_synth_shotgun_03".to_string(),
            ],
            backpack_item_ids: vec![
                "item_synth_mod_a".to_string(),
                "item_synth_shield_b".to_string(),
                "item_synth_mod_a".to_string(),
            ],
            active_mission_id: Some("M_BestMinionEver".to_string()),
            completed_missions: vec![
                "M_CleaningUpTheBerg".to_string(),
                "M_MyFirstGun".to_string(),
            ],
            story_flags: vec![
                STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string(),
                STORY_FLAG_CAPTAIN_FLYNT_DEFEATED.to_string(),
            ],
            discovered_zones: vec![
                "Glacial_P".to_string(),
                "SouthernShelf_P".to_string(),
                "Ice_P".to_string(),
            ],
            target_spawn_tag: Some("IceFromSouthernShelf".to_string()),
        };

        let encoded_a = bundle.encode_kv_text();
        let encoded_b = bundle.encode_kv_text();
        assert_eq!(encoded_a, encoded_b, "KV encoding must be 100% deterministic");
        assert!(encoded_a.starts_with("ow_carryover_v1\n"));

        let decoded = CampaignTravelCarryover::decode_kv_text(&encoded_a)
            .expect("encoded carryover bundle must decode cleanly");

        // `encode_kv_text` encodes a sanitized copy (sorted skills, missions, flags, zones).
        bundle.sanitize();
        assert_eq!(decoded, bundle);
        assert_eq!(decoded.player_name, "Maya | Siren \\ One");
        assert_eq!(decoded.backpack_item_ids.len(), 3, "backpack duplicates must be preserved");
        assert!(decoded.has_story_flag(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED));
        assert!(decoded.has_story_flag(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED));
        assert!(!decoded.has_story_flag(STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    }

    #[test]
    fn campaign_travel_carryover_sanitize_and_decode_reject_nan_inf_and_malformed_inputs() {
        let mut dirty = CampaignTravelCarryover {
            vault_hunter_class: "  \n\t ".to_string(),
            player_name: "\x07  Maya\r\n  ".to_string(),
            level: 0,
            xp: 500,
            skill_points: 1,
            allocated_skill_ranks: vec![
                ("Wreck".to_string(), 2),
                ("Wreck".to_string(), 4),
                ("ZeroSkill".to_string(), 0),
                ("Accelerate".to_string(), 5),
                ("   ".to_string(), 3),
            ],
            health: f32::NAN,
            max_health: f32::INFINITY,
            shield: -50.0,
            max_shield: f32::NEG_INFINITY,
            money: 100,
            eridium: 5,
            grenades: 99,
            max_grenades: 4,
            ammo_reserves: DetMap::new(),
            equipped_weapon_slot: 9,
            equipped_weapon_ids: vec![
                "wpn_1".to_string(),
                "wpn_2".to_string(),
                "wpn_3".to_string(),
                "wpn_4".to_string(),
                "wpn_5_overflow".to_string(),
            ],
            backpack_item_ids: vec!["  ".to_string(), "item_a".to_string()],
            active_mission_id: Some("   \t ".to_string()),
            completed_missions: vec![
                "M_B".to_string(),
                "M_A".to_string(),
                "M_B".to_string(),
                "".to_string(),
            ],
            story_flags: vec![
                "flag_z".to_string(),
                "flag_a".to_string(),
                "flag_z".to_string(),
            ],
            discovered_zones: vec![
                "SouthernShelf_P".to_string(),
                "Glacial_P".to_string(),
                "Glacial_P".to_string(),
            ],
            target_spawn_tag: Some("  SpawnTag_1\n".to_string()),
        };

        dirty.sanitize();

        assert_eq!(dirty.vault_hunter_class, "Siren");
        assert_eq!(dirty.player_name, "Maya");
        assert_eq!(dirty.level, 1);
        assert_eq!(dirty.max_health, DEFAULT_CARRYOVER_MAX_HEALTH);
        assert_eq!(dirty.health, 0.0);
        assert_eq!(dirty.max_shield, 0.0);
        assert_eq!(dirty.shield, 0.0);
        assert_eq!(dirty.health_ratio(), 0.0);
        assert_eq!(dirty.shield_ratio(), 0.0);
        assert_eq!(dirty.grenades, 4);
        assert_eq!(dirty.max_grenades, 4);
        assert_eq!(dirty.equipped_weapon_ids.len(), 4);
        assert_eq!(dirty.equipped_weapon_slot, 3);
        assert_eq!(dirty.backpack_item_ids, vec!["item_a".to_string()]);
        assert_eq!(dirty.active_mission_id, None);
        assert_eq!(dirty.target_spawn_tag.as_deref(), Some("SpawnTag_1"));
        assert_eq!(
            dirty.allocated_skill_ranks,
            vec![("Accelerate".to_string(), 5), ("Wreck".to_string(), 4)]
        );
        assert_eq!(dirty.completed_missions, vec!["M_A".to_string(), "M_B".to_string()]);
        assert_eq!(dirty.story_flags, vec!["flag_a".to_string(), "flag_z".to_string()]);
        assert_eq!(
            dirty.discovered_zones,
            vec!["Glacial_P".to_string(), "SouthernShelf_P".to_string()]
        );

        // Over-max health/shield & high level clamp cleanly.
        dirty.level = 999;
        dirty.max_health = 200.0;
        dirty.health = 500.0;
        dirty.max_shield = 150.0;
        dirty.shield = 999.0;
        dirty.sanitize();
        assert_eq!(dirty.level, MAX_CARRYOVER_LEVEL);
        assert_eq!(dirty.health, 200.0);
        assert_eq!(dirty.shield, 150.0);
        assert_eq!(dirty.health_ratio(), 1.0);
        assert_eq!(dirty.shield_ratio(), 1.0);

        // Malformed / adversarial KV text inputs must return None cleanly.
        let malformed_cases = [
            "",
            "not_a_carryover_header\nvault_hunter_class=Siren\nlevel=1\n",
            "ow_carryover_v1\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nunknown_key=123\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nline_without_equals\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nhealth=NaN\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nmax_health=inf\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nshield=-inf\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=not_an_int\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nplayer_name=bad\\xescape\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nplayer_name=trailing\\\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nskill=NoPipeSeparator\n",
            "ow_carryover_v1\nvault_hunter_class=Siren\0\nlevel=1\n",
        ];
        for bad in malformed_cases {
            assert!(
                CampaignTravelCarryover::decode_kv_text(bad).is_none(),
                "decode_kv_text must reject malformed input: {bad:?}"
            );
        }

        // Canonical `-0.0` vital sanitization + `=` inside values round-trip cleanly.
        let mut neg_zero = CampaignTravelCarryover::default();
        neg_zero.player_name = "Maya = Siren".to_string();
        neg_zero.health = -0.0;
        neg_zero.shield = -0.0;
        neg_zero.max_shield = -0.0;
        let encoded_nz = neg_zero.encode_kv_text();
        assert!(!encoded_nz.contains("=-0"), "negative zero must be canonicalized: {encoded_nz}");
        let decoded_nz = CampaignTravelCarryover::decode_kv_text(&encoded_nz).expect("decode = in value");
        assert_eq!(decoded_nz.player_name, "Maya = Siren");
        assert_eq!(decoded_nz.health.to_bits(), 0.0f32.to_bits());

        // Unsafe explicit DestinationMap must be rejected (not fall through) and self-loops filtered.
        assert_eq!(
            infer_portal_destination_map(
                Some("../EvilMap_P"),
                Some("GlacialToWaterfront"),
                Some("GlacialToWaterfront"),
                "GlacialToWaterfront",
                "Glacial_P",
            ),
            None
        );
        assert_eq!(
            infer_portal_destination_map(
                None,
                Some("IceToSanctuary"),
                Some("SanctuaryToIce"),
                "SanctuaryToIce",
                "Sanctuary_P",
            ),
            Some("Ice_P".to_string())
        );

        // Duplicate walk-in portal IDs must not clear arrival suppression on distant sibling portal.
        let dup_a = LevelTravelPortal::new(
            "dup_gate",
            "A",
            "Glacial_P",
            "SouthernShelf_P",
            "spawn_a",
            [0.0, 0.0, 0.0],
            200.0,
            false,
            None,
        );
        let dup_b = LevelTravelPortal::new(
            "dup_gate",
            "B",
            "Glacial_P",
            "Ice_P",
            "spawn_b",
            [5000.0, 0.0, 0.0],
            200.0,
            false,
            None,
        );
        let mut dup_set = LevelTravelPortalSet::new(vec![dup_a, dup_b]);
        dup_set.mark_arrived_at([0.0, 0.0, 0.0], 0.0);
        let t_dup = dup_set.update([0.0, 0.0, 0.0], false, std::iter::empty::<&str>());
        assert!(t_dup.request.is_none() && t_dup.debounced, "duplicate portal ID must keep arrival latch");

        // Oversized input (> 128 KiB) and excessive line count (> 2048 lines) must be rejected.
        let huge_payload = format!(
            "ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\nplayer_name={}\n",
            "A".repeat(MAX_CARRYOVER_TEXT_BYTES + 16)
        );
        assert!(CampaignTravelCarryover::decode_kv_text(&huge_payload).is_none());

        let mut too_many_lines = String::from("ow_carryover_v1\nvault_hunter_class=Siren\nlevel=1\n");
        for i in 0..=MAX_CARRYOVER_TEXT_LINES {
            too_many_lines.push_str(&format!("story_flag=f_{i}\n"));
        }
        assert!(CampaignTravelCarryover::decode_kv_text(&too_many_lines).is_none());
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation"]
    fn real_install_inspects_early_game_level_travel_stations() {
        let Some(cooked) = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(|r| PathBuf::from(r).join("WillowGame").join("CookedPCConsole"))
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
        else {
            println!("skipping real_install_inspects_early_game_level_travel_stations: BL2 not installed");
            return;
        };

        for map_stem in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
            let upk_path = cooked.join(format!("{map_stem}.upk"));
            if !upk_path.is_file() {
                continue;
            }
            let pkg = Package::load(&upk_path)
                .unwrap_or_else(|e| panic!("failed to load {map_stem}.upk: {e}"));
            let extracted = extract_level_travel_portals_from_package(&pkg, map_stem);
            let set = LevelTravelPortalSet::from_package_or_builtin(Some(&pkg), map_stem);
            println!(
                "{map_stem}: extracted={} cooked level-travel portals, active_set={}",
                extracted.len(),
                set.portals().len()
            );
            for p in set.portals() {
                println!(
                    "  id={} dest={} tag={} cooked={} lock={:?}",
                    p.id, p.destination_map, p.destination_spawn_tag, p.from_cooked_package, p.locked_by_story_flag
                );
            }
            assert!(
                !set.portals().is_empty(),
                "{map_stem} must have at least one active portal (cooked or built-in)"
            );
        }
    }

    #[test]
    fn fast_travel_network_discovery_gating_sorting_and_bidirectional_round_trip() {
        let mut net = FastTravelNetworkState::new_vertical_slice();
        assert!(net.discovery_gating_enabled());

        // Start in Windshear Waste (`Glacial_P`): auto-discovers Glacial_P; SouthernShelf_P &
        // Sanctuary_P remain discovery-gated until unlocked.
        assert!(net.set_current_map("Glacial_P"));
        assert!(net.is_discovered("Glacial_P"));
        assert!(!net.is_discovered("SouthernShelf_P"));
        assert!(!net.is_discovered("Sanctuary_P"));

        // Selecting an undiscovered destination must fail with `UndiscoveredDestination`.
        assert_eq!(
            net.select_destination("Sanctuary", None),
            Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: "Sanctuary".to_string(),
                map_package_name: "Sanctuary_P".to_string(),
            })
        );
        assert_eq!(
            net.select_destination("Liar's Berg", None),
            Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: "SouthernShelfTown".to_string(),
                map_package_name: "SouthernShelf_P".to_string(),
            })
        );

        // Path traversal and empty inputs are rejected safely.
        assert!(matches!(
            net.select_destination("", None),
            Err(FastTravelSelectionError::UnsafeOrEmptyInput(_))
        ));
        assert!(matches!(
            net.select_destination("../Sanctuary_P", None),
            Err(FastTravelSelectionError::UnsafeOrEmptyInput(_))
        ));
        assert!(matches!(
            net.select_destination("Sanctuary\0", None),
            Err(FastTravelSelectionError::UnsafeOrEmptyInput(_))
        ));

        // Ingest synthetic cooked `FastTravelStationDefinition`s: `AlphaStation` (`alphaoutpost_p`,
        // `bInitiallyActive=true`), `BetaStation` (`BetaRidge_P`, `bInitiallyActive=false`), and
        // `GammaOneWay` (`bSendOnly=true`), while `BadStation` (`../EvilMap_P`) is skipped.
        let cooked_pkg_bytes = make_synthetic_travel_defs_package();
        let cooked_pkg = Package::from_decoded(
            PathBuf::new(),
            "SyntheticTravelDefs".to_string(),
            cooked_pkg_bytes,
        )
        .expect("synthetic travel defs package must load");
        let extracted = extract_travel_definitions_from_package(&cooked_pkg);
        let ingested = net.ingest_cooked_definitions(&extracted, None);
        assert_eq!(ingested, 3);
        // `bInitiallyActive` cooked definition (`AlphaStation`) is auto-discovered immediately.
        assert!(net.is_discovered("AlphaStation"));
        assert!(net.select_destination("AlphaStation", None).is_ok());
        // `BetaStation` (`bInitiallyActive=false`) stays discovery-gated until discovered.
        assert!(!net.is_discovered("BetaStation"));
        assert_eq!(
            net.select_destination("BetaStation", None),
            Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: "BetaStation".to_string(),
                map_package_name: "BetaRidge_P".to_string(),
            })
        );
        // `bSendOnly` station (`GammaOneWay`) must be rejected cleanly.
        assert_eq!(
            net.select_destination("GammaOneWay", None),
            Err(FastTravelSelectionError::SendOnlyStation {
                station_id: "GammaOneWay".to_string(),
            })
        );

        // Discover Southern Shelf (`Liar's Berg`) and Sanctuary, then verify bidirectional
        // round-trip travel across Glacial_P -> SouthernShelf_P -> Sanctuary_P -> Glacial_P.
        assert!(net.discover_map("LiarsBerg"));
        assert!(net.discover_station("Sanctuary"));
        assert!(net.is_discovered("SouthernShelf_P"));
        assert!(net.is_discovered("Sanctuary_P"));

        // Verify all 4 deterministic sorting modes.
        let by_story: Vec<String> = net
            .destinations_sorted(FastTravelDestinationSort::StoryOrder)
            .into_iter()
            .map(|n| n.map_package_name)
            .collect();
        let pos_glacial = by_story.iter().position(|m| m == "Glacial_P").unwrap();
        let pos_shelf = by_story.iter().position(|m| m == "SouthernShelf_P").unwrap();
        let pos_sanc = by_story.iter().position(|m| m == "Sanctuary_P").unwrap();
        assert!(pos_glacial < pos_shelf && pos_shelf < pos_sanc);

        let by_sanc_first = net.destinations_sorted(FastTravelDestinationSort::SanctuaryFirst);
        assert_eq!(by_sanc_first[0].map_package_name, "Sanctuary_P");

        let by_alpha = net.destinations_sorted(FastTravelDestinationSort::Alphabetical);
        for pair in by_alpha.windows(2) {
            assert!(
                pair[0].display_name.to_ascii_lowercase()
                    <= pair[1].display_name.to_ascii_lowercase()
            );
        }

        // Add an undiscovered runtime station and verify `DiscoveredFirst` puts discovered nodes first.
        let locked_def = ExtractedTravelDef {
            export_path: "GD_FastTravelStations.Frost.IceWest".to_string(),
            station_id: "IceWest".to_string(),
            display_name: "Three Horns Valley".to_string(),
            level_name: "Frost_P".to_string(),
            initially_active: false,
            send_only: false,
        };
        assert_eq!(net.ingest_cooked_definitions(&[locked_def], None), 1);
        let by_disc = net.destinations_sorted(FastTravelDestinationSort::DiscoveredFirst);
        // Undiscovered nodes (`BetaRidge_P`, `Frost_P`) must sort strictly after discovered nodes.
        let first_locked = by_disc.iter().position(|n| !n.discovered).unwrap();
        assert!(by_disc[..first_locked].iter().all(|n| n.discovered));
        assert!(by_disc[first_locked..].iter().all(|n| !n.discovered));
        assert!(by_disc[first_locked..].iter().any(|n| n.map_package_name == "Frost_P"));
        assert!(by_disc[first_locked..].iter().any(|n| n.map_package_name == "BetaRidge_P"));

        // Seamless bidirectional round-trip hops:
        // 1. Glacial_P -> SouthernShelf_P (Liar's Berg)
        let req1 = net
            .select_destination("Liar's Berg", None)
            .expect("Glacial -> SouthernShelf");
        assert_eq!(req1.target_map_name, "SouthernShelf_P");
        assert!(!req1.is_same_map);
        assert!(net.set_current_map(&req1.target_map_name));

        // 2. SouthernShelf_P -> Sanctuary_P
        let req2 = net
            .select_destination("Sanctuary_P", None)
            .expect("SouthernShelf -> Sanctuary");
        assert_eq!(req2.target_map_name, "Sanctuary_P");
        assert!(!req2.is_same_map);
        assert!(net.set_current_map(&req2.target_map_name));

        // 3. Sanctuary_P -> Glacial_P (Windshear Waste)
        let req3 = net
            .select_destination("Windshear Waste", None)
            .expect("Sanctuary -> Glacial");
        assert_eq!(req3.target_map_name, "Glacial_P");
        assert!(!req3.is_same_map);
        assert!(net.set_current_map(&req3.target_map_name));

        // Same-map warp gating: allowed by default, rejected when `allow_same_map_warp = false`.
        let same_ok = net
            .select_destination("Glacial_P", None)
            .expect("same-map warp allowed by default");
        assert!(same_ok.is_same_map);
        net.set_allow_same_map_warp(false);
        assert!(matches!(
            net.select_destination("Glacial_P", None),
            Err(FastTravelSelectionError::AlreadyAtDestination { .. })
        ));

        // Carryover sync round-trip preserves discovered zones cleanly.
        let mut carryover = CampaignTravelCarryover::default();
        net.export_to_carryover(&mut carryover);
        let mut restored = FastTravelNetworkState::new_vertical_slice();
        restored.sync_from_carryover(&carryover);
        assert!(restored.is_discovered("Glacial_P"));
        assert!(restored.is_discovered("SouthernShelf_P"));
        assert!(restored.is_discovered("Sanctuary_P"));
    }

    #[test]
    fn arrival_spawn_point_matching_prefers_exact_station_and_guards_non_finite_exits() {
        let mut st_main = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [100.0, 200.0, 50.0],
            Rotator::new(0, 16384, 0),
            vec![
                // Corrupt NaN exit must be skipped cleanly!
                StationExitPoint {
                    path: "Exit_Broken".to_string(),
                    location: [f32::NAN, 0.0, 0.0],
                    rotation: Rotator::default(),
                    yaw_deg: 0.0,
                },
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
                    [120.0, 200.0, 50.0],
                    Rotator::new(0, 16384, 0),
                ),
            ],
        )
        .unwrap();
        st_main.travel_definition = Some("GD_FastTravelStations.Sanctuary.Sanctuary".to_string());

        let mut st_secondary = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_1",
            TravelStationKind::FastTravel,
            [500.0, 600.0, 50.0],
            Rotator::new(0, 32768, 0),
            vec![
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.StationTeleporterExitPoint_10",
                    [520.0, 600.0, 50.0],
                    Rotator::new(0, 32768, 0),
                ),
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.ExitTag_NorthGate",
                    [540.0, 610.0, 50.0],
                    Rotator::new(0, 8192, 0),
                ),
            ],
        )
        .unwrap();
        st_secondary.travel_definition =
            Some("GD_FastTravelStations.SouthernShelf.SouthernShelfTown".to_string());

        let state = FastTravelStationsState::from_stations(vec![st_main, st_secondary]);

        // 1. Exact station + spawn tag match.
        let exact = state
            .resolve_arrival_spawn(Some("SouthernShelfTown"), Some("ExitTag_NorthGate"))
            .expect("exact station+tag match");
        assert_eq!(exact.matched_by, ArrivalSpawnMatchKind::ExactStationExit);
        assert_eq!(exact.location, [540.0, 610.0, 50.0]);
        assert!((exact.yaw_deg - 45.0).abs() < 1.0e-3);

        // 2. Matched station primary finite exit (skips NaN exit 0 cleanly!).
        let primary_match = state
            .resolve_arrival_spawn(Some("Sanctuary"), None)
            .expect("matched station primary finite exit");
        assert_eq!(
            primary_match.matched_by,
            ArrivalSpawnMatchKind::MatchedStationPrimaryExit
        );
        assert_eq!(primary_match.location, [120.0, 200.0, 50.0]);
        assert!(primary_match.location.iter().all(|c| c.is_finite()));

        // 3. Tag-only match across stations when station ID is unknown.
        let tag_match = state
            .resolve_arrival_spawn(Some("UnknownStation"), Some("ExitTag_NorthGate"))
            .expect("tag fallback match");
        assert_eq!(tag_match.matched_by, ArrivalSpawnMatchKind::MatchedExitTag);
        assert_eq!(tag_match.location, [540.0, 610.0, 50.0]);

        // 4. Primary FastTravel fallback when neither station ID nor tag matches.
        let fallback = state
            .resolve_arrival_spawn(Some("OtherStation"), None)
            .expect("primary fallback");
        assert_eq!(
            fallback.matched_by,
            ArrivalSpawnMatchKind::PrimaryFastTravelFallback
        );
        assert_eq!(fallback.location, [120.0, 200.0, 50.0]);

        // 5. ResurrectCheckpoint fallback when no FastTravel station exists.
        let cp = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.ResurrectTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            [300.0, 300.0, 25.0],
            Rotator::default(),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.CheckpointExit_0",
                [310.0, 300.0, 25.0],
                Rotator::default(),
            )],
        )
        .unwrap();
        let cp_only = FastTravelStationsState::from_stations(vec![cp]);
        let cp_match = cp_only
            .resolve_arrival_spawn(None, None)
            .expect("checkpoint fallback");
        assert_eq!(
            cp_match.matched_by,
            ArrivalSpawnMatchKind::ResurrectCheckpointFallback
        );
        assert_eq!(cp_match.location, [310.0, 300.0, 25.0]);
    }

    #[test]
    fn station_activation_deploy_countdown_cancel_warp_arrival_and_nan_guards() {
        let mut act = FastTravelActivationState::new();
        assert_eq!(act.phase(), FastTravelStationPhase::Dormant);
        assert_eq!(act.deploy_progress(), 0.0);
        assert!(!act.is_input_locked());

        // Deploy station with NaN duration falls back cleanly to DEFAULT_STATION_DEPLOY_SECS.
        assert!(act.begin_deploy("FastTravelStation_0", f32::NAN));
        assert_eq!(act.phase(), FastTravelStationPhase::Deploying);
        act.advance(f32::NAN);
        act.advance(-1.0);
        assert_eq!(act.phase(), FastTravelStationPhase::Deploying);
        act.advance(DEFAULT_STATION_DEPLOY_SECS * 0.5);
        assert!(act.deploy_progress() > 0.45 && act.deploy_progress() < 0.55);
        act.advance(DEFAULT_STATION_DEPLOY_SECS);
        assert_eq!(act.phase(), FastTravelStationPhase::MenuOpen);
        assert_eq!(act.deploy_progress(), 1.0);

        let req = MapTransitionRequest {
            target_map_name: "Sanctuary_P".to_string(),
            target_station_id: "Sanctuary".to_string(),
            target_display_name: "Sanctuary".to_string(),
            target_upk_path: PathBuf::from("Sanctuary_P.upk"),
            is_same_map: false,
        };

        // Confirm destination -> cancellable Countdown -> cancel returns to MenuOpen!
        assert!(act.confirm_destination(req.clone(), 0.5, 1.0));
        assert_eq!(act.phase(), FastTravelStationPhase::Countdown);
        act.advance(0.2);
        assert!((act.countdown_remaining_secs() - 0.3).abs() < 1.0e-4);
        assert!(act.countdown_progress() > 0.35 && act.countdown_progress() < 0.45);
        assert!(!act.is_input_locked());
        assert!(act.cancel_countdown());
        assert_eq!(act.phase(), FastTravelStationPhase::MenuOpen);

        // Confirm again and let countdown overflow cleanly into Warping -> ReadyToLoad.
        assert!(act.confirm_destination(req.clone(), 0.3, 1.0));
        act.advance(0.5); // 0.3 finishes countdown, 0.2 advances warp tunnel!
        assert_eq!(act.phase(), FastTravelStationPhase::Warping);
        assert!(act.is_input_locked());
        assert!(!act.cancel_countdown());
        assert!(!act.close_menu());
        assert!(act.tunnel_alpha() > 0.15 && act.tunnel_alpha() < 0.25);
        assert_eq!(act.warp_state().phase_label(), "warp_tunnel_in");
        assert!((act.warp_state().remaining_secs() - 0.8).abs() < 1.0e-4);

        act.advance(0.8);
        assert_eq!(act.phase(), FastTravelStationPhase::ReadyToLoad);
        assert_eq!(act.tunnel_alpha(), 1.0);
        let ready = act
            .take_ready_request()
            .expect("ready transition request must be emitted");
        assert_eq!(ready, req);
        assert_eq!(act.phase(), FastTravelStationPhase::Dormant);

        // Arrival flash fades out cleanly to Dormant.
        act.begin_arrival_flash(0.5);
        assert_eq!(act.phase(), FastTravelStationPhase::Arriving);
        assert_eq!(act.arrival_flash_alpha(), 1.0);
        act.advance(0.25);
        assert!((act.arrival_flash_alpha() - 0.5).abs() < 1.0e-4);
        act.advance(0.25);
        assert_eq!(act.phase(), FastTravelStationPhase::Dormant);
        assert_eq!(act.arrival_flash_alpha(), 0.0);
    }

    #[test]
    fn southern_shelf_arrival_prefers_waterfront_to_glacial_over_generic_fast_travel() {
        // Synthetic SouthernShelf_P layout: generic FastTravelStation_0 in town +
        // LevelTravelStation_0 (`WaterfrontToGlacial`) at the Windshear Waste arrival dock.
        let mut generic_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [900.0, 800.0, 100.0],
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.StationTeleporterExitPoint_0",
                [920.0, 800.0, 100.0],
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        generic_ft.level = "SouthernShelf_P".to_string();
        generic_ft.travel_definition =
            Some("GD_FastTravelStations.SouthernShelf.SouthernShelfTown".to_string());

        let mut dock_arrival = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            [120.0, 40.0, 20.0],
            Rotator::new(0, 8192, 0),
            vec![
                // Corrupt NaN exit must be skipped cleanly in favor of the finite dock exit.
                StationExitPoint {
                    path: "TheWorld.PersistentLevel.Exit_Bad".to_string(),
                    location: [f32::NAN, 0.0, 0.0],
                    rotation: Rotator::default(),
                    yaw_deg: 0.0,
                },
                StationExitPoint::new(
                    "TheWorld.PersistentLevel.StationTeleporterExitPoint_Dock0",
                    [150.0, 60.0, 25.0],
                    Rotator::new(0, 8192, 0),
                ),
            ],
        )
        .unwrap();
        dock_arrival.level = "SouthernShelf_Dynamic".to_string();
        dock_arrival.travel_definition =
            Some("GD_LevelTravelStations.SouthernShelf.WaterfrontToGlacial".to_string());
        dock_arrival.can_resurrect = false;

        let state = FastTravelStationsState::from_stations(vec![generic_ft.clone()])
            .with_level_travel_arrivals(vec![dock_arrival.clone()]);

        // `SouthernShelf_P` prefers `WaterfrontToGlacial` / `LevelTravelStation_0` over generic
        // Fast Travel exits via both `initial_arrival_exit_point` and `initial_spawn_exit_point`.
        let (loc, yaw) = state
            .initial_arrival_exit_point("SouthernShelf_P")
            .expect("SouthernShelf_P must resolve dock arrival");
        assert_eq!(loc, [150.0, 60.0, 25.0]);
        assert!((yaw - 45.0).abs() < 1.0e-3);
        assert_eq!(
            state.initial_arrival_exit_point("SouthernShelf.upk"),
            Some(([150.0, 60.0, 25.0], yaw))
        );
        assert_eq!(
            state.initial_spawn_exit_point(),
            Some(([150.0, 60.0, 25.0], yaw))
        );

        // `resolve_arrival_spawn` for SouthernShelf_P without an explicit town tag also prefers
        // the Windshear Waste dock arrival, while an explicit town station ID still resolves to town.
        let resolved_dock = state
            .resolve_arrival_spawn(Some("SouthernShelf_P"), None)
            .expect("SouthernShelf_P arrival spawn");
        assert_eq!(resolved_dock.location, [150.0, 60.0, 25.0]);
        assert_eq!(
            resolved_dock.station_path,
            "TheWorld.PersistentLevel.LevelTravelStation_0"
        );
        let resolved_town = state
            .resolve_arrival_spawn(Some("SouthernShelfTown"), None)
            .expect("explicit town Fast Travel station still resolves directly");
        assert_eq!(resolved_town.location, [920.0, 800.0, 100.0]);

        // Non-SouthernShelf map names keep primary Fast Travel exit logic strictly invariant.
        let (sanc_loc, sanc_yaw) = state
            .initial_arrival_exit_point("Sanctuary_P")
            .expect("Sanctuary_P falls back to primary FastTravel exit");
        assert_eq!(sanc_loc, [920.0, 800.0, 100.0]);
        assert!((sanc_yaw - 90.0).abs() < 1.0e-3);

        // When `WaterfrontToGlacial` / `LevelTravelStation_0` is absent, `SouthernShelf_P`
        // falls back gracefully to the primary Fast Travel exit.
        let fallback_only = FastTravelStationsState::from_stations(vec![generic_ft]);
        let (fb_loc, fb_yaw) = fallback_only
            .initial_arrival_exit_point("SouthernShelf_P")
            .expect("SouthernShelf_P must fall back cleanly when dock station is absent");
        assert_eq!(fb_loc, [920.0, 800.0, 100.0]);
        assert!((fb_yaw - 90.0).abs() < 1.0e-3);
    }

    #[test]
    fn southern_shelf_arrival_prefers_waterfront_to_glacial_inside_stations_and_lt0_fallback() {
        let generic_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [800.0, 100.0, 50.0],
            Rotator::new(0, 0, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_Town0",
                [820.0, 100.0, 50.0],
                Rotator::new(0, 0, 0),
            )],
        )
        .unwrap();

        // Station named `LevelTravelStation_0` (no `WaterfrontToGlacial` string) still takes
        // priority over generic FastTravel on `SouthernShelf_P`.
        let lt0_only = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            [200.0, 50.0, 10.0],
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_LT0",
                [210.0, 55.0, 12.0],
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        let state_lt0 = FastTravelStationsState::from_stations(vec![generic_ft.clone(), lt0_only.clone()]);
        assert_eq!(
            state_lt0.initial_arrival_exit_point("SouthernShelf_P"),
            Some(([210.0, 55.0, 12.0], 90.0))
        );

        // Explicit `WaterfrontToGlacial` ranks ahead of a generic `LevelTravelStation_0`.
        let mut w2g = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_1",
            TravelStationKind::ResurrectCheckpoint,
            [40.0, 20.0, 5.0],
            Rotator::new(0, 32768, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_WaterfrontToGlacial",
                [45.0, 25.0, 8.0],
                Rotator::new(0, 32768, 0),
            )],
        )
        .unwrap();
        w2g.travel_definition = Some("GD_LevelTravel.WaterfrontToGlacial".to_string());
        let state_both = FastTravelStationsState::from_stations(vec![generic_ft, lt0_only, w2g]);
        assert_eq!(
            state_both.initial_arrival_exit_point("southern_shelf"),
            Some(([45.0, 25.0, 8.0], 180.0))
        );
    }

    #[test]
    fn wd9_arrival_spawn_resolution_portal_vs_fast_travel_vs_player_start_and_fallback() {
        let zero_fb = ([0.0f32, 0.0, 0.0], 0.0f32);
        let mk_station = |path: &str,
                          level: &str,
                          kind: TravelStationKind,
                          def: &str,
                          loc: [f32; 3],
                          yaw: i32,
                          exit_path: &str,
                          exit_loc: [f32; 3]| {
            let rot = Rotator::new(0, yaw, 0);
            let exit = StationExitPoint::new(exit_path, exit_loc, rot);
            let mut st = PlacedTravelStation::synthetic(path, kind, loc, rot, vec![exit]).unwrap();
            st.level = level.to_string();
            st.travel_definition = Some(def.to_string());
            st
        };

        // 1. SouthernShelf_P: town Fast Travel station + two distinct LevelTravelStation docks
        //    (Windshear Waste barge `WaterfrontToGlacial` and Claptrap's ship `WaterfrontToIce`).
        let shelf_ft = mk_station(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            "SouthernShelf_P",
            TravelStationKind::FastTravel,
            "GD_FastTravelStations.SouthernShelf.SouthernShelfTown",
            [900.0, 400.0, 80.0],
            16384,
            "TheWorld.PersistentLevel.Exit_TownFT",
            [920.0, 400.0, 80.0],
        );
        let shelf_barge = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            "SouthernShelf_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.SouthernShelf.WaterfrontToGlacial",
            [100.0, 50.0, 20.0],
            8192,
            "TheWorld.PersistentLevel.Exit_BargeDock",
            [130.0, 60.0, 22.0],
        );
        let shelf_ship = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_1",
            "SouthernShelf_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.SouthernShelf.WaterfrontToIce",
            [2400.0, -200.0, 40.0],
            32768,
            "TheWorld.PersistentLevel.Exit_ClaptrapShipDock",
            [2430.0, -210.0, 44.0],
        );

        let shelf_state = FastTravelStationsState::from_stations(vec![shelf_ft])
            .with_map_name("SouthernShelf_P")
            .with_level_travel_arrivals(vec![shelf_barge, shelf_ship]);

        // Glacial_P -> SouthernShelf_P via barge portal resolves to barge dock, NOT town FT.
        let from_glacial = resolve_arrival_spawn(
            &shelf_state,
            "SouthernShelf_P",
            Some("SouthernShelfFromGlacial"),
            zero_fb,
        );
        assert_eq!(from_glacial.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(from_glacial.location, [130.0, 60.0, 22.0]);
        assert!((from_glacial.yaw_deg - 45.0).abs() < 1.0e-3);

        // Ice_P -> SouthernShelf_P return via Claptrap's ship resolves to ship dock (NOT barge!).
        let from_ice = resolve_arrival_spawn(
            &shelf_state,
            "SouthernShelf_P",
            Some("SouthernShelfFromIce"),
            zero_fb,
        );
        assert_eq!(from_ice.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(from_ice.location, [2430.0, -210.0, 44.0]);
        assert!((from_ice.yaw_deg - 180.0).abs() < 1.0e-3);

        // Fast Travel warp to Liar's Berg resolves to FastTravelStation_0, NEVER a zone dock!
        let ft_req =
            ArrivalSpawnRequest::for_fast_travel("SouthernShelf_P", Some("Liar's Berg"), zero_fb);
        let ft_warp = shelf_state.resolve_arrival_pose(&ft_req);
        assert_eq!(ft_warp.source, ArrivalSpawnSource::MatchedFastTravelStation);
        assert_eq!(ft_warp.location, [920.0, 400.0, 80.0]);
        assert!((ft_warp.yaw_deg - 90.0).abs() < 1.0e-3);

        // 2. Bidirectional return tag helpers + Glacial_P barge exit resolution.
        let glacial_portals = early_game_level_portals_for_map("Glacial_P");
        assert_eq!(glacial_portals[0].return_arrival_tag(), "GlacialFromSouthernShelf");
        assert_eq!(
            inverse_arrival_tag("SouthernShelfFromGlacial", "SouthernShelf_P").as_deref(),
            Some("GlacialFromSouthernShelf")
        );
        assert_eq!(
            inverse_arrival_tag("WaterfrontToGlacial", "SouthernShelf_P").as_deref(),
            Some("GlacialFromSouthernShelf")
        );

        let glacial_barge = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            "Glacial_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.Glacial.GlacialToWaterfront",
            [3100.0, 120.0, 60.0],
            49152,
            "TheWorld.PersistentLevel.Exit_GlacialBarge",
            [3080.0, 125.0, 62.0],
        );
        let glacial_intro_loc = [10.0, 10.0, 10.0];
        let glacial_intro_start = PlacedPlayerStart::synthetic(
            "TheWorld.PersistentLevel.PlayerStart_0",
            Some("IntroSpawn"),
            glacial_intro_loc,
            Rotator::default(),
        )
        .unwrap();
        let glacial_state = FastTravelStationsState::empty()
            .with_map_name("Glacial_P")
            .with_level_travel_arrivals(vec![glacial_barge])
            .with_player_starts(vec![glacial_intro_start]);

        let back_req =
            ArrivalSpawnRequest::for_portal("SouthernShelf_P", "Glacial_P", None, zero_fb);
        let back_to_glacial = glacial_state.resolve_arrival_pose(&back_req);
        assert_eq!(back_to_glacial.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(back_to_glacial.location, [3080.0, 125.0, 62.0]);
        assert!((back_to_glacial.yaw_deg - 270.0).abs() < 1.0e-3);

        // 3. Ice_P <-> Sanctuary_P outer gate bidirectional matching + PlayerStart tag matching.
        let sanc_ft = mk_station(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            "Sanctuary_P",
            TravelStationKind::FastTravel,
            "GD_FastTravelStations.Sanctuary.Sanctuary",
            [500.0, 500.0, 100.0],
            16384,
            "TheWorld.PersistentLevel.Exit_SanctuaryPlaza",
            [515.0, 500.0, 100.0],
        );
        let sanc_gate = mk_station(
            "TheWorld.PersistentLevel.LevelTravelStation_0",
            "Sanctuary_P",
            TravelStationKind::ResurrectCheckpoint,
            "GD_LevelTravelStations.Sanctuary.SanctuaryToIce",
            [-400.0, -600.0, 30.0],
            0,
            "TheWorld.PersistentLevel.Exit_SanctuaryGate",
            [-380.0, -590.0, 32.0],
        );
        let sanc_state = FastTravelStationsState::from_stations(vec![sanc_ft])
            .with_map_name("Sanctuary_P")
            .with_level_travel_arrivals(vec![sanc_gate]);

        // Outer gate portal from Three Horns Divide places player at Sanctuary gate, not FT plaza.
        let sanc_portal = resolve_arrival_spawn(
            &sanc_state,
            "Sanctuary_P",
            Some("SanctuaryFromIce"),
            zero_fb,
        );
        assert_eq!(sanc_portal.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(sanc_portal.location, [-380.0, -590.0, 32.0]);

        // Fast Travel via `Station_Sanctuary` lands at Sanctuary plaza Fast Travel station.
        let sanc_fast = resolve_arrival_spawn(
            &sanc_state,
            "Sanctuary_P",
            Some("Station_Sanctuary"),
            zero_fb,
        );
        assert_eq!(sanc_fast.source, ArrivalSpawnSource::MatchedFastTravelStation);
        assert_eq!(sanc_fast.location, [515.0, 500.0, 100.0]);

        // Walking back Sanctuary_P -> Ice_P matches tagged cooked `PlayerStart` (`IceFromSanctuary`).
        let ice_gate_loc = [1800.0, 220.0, 48.0];
        let ice_gate_start = PlacedPlayerStart::synthetic(
            "TheWorld.PersistentLevel.WillowPlayerStart_OuterGate",
            Some("IceFromSanctuary"),
            ice_gate_loc,
            Rotator::new(0, 32768, 0),
        )
        .unwrap();
        let ice_state = FastTravelStationsState::empty()
            .with_map_name("Ice_P")
            .with_player_starts(vec![ice_gate_start]);
        let ice_return = resolve_arrival_spawn(
            &ice_state,
            "Ice_P",
            Some("IceFromSanctuary"),
            zero_fb,
        );
        assert_eq!(ice_return.source, ArrivalSpawnSource::MatchedPlayerStart);
        assert_eq!(ice_return.location, [1800.0, 220.0, 48.0]);
        assert!((ice_return.yaw_deg - 180.0).abs() < 1.0e-3);

        // 4. Fallback when tag is absent: prefers primary FT on populated map, CallerFallback on empty.
        let custom_fb_a = ([1.0, 2.0, 3.0], 15.0);
        let untagged_sanc = resolve_arrival_spawn(&sanc_state, "Sanctuary_P", None, custom_fb_a);
        assert_eq!(untagged_sanc.source, ArrivalSpawnSource::PrimaryFastTravelFallback);
        assert_eq!(untagged_sanc.location, [515.0, 500.0, 100.0]);

        let empty_state = FastTravelStationsState::empty();
        let custom_fb_b = ([77.0, 88.0, 99.0], 135.0);
        let caller_fb = resolve_arrival_spawn(&empty_state, "Ice_P", None, custom_fb_b);
        assert_eq!(caller_fb.source, ArrivalSpawnSource::CallerFallback);
        assert_eq!(caller_fb.location, [77.0, 88.0, 99.0]);
        assert!((caller_fb.yaw_deg - 135.0).abs() < 1.0e-3);

        // Non-finite caller fallback sanitizes cleanly to finite zone fallback!
        let bad_fb = ([f32::NAN, f32::INFINITY, 0.0], f32::NAN);
        let nan_fb = resolve_arrival_spawn(&empty_state, "Ice_P", None, bad_fb);
        assert_eq!(nan_fb.source, ArrivalSpawnSource::CallerFallback);
        assert!(nan_fb.location.iter().all(|c| c.is_finite()));
        assert!(nan_fb.yaw_deg.is_finite());
        assert_eq!(nan_fb.location, [0.0, 0.0, 128.0]);
    }

    #[test]
    fn wd9_station_proximity_discovery_idempotent_unlock_and_persistence() {
        let ice_loc = [1200.0, 300.0, 50.0];
        let ice_exit = StationExitPoint::new(
            "TheWorld.PersistentLevel.Exit_Ice0",
            [1220.0, 300.0, 50.0],
            Rotator::default(),
        );
        let mut ice_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            ice_loc,
            Rotator::default(),
            vec![ice_exit],
        )
        .unwrap();
        ice_ft.level = "Ice_P".to_string();
        ice_ft.travel_definition = Some("GD_FastTravelStations.Ice.IceEast".to_string());

        let cp_loc = [100.0, 100.0, 50.0];
        let mut checkpoint = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.ResurrectTravelStation_0",
            TravelStationKind::ResurrectCheckpoint,
            cp_loc,
            Rotator::default(),
            Vec::new(),
        )
        .unwrap();
        checkpoint.level = "Ice_P".to_string();

        let mut placed = FastTravelStationsState::from_stations(vec![ice_ft.clone(), checkpoint.clone()])
            .with_map_name("Ice_P");
        let mut net = FastTravelNetworkState::new_early_campaign();
        assert!(net.set_current_map("Glacial_P"));
        assert!(!net.is_discovered("Ice_P"));
        assert!(matches!(
            net.select_destination("IceEast", None),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));

        // Non-finite inputs and negative radius return empty without mutating state.
        assert!(placed.discover_nearby_stations([f32::NAN, 0.0, 0.0], 500.0).is_empty());
        assert!(placed.discover_nearby_stations(ice_loc, -50.0).is_empty());
        assert!(placed.discover_nearby_stations(ice_loc, f32::NAN).is_empty());

        // Standing right on top of a New-U ResurrectCheckpoint must NOT discover a Fast Travel station.
        assert!(net.discover_nearby_stations(&mut placed, cp_loc, 250.0).is_empty());
        assert!(!net.is_discovered("Ice_P"));

        // Approaching within radius discovers `Three Horns - Divide` ONCE and unlocks travel destination!
        let newly = net.discover_nearby_stations(&mut placed, [1000.0, 300.0, 50.0], 300.0);
        assert_eq!(newly, vec!["Three Horns - Divide".to_string()]);
        assert!(placed.is_station_discovered("IceEast"));
        assert!(net.is_discovered("Ice_P"));
        let req = net
            .select_destination("Three Horns - Divide", None)
            .expect("discovered station must immediately unlock travel destination");
        assert_eq!(req.target_map_name, "Ice_P");
        assert_eq!(req.target_station_id, "IceEast");

        // Re-evaluating inside range or leaving & re-entering is strictly idempotent (empty Vec).
        assert!(net.discover_nearby_stations(&mut placed, ice_loc, 300.0).is_empty());
        assert!(net.discover_nearby_stations(&mut placed, [0.0, 0.0, 0.0], 300.0).is_empty());
        assert!(net.discover_nearby_stations(&mut placed, ice_loc, 300.0).is_empty());

        // Save persistence round-trip: seeded stations do NOT re-emit duplicate HUD notifications.
        let saved_placed_ids = placed.discovered_station_ids();
        assert_eq!(saved_placed_ids, vec!["IceEast".to_string()]);
        let mut reloaded_placed =
            FastTravelStationsState::from_stations(vec![ice_ft, checkpoint]).with_map_name("Ice_P");
        reloaded_placed.seed_discovered_stations(&saved_placed_ids);
        assert!(reloaded_placed.is_station_discovered("IceEast"));
        assert!(reloaded_placed.discover_nearby_stations(ice_loc, 400.0).is_empty());

        let saved_net_ids = net.export_discovered_station_ids();
        let mut reloaded_net = FastTravelNetworkState::new_early_campaign();
        reloaded_net.sync_from_station_ids(&saved_net_ids);
        assert!(reloaded_net.is_discovered("Ice_P"));
        assert!(reloaded_net.is_discovered("Glacial_P"));
        assert!(!reloaded_net.is_discovered("Sanctuary_P"));
    }

    #[test]
    fn wd9_cooked_package_scans_player_starts_and_station_object_definitions() {
        let zero_fb = ([0.0f32, 0.0, 0.0], 0.0f32);
        let mut b = ow_package::testkit::PackageBuilder::new_empty();
        let engine = b.add_import("Core", "Package", 0, "Engine");
        let willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_world = b.add_import("Core", "Class", engine, "World");
        let cls_level = b.add_import("Core", "Class", engine, "Level");
        let cls_player_start = b.add_import("Core", "Class", willow, "WillowPlayerStart");
        let cls_ft_obj = b.add_import("Core", "Class", willow, "FastTravelStationObject");
        let cls_lt_obj = b.add_import("Core", "Class", willow, "LevelTravelStationObject");
        let cls_def = b.add_import("Core", "Class", willow, "FastTravelStationDefinition");

        let world_ref = b.add_export_with(ow_package::testkit::Export::new(cls_world, "TheWorld", vec![0; 4]));
        let mut level_exp = ow_package::testkit::Export::new(cls_level, "PersistentLevel", vec![0; 4]);
        level_exp.outer = world_ref;
        let level_ref = b.add_export_with(level_exp);

        // Station definition asset (`StationDisplayName = "Synth Outpost"`).
        let mut def_payload = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        def_payload.extend(b.str_tag("StationDisplayName", "Synth Outpost"));
        def_payload.extend(b.name_tag("StationLevelName", "SynthZone_P"));
        def_payload.extend(b.none());
        let def_ref = b.add_export_with(ow_package::testkit::Export::new(cls_def, "SynthOutpostDef", def_payload));

        // WillowPlayerStart with `PlayerStartTag = "SynthFromGlacial"`.
        let mut ps_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let ps_loc: Vec<u8> = [320.0f32, -110.0, 48.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        let ps_rot: Vec<u8> = [0i32, 16384, 0].iter().flat_map(|v| v.to_le_bytes()).collect();
        ps_payload.extend(b.struct_tag("Location", "Vector", &ps_loc));
        ps_payload.extend(b.struct_tag("Rotation", "Rotator", &ps_rot));
        ps_payload.extend(b.name_tag("PlayerStartTag", "SynthFromGlacial"));
        ps_payload.extend(b.none());
        let mut ps_exp = ow_package::testkit::Export::new(cls_player_start, "WillowPlayerStart_0", ps_payload);
        ps_exp.outer = level_ref;
        b.add_export_with(ps_exp);

        // FastTravelStationObject using `StationDefinition` fallback property.
        let mut ft_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let ft_loc: Vec<u8> = [800.0f32, 200.0, 64.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        ft_payload.extend(b.struct_tag("Location", "Vector", &ft_loc));
        ft_payload.extend(b.object_tag("StationDefinition", def_ref));
        ft_payload.extend(b.none());
        let mut ft_exp = ow_package::testkit::Export::new(cls_ft_obj, "FastTravelStationObject_0", ft_payload);
        ft_exp.outer = level_ref;
        b.add_export_with(ft_exp);

        // LevelTravelStationObject using `Tag`.
        let mut lt_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let lt_loc: Vec<u8> = [-250.0f32, 40.0, 16.0].iter().flat_map(|v| v.to_le_bytes()).collect();
        lt_payload.extend(b.struct_tag("Location", "Vector", &lt_loc));
        lt_payload.extend(b.name_tag("Tag", "SynthToIce"));
        lt_payload.extend(b.none());
        let mut lt_exp = ow_package::testkit::Export::new(cls_lt_obj, "LevelTravelStationObject_0", lt_payload);
        lt_exp.outer = level_ref;
        b.add_export_with(lt_exp);

        let pkg = Package::from_decoded(PathBuf::new(), "SynthZone_P".to_string(), b.build())
            .expect("decode synthetic package");
        let bounds = aabb_corners(FALLBACK_LOCAL_MIN, FALLBACK_LOCAL_MAX);
        let scanned = scan_level_stations(&pkg, "SynthZone_P", &bounds, &bounds)
            .expect("scan synthetic level stations");

        assert_eq!(scanned.stations.len(), 1);
        assert_eq!(scanned.stations[0].kind, TravelStationKind::FastTravel);
        assert_eq!(scanned.stations[0].travel_definition.as_deref(), Some("SynthOutpostDef"));
        assert_eq!(scanned.level_travel_arrivals.len(), 1);
        assert_eq!(scanned.player_starts.len(), 1);
        assert_eq!(scanned.player_starts[0].tag.as_deref(), Some("SynthFromGlacial"));
        assert_eq!(scanned.player_starts[0].location, [320.0, -110.0, 48.0]);
        assert!((scanned.player_starts[0].yaw_deg - 90.0).abs() < 1.0e-3);

        let mut state = FastTravelStationsState::from_stations(scanned.stations)
            .with_map_name("SynthZone_P")
            .with_level_travel_arrivals(scanned.level_travel_arrivals)
            .with_player_starts(scanned.player_starts);
        for (p, tags) in scanned.station_tags {
            state = state.with_station_tags(p, tags);
        }
        state.station_display_names = scanned.station_display_names;

        // PlayerStart tag matches cleanly.
        let ps_pose = resolve_arrival_spawn(&state, "SynthZone_P", Some("SynthFromGlacial"), zero_fb);
        assert_eq!(ps_pose.source, ArrivalSpawnSource::MatchedPlayerStart);
        assert_eq!(ps_pose.location, [320.0, -110.0, 48.0]);

        // LevelTravelStationObject tag matches normalized return tag `SynthFromIce` -> `SynthToIce`!
        let lt_pose = resolve_arrival_spawn(&state, "SynthZone_P", Some("SynthFromIce"), zero_fb);
        assert_eq!(lt_pose.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(lt_pose.location, [-250.0, 40.0, 16.0]);

        // Proximity discovery reads cooked `StationDisplayName` from `StationDefinition`.
        let discovered = state.discover_nearby_stations([810.0, 200.0, 64.0], 100.0);
        assert_eq!(discovered, vec!["Synth Outpost".to_string()]);
    }

    #[test]
    fn p5_05_touch_cylinder_discovery_strict_gating_persistence_beacon_hints_and_spawn_tags() {
        // 1. Per-station cooked `StationTouchRadius` + `StationTouchHeight` cylinder discovery
        //    (matching `TravelStation.InitializeFromDefinition`: `Ice_P` = 2048 radius x 512 half-height).
        let ice_loc = [1000.0, 2000.0, 100.0];
        let ice_exit_loc = [1020.0, 2040.0, 100.0];
        let mut ice_ft = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            ice_loc,
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_IceEast",
                ice_exit_loc,
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        ice_ft.level = "Ice_P".to_string();
        ice_ft.travel_definition = Some("GD_FastTravelStations.Zone1.IceEast".to_string());
        ice_ft.touch_radius = Some(2048.0);
        ice_ft.touch_height = Some(512.0);

        let expected_radius = 2048.0_f32;
        assert_eq!(
            ice_ft.effective_discovery_radius_uu(DEFAULT_STATION_DISCOVERY_RADIUS_UU),
            expected_radius
        );
        // Inside cooked 2048 uu cylinder (horizontal 1500 uu > 900 uu fallback, |dz| = 200 <= 512).
        let in_cyl_pos = [2500.0, 2000.0, 300.0];
        assert!(ice_ft.is_within_discovery_volume(in_cyl_pos, DEFAULT_STATION_DISCOVERY_RADIUS_UU));
        // Rejected when vertical delta exceeds cooked `StationTouchHeight = 512 uu`.
        let above_cyl_pos = [1100.0, 2000.0, 700.0];
        assert!(!ice_ft.is_within_discovery_volume(above_cyl_pos, DEFAULT_STATION_DISCOVERY_RADIUS_UU));
        // Non-finite inputs safely return false.
        assert!(!ice_ft.is_within_discovery_volume([f32::NAN, 0.0, 0.0], 900.0));
        assert!(!ice_ft.is_within_discovery_volume(ice_loc, -10.0));

        // Exact BL2 solo discovery notification wording (`WillowGame.int`).
        assert_eq!(
            format_station_discovered_message("Three Horns Divide"),
            "You Have Discovered Fast Travel Station Three Horns Divide"
        );

        let mut ice_placed = FastTravelStationsState::from_stations(vec![ice_ft.clone()])
            .with_map_name("Ice_P");

        // 2. Real-BL2 strict discovery gating: `bInitiallyActive` does NOT bypass Fast Travel
        //    discovery (`02_real_fast_travel_menu.png` + `Startup.upk`), preventing travel to
        //    locked/undiscovered zones until explicitly discovered!
        let mut strict_net = FastTravelNetworkState::new_strict_early_campaign();
        assert!(strict_net.strict_discovery_gating());
        assert!(strict_net.set_current_map("Sanctuary_P"));
        strict_net.set_allow_same_map_warp(false);

        let late_zone_def = ExtractedTravelDef {
            export_path: "GD_FastTravelStations.Zone1.Caverns".to_string(),
            station_id: "Caverns".to_string(),
            display_name: "Caustic Caverns".to_string(),
            level_name: "Caverns_P".to_string(),
            initially_active: true,
            send_only: false,
        };
        assert_eq!(strict_net.ingest_cooked_definitions(&[late_zone_def], None), 1);
        assert!(
            !strict_net.is_discovered("Caverns_P"),
            "in strict BL2 mode bInitiallyActive must NOT auto-unlock undiscovered zones for Fast Travel"
        );
        assert!(matches!(
            strict_net.select_destination("Caverns", None),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));
        assert!(matches!(
            strict_net.select_destination("IceEast", None),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));

        // Activation controller refuses locked/undiscovered destinations before entering Countdown.
        let mut activation = FastTravelActivationState::new();
        assert!(activation.open_menu("TheWorld.PersistentLevel.FastTravelStation_0"));
        assert!(matches!(
            activation.confirm_destination_checked(&strict_net, "IceEast", None, 1.0, 2.0),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));
        assert_eq!(activation.phase(), FastTravelStationPhase::MenuOpen);

        // `plan_fast_travel_transition_checked` refuses undiscovered destinations even when .upk exists on disk!
        let tmp_dir = std::env::temp_dir().join("ow_p5_05_checked_ft_test");
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).unwrap();
        std::fs::write(tmp_dir.join("Sanctuary_P.upk"), b"synth").unwrap();
        std::fs::write(tmp_dir.join("Ice_P.upk"), b"synth").unwrap();
        std::fs::write(tmp_dir.join("Caverns_P.upk"), b"synth").unwrap();

        assert!(matches!(
            plan_fast_travel_transition_checked(
                &strict_net,
                "Sanctuary_P",
                "GD_FastTravelStations.Zone1.IceEast",
                "Ice_P",
                &tmp_dir,
            ),
            Err(FastTravelSelectionError::UndiscoveredDestination { .. })
        ));

        // Approaching `Ice_P` station within its cooked 2048 uu cylinder discovers & unlocks it!
        let approach_pos = [2400.0, 2000.0, 180.0];
        let newly = strict_net.discover_nearby_stations(
            &mut ice_placed,
            approach_pos,
            DEFAULT_STATION_DISCOVERY_RADIUS_UU,
        );
        assert_eq!(newly.len(), 1);
        assert!(strict_net.is_discovered("Ice_P"));

        // Now both `plan_fast_travel_transition_checked` and `confirm_destination_checked` succeed!
        let checked_req = plan_fast_travel_transition_checked(
            &strict_net,
            "Sanctuary_P",
            "GD_FastTravelStations.Zone1.IceEast",
            "Ice_P",
            &tmp_dir,
        )
        .expect("discovered Ice_P must pass checked transition plan");
        assert_eq!(checked_req.target_map_name, "Ice_P");
        assert!(!checked_req.is_same_map);

        let confirmed = activation
            .confirm_destination_checked(&strict_net, "IceEast", Some(&tmp_dir), 1.0, 2.0)
            .expect("discovered destination must start countdown");
        assert_eq!(confirmed.target_map_name, "Ice_P");
        assert_eq!(activation.phase(), FastTravelStationPhase::Countdown);

        // Discovery persistence text round-trip + explicit `lock_destination`.
        let encoded = strict_net.encode_discovered_stations_text();
        assert!(encoded.contains("ow_ft_discovered_v1"));
        assert!(encoded.contains("IceEast"));
        assert!(!encoded.contains("Caverns"));

        let mut restored_net = FastTravelNetworkState::new_strict_early_campaign();
        let hydrated = restored_net.decode_discovered_stations_text(&encoded);
        assert!(hydrated >= 2);
        assert!(restored_net.is_discovered("Ice_P"));
        assert!(restored_net.is_discovered("Sanctuary_P"));
        assert!(!restored_net.is_discovered("SouthernShelf_P"));

        assert!(restored_net.lock_destination("IceEast"));
        assert!(!restored_net.is_discovered("Ice_P"));
        let _ = std::fs::remove_dir_all(&tmp_dir);

        // 3. Glacial_P Fast Travel arrival prefers `GlacialIgloo` ("Claptrap's Place") over
        //    send-only intro cliff `Glacial`, and cooked neighbor portal tags resolve cleanly!
        let cliff_loc = [100.0, 100.0, 10.0];
        let cliff_exit_loc = [110.0, 100.0, 10.0];
        let mut glacial_cliff = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_2",
            TravelStationKind::FastTravel,
            cliff_loc,
            Rotator::default(),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_IntroCliff",
                cliff_exit_loc,
                Rotator::default(),
            )],
        )
        .unwrap();
        glacial_cliff.level = "Glacial_P".to_string();
        glacial_cliff.travel_definition = Some("GD_FastTravelStations.Zone1.Glacial".to_string());

        let igloo_loc = [900.0, 500.0, 40.0];
        let igloo_exit_loc = [920.0, 520.0, 42.0];
        let mut glacial_igloo = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            igloo_loc,
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_ClaptrapPlace",
                igloo_exit_loc,
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        glacial_igloo.level = "Glacial_P".to_string();
        glacial_igloo.travel_definition = Some("GD_FastTravelStations.Zone1.GlacialIgloo".to_string());

        let glacial_state =
            FastTravelStationsState::from_stations(vec![glacial_cliff, glacial_igloo])
                .with_map_name("Glacial_P");
        let zero_fb = ([0.0_f32; 3], 0.0_f32);
        let claptrap_req = ArrivalSpawnRequest::for_fast_travel(
            "Glacial_P",
            Some("Claptrap's Place"),
            zero_fb,
        );
        let claptrap_pose = glacial_state.resolve_arrival_pose(&claptrap_req);
        assert_eq!(claptrap_pose.source, ArrivalSpawnSource::MatchedFastTravelStation);
        assert_eq!(claptrap_pose.location, igloo_exit_loc);

        // Cooked Ice_P -> IceCanyon_P portal alias round-trip.
        let gate_loc = [-500.0, 800.0, 30.0];
        let gate_exit_loc = [-480.0, 810.0, 32.0];
        let mut canyon_gate = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.LevelTravelStation_4",
            TravelStationKind::ResurrectCheckpoint,
            gate_loc,
            Rotator::new(0, 8192, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_CanyonGate",
                gate_exit_loc,
                Rotator::new(0, 8192, 0),
            )],
        )
        .unwrap();
        canyon_gate.level = "Ice_P".to_string();
        canyon_gate.travel_definition =
            Some("GD_LevelTravelStations.Zone1.IceToIceCanyon".to_string());
        let ice_with_gate = FastTravelStationsState::from_stations(vec![ice_ft])
            .with_map_name("Ice_P")
            .with_level_travel_arrivals(vec![canyon_gate]);
        let from_canyon = resolve_arrival_spawn(
            &ice_with_gate,
            "Ice_P",
            Some("IceFromIceCanyon"),
            zero_fb,
        );
        assert_eq!(from_canyon.source, ArrivalSpawnSource::MatchedLevelTravelStation);
        assert_eq!(from_canyon.location, gate_exit_loc);

        // 4. Station hologram beacon visual hints & full lowercase banner rasterization.
        let hints_far = ice_placed.beacon_visual_hints([9999.0, 9999.0, 100.0], 0.5, false);
        let hints_open = ice_placed.beacon_visual_hints([1050.0, 2000.0, 100.0], 0.5, true);
        let hints_nan = ice_placed.beacon_visual_hints([f32::NAN, 0.0, 0.0], f32::NAN, false);
        assert_eq!(hints_far.len(), 1);
        assert_eq!(hints_open[0].banner_label, "Three Horns Divide");
        assert!(hints_open[0].discovered);
        assert!(hints_open[0].within_discovery_volume);
        assert!(hints_open[0].within_interact_distance);
        assert!(
            hints_open[0].eye_projection_beam_intensity > hints_far[0].eye_projection_beam_intensity,
            "Eye projection beam must intensify when ECHO menu is open at the station"
        );
        assert!(
            hints_open[0].console_pad_color_rgba[1] > hints_open[0].console_pad_color_rgba[0],
            "discovered Fast Travel console pad must glow green"
        );
        assert!(hints_nan[0].beacon_pulse.is_finite());
        assert!(hints_nan[0].holo_banner_position.iter().all(|c| c.is_finite()));

        // Verify full lowercase banner rasterization (e.g. "Southern Shelf", "Three Horns Divide").
        let mixed_banner = rasterize_holo_banner_texture("test_mixed", "Southern Shelf");
        let mmip = best_mip(&mixed_banner).expect("mixed-case banner mip");
        let lit_mixed = mmip.rgba.chunks_exact(4).filter(|px| px[3] > 180).count();
        assert!(lit_mixed > 600, "mixed-case lowercase banner must rasterize crisp glyphs, got {lit_mixed}");
        assert_eq!(mmip.rgba[3], 0);
    }

    fn ft_disk_cache_test_guard() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<std::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| std::sync::Mutex::new(()))
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    struct FtScratchDir(PathBuf);

    impl FtScratchDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow_ft_w64_{label}_{}_{n}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for FtScratchDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn assert_ft_states_bit_identical(a: &FastTravelStationsState, b: &FastTravelStationsState) {
        assert_eq!(a.map_name, b.map_name);
        assert_eq!(a.stations.len(), b.stations.len());
        for (sa, sb) in a.stations.iter().zip(b.stations.iter()) {
            assert_eq!(sa.level, sb.level);
            assert_eq!(sa.path, sb.path);
            assert_eq!(sa.kind, sb.kind);
            assert_eq!(sa.travel_definition, sb.travel_definition);
            assert_eq!(sa.teleport_dest_path, sb.teleport_dest_path);
            assert_eq!(sa.location.map(f32::to_bits), sb.location.map(f32::to_bits));
            assert_eq!(sa.rotation, sb.rotation);
            assert_eq!(sa.draw_scale.to_bits(), sb.draw_scale.to_bits());
            assert_eq!(sa.draw_scale3d.map(f32::to_bits), sb.draw_scale3d.map(f32::to_bits));
            assert_eq!(sa.world_aabb.min.map(f32::to_bits), sb.world_aabb.min.map(f32::to_bits));
            assert_eq!(sa.world_aabb.max.map(f32::to_bits), sb.world_aabb.max.map(f32::to_bits));
            assert_eq!(sa.can_resurrect, sb.can_resurrect);
            assert_eq!(sa.touch_radius.map(f32::to_bits), sb.touch_radius.map(f32::to_bits));
            assert_eq!(sa.touch_height.map(f32::to_bits), sb.touch_height.map(f32::to_bits));
            assert_eq!(sa.exit_points.len(), sb.exit_points.len());
            for (ea, eb) in sa.exit_points.iter().zip(sb.exit_points.iter()) {
                assert_eq!(ea.path, eb.path);
                assert_eq!(ea.location.map(f32::to_bits), eb.location.map(f32::to_bits));
                assert_eq!(ea.rotation, eb.rotation);
                assert_eq!(ea.yaw_deg.to_bits(), eb.yaw_deg.to_bits());
            }
        }
        assert_eq!(a.level_travel_arrivals.len(), b.level_travel_arrivals.len());
        assert_eq!(a.player_starts.len(), b.player_starts.len());
        assert_eq!(a.station_tags, b.station_tags);
        assert_eq!(a.station_display_names, b.station_display_names);
        assert_eq!(a.section_slots, b.section_slots);
        assert_eq!(a.material_paths, b.material_paths);
        assert_eq!(a.bone_count, b.bone_count);
        assert_eq!(a.fast_travel_texture_key, b.fast_travel_texture_key);
        assert_eq!(a.checkpoint_texture_key, b.checkpoint_texture_key);
        assert_eq!(a.has_distinct_checkpoint_material, b.has_distinct_checkpoint_material);
        assert_eq!(a.respawn_exit_cursor, b.respawn_exit_cursor);
        assert_eq!(a.mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)),
                   b.mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)));
        if let (Some(ma), Some(mb)) = (&a.mesh, &b.mesh) {
            for (va, vb) in ma.vertices.iter().zip(mb.vertices.iter()) {
                assert_eq!(va.position.map(f32::to_bits), vb.position.map(f32::to_bits));
                assert_eq!(va.normal.map(f32::to_bits), vb.normal.map(f32::to_bits));
                assert_eq!(va.uv.map(f32::to_bits), vb.uv.map(f32::to_bits));
                assert_eq!(va.lightmap_uv.map(f32::to_bits), vb.lightmap_uv.map(f32::to_bits));
            }
        }
        assert_eq!(a.checkpoint_mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)),
                   b.checkpoint_mesh.as_ref().map(|m| (&m.path, m.vertices.len(), &m.indices, &m.sections, m.lightmap_uvs)));
        assert_eq!(a.textures, b.textures);
    }

    #[test]
    fn fast_travel_destinations_and_scene_disk_caches_roundtrip_invalidate_and_recover() {
        use ow_package::testkit::PackageBuilder;

        let _guard = ft_disk_cache_test_guard();
        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        FT_SCENE_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);

        let cooked = FtScratchDir::new("dest_cooked");
        let cache_dir = FtScratchDir::new("dest_cache");

        // Synthetic Startup.upk with one FastTravelStationDefinition + two *_P.upk map files.
        let mut sb = PackageBuilder::new_empty();
        let cls_ft = sb.add_import("WillowGame", "Class", 0, "FastTravelStationDefinition");
        let mut payload = vec![0u8; 4];
        payload.extend_from_slice(&sb.str_tag("StationLevelName", "Sanctuary_P"));
        payload.extend_from_slice(&sb.str_tag("StationDisplayName", "Sanctuary Hub"));
        payload.extend_from_slice(&sb.none());
        sb.add_export(cls_ft, "Sanctuary", payload);
        let startup_path = cooked.0.join("Startup.upk");
        fs::write(&startup_path, sb.build()).unwrap();
        fs::write(cooked.0.join("Sanctuary_P.upk"), b"SYNTH_MAP_A").unwrap();
        fs::write(cooked.0.join("Glacial_P.upk"), b"SYNTH_MAP_B").unwrap();

        // 1. Cold destination discovery writes disk cache.
        let cold = discover_installed_travel_destinations_with_cache_dir(
            &cooked.0,
            "Glacial_P",
            Some(&cache_dir.0),
        );
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        assert_eq!(cold.len(), 2);
        assert!(cold.iter().any(|d| d.map_package_name == "Glacial_P" && d.is_current_map));
        assert!(cold.iter().any(|d| d.display_name == "Sanctuary Hub" && !d.is_current_map));

        // 2. Warm destination discovery hits disk cache and re-applies `current_map` dynamically.
        Package::clear_load_cache();
        let warm = discover_installed_travel_destinations_with_cache_dir(
            &cooked.0,
            "Sanctuary_P",
            Some(&cache_dir.0),
        );
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(warm.len(), 2);
        assert!(warm.iter().any(|d| d.map_package_name == "Sanctuary_P" && d.is_current_map));
        assert!(warm.iter().any(|d| d.map_package_name == "Glacial_P" && !d.is_current_map));

        // 3. Stale mtime on Startup.upk invalidates destination disk cache.
        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        let bumped = SystemTime::now() + std::time::Duration::from_secs(10);
        fs::OpenOptions::new()
            .write(true)
            .open(&startup_path)
            .unwrap()
            .set_modified(bumped)
            .unwrap();
        let after_mtime = discover_installed_travel_destinations_with_cache_dir(
            &cooked.0,
            "Glacial_P",
            Some(&cache_dir.0),
        );
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 0);
        assert_eq!(cold, after_mtime);

        // 4. Corruption recovery for destination disk cache (bad magic, version, checksum flip, truncation, trailing).
        let upk_index = scan_cooked_upk_index(&cooked.0);
        let manifest = build_ft_dest_disk_manifest(&cooked.0, &upk_index);
        let cache_file = ft_dest_disk_cache_path(&cache_dir.0, &manifest);
        let valid_blob = fs::read(&cache_file).expect("destination cache blob must exist");

        let mut bad_magic = valid_blob.clone();
        bad_magic[0] ^= 0xFF;
        let mut bad_ver = valid_blob.clone();
        bad_ver[8..12].copy_from_slice(&77u32.to_le_bytes());
        let mut flipped = valid_blob.clone();
        let last = flipped.len() - 1;
        flipped[last] ^= 0x02;
        let truncated = valid_blob[..valid_blob.len() / 2].to_vec();
        let mut trailing = valid_blob.clone();
        trailing.push(0x99);

        for (label, bad) in [
            ("bad_magic", bad_magic),
            ("bad_ver", bad_ver),
            ("checksum_flip", flipped),
            ("truncated", truncated),
            ("trailing", trailing),
        ] {
            FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
            fs::write(&cache_file, &bad).unwrap();
            let recovered = discover_installed_travel_destinations_with_cache_dir(
                &cooked.0,
                "Glacial_P",
                Some(&cache_dir.0),
            );
            assert_eq!(
                FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed),
                0,
                "corrupt destination cache {label} must miss"
            );
            assert_eq!(recovered, cold);

            let healed = discover_installed_travel_destinations_with_cache_dir(
                &cooked.0,
                "Glacial_P",
                Some(&cache_dir.0),
            );
            assert_eq!(
                FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed),
                1,
                "destination cache must self-heal after {label}"
            );
            assert_eq!(healed, cold);
        }

        // 5. Scene state binary round-trip + corruption recovery on synthetic FastTravelStationsState.
        let mut st = PlacedTravelStation::synthetic(
            "TheWorld.PersistentLevel.FastTravelStation_0",
            TravelStationKind::FastTravel,
            [100.0, -250.5, 42.25],
            Rotator::new(0, 16384, 0),
            vec![StationExitPoint::new(
                "TheWorld.PersistentLevel.Exit_0",
                [140.0, -250.5, 42.25],
                Rotator::new(0, 16384, 0),
            )],
        )
        .unwrap();
        st.touch_radius = Some(1200.0);
        st.touch_height = Some(256.0);
        let mesh = build_hologram_mesh();
        let mut texs = DetMap::new();
        let lens_key = FastTravelStationsState::projector_lens_texture_key();
        texs.insert(lens_key.clone(), build_projector_lens_texture(&lens_key));
        let ft_state = FastTravelStationsState::from_stations(vec![st])
            .with_map_name("Glacial_P")
            .with_station_tags("TheWorld.PersistentLevel.FastTravelStation_0", vec!["GlacialIgloo".to_string()])
            .with_mesh_and_textures(mesh, vec![0], texs);

        let scene_manifest = FtSceneDiskManifest {
            cache_key_hash: 0x1234_5678_9ABC_DEF0,
            scene_map: "Glacial_P".to_string(),
            level_order_hash: 0x1111_2222_3333_4444,
            player_starts_hash: 0x5555_6666_7777_8888,
            sources: vec![FtDiskSourceEntry {
                path: "/synth/Glacial_P.upk".to_string(),
                file_len: 1024,
                modified_nanos: 1_700_000_000_000_000_000,
            }],
        };
        let encoded = encode_ft_scene_disk_cache(&scene_manifest, &ft_state)
            .expect("encode synthetic FastTravelStationsState");
        let decoded = decode_ft_scene_disk_cache(&encoded, &scene_manifest)
            .expect("decode synthetic FastTravelStationsState");
        assert_ft_states_bit_identical(&ft_state, &decoded);

        // Stale manifest mtime rejects decoded state.
        let mut stale_manifest = scene_manifest.clone();
        stale_manifest.sources[0].modified_nanos += 1;
        assert!(decode_ft_scene_disk_cache(&encoded, &stale_manifest).is_none());

        // Checksum flip rejects decoded state.
        let mut bad_scene = encoded.clone();
        let last = bad_scene.len() - 1;
        bad_scene[last] ^= 0x10;
        assert!(decode_ft_scene_disk_cache(&bad_scene, &scene_manifest).is_none());
    }

    #[test]
    fn fast_travel_disk_cache_env_and_default_dir_resolution_rules() {
        use std::ffi::OsStr;

        assert!(ft_default_disk_cache_dir().is_none());
        let repo = FtScratchDir::new("ft_repo_root");
        fs::write(repo.0.join("Cargo.toml"), "[workspace]\n").unwrap();
        fs::create_dir_all(repo.0.join("crates").join("sub")).unwrap();
        let nested = repo.0.join("crates").join("sub");

        assert_eq!(
            ft_resolve_default_disk_cache_dir_from(None, None, Some(&nested), None),
            Some(repo.0.join("local").join("cache").join("meta_v1")),
        );
        assert_eq!(
            ft_resolve_default_disk_cache_dir_from(
                Some(OsStr::new("1")),
                Some(OsStr::new("/tmp/ignored")),
                Some(&nested),
                None,
            ),
            None,
        );
        assert_eq!(
            ft_resolve_default_disk_cache_dir_from(
                Some(OsStr::new("0")),
                Some(OsStr::new("/tmp/custom_ft_cache")),
                Some(&nested),
                None,
            ),
            Some(PathBuf::from("/tmp/custom_ft_cache")),
        );
    }

    #[test]
    #[ignore = "benchmarks cold vs warm Fast Travel destinations & Glacial_P scene disk caches on installed BL2"]
    fn real_install_glacial_fast_travel_disk_cache_benchmark() {
        let _guard = ft_disk_cache_test_guard();
        let root = std::env::var_os("OPENWILLOW_BL2")
            .or_else(|| std::env::var_os("OW_BL2_ROOT"))
            .map(PathBuf::from)
            .expect("set OPENWILLOW_BL2 or OW_BL2_ROOT");
        let install = crate::find_install(&root).expect("installed Borderlands 2");
        let cache_dir = FtScratchDir::new("real_ft_bench");

        // 1. Installed Fast Travel destinations (40+ destinations from Startup.upk + *_P.upk).
        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_d0 = std::time::Instant::now();
        let cold_dests = discover_installed_travel_destinations_sorted_with_cache_dir(
            &install.cooked,
            Some(&cache_dir.0),
        );
        let d_cold_us = t_d0.elapsed().as_micros();

        FT_DEST_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        Package::clear_load_cache();
        let t_d1 = std::time::Instant::now();
        let warm_dests = discover_installed_travel_destinations_sorted_with_cache_dir(
            &install.cooked,
            Some(&cache_dir.0),
        );
        let d_warm_us = t_d1.elapsed().as_micros();
        assert_eq!(FT_DEST_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_eq!(cold_dests, warm_dests, "warm destinations must match cold bit-for-bit");
        assert!(cold_dests.len() >= 35, "expected ~40 installed destinations, got {}", cold_dests.len());

        // 2. Glacial_P FastTravelStationsState::load_from_scene (stations, meshes, textures, exit points).
        let loaded = ow_assets::movement::sanctuary::load(&install.cooked, "Glacial_P")
            .expect("load Glacial_P scene");
        let mut defs = loaded.defs;
        let mut space = ObjectSpace::new();

        FT_SCENE_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        let t_s0 = std::time::Instant::now();
        let cold_state = FastTravelStationsState::load_from_scene_with_cache_dir(
            &loaded.scene,
            &mut defs,
            &mut space,
            Some(&cache_dir.0),
        )
        .expect("cold Glacial_P FastTravelStationsState");
        let s_cold_us = t_s0.elapsed().as_micros();

        FT_SCENE_DISK_CACHE_HITS.store(0, AtomicOrdering::Relaxed);
        let t_s1 = std::time::Instant::now();
        let warm_state = FastTravelStationsState::load_from_scene_with_cache_dir(
            &loaded.scene,
            &mut defs,
            &mut space,
            Some(&cache_dir.0),
        )
        .expect("warm Glacial_P FastTravelStationsState");
        let s_warm_us = t_s1.elapsed().as_micros();

        assert_eq!(FT_SCENE_DISK_CACHE_HITS.load(AtomicOrdering::Relaxed), 1);
        assert_ft_states_bit_identical(&cold_state, &warm_state);

        let (st_count, verts, tris, texs) = cold_state.counts();
        let exits: usize = cold_state.stations().iter().map(|s| s.exit_points.len()).sum();
        println!(
            "fast_travel_station Glacial_P benchmark: destinations={} (cold={}.{:03} ms, warm={}.{:03} ms) | scene stations={}, verts={}, tris={}, texs={}, exits={} (cold={}.{:03} ms, warm={}.{:03} ms)",
            cold_dests.len(),
            d_cold_us / 1000,
            d_cold_us % 1000,
            d_warm_us / 1000,
            d_warm_us % 1000,
            st_count,
            verts,
            tris,
            texs,
            exits,
            s_cold_us / 1000,
            s_cold_us % 1000,
            s_warm_us / 1000,
            s_warm_us % 1000,
        );
        assert!(d_warm_us < 10_000, "warm destinations load too slow: {d_warm_us} us");
    }
