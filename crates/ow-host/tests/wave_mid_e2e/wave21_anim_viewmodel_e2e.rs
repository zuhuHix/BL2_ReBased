//! Wave 21B #3 E2E tests: 8-way locomotion blend & lean, crouch/land knee-compression spring,
//! upper-body recoil additive layer (root-motion safe), directional death-launch impulse
//! descriptors & ground-settle damping, and first-person viewmodel tactile motion polish.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_host::anim::death_impulse::{DeathImpulseSolver, DeathImpulseState, DeathLaunchKind};
use ow_host::anim::locomotion::{
    CROUCH_PELVIS_OFFSET_Z_UU, LocomotionBlendState, LocomotionBlendWeights, LocomotionDirection,
    MAX_RECOIL_KICKBACK_UU, MAX_RECOIL_PITCH_RAD, MAX_RECOIL_ROLL_RAD, MAX_RECOIL_YAW_RAD,
    MAX_SPRINT_LEAN_RAD, MAX_STRAFE_LEAN_RAD, UpperBodyRecoilAdditive,
};
use ow_host::anim::pose::Skeleton;
use ow_host::viewmodel::tactile::{
    TACTILE_ADS_SWAY_DAMP_FACTOR, TACTILE_ADS_SWAY_MIN_SCALE, ViewmodelTactileInput,
    ViewmodelTactileOffset, ViewmodelTactileState, viewmodel_family_inertia,
    viewmodel_weapon_inertia,
};
use ow_host::viewmodel::WeaponViewmodelClass;

fn assert_send_sync<T: Send + Sync>() {}

fn synthetic_biped_skeleton() -> Skeleton {
    let id = [0.0_f32, 0.0, 0.0, 1.0];
    let bone = |name: &str, parent: Option<usize>, pos: [f32; 3]| {
        Bone::new(name, parent, BoneTransform::new(id, pos))
    };
    let bones = vec![
        bone("Root", None, [0.0, 0.0, 0.0]),
        bone("Pelvis", Some(0), [0.0, 0.0, 90.0]),
        bone("L_Thigh", Some(1), [0.0, -10.0, -5.0]),
        bone("R_Thigh", Some(1), [0.0, 10.0, -5.0]),
        bone("Spine1", Some(1), [0.0, 0.0, 15.0]),
        bone("Spine2", Some(4), [0.0, 0.0, 18.0]),
        bone("R_UpperArm", Some(5), [0.0, 18.0, 10.0]),
    ];
    let verts = vec![
        SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
        SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(1, 1.0)]),
        SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(4, 1.0)]),
    ];
    let mesh = SkeletalMesh::new(
        bones,
        verts,
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat0".to_string()],
    );
    match Skeleton::new(&mesh) {
        Ok(sk) => sk,
        Err(err) => panic!("synthetic skeleton failed: {err}"),
    }
}

#[test]
fn all_wave21_types_are_send_and_sync() {
    assert_send_sync::<LocomotionDirection>();
    assert_send_sync::<LocomotionBlendWeights>();
    assert_send_sync::<LocomotionBlendState>();
    assert_send_sync::<UpperBodyRecoilAdditive>();
    assert_send_sync::<DeathLaunchKind>();
    assert_send_sync::<DeathImpulseState>();
    assert_send_sync::<DeathImpulseSolver>();
    assert_send_sync::<ViewmodelTactileInput>();
    assert_send_sync::<ViewmodelTactileOffset>();
    assert_send_sync::<ViewmodelTactileState>();
}

#[test]
fn locomotion_covers_all_eight_directions_and_partitions_unity() {
    for dir in LocomotionDirection::ALL {
        let [f, s] = dir.unit_vector();
        let w = LocomotionBlendWeights::from_velocity(f * 300.0, s * 300.0);
        assert!(w.is_finite());
        assert!((w.get(dir) - 1.0).abs() < 1e-4, "direction {dir:?} expected weight 1.0, got {}", w.get(dir));
        assert!((w.sum() - 1.0).abs() < 1e-4, "direction {dir:?} weights sum {}", w.sum());
        for other in LocomotionDirection::ALL {
            if other != dir {
                assert!(w.get(other) < 1e-4, "unexpected bleed {dir:?} -> {other:?}: {}", w.get(other));
            }
        }
    }

    // Halfway between Forward (0) and ForwardRight (1): 22.5 deg clockwise from +X.
    let angle = std::f64::consts::FRAC_PI_8;
    let w_mid = LocomotionBlendWeights::from_velocity(
        (ow_core::num::cos_f64(angle) * 250.0) as f32,
        (ow_core::num::sin_f64(angle) * 250.0) as f32,
    );
    assert!((w_mid.get(LocomotionDirection::Forward) - 0.5).abs() < 1e-3);
    assert!((w_mid.get(LocomotionDirection::ForwardRight) - 0.5).abs() < 1e-3);
    assert!((w_mid.sum() - 1.0).abs() < 1e-4);

    // Idle produces zero weights.
    let w_idle = LocomotionBlendWeights::from_velocity(0.0, 0.0);
    assert_eq!(w_idle, LocomotionBlendWeights::ZERO);
    assert_eq!(w_idle.sum(), 0.0);

    // State machine converges to sprint lean, strafe lean, and directional weights.
    let mut state = LocomotionBlendState::new();
    for _ in 0..90 {
        state.step(1.0 / 60.0, 600.0, 0.0, 600.0, true, false, true, 0.0);
    }
    let sprint_sample = state.sample();
    assert!(sprint_sample.is_finite());
    assert!(sprint_sample.weights.get(LocomotionDirection::Forward) > 0.99);
    assert!((sprint_sample.sprint_lean_rad - MAX_SPRINT_LEAN_RAD).abs() < 0.005);
    assert!(sprint_sample.strafe_lean_rad.abs() < 1e-4);

    for _ in 0..90 {
        state.step(1.0 / 60.0, 0.0, 400.0, 400.0, false, false, true, 0.0);
    }
    let strafe_sample = state.sample();
    assert!(strafe_sample.weights.get(LocomotionDirection::Right) > 0.99);
    assert!(strafe_sample.sprint_lean_rad < 0.005);
    assert!((strafe_sample.strafe_lean_rad - MAX_STRAFE_LEAN_RAD).abs() < 0.005);
}

#[test]
fn crouch_pelvis_offset_and_landing_knee_compression_spring() {
    let mut state = LocomotionBlendState::new();

    // Smooth crouch transition lowers pelvis smoothly toward CROUCH_PELVIS_OFFSET_Z_UU.
    let mut prev_pelvis = 0.0_f32;
    for _ in 0..60 {
        let s = state.step(1.0 / 60.0, 0.0, 0.0, 400.0, false, true, true, 0.0);
        assert!(s.pelvis_offset_z_uu <= prev_pelvis + 1e-5);
        prev_pelvis = s.pelvis_offset_z_uu;
    }
    let crouched = state.sample();
    assert!(crouched.crouch_blend_01 > 0.98);
    assert!((crouched.pelvis_offset_z_uu - CROUCH_PELVIS_OFFSET_Z_UU).abs() < 0.8);

    // Stand back up cleanly.
    for _ in 0..60 {
        state.step(1.0 / 60.0, 0.0, 0.0, 400.0, false, false, true, 0.0);
    }
    assert!(state.sample().crouch_blend_01 < 0.01);
    assert!(state.sample().pelvis_offset_z_uu.abs() < 0.5);

    // Jump -> fall -> land triggers bounded knee compression and decays back to zero.
    state.step(1.0 / 60.0, 0.0, 0.0, 400.0, false, false, false, 320.0);
    assert!(state.sample().airborne);
    state.step(1.0 / 60.0, 0.0, 0.0, 400.0, false, false, false, -600.0);
    let on_land = state.step(1.0 / 60.0, 0.0, 0.0, 400.0, false, false, true, -600.0);
    assert!(!on_land.airborne);
    assert!(on_land.land_compression_01 > 0.25, "expected visible knee compression on landing, got {}", on_land.land_compression_01);
    assert!(on_land.land_compression_01 <= 1.0);

    let mut peak = on_land.land_compression_01;
    for _ in 0..120 {
        let s = state.step(1.0 / 60.0, 0.0, 0.0, 400.0, false, false, true, 0.0);
        assert!(s.land_compression_01 >= 0.0 && s.land_compression_01 <= 1.0);
        peak = peak.max(s.land_compression_01);
    }
    assert!(peak <= 1.0);
    assert!(state.sample().land_compression_01 < 0.01, "landing spring should settle, got {}", state.sample().land_compression_01);
}

#[test]
fn upper_body_recoil_additive_is_bounded_decays_and_preserves_root_motion() {
    let mut recoil = UpperBodyRecoilAdditive::new();
    // Spam massive shots to verify hard clamping.
    for _ in 0..50 {
        recoil.add_shot(999.0, 99.0, 99.0, -99.0);
    }
    let peak = recoil.sample();
    assert!(peak.is_finite());
    assert!(peak.kickback_uu <= MAX_RECOIL_KICKBACK_UU + 1e-4);
    assert!(peak.pitch_rad <= MAX_RECOIL_PITCH_RAD + 1e-4);
    assert!(peak.yaw_rad <= MAX_RECOIL_YAW_RAD + 1e-4);
    assert!(peak.roll_rad >= -MAX_RECOIL_ROLL_RAD - 1e-4);

    // Layer atop a biped skeleton; deliberately pass 1.0 for bone 0 to prove root is protected.
    let skeleton = synthetic_biped_skeleton();
    let bind_locals = skeleton.bind_pose().locals;
    let mut posed = bind_locals.clone();
    let mask = vec![1.0, 0.0, 0.0, 0.0, 0.5, 1.0, 1.0];
    let touched = recoil.apply_to_locals(&skeleton, &mut posed, &mask);
    assert_eq!(touched, 3, "only Spine1, Spine2, and R_UpperArm should be touched");

    // Root (0), Pelvis (1), L_Thigh (2), R_Thigh (3) must remain bit-for-bit untouched.
    for idx in 0..=3 {
        assert_eq!(posed[idx].rotation, bind_locals[idx].rotation, "bone {idx} rotation changed");
        assert_eq!(posed[idx].translation, bind_locals[idx].translation, "bone {idx} translation changed");
    }
    // Upper-body bones must actually deviate.
    assert_ne!(posed[4].translation, bind_locals[4].translation);
    assert_ne!(posed[5].rotation, bind_locals[5].rotation);

    // Decay cleanly back to settled zero.
    for _ in 0..180 {
        let s = recoil.step(1.0 / 60.0);
        assert!(s.is_finite());
    }
    assert!(recoil.is_settled(), "recoil should settle: {:?}", recoil.sample());
}

#[test]
fn death_launch_all_six_kinds_are_deterministic_bounded_and_settle() {
    let solver = DeathImpulseSolver::new();
    let mut initial = Vec::new();

    for kind in DeathLaunchKind::ALL {
        let desc = DeathImpulseSolver::descriptor(kind);
        let a = solver.solve(kind, [1.0, 0.25, 0.0], 80.0, 1.0);
        let b = solver.solve(kind, [1.0, 0.25, 0.0], 80.0, 1.0);
        assert_eq!(a, b, "death launch solver must be deterministic for {kind:?}");
        assert!(a.is_finite());
        assert!(a.linear_speed() <= desc.max_linear_speed_uu_s + 1e-2);
        assert!(a.angular_speed() <= desc.max_angular_speed_rad_s + 1e-2);
        assert_eq!(a.shatter_requested, kind == DeathLaunchKind::CryoShatter);
        if kind == DeathLaunchKind::CryoShatter {
            assert!(desc.shatter_fragments_hint > 0);
        }

        // Integrate until settled on ground.
        let mut s = a;
        for _ in 0..600 {
            solver.step(&mut s, 1.0 / 60.0);
            assert!(s.is_finite());
            assert!(s.position_offset_uu[2] >= 0.0);
            assert!(s.linear_speed() <= desc.max_linear_speed_uu_s + 1e-2);
            assert!(s.angular_speed() <= desc.max_angular_speed_rad_s + 1e-2);
            if s.settled {
                break;
            }
        }
        assert!(s.grounded && s.settled, "{kind:?} failed to settle cleanly: {s:?}");
        assert_eq!(s.linear_velocity_uu_s, [0.0; 3]);
        assert_eq!(s.angular_velocity_rad_s, [0.0; 3]);
        initial.push((kind, a));
    }

    let get = |k: DeathLaunchKind| -> DeathImpulseState {
        initial
            .iter()
            .find(|(kind, _)| *kind == k)
            .map(|(_, s)| *s)
            .unwrap_or_else(|| solver.solve(k, [1.0, 0.0, 0.0], 80.0, 1.0))
    };

    // Distinct silhouette reactions per category.
    assert!(get(DeathLaunchKind::ExplosiveLaunch).linear_velocity_uu_s[2]
        > get(DeathLaunchKind::ShotgunBlastback).linear_velocity_uu_s[2]);
    assert!(get(DeathLaunchKind::ShotgunBlastback).linear_velocity_uu_s[0]
        > get(DeathLaunchKind::StandardCollapse).linear_velocity_uu_s[0]);
    assert!(get(DeathLaunchKind::SniperHeadSnap).angular_speed()
        > get(DeathLaunchKind::StandardCollapse).angular_speed());
    assert!(get(DeathLaunchKind::MeleeKnockback).linear_speed()
        > get(DeathLaunchKind::StandardCollapse).linear_speed());

    // Symmetric lateral reaction flips yaw/roll sign for left vs right hit direction.
    let right_hit = solver.solve(DeathLaunchKind::ShotgunBlastback, [1.0, 0.5, 0.0], 80.0, 1.0);
    let left_hit = solver.solve(DeathLaunchKind::ShotgunBlastback, [1.0, -0.5, 0.0], 80.0, 1.0);
    assert!((right_hit.angular_velocity_rad_s[1] + left_hit.angular_velocity_rad_s[1]).abs() < 1e-4);
    assert!((right_hit.angular_velocity_rad_s[2] + left_hit.angular_velocity_rad_s[2]).abs() < 1e-4);

    // Extreme mass/damage clamps stay bounded and finite.
    let extreme = solver.solve(DeathLaunchKind::ExplosiveLaunch, [f32::NAN, f32::INFINITY, 0.0], 0.0, 999.0);
    assert!(extreme.is_finite());
    assert!(
        extreme.linear_speed()
            <= DeathImpulseSolver::descriptor(DeathLaunchKind::ExplosiveLaunch).max_linear_speed_uu_s + 1e-2
    );
}

#[test]
fn viewmodel_tactile_ads_damping_weapon_inertia_landing_sprint_equip_inspect() {
    // 1. Exact 75% ADS damping on mouse-look lag sway.
    assert!((TACTILE_ADS_SWAY_DAMP_FACTOR - 0.75).abs() < 1e-6);
    assert!((TACTILE_ADS_SWAY_MIN_SCALE - 0.25).abs() < 1e-6);

    let mut hip = ViewmodelTactileState::new(WeaponViewmodelClass::AssaultRifle);
    let mut ads = ViewmodelTactileState::new(WeaponViewmodelClass::AssaultRifle);
    let mut hip_out = ViewmodelTactileOffset::default();
    let mut ads_out = ViewmodelTactileOffset::default();
    for _ in 0..8 {
        hip_out = hip.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            look_delta_yaw_rad: 0.05,
            look_delta_pitch_rad: -0.02,
            ads_blend: 0.0,
            ..ViewmodelTactileInput::default()
        });
        ads_out = ads.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            look_delta_yaw_rad: 0.05,
            look_delta_pitch_rad: -0.02,
            ads_blend: 1.0,
            ..ViewmodelTactileInput::default()
        });
    }
    assert!((hip_out.ads_sway_multiplier - 1.0).abs() < 1e-5);
    assert!((ads_out.ads_sway_multiplier - 0.25).abs() < 1e-5);
    assert!(hip_out.sway_pos_uu[1].abs() > 0.1);
    assert!(
        (ads_out.sway_pos_uu[1] / hip_out.sway_pos_uu[1] - 0.25).abs() < 1e-3,
        "ADS must damp mouse-look sway by 75% (got hip={}, ads={})",
        hip_out.sway_pos_uu[1],
        ads_out.sway_pos_uu[1]
    );
    assert!((ads_out.sway_rot_rad[1] / hip_out.sway_rot_rad[1] - 0.25).abs() < 1e-3);

    // 2. Weapon-class weight inertia ordering across all 6 classes.
    let ordered = [
        WeaponViewmodelClass::Pistol,
        WeaponViewmodelClass::Smg,
        WeaponViewmodelClass::AssaultRifle,
        WeaponViewmodelClass::Shotgun,
        WeaponViewmodelClass::SniperRifle,
        WeaponViewmodelClass::RocketLauncher,
    ];
    for pair in ordered.windows(2) {
        let light = viewmodel_weapon_inertia(pair[0]);
        let heavy = viewmodel_weapon_inertia(pair[1]);
        assert!(heavy.mass_factor > light.mass_factor);
        assert!(heavy.sway_freq_rad_s < light.sway_freq_rad_s);
        assert!(heavy.land_dip_z_uu > light.land_dip_z_uu);
        assert!(heavy.equip_duration_s > light.equip_duration_s);
    }
    assert_eq!(
        viewmodel_family_inertia(WeaponViewmodelClass::RocketLauncher.to_family()),
        viewmodel_weapon_inertia(WeaponViewmodelClass::RocketLauncher)
    );

    // 3. Landing dip spring triggers and decays back to zero.
    let mut vm = ViewmodelTactileState::new(WeaponViewmodelClass::Shotgun);
    let land = vm.step(ViewmodelTactileInput {
        dt: 1.0 / 60.0,
        landing_impact_uu_s: 600.0,
        ..ViewmodelTactileInput::default()
    });
    assert!(land.land_dip_z_uu < -0.5);
    assert!(land.land_dip_pitch_rad < -0.01);
    for _ in 0..120 {
        vm.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            ..ViewmodelTactileInput::default()
        });
    }
    assert!(vm.sample(0.0).land_dip_z_uu.abs() < 0.02);

    // 4. Sprint tuck engages when sprinting and exits on firing/ADS.
    for _ in 0..60 {
        vm.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            sprinting: true,
            ..ViewmodelTactileInput::default()
        });
    }
    assert!(vm.sample(0.0).sprint_tuck_01 > 0.95);
    for _ in 0..45 {
        vm.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            sprinting: true,
            is_firing: true,
            ..ViewmodelTactileInput::default()
        });
    }
    assert!(vm.sample(0.0).sprint_tuck_01 < 0.05);

    // 5. Smooth equip raise/tilt curve & inspect curve lifecycle.
    vm.trigger_equip();
    assert!(vm.is_equipping());
    let eq_start = vm.sample(0.0);
    assert!((eq_start.equip_tilt_01 - 1.0).abs() < 1e-4);
    assert!(eq_start.pos_uu[2] < -4.0);
    // Inspect is ignored during equip.
    vm.trigger_inspect();
    assert!(!vm.is_inspecting());
    for _ in 0..45 {
        vm.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            ..ViewmodelTactileInput::default()
        });
    }
    assert!(!vm.is_equipping());
    assert_eq!(vm.sample(0.0).equip_tilt_01, 0.0);

    vm.trigger_inspect();
    assert!(vm.is_inspecting());
    let mid_steps = (viewmodel_weapon_inertia(WeaponViewmodelClass::Shotgun).inspect_duration_s * 30.0) as usize;
    let mut inspect_sample = ViewmodelTactileOffset::default();
    for _ in 0..mid_steps {
        inspect_sample = vm.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            ..ViewmodelTactileInput::default()
        });
    }
    assert!(inspect_sample.inspect_tilt_01 > 0.85);
    for _ in 0..(mid_steps + 20) {
        vm.step(ViewmodelTactileInput {
            dt: 1.0 / 60.0,
            ..ViewmodelTactileInput::default()
        });
    }
    assert!(!vm.is_inspecting());
    assert_eq!(vm.sample(0.0).inspect_tilt_01, 0.0);
}

#[test]
fn nan_inf_zero_dt_and_negative_dt_are_always_safe() {
    let bad_dts = [0.0_f32, -0.016, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 100.0];

    let mut loco = LocomotionBlendState::new();
    for &dt in &bad_dts {
        let s = loco.step(dt, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, true, true, false, f32::NAN);
        assert!(s.is_finite(), "locomotion produced non-finite output for dt={dt}: {s:?}");
    }
    loco.trigger_landing(f32::NAN);
    loco.trigger_landing(f32::INFINITY);
    assert!(loco.sample().is_finite());

    let mut recoil = UpperBodyRecoilAdditive::new();
    recoil.add_shot(f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN);
    for &dt in &bad_dts {
        let s = recoil.step(dt);
        assert!(s.is_finite(), "recoil produced non-finite output for dt={dt}: {s:?}");
    }

    let solver = DeathImpulseSolver::new();
    let mut death = solver.solve(DeathLaunchKind::ExplosiveLaunch, [f32::NAN, 0.0, f32::NEG_INFINITY], f32::NAN, f32::INFINITY);
    for &dt in &bad_dts {
        solver.step(&mut death, dt);
        assert!(death.is_finite(), "death impulse produced non-finite output for dt={dt}: {death:?}");
    }
    // Inject NaN into state directly and ensure step sanitizes cleanly.
    death.linear_velocity_uu_s = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    death.angular_velocity_rad_s = [f32::INFINITY, f32::NAN, f32::NEG_INFINITY];
    death.position_offset_uu = [f32::NAN, f32::INFINITY, -50.0];
    solver.step(&mut death, 1.0 / 60.0);
    assert!(death.is_finite());
    assert!(death.position_offset_uu[2] >= 0.0);

    let mut vm = ViewmodelTactileState::new(WeaponViewmodelClass::SniperRifle);
    for &dt in &bad_dts {
        let out = vm.step(ViewmodelTactileInput {
            dt,
            look_delta_yaw_rad: f32::NAN,
            look_delta_pitch_rad: f32::INFINITY,
            ads_blend: f32::NEG_INFINITY,
            sprinting: true,
            is_firing: false,
            landing_impact_uu_s: f32::INFINITY,
        });
        assert!(out.is_finite(), "viewmodel tactile produced non-finite output for dt={dt}: {out:?}");
    }
}
