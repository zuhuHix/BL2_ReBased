//! Wave 34 E2E verification: Maya 3D Phaselock augment visuals, combat/ambient VFX cap & NaN
//! resilience, and cel-shaded depth-edge ink hardening across `1280x720..3840x2160`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room synthetic fixtures only; host VFX/ink
//! tunings remain UNVERIFIED against `Borderlands2.exe` (AGENTS.md rules 7 & 9).

use ow_core::units::Rotator;
use ow_host::ambient_vfx::{
    AmbientBiomePalette, AmbientEmitter, AmbientEmitterKind, AmbientVfxState,
    AmbientWeatherPreset, CameraViewFilter, CoastalEmberSmokeProfile, MAX_AMBIENT_QUADS,
    MAX_SCREEN_SNOW_SPLATS, WindDriftSnowProfile,
};
use ow_host::ink::{
    DEFAULT_WORLD_INK_STRENGTH, InkDistanceProfile, InkLiveOverrides, InkParams,
    WILLOW_INK_SKY_DEPTH_UU, apply_willow_ink_rgb, eval_willow_ink_edge,
    eval_willow_ink_edge_reverse_z_4tap, eval_willow_ink_edge_reverse_z_tuned,
    eval_willow_ink_fog_attenuation, eval_willow_ink_pair_convexity,
    eval_willow_ink_rel_depth_reverse_z, willow_ink_tap_stride,
};
use ow_host::vfx::{
    DEFAULT_PHASELOCK_COLOR, ImpactSurfaceKind, LivePhaselockVfxFrame, MAX_BURST_RINGS,
    MAX_HEALING_ORBS, MAX_MUZZLE_FLASHES, MAX_SPARKS, MAX_STATUS_PARTICLES, MAX_TENDRILS,
    MAX_TRACERS, MAX_VFX_QUADS, PHASELOCK_BUBBLE_BASE_RADIUS_UU, PHASELOCK_MAX_MESH_INDICES,
    PHASELOCK_MAX_MESH_VERTICES, PhaselockAugmentVisuals, PhaselockModifiers, PhaselockOrb,
    THOUGHTLOCK_MAGENTA_VIOLET_RGB, VfxElement, VfxState, build_combat_alpha_vfx_vertices,
    build_phaselock_augmented_mesh, build_phaselock_vortex_mesh, build_vfx_vertices,
    evaluate_phaselock_anim, sync_live_phaselock_vfx_frame,
};

#[test]
fn phaselock_all_six_augments_and_combined_ruin_converge_helios_mesh_bounds() {
    let base = build_phaselock_vortex_mesh();
    assert!(base.is_valid(), "base 3D Phaselock mesh must be valid");
    assert!(base.vertex_count <= PHASELOCK_MAX_MESH_VERTICES);
    assert!(base.index_count <= PHASELOCK_MAX_MESH_INDICES);

    let cases: [(&str, PhaselockAugmentVisuals); 8] = [
        (
            "converge",
            PhaselockAugmentVisuals {
                converge: true,
                ..Default::default()
            },
        ),
        (
            "ruin",
            PhaselockAugmentVisuals {
                ruin: true,
                ..Default::default()
            },
        ),
        (
            "helios",
            PhaselockAugmentVisuals {
                helios: true,
                ..Default::default()
            },
        ),
        (
            "sweet_release",
            PhaselockAugmentVisuals {
                sweet_release: true,
                ..Default::default()
            },
        ),
        (
            "thoughtlock",
            PhaselockAugmentVisuals {
                thoughtlock: true,
                ..Default::default()
            },
        ),
        (
            "sub_sequence",
            PhaselockAugmentVisuals {
                sub_sequence: true,
                ..Default::default()
            },
        ),
        (
            "ruin_converge_helios",
            PhaselockAugmentVisuals {
                converge: true,
                ruin: true,
                helios: true,
                ..Default::default()
            },
        ),
        (
            "all_six",
            PhaselockAugmentVisuals {
                converge: true,
                ruin: true,
                helios: true,
                sweet_release: true,
                thoughtlock: true,
                sub_sequence: true,
            },
        ),
    ];

    for (label, augments) in cases {
        let mesh = build_phaselock_augmented_mesh(augments);
        assert!(mesh.is_valid(), "{label}: augmented mesh must be valid and finite");
        assert!(
            mesh.vertex_count > base.vertex_count,
            "{label}: augment should add procedural geometry"
        );
        assert!(
            mesh.vertex_count <= PHASELOCK_MAX_MESH_VERTICES,
            "{label}: vertex count {} exceeds cap {}",
            mesh.vertex_count,
            PHASELOCK_MAX_MESH_VERTICES
        );
        assert!(
            mesh.index_count <= PHASELOCK_MAX_MESH_INDICES,
            "{label}: index count {} exceeds cap {}",
            mesh.index_count,
            PHASELOCK_MAX_MESH_INDICES
        );
        let r = mesh.bounding_radius();
        assert!(r.is_finite() && r > 1.0 && r < 3.0, "{label}: unexpected bounding radius {r}");
    }
}

#[test]
fn sync_live_phaselock_vfx_frame_drives_all_six_augments_and_thoughtlock_shift() {
    let mut vfx = VfxState::with_preallocated_budgets();
    let pulled = [[360.0, 40.0, 90.0], [180.0, -70.0, 85.0]];
    let frame = LivePhaselockVfxFrame {
        active: true,
        target_world: [260.0, 0.0, 140.0],
        hand_world: Some([0.0, 0.0, 72.0]),
        target_bounds_radius_uu: 82.0,
        remaining_sec: 4.2,
        duration_sec: 5.0,
        augments: PhaselockAugmentVisuals {
            converge: true,
            ruin: true,
            helios: true,
            sweet_release: true,
            thoughtlock: true,
            sub_sequence: true,
        },
        trigger_cast_bursts: true,
        pulled_targets: &pulled,
        sweet_release_target: Some([0.0, 0.0, 80.0]),
        sweet_release_orb_count: 4,
        sub_sequence_next_target: Some([440.0, 30.0, 110.0]),
    };

    let report = sync_live_phaselock_vfx_frame(&mut vfx, &frame);
    assert!(report.orb_active);
    assert_eq!(report.spawned_augment_bursts, 6);
    assert_eq!(report.orb_tint_rgb, THOUGHTLOCK_MAGENTA_VIOLET_RGB);
    let anim = report.anim.expect("active report must include animation state");
    assert!(anim.is_finite());
    assert!(anim.effective_radius > 0.0);

    let orb = vfx.phaselock_orb().expect("orb must be staged on VfxState");
    assert_eq!(orb.color, THOUGHTLOCK_MAGENTA_VIOLET_RGB);
    assert!(vfx.burst_ring_count() > 0);
    assert!(vfx.tendril_count() > 0);
    assert!(vfx.healing_orb_count() >= 5, "4 Sweet Release + 1 Sub-Sequence orb");

    // Deactivating or passing NaN clears the orb cleanly without panicking.
    let nan_frame = LivePhaselockVfxFrame {
        active: true,
        target_world: [f32::NAN, 0.0, 100.0],
        ..frame
    };
    let cleared = sync_live_phaselock_vfx_frame(&mut vfx, &nan_frame);
    assert!(!cleared.orb_active);
    assert!(cleared.anim.is_none());
    assert!(vfx.phaselock_orb().is_none());

    // Default (non-Thoughtlock) tint stays on DEFAULT_PHASELOCK_COLOR.
    assert_eq!(
        PhaselockAugmentVisuals::default().orb_tint_rgb(),
        DEFAULT_PHASELOCK_COLOR
    );
}

#[test]
fn phaselock_anim_and_modifiers_survive_nan_inf_and_extreme_values() {
    let broken_orb = PhaselockOrb {
        position: [f32::NAN, f32::INFINITY, 0.0],
        radius: f32::NAN,
        remaining: f32::NEG_INFINITY,
        duration: f32::NAN,
        color: [f32::NAN; 3],
        sphere_collapse: Some(f32::INFINITY),
    };
    let anim = evaluate_phaselock_anim(&broken_orb, f32::NAN);
    assert!(anim.is_finite());
    assert_eq!(anim.alpha, 0.0);
    assert_eq!(anim.effective_radius, 0.0);

    let valid_orb = PhaselockOrb::new([100.0, 0.0, 80.0], 45.0, 5.0).expect("valid orb");
    for sim_t in [0.0, 1.5, 1e9, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let a = evaluate_phaselock_anim(&valid_orb, sim_t);
        assert!(a.is_finite(), "sim_time={sim_t} must yield finite anim");
    }

    let mods = PhaselockModifiers {
        converge: true,
        helios: false,
        ruin: true,
        sub_sequence: false,
        suspension_grade: 99,
        diminishing_returns: true,
    };
    let clean = mods.sanitized();
    assert_eq!(clean.suspension_grade, 5);
    assert!(clean.any_augment_active());
    let aug = PhaselockAugmentVisuals::from(clean);
    assert!(aug.converge && aug.ruin && !aug.thoughtlock && !aug.sweet_release);
}

#[test]
fn combat_vfx_and_first_hour_ambient_weather_caps_under_nan_and_extreme_dt() {
    let mut vfx = VfxState::with_preallocated_budgets();
    for i in 0..400usize {
        let x = (i as f32) * 3.0;
        let _ = vfx.spawn_muzzle_flash([x, 0.0, 60.0], 10.0);
        let _ = vfx.spawn_tracer_default([x, 0.0, 60.0], [x + 120.0, 5.0, 60.0]);
        let _ = vfx.spawn_shield_hit_ripple([x + 120.0, 5.0, 60.0], [-1.0, 0.0, 0.0], VfxElement::Shock);
        let _ = vfx.spawn_surface_impact([x + 60.0, 0.0, 60.0], [0.0, 0.0, 1.0], ImpactSurfaceKind::Shield, None);
        let _ = vfx.spawn_elemental_dot_aura([x, 12.0, 60.0], 35.0, VfxElement::Fire);
        let _ = vfx.spawn_ruin_burst([x, 20.0, 60.0], 150.0);
        let _ = vfx.spawn_sweet_release_orbs([x, 0.0, 60.0], [0.0, 0.0, 60.0], 5);
    }

    // Reject NaN/Inf spawns cleanly.
    assert!(!vfx.spawn_muzzle_flash([f32::NAN, 0.0, 0.0], 8.0));
    assert!(!vfx.spawn_shield_break_burst([0.0, f32::INFINITY, 0.0], 120.0, None));
    assert!(!vfx.spawn_thoughtlock_shift_fx([0.0, 0.0, 0.0], f32::NAN));

    let snap = vfx.budget_snapshot();
    assert!(snap.muzzle_flashes <= MAX_MUZZLE_FLASHES);
    assert!(snap.tracers <= MAX_TRACERS);
    assert!(snap.sparks <= MAX_SPARKS);
    assert!(snap.burst_rings <= MAX_BURST_RINGS);
    assert!(snap.tendrils <= MAX_TENDRILS);
    assert!(snap.healing_orbs <= MAX_HEALING_ORBS);
    assert!(snap.status_particles <= MAX_STATUS_PARTICLES);

    // Step with NaN, negative, zero, and clamped extreme dt.
    for dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.016, 100.0] {
        vfx.step_clamped(dt);
    }
    let (bytes, quads) =
        build_vfx_vertices([0.0, 0.0, 70.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &vfx)
            .expect("build_vfx_vertices");
    assert!(quads <= MAX_VFX_QUADS);
    assert!(bytes.chunks_exact(4).all(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).is_finite()));
    let (alpha_bytes, alpha_quads) =
        build_combat_alpha_vfx_vertices([0.0, 0.0, 70.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &vfx)
            .expect("build_combat_alpha_vfx_vertices");
    assert!(alpha_quads <= MAX_VFX_QUADS);
    assert!(alpha_bytes
        .chunks_exact(4)
        .all(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]).is_finite()));

    // First-Hour maps: Glacial_P, SouthernShelf_P, Ice_P, Sanctuary_P.
    let first_hour_maps = [
        ("Glacial_P", AmbientWeatherPreset::ArcticBlizzard, AmbientEmitterKind::Snowfall),
        ("SouthernShelf_P", AmbientWeatherPreset::ArcticBlizzard, AmbientEmitterKind::FireFlame),
        ("Ice_P", AmbientWeatherPreset::ArcticBlizzard, AmbientEmitterKind::SteamVent),
        ("Sanctuary_P", AmbientWeatherPreset::SunlitDust, AmbientEmitterKind::AmbientDust),
    ];
    for (map, expected_preset, kind) in first_hour_maps {
        assert_eq!(AmbientWeatherPreset::for_map(map), expected_preset);
        let mut emitters = Vec::new();
        for i in 0..80usize {
            emitters.push(AmbientEmitter {
                level: map.to_string(),
                path: format!("TheWorld.PersistentLevel.Emitter_{i}"),
                template: format!("FX_{map}.Part_{i}"),
                location: [(i as f32) * 18.0, ((i % 7) as f32) * 20.0, 40.0],
                rotation: Rotator::default(),
                scale: 1.0,
                kind,
                seed: (i as u32).wrapping_add(1),
            });
        }
        let mut bad_palette = AmbientBiomePalette::for_map(map);
        bad_palette.wind_speed_scale = f32::NAN;
        let mut amb = AmbientVfxState::from_emitters(emitters, true)
            .with_biome_palette(bad_palette)
            .with_weather_preset(expected_preset);
        for dt in [f32::NAN, f32::INFINITY, -2.0, 0.0, 0.25, 0.25, 999.0] {
            amb.step_with_camera_velocity(dt, [f32::NAN, 100.0, 0.0]);
        }
        let view = CameraViewFilter::new([0.0, 0.0, 64.0], [1.0, 0.0, 0.0]);
        let (alpha_q, add_q) = amb.collect_quads_for_view(&view);
        assert!(
            alpha_q.len() + add_q.len() <= MAX_AMBIENT_QUADS,
            "{map}: ambient quads exceeded MAX_AMBIENT_QUADS"
        );
        assert!(
            amb.collect_screen_snow_splats().len() <= MAX_SCREEN_SNOW_SPLATS,
            "{map}: screen splats exceeded MAX_SCREEN_SNOW_SPLATS"
        );
        assert!(amb.elapsed().is_finite());
        let coastal = CoastalEmberSmokeProfile::flynts_burning_ship().evaluate(f32::NAN, f32::NAN);
        assert!(coastal.effective_exposure_01.is_finite() && coastal.rise_speed_uu_per_sec.is_finite());
        let drift = WindDriftSnowProfile::three_horns_divide().evaluate(f32::INFINITY, f32::NAN);
        assert!(drift.sheet_opacity.is_finite() && drift.drift_speed_uu_per_sec.is_finite());
    }
}

#[test]
fn ink_resolution_crispness_nan_and_snow_sky_horizon_resilience() {
    // Proportional resolution tap stride scaling across 1280x720..3840x2160 + zero/extreme
    // viewports (Wave 38, UNVERIFIED vs live BL2 720p: `<1080p` floors at 1 instead of 2).
    assert_eq!(willow_ink_tap_stride(0, 0), (1, 1));
    assert_eq!(willow_ink_tap_stride(1280, 720), (1, 1));
    assert_eq!(willow_ink_tap_stride(1920, 1080), (2, 2));
    assert_eq!(willow_ink_tap_stride(2560, 1440), (3, 3));
    assert_eq!(willow_ink_tap_stride(3840, 2160), (4, 4));
    let (sx_max, sy_max) = willow_ink_tap_stride(u32::MAX, u32::MAX);
    assert!((1..=16).contains(&sx_max) && (1..=16).contains(&sy_max));

    // Zero viewport & NaN/Inf InkParams sanitization.
    let raw = InkParams {
        width: 0,
        height: 0,
        near_plane: f32::NAN,
        strength: f32::INFINITY,
        inv_fx: -1.0,
        inv_fy: f32::NAN,
        normal_weight: f32::NEG_INFINITY,
        detail_weight: f32::NAN,
    };
    let clean = raw.sanitized();
    assert_eq!((clean.width, clean.height), (1, 1));
    assert!(clean.near_plane.is_finite() && clean.near_plane > 1e-4);
    assert!(clean.strength.is_finite() && (0.0..=2.0).contains(&clean.strength));
    assert!(clean.inv_fx.is_finite() && clean.inv_fy.is_finite());

    // Extreme near-plane (subnormal 1e-35, 0.0, negative, >= 65000, NaN, Inf) must never NaN/panic.
    let silhouette = [0.02, 0.02, 0.0, 0.02, 0.0, 0.02, 0.02, 0.0];
    for near in [1e-35, 0.0, -10.0, 10.0, 65_000.0, 1e20, f32::NAN, f32::INFINITY] {
        let e8 = eval_willow_ink_edge_reverse_z_tuned(
            0.02,
            silhouette,
            near,
            DEFAULT_WORLD_INK_STRENGTH,
            InkLiveOverrides::default(),
        );
        let e4 = eval_willow_ink_edge_reverse_z_4tap(
            0.02,
            [0.02, 0.02, 0.0, 0.02],
            near,
            DEFAULT_WORLD_INK_STRENGTH,
        );
        let rel = eval_willow_ink_rel_depth_reverse_z(0.02, 0.0, near);
        let curv = eval_willow_ink_pair_convexity(0.02, 0.02, 0.0, near);
        assert!(e8.is_finite() && (0.0..=1.0).contains(&e8), "near={near} e8={e8}");
        assert!(e4.is_finite() && (0.0..=1.0).contains(&e4), "near={near} e4={e4}");
        assert!(rel.is_finite() && rel >= 0.0, "near={near} rel={rel}");
        assert!(curv.is_finite() && (0.0..=1.0).contains(&curv), "near={near} curv={curv}");
    }

    // Snow sky horizons (`z >= 65000 uu` or `d_c == 0.0`) must never be darkened.
    let sky_edge = eval_willow_ink_edge(
        WILLOW_INK_SKY_DEPTH_UU,
        [400.0; 8],
        DEFAULT_WORLD_INK_STRENGTH,
    );
    assert_eq!(sky_edge, 0.0);
    let snow_sky_rgb = [0.86, 0.92, 0.98];
    assert_eq!(apply_willow_ink_rgb(snow_sky_rgb, sky_edge), snow_sky_rgb);

    // Distant snow-horizon fog/distance attenuation dissolves smoothly to 0.0 without NaN.
    let fog_far = eval_willow_ink_fog_attenuation(20_000.0, 0.0008, 550.0, 1.0, 0.0, 0.0, 0.0);
    assert!(fog_far.is_finite() && fog_far < 0.05);
    let prof = InkDistanceProfile::new(f32::NAN, f32::INFINITY, f32::NAN);
    assert!(prof.evaluate_ink_distance_weight(f32::NAN).is_finite());
    assert_eq!(prof.evaluate_ink_distance_weight(500.0), 1.0);
    assert_eq!(prof.evaluate_ink_distance_weight(20_000.0), 0.0);

    // Foreground silhouette (`500 uu` rock against sky) keeps crisp 100% outline.
    let fg_edge = eval_willow_ink_edge(
        500.0,
        [500.0, 500.0, 65_536.0, 500.0, 65_536.0, 500.0, 500.0, 65_536.0],
        DEFAULT_WORLD_INK_STRENGTH,
    );
    assert!(fg_edge > 0.99, "foreground rock-vs-sky silhouette must stay crisp: {fg_edge}");
    assert_eq!(apply_willow_ink_rgb([0.75, 0.85, 0.95], fg_edge), [0.0, 0.0, 0.0]);
    assert!(PHASELOCK_BUBBLE_BASE_RADIUS_UU > 0.0);
}
