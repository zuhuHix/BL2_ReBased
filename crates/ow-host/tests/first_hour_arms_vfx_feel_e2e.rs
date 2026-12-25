//! E2E verification for Wave 5 first-hour first-person arms/viewmodel 240 Hz feel,
//! dt-spike/NaN safety, surface/elemental/boss/Phaselock VFX, and bounded 4-map weather/lens-splat pools.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium). Lane `swarm-w5-arms-vfx`.

use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;

fn dist3(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dx = f64::from(a[0] - b[0]);
    let dy = f64::from(a[1] - b[1]);
    let dz = f64::from(a[2] - b[2]);
    sqrt_f64(dx * dx + dy * dy + dz * dz) as f32
}
use ow_host::ambient_vfx::{
    AMBIENT_TRANSIENT_RING_CAP, AmbientBiomePalette, AmbientBlend, AmbientQuadShape,
    AmbientRingParticle, AmbientVfxState, AmbientWeatherPreset, BLIZZARD_POOL_CAPACITY,
    MAX_AMBIENT_QUADS, MAX_AMBIENT_STEP_DT_S, MAX_SCREEN_SNOW_SPLATS,
    SCREEN_SPLAT_CENTER_KEEPOUT_NDC,
};
use ow_host::anim::arms::{
    FIRST_PERSON_MESH_VFOV_DEG, INTRO_CAMERA_MIN_FEET_CLEARANCE_UU, MAX_CONTINUOUS_FRAME_DT_SECS,
    WeaponSocketTransform, foreground_viewmodel_vfov_deg,
};
use ow_host::loadout::WeaponFamily;
use ow_host::vfx::{
    ImpactSurfaceKind, MAX_BURST_RINGS, MAX_COMBAT_ALPHA_PARTICLES, MAX_IMPACT_DECALS,
    MAX_MUZZLE_FLASHES, MAX_SPARKS, MAX_STATUS_PARTICLES, MAX_TENDRILS, MAX_VFX_QUADS,
    PHASELOCK_VERTEX_BYTES, PhaselockModifiers, PhaselockOrb, VFX_MAX_FRAME_DT_S,
    VFX_VERTEX_BYTES, VfxElement, VfxState, build_ambient_vfx_vertices,
    build_combat_alpha_vfx_vertices, build_impact_decal_vertices, build_phaselock_vortex_mesh,
    build_screen_splat_vertices, build_vfx_vertices, evaluate_phaselock_anim,
    evaluate_phaselock_timeline,
};
use ow_host::viewmodel::{
    CombatViewmodelPose, CriticallyDampedSpring, MuzzleKickSpring, ReloadAnimPhase,
    VIEW_MODEL_LEADING_ZOOMED_SCALE, VIEWMODEL_MAX_DT_S, VIEWMODEL_MIN_FORWARD_OFFSET_UU,
    ViewModelSway, WeaponViewmodelClass, ads_rig_camera_offset, class_sprint_lower_offset,
    evaluate_ads_viewmodel_lerp, evaluate_equip_holster_pose, evaluate_reload_phase_pose,
    native_arms_sprint_feel_delta, viewmodel_combat_offset,
};
use ow_host::weapon::WeaponManufacturerFeel;

#[test]
fn ads_240hz_transition_is_smooth_monotonic_near_plane_safe_and_locks_sprint_fg_fov() {
    // Foreground FOV stays strictly locked at 45.0 deg during hipfire and sprint, narrowing only on ADS.
    assert_eq!(foreground_viewmodel_vfov_deg(0.0, None), FIRST_PERSON_MESH_VFOV_DEG);
    assert_eq!(foreground_viewmodel_vfov_deg(0.0, Some(30.0)), FIRST_PERSON_MESH_VFOV_DEG);
    assert!(foreground_viewmodel_vfov_deg(1.0, Some(30.0)) < FIRST_PERSON_MESH_VFOV_DEG);

    for class in WeaponViewmodelClass::ALL {
        let family = class.to_family();
        let mut prev_blend = -1.0f32;
        let mut prev_fov = f32::INFINITY;
        let mut prev_sway = f32::INFINITY;
        let mut prev_pos = [0.0f32; 3];
        for step in 0..=240u32 {
            let t = step as f32 / 240.0;
            let sample = evaluate_ads_viewmodel_lerp(family, t, 90.0, 50.0, 16.0 / 9.0);
            assert!(sample.smooth_blend.is_finite());
            assert!(sample.effective_fov_deg.is_finite());
            assert!(sample.pos_offset_uu.iter().all(|v| v.is_finite()));
            assert!(sample.rot_offset_rad.iter().all(|v| v.is_finite()));
            assert!(sample.pos_offset_uu[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            assert!(
                sample.smooth_blend >= prev_blend - 1e-6,
                "{class:?} ADS smooth_blend regressed at step {step}"
            );
            assert!(
                sample.effective_fov_deg <= prev_fov + 1e-4,
                "{class:?} ADS FOV widened at step {step}"
            );
            assert!(
                sample.sway_damp_scale <= prev_sway + 1e-6,
                "{class:?} ADS sway damp regressed at step {step}"
            );
            if step > 0 {
                let jump = dist3(sample.pos_offset_uu, prev_pos);
                assert!(
                    jump < 0.35,
                    "{class:?} ADS 240Hz step {step} popped by {jump} uu"
                );
            }
            prev_blend = sample.smooth_blend;
            prev_fov = sample.effective_fov_deg;
            prev_sway = sample.sway_damp_scale;
            prev_pos = sample.pos_offset_uu;
        }
        assert!((prev_sway - VIEW_MODEL_LEADING_ZOOMED_SCALE).abs() < 1e-5);
    }
}

#[test]
fn sprint_tilt_gait_bob_and_recoil_kickback_spring_are_smooth_at_240hz() {
    // 1. Native arms sprint carry keeps zero artificial rotation and bounded pullback.
    let (native_pos, native_rot) = native_arms_sprint_feel_delta(1.0);
    assert_eq!(native_rot, [0.0, 0.0, 0.0]);
    assert!(native_pos[0] < 0.0 && native_pos[2] < 0.0);
    assert_eq!(native_arms_sprint_feel_delta(f32::NAN), ([0.0; 3], [0.0; 3]));

    // 2. Per-class sprint lower + gait bob stays smooth & finite across full stride cycle.
    for class in WeaponViewmodelClass::ALL {
        let mut prev = class_sprint_lower_offset(class, 1.0, 0.0);
        for step in 1..=240u32 {
            let phase = (step as f32 / 240.0) * std::f32::consts::TAU;
            let cur = class_sprint_lower_offset(class, 1.0, phase);
            assert!(cur.0.iter().all(|v| v.is_finite()));
            assert!(cur.1.iter().all(|v| v.is_finite()));
            assert!(cur.0[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            let jump = dist3(cur.0, prev.0);
            assert!(jump < 0.25, "{class:?} sprint gait popped by {jump} uu at step {step}");
            prev = cur;
        }
    }

    // 3. MuzzleKickSpring: punchy recoil kickback + damped recovery without overshoot or NaN.
    let dt = 1.0 / 240.0;
    for mfr in [
        WeaponManufacturerFeel::Jakobs,
        WeaponManufacturerFeel::Maliwan,
        WeaponManufacturerFeel::Dahl,
        WeaponManufacturerFeel::Torgue,
        WeaponManufacturerFeel::Bandit,
        WeaponManufacturerFeel::Vladof,
    ] {
        let mut hip_kick = MuzzleKickSpring::new(WeaponViewmodelClass::Pistol, mfr);
        let mut ads_kick = MuzzleKickSpring::new(WeaponViewmodelClass::Pistol, mfr);
        hip_kick.on_shot(0.0);
        ads_kick.on_shot(1.0);
        let mut min_x = 0.0f32;
        let mut max_pitch_hip = 0.0f32;
        let mut max_pitch_ads = 0.0f32;
        for _ in 0..480 {
            let (hp, hr) = hip_kick.step(dt);
            let (ap, ar) = ads_kick.step(dt);
            assert!(hp.iter().all(|v| v.is_finite()) && hr.iter().all(|v| v.is_finite()));
            assert!(ap.iter().all(|v| v.is_finite()) && ar.iter().all(|v| v.is_finite()));
            assert!(hp[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            assert!(hp[0] <= 1e-4, "{mfr:?} kick_x overshot forward: {}", hp[0]);
            min_x = min_x.min(hp[0]);
            max_pitch_hip = max_pitch_hip.max(hr[0]);
            max_pitch_ads = max_pitch_ads.max(ar[0]);
        }
        assert!(min_x < -0.20, "{mfr:?} must kick backward (-X), got {min_x}");
        assert!(max_pitch_hip > 0.01, "{mfr:?} must kick upward pitch, got {max_pitch_hip}");
        assert!(
            max_pitch_ads < max_pitch_hip,
            "{mfr:?} ADS recoil ({max_pitch_ads}) must be damped vs hip ({max_pitch_hip})"
        );
        let (rest_p, rest_r) = hip_kick.current_offset();
        assert!(rest_p.iter().all(|v| v.abs() < 1e-4));
        assert!(rest_r.iter().all(|v| v.abs() < 1e-4));
    }
}

#[test]
fn equip_holster_reload_and_melee_curves_are_continuous_with_zero_pop() {
    // 1. Equip & holster curves across all 6 classes: monotonic and near-plane safe.
    for class in WeaponViewmodelClass::ALL {
        let mut prev_eq_z = -f32::INFINITY;
        let mut prev_ho_z = f32::INFINITY;
        for step in 0..=240u32 {
            let t = step as f32 / 240.0;
            let (eq_p, eq_r) = evaluate_equip_holster_pose(class, t, false);
            let (ho_p, ho_r) = evaluate_equip_holster_pose(class, t, true);
            assert!(eq_p.iter().all(|v| v.is_finite()) && eq_r.iter().all(|v| v.is_finite()));
            assert!(ho_p.iter().all(|v| v.is_finite()) && ho_r.iter().all(|v| v.is_finite()));
            assert!(eq_p[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            assert!(ho_p[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            assert!(eq_p[2] >= prev_eq_z - 1e-5, "{class:?} equip raise regressed at step {step}");
            assert!(ho_p[2] <= prev_ho_z + 1e-5, "{class:?} holster stow regressed at step {step}");
            prev_eq_z = eq_p[2];
            prev_ho_z = ho_p[2];
        }
        assert_eq!(evaluate_equip_holster_pose(class, 1.0, false), ([0.0; 3], [0.0; 3]));
        assert_eq!(evaluate_equip_holster_pose(class, 0.0, true), ([0.0; 3], [0.0; 3]));
    }

    // 2. Standard & Tediore reload phases stay continuous and finite across 240 steps.
    for &tediore in &[false, true] {
        let mut saw_phases = Vec::new();
        for step in 0..=240u32 {
            let t = step as f32 / 240.0;
            let pose = evaluate_reload_phase_pose(WeaponViewmodelClass::AssaultRifle, t, 0.72, tediore);
            assert!(pose.pos_offset_uu.iter().all(|v| v.is_finite()));
            assert!(pose.rot_offset_rad.iter().all(|v| v.is_finite()));
            assert!(pose.pos_offset_uu[0] >= VIEWMODEL_MIN_FORWARD_OFFSET_UU);
            if saw_phases.last().copied() != Some(pose.phase) {
                saw_phases.push(pose.phase);
            }
        }
        if tediore {
            assert_eq!(
                saw_phases,
                vec![
                    ReloadAnimPhase::TedioreThrowPrep,
                    ReloadAnimPhase::TedioreThrowRelease,
                    ReloadAnimPhase::TedioreDigistructRise,
                ]
            );
        } else {
            assert_eq!(
                saw_phases,
                vec![
                    ReloadAnimPhase::MagOut,
                    ReloadAnimPhase::MagSwap,
                    ReloadAnimPhase::BoltChamber,
                ]
            );
        }
    }

    // 3. Melee swing curve has ZERO discontinuity/pop across the 0.14 windup->lunge handoff!
    let mut prev_rig = ads_rig_camera_offset(WeaponFamily::Pistol, CombatViewmodelPose::new(0.0, 0.0, 0.0));
    let mut prev_feel = viewmodel_combat_offset(WeaponFamily::Pistol, ([0.0; 3], [0.0; 3]), 0.0, 0.0, 0.0);
    for step in 1..=240u32 {
        let m = step as f32 / 240.0;
        let cur_rig = ads_rig_camera_offset(WeaponFamily::Pistol, CombatViewmodelPose::new(0.0, m, 0.0));
        let cur_feel = viewmodel_combat_offset(WeaponFamily::Pistol, ([0.0; 3], [0.0; 3]), 0.0, m, 0.0);
        let rig_jump = dist3(cur_rig.0, prev_rig.0);
        let feel_jump = dist3(cur_feel.0, prev_feel.0);
        assert!(rig_jump < 1.2, "melee rig curve popped by {rig_jump} uu at m={m}");
        assert!(feel_jump < 1.6, "melee feel curve popped by {feel_jump} uu at m={m}");
        prev_rig = cur_rig;
        prev_feel = cur_feel;
    }
}

#[test]
fn dt_spike_nan_clamping_intro_clearance_and_weapon_socket_transforms_stay_rock_solid() {
    // 1. Strict dt <= 0.1 s clamp constants for arms/viewmodel/vfx and 0.25 s stall clamp for ambient_vfx
    //    (UNVERIFIED) & intro camera feet clearance (18.0 uu).
    assert!((MAX_CONTINUOUS_FRAME_DT_SECS - 0.1).abs() < 1e-9);
    assert!((VIEWMODEL_MAX_DT_S - 0.1).abs() < 1e-9);
    assert!((VFX_MAX_FRAME_DT_S - 0.1).abs() < 1e-6);
    assert!((MAX_AMBIENT_STEP_DT_S - 0.25).abs() < 1e-6);
    assert!((INTRO_CAMERA_MIN_FEET_CLEARANCE_UU - 18.0).abs() < 1e-9);

    // 2. ViewModelSway clamps dt = 5.0 identically to dt = 0.1 and ignores NaN/Inf.
    let mut sway_spike = ViewModelSway::new();
    let mut sway_cap = ViewModelSway::new();
    sway_spike.step(5.0, 0.08, 0.04, 0.0);
    sway_cap.step(0.1, 0.08, 0.04, 0.0);
    assert_eq!(sway_spike.local_offset(), sway_cap.local_offset());
    sway_spike.step(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN);
    assert!(sway_spike.local_offset().0.iter().all(|v| v.is_finite()));

    // 3. CriticallyDampedSpring clamps dt = 10.0 identically to dt = 0.1.
    let mut sp_spike = CriticallyDampedSpring::new(1.0, 14.0);
    let mut sp_cap = CriticallyDampedSpring::new(1.0, 14.0);
    assert!((sp_spike.step(0.0, 10.0) - sp_cap.step(0.0, 0.1)).abs() < 1e-6);

    // 4. VfxState::step_clamped clamps dt = 5.0 identically to dt = 0.1 and ignores NaN/Inf.
    let mut vfx_spike = VfxState::new();
    let mut vfx_cap = VfxState::new();
    assert!(vfx_spike.spawn_impact([100.0, 0.0, 50.0], [0.0, 0.0, 1.0]));
    assert!(vfx_cap.spawn_impact([100.0, 0.0, 50.0], [0.0, 0.0, 1.0]));
    vfx_spike.step_clamped(5.0);
    vfx_cap.step_clamped(0.1);
    assert!((vfx_spike.elapsed() - vfx_cap.elapsed()).abs() < 1e-6);
    vfx_spike.step_clamped(f32::NAN);
    vfx_spike.step_clamped(f32::INFINITY);
    vfx_spike.step_clamped(-1.0);
    assert!(vfx_spike.elapsed().is_finite());

    // 5. WeaponSocketTransform validates and rejects malformed transforms cleanly.
    let valid = WeaponSocketTransform::new(
        "R_Weapon_Bone",
        [1.5, -0.25, 0.4],
        Rotator::default(),
        [1.0, 1.0, 1.0],
    )
    .expect("valid weapon socket");
    assert!(valid.affine().is_some_and(|a| a.is_finite()));
    assert!(WeaponSocketTransform::new("   ", [0.0; 3], Rotator::default(), [1.0; 3]).is_none());
    assert!(WeaponSocketTransform::new("R_Weapon_Bone", [f32::NAN, 0.0, 0.0], Rotator::default(), [1.0; 3]).is_none());
    assert!(WeaponSocketTransform::new("R_Weapon_Bone", [0.0; 3], Rotator::default(), [1.0, 0.0, 1.0]).is_none());
}

#[test]
fn all_five_surface_impacts_five_elements_phaselock_and_boss_bursts_pack_bounded_finite_vertices() {
    let cam = [0.0, 0.0, 80.0];
    let right = [0.0, 1.0, 0.0];
    let up = [0.0, 0.0, 1.0];

    // 1. All 5 required surface impacts: Snow, Ice, Metal, Wood, Flesh.
    for surface in [
        ImpactSurfaceKind::Snow,
        ImpactSurfaceKind::Ice,
        ImpactSurfaceKind::Metal,
        ImpactSurfaceKind::Wood,
        ImpactSurfaceKind::Flesh,
    ] {
        let mut vfx = VfxState::new();
        assert!(vfx.spawn_surface_impact([220.0, 0.0, 40.0], [0.0, 0.0, 1.0], surface, None));
        if let Some(decal) = surface.default_decal_kind() {
            assert!(vfx.spawn_impact_decal([220.0, 0.0, 40.0], [0.0, 0.0, 1.0], 14.0, decal));
        }
        vfx.step_clamped(0.016);
        let (add_bytes, add_n) = build_vfx_vertices(cam, right, up, &vfx).expect("vfx vertices");
        let (alpha_bytes, alpha_n) =
            build_combat_alpha_vfx_vertices(cam, right, up, &vfx).expect("alpha vertices");
        let (decal_bytes, decal_n) = build_impact_decal_vertices(&vfx);
        assert_eq!(add_bytes.len(), add_n * 4 * VFX_VERTEX_BYTES);
        assert_eq!(alpha_bytes.len(), alpha_n * 4 * VFX_VERTEX_BYTES);
        assert_eq!(decal_bytes.len(), decal_n * 4 * VFX_VERTEX_BYTES);
        assert!(
            add_n + alpha_n > 0,
            "{surface:?} surface impact must emit visible VFX quads"
        );
        // Wood must emit both sawdust + splinters (alpha) and friction sparks (additive);
        // kinetic Flesh emits blood droplets/mist + crimson hit flash on the alpha channel (zero metallic sparks).
        if surface == ImpactSurfaceKind::Wood {
            assert!(add_n > 0 && alpha_n > 0, "Wood must emit both alpha splinters/dust and additive sparks");
        }
        if surface == ImpactSurfaceKind::Flesh {
            assert!(alpha_n >= 10 && add_n == 0, "kinetic Flesh must emit crimson blood/flash alpha quads without metallic sparks");
        }
    }

    // 2. All 5 elemental VFX types: Fire, Shock, Corrosive, Slag, Explosive.
    let elements = [
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Slag,
        VfxElement::Explosive,
    ];
    for elem in elements {
        let mut vfx = VfxState::new();
        assert!(vfx.spawn_elemental_impact([260.0, 20.0, 40.0], [0.0, 0.0, 1.0], elem));
        assert!(vfx.spawn_elemental_dot_aura([260.0, 20.0, 60.0], 45.0, elem));
        assert!(vfx.spawn_elemental_burst([260.0, 20.0, 60.0], elem, 120.0));
        vfx.step_clamped(0.02);
        let (add_bytes, add_n) = build_vfx_vertices(cam, right, up, &vfx).expect("elemental vfx vertices");
        assert_eq!(add_bytes.len(), add_n * 4 * VFX_VERTEX_BYTES);
        assert!(add_n > 0, "{elem:?} must emit visible elemental VFX quads");
    }

    // 3. Phaselock orb 3D vortex mesh + timeline + cast/target/release VFX.
    let mesh = build_phaselock_vortex_mesh();
    assert!(!mesh.vertices.is_empty() && !mesh.indices.is_empty());
    assert_eq!(mesh.vertices.len() % PHASELOCK_VERTEX_BYTES, 0);
    let orb = PhaselockOrb {
        position: [320.0, 0.0, 140.0],
        radius: 66.7,
        remaining: 4.5,
        duration: 5.7,
        color: [0.82, 0.20, 1.0],
        sphere_collapse: None,
    };
    let anim = evaluate_phaselock_anim(&orb, 1.2);
    assert!(anim.effective_radius.is_finite() && anim.alpha.is_finite());
    let tl = evaluate_phaselock_timeline(1.0, PhaselockModifiers::default());
    assert!(tl.skill_duration_sec > 5.0 && tl.active && tl.bubble_visible);

    let mut pl_vfx = VfxState::new();
    assert!(pl_vfx.spawn_phaselock_hand_cast_flash([25.0, -8.0, 72.0], [1.0, 0.0, 0.0]));
    assert!(pl_vfx.spawn_phaselock_cast_fx(orb.position, orb.radius));
    assert!(pl_vfx.spawn_phaselock_target_burst(orb.position, orb.radius));
    assert!(pl_vfx.spawn_phaselock_release_burst(orb.position, orb.radius));
    let (_, pl_n) = build_vfx_vertices(cam, right, up, &pl_vfx).expect("phaselock vfx vertices");
    assert!(pl_n > 0, "Phaselock cast/target/release must emit VFX quads");

    // 4. Boss explosion bursts (Boom & Bewm cannonballs + Captain Flynt fire waves) & strict pool caps.
    let mut boss_vfx = VfxState::new();
    assert!(!boss_vfx.spawn_boom_bewm_cannonball_burst([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], 200.0));
    assert!(!boss_vfx.spawn_flynt_fire_wave_burst([0.0; 3], [1.0, 0.0, 0.0], -10.0));

    for i in 0..160u32 {
        let p = [300.0 + (i % 10) as f32 * 20.0, 0.0, 20.0];
        assert!(boss_vfx.spawn_boom_bewm_cannonball_burst(p, [0.0, 0.0, 1.0], 260.0));
        assert!(boss_vfx.spawn_flynt_fire_wave_burst(p, [1.0, 0.0, 0.0], 240.0));
    }
    let snap = boss_vfx.budget_snapshot();
    assert!(snap.muzzle_flashes <= MAX_MUZZLE_FLASHES);
    assert!(snap.sparks <= MAX_SPARKS);
    assert!(snap.burst_rings <= MAX_BURST_RINGS);
    assert!(snap.tendrils <= MAX_TENDRILS);
    assert!(snap.status_particles <= MAX_STATUS_PARTICLES);
    assert!(snap.combat_alpha_particles <= MAX_COMBAT_ALPHA_PARTICLES);
    assert!(snap.impact_decals <= MAX_IMPACT_DECALS);
    let (_, boss_add_n) = build_vfx_vertices(cam, right, up, &boss_vfx).expect("boss add vertices");
    let (_, boss_alpha_n) =
        build_combat_alpha_vfx_vertices(cam, right, up, &boss_vfx).expect("boss alpha vertices");
    assert!(boss_add_n <= MAX_VFX_QUADS && boss_add_n > 0);
    assert!(boss_alpha_n <= MAX_VFX_QUADS && boss_alpha_n > 0);
}

#[test]
fn four_map_weather_and_screen_snow_splat_pools_stay_strictly_bounded() {
    let maps = [
        ("Glacial_P", AmbientWeatherPreset::ArcticBlizzard, true),
        ("SouthernShelf_P", AmbientWeatherPreset::ArcticBlizzard, true),
        ("Ice_P", AmbientWeatherPreset::ArcticBlizzard, true),
        ("Sanctuary_P", AmbientWeatherPreset::SunlitDust, false),
    ];

    for (map, expected_preset, expect_splats) in maps {
        assert_eq!(AmbientWeatherPreset::for_map(map), expected_preset);
        let mut amb = AmbientVfxState::empty()
            .with_biome_palette(AmbientBiomePalette::for_map(map))
            .with_weather_preset(expected_preset);
        amb.set_outdoor_density(1.0);
        amb.set_screen_splat_viewport_aspect(16.0 / 9.0);
        assert!(BLIZZARD_POOL_CAPACITY <= MAX_AMBIENT_QUADS);

        // Saturate transient ring buffer well beyond capacity to prove zero unbounded growth.
        for i in 0..(AMBIENT_TRANSIENT_RING_CAP + 40) {
            let _ = amb.push_transient_particle(AmbientRingParticle {
                position: [260.0 + i as f32, 0.0, 60.0],
                velocity: [0.0, 0.0, 15.0],
                half_size: 4.0,
                roll_rad: 0.0,
                angular_vel: 1.0,
                color: [0.8, 0.9, 1.0, 0.6],
                shape: AmbientQuadShape::DustMote,
                blend: AmbientBlend::Additive,
                age: 0.0,
                duration: 0.5,
            });
        }
        assert!(amb.transient_ring_len() <= AMBIENT_TRANSIENT_RING_CAP);

        // Sustained 240 Hz stepping + dt spike + NaN safety.
        for _ in 0..480 {
            amb.step(1.0 / 240.0);
        }
        amb.step(5.0);
        amb.step(f32::NAN);
        amb.step(f32::INFINITY);
        assert!(amb.elapsed().is_finite());

        let (alpha_q, add_q) = amb.collect_quads([0.0, 0.0, 80.0]);
        assert!(alpha_q.len() + add_q.len() <= MAX_AMBIENT_QUADS);
        let (ab, an, db, dn) =
            build_ambient_vfx_vertices([0.0, 0.0, 80.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &amb)
                .expect("ambient vertex pack");
        assert_eq!(ab.len(), an * 4 * VFX_VERTEX_BYTES);
        assert_eq!(db.len(), dn * 4 * VFX_VERTEX_BYTES);

        // Part_Snow_Screen lens splats: bounded <= MAX_SCREEN_SNOW_SPLATS, strictly outside center keepout.
        let splats = amb.collect_screen_snow_splats();
        assert!(splats.len() <= MAX_SCREEN_SNOW_SPLATS);
        if expect_splats {
            assert!(!splats.is_empty(), "{map} outdoor blizzard must emit screen snow splats");
            for s in &splats {
                let c = cos_f64(f64::from(s.roll_rad)).abs() as f32;
                let sn = sin_f64(f64::from(s.roll_rad)).abs() as f32;
                let bx = (s.half_extent_ndc[0] * c + s.half_extent_ndc[1] * sn) / s.viewport_aspect;
                let by = s.half_extent_ndc[0] * sn + s.half_extent_ndc[1] * c;
                let outside_x = s.ndc_pos[0].abs() - bx >= SCREEN_SPLAT_CENTER_KEEPOUT_NDC - 1e-4;
                let outside_y = s.ndc_pos[1].abs() - by >= SCREEN_SPLAT_CENTER_KEEPOUT_NDC - 1e-4;
                assert!(
                    outside_x || outside_y,
                    "{map} screen splat overlapped center keepout: {s:?}"
                );
            }
            let (sbytes, sn_count) = build_screen_splat_vertices(&amb, false);
            assert_eq!(sbytes.len(), sn_count * 4 * VFX_VERTEX_BYTES);
            assert_eq!(sn_count, splats.len());

            // Walking indoors melts all active screen snow splats cleanly to 0.
            amb.set_outdoor_density(0.0);
            for _ in 0..40 {
                amb.step(0.1);
            }
            assert!(
                amb.collect_screen_snow_splats().is_empty(),
                "{map} indoor transition must melt all screen snow splats"
            );
        } else {
            assert!(splats.is_empty(), "{map} non-arctic map must emit zero snow lens splats");
        }
    }
}
