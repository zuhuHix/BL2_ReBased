//! Wave 14 #7 synthetic integration tests for first-person weapon draw/stow interpolation,
//! scoped-ADS sway damping, sprint-tilt feel, four-beat reload cadence offsets, and critically
//! damped per-family recoil recovery (`UNVERIFIED` clean-room host feel curves).
//!
//! AI-assisted (Antigravity / Gemini Helium).

use ow_host::viewmodel::{
    MuzzleKickSpring, ReloadCadencePhase, SprintTiltController, WeaponDrawState,
    WeaponDrawTransition, WeaponViewmodelClass, evaluate_ads_sway_and_breathing,
    evaluate_reload_cadence_pose, evaluate_sprint_tilt_pose, scoped_ads_sway_damp_floor,
    sprint_tilt_profile, weapon_draw_speed_profile,
};
use ow_host::weapon::WeaponManufacturerFeel;

fn assert_finite_pair(pair: ([f32; 3], [f32; 3])) {
    assert!(pair.0.iter().all(|v| v.is_finite()), "non-finite pos: {:?}", pair.0);
    assert!(pair.1.iter().all(|v| v.is_finite()), "non-finite rot: {:?}", pair.1);
}

#[test]
fn draw_speed_profiles_order_snappy_to_weighty() {
    let pistol = weapon_draw_speed_profile(WeaponViewmodelClass::Pistol);
    let smg = weapon_draw_speed_profile(WeaponViewmodelClass::Smg);
    let ar = weapon_draw_speed_profile(WeaponViewmodelClass::AssaultRifle);
    let sg = weapon_draw_speed_profile(WeaponViewmodelClass::Shotgun);
    let sn = weapon_draw_speed_profile(WeaponViewmodelClass::SniperRifle);
    let rl = weapon_draw_speed_profile(WeaponViewmodelClass::RocketLauncher);

    assert!(pistol.raise_rate_per_s > smg.raise_rate_per_s);
    assert!(smg.raise_rate_per_s > ar.raise_rate_per_s);
    assert!(ar.raise_rate_per_s > sg.raise_rate_per_s);
    assert!(sg.raise_rate_per_s > sn.raise_rate_per_s);
    assert!(sn.raise_rate_per_s > rl.raise_rate_per_s);

    assert!(pistol.stow_rate_per_s > ar.stow_rate_per_s);
    assert!(ar.stow_rate_per_s > sn.stow_rate_per_s);
    assert!(sn.stow_rate_per_s > rl.stow_rate_per_s);
}

#[test]
fn draw_state_switch_stows_swaps_and_raises_cleanly() {
    let mut state = WeaponDrawState::ready(WeaponViewmodelClass::Pistol);
    assert!(state.is_ready());
    assert_eq!(state.draw_raise_blend(), 1.0);
    assert_eq!(state.pose_offset(), ([0.0; 3], [0.0; 3]));

    state.request_switch(WeaponViewmodelClass::RocketLauncher);
    assert!(state.is_stowing());
    assert_eq!(state.active_class(), WeaponViewmodelClass::Pistol);
    assert_eq!(state.pending_class(), Some(WeaponViewmodelClass::RocketLauncher));

    let mut swapped = false;
    for _ in 0..150 {
        let b = state.step(0.016);
        assert!((0.0..=1.0).contains(&b));
        assert_finite_pair(state.pose_offset());
        if state.active_class() == WeaponViewmodelClass::RocketLauncher {
            swapped = true;
            assert!(state.pending_class().is_none());
        }
        if state.is_ready() {
            break;
        }
    }

    assert!(swapped, "switch must swap to RocketLauncher after stowing");
    assert!(state.is_ready());
    assert_eq!(state.active_class(), WeaponViewmodelClass::RocketLauncher);
    assert_eq!(state.draw_raise_blend(), 1.0);
    assert_eq!(state.pose_offset(), ([0.0; 3], [0.0; 3]));
}

#[test]
fn draw_state_raise_is_frame_rate_independent_and_nan_safe() {
    let mut coarse = WeaponDrawState::new(WeaponViewmodelClass::AssaultRifle);
    let mut fine = WeaponDrawState::new(WeaponViewmodelClass::AssaultRifle);

    // Invalid dt values must leave state untouched.
    for bad_dt in [0.0_f32, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(coarse.step(bad_dt), 0.0);
        assert_eq!(coarse.phase(), WeaponDrawTransition::Raising);
    }

    coarse.step(0.08);
    for _ in 0..8 {
        fine.step(0.01);
    }
    assert!(
        (coarse.draw_raise_blend() - fine.draw_raise_blend()).abs() < 1e-4,
        "coarse={} vs fine={}",
        coarse.draw_raise_blend(),
        fine.draw_raise_blend()
    );
}

#[test]
fn draw_state_requesting_active_class_cancels_pending_swap() {
    let mut state = WeaponDrawState::ready(WeaponViewmodelClass::Smg);
    state.request_switch(WeaponViewmodelClass::SniperRifle);
    state.step(0.05);
    assert!(state.is_stowing());
    assert_eq!(state.pending_class(), Some(WeaponViewmodelClass::SniperRifle));

    state.request_switch(WeaponViewmodelClass::Smg);
    assert_eq!(state.phase(), WeaponDrawTransition::Raising);
    assert!(state.pending_class().is_none());
    for _ in 0..60 {
        state.step(0.02);
    }
    assert!(state.is_ready());
    assert_eq!(state.active_class(), WeaponViewmodelClass::Smg);
}

#[test]
fn scoped_ads_dampens_sniper_and_ar_strongest_with_breathing_sway() {
    let sn_scoped = scoped_ads_sway_damp_floor(WeaponViewmodelClass::SniperRifle, true);
    let ar_scoped = scoped_ads_sway_damp_floor(WeaponViewmodelClass::AssaultRifle, true);
    let pistol_hip = scoped_ads_sway_damp_floor(WeaponViewmodelClass::Pistol, false);
    assert!(sn_scoped < ar_scoped);
    assert!(ar_scoped < pistol_hip);

    let hip = evaluate_ads_sway_and_breathing(WeaponViewmodelClass::SniperRifle, true, 0.0, 1.0, 0.5);
    let mid = evaluate_ads_sway_and_breathing(WeaponViewmodelClass::SniperRifle, true, 0.5, 1.0, 0.5);
    let ads = evaluate_ads_sway_and_breathing(WeaponViewmodelClass::SniperRifle, true, 1.0, 1.0, 0.5);

    assert!(hip.look_lag_scale > mid.look_lag_scale);
    assert!(mid.look_lag_scale > ads.look_lag_scale);
    assert!((ads.look_lag_scale - sn_scoped).abs() < 1e-5);
    assert!(ads.walk_bob_scale < mid.walk_bob_scale);
    assert!(mid.walk_bob_scale < hip.walk_bob_scale);

    // Subtle organic breathing sway must stay non-zero at full scoped ADS.
    assert!(ads.breath_pos_uu[2].abs() > 1e-4);
    assert!(ads.breath_rot_rad[0].abs() > 1e-5);

    let nan_sample = evaluate_ads_sway_and_breathing(
        WeaponViewmodelClass::AssaultRifle,
        true,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    );
    assert_finite_pair((nan_sample.breath_pos_uu, nan_sample.breath_rot_rad));
    assert!(nan_sample.look_lag_scale.is_finite());
    assert!(nan_sample.walk_bob_scale.is_finite());
}

#[test]
fn sprint_tilt_has_per_family_cant_and_exits_smoothly_on_fire_or_ads() {
    for class in WeaponViewmodelClass::ALL {
        let prof = sprint_tilt_profile(class);
        assert!(prof.pitch_dip_rad < 0.0);
        assert!(prof.cant_roll_rad > 0.0);

        let full = evaluate_sprint_tilt_pose(class, 1.0, 0.0, false, 0.0);
        assert_finite_pair(full);
        assert!(full.1[0] < 0.0);
        assert!(full.1[2] > 0.0);

        // ADS and firing suppress sprint tilt.
        let firing = evaluate_sprint_tilt_pose(class, 1.0, 0.0, true, 0.0);
        assert_eq!(firing, ([0.0; 3], [0.0; 3]));
        let adsing = evaluate_sprint_tilt_pose(class, 1.0, 1.0, false, 0.0);
        assert_eq!(adsing, ([0.0; 3], [0.0; 3]));
    }

    let mut ctrl = SprintTiltController::new();
    for _ in 0..40 {
        ctrl.step(0.02, true, 0.0, false);
    }
    assert!(ctrl.blend() > 0.95);

    // Firing triggers faster exit toward 0.0 without popping.
    let before = ctrl.blend();
    let after_fire = ctrl.step(0.02, true, 0.0, true);
    assert!(after_fire < before && after_fire > 0.0);

    for _ in 0..40 {
        ctrl.step(0.02, true, 0.0, true);
    }
    assert_eq!(ctrl.blend(), 0.0);

    // ADS also exits smoothly back to 0.0.
    for _ in 0..40 {
        ctrl.step(0.02, true, 0.0, false);
    }
    assert!(ctrl.blend() > 0.95);
    for _ in 0..40 {
        ctrl.step(0.02, true, 0.8, false);
    }
    assert_eq!(ctrl.blend(), 0.0);

    // Zero/NaN dt ignored safely.
    let keep = ctrl.blend();
    assert_eq!(ctrl.step(f32::NAN, true, 0.0, false), keep);
    assert_eq!(ctrl.step(0.0, true, 0.0, false), keep);
}

#[test]
fn reload_cadence_covers_four_beats_with_zero_endpoints_and_shotgun_pump() {
    for class in WeaponViewmodelClass::ALL {
        let start = evaluate_reload_cadence_pose(class, 0.0);
        let end = evaluate_reload_cadence_pose(class, 1.0);
        assert_eq!(start.pos_offset_uu, [0.0; 3]);
        assert_eq!(start.rot_offset_rad, [0.0; 3]);
        assert_eq!(end.pos_offset_uu, [0.0; 3]);
        assert_eq!(end.rot_offset_rad, [0.0; 3]);

        assert_eq!(evaluate_reload_cadence_pose(class, 0.10).phase, ReloadCadencePhase::Dip);
        assert_eq!(
            evaluate_reload_cadence_pose(class, 0.38).phase,
            ReloadCadencePhase::MagOutOrPump
        );
        assert_eq!(evaluate_reload_cadence_pose(class, 0.66).phase, ReloadCadencePhase::Seat);
        assert_eq!(evaluate_reload_cadence_pose(class, 0.88).phase, ReloadCadencePhase::Return);

        let nan_pose = evaluate_reload_cadence_pose(class, f32::NAN);
        assert_finite_pair((nan_pose.pos_offset_uu, nan_pose.rot_offset_rad));
    }

    let sg_pump = evaluate_reload_cadence_pose(WeaponViewmodelClass::Shotgun, 0.39);
    let ar_mag = evaluate_reload_cadence_pose(WeaponViewmodelClass::AssaultRifle, 0.39);
    assert_ne!(sg_pump.pos_offset_uu, ar_mag.pos_offset_uu);
    assert!(sg_pump.pos_offset_uu[2] > ar_mag.pos_offset_uu[2]);
}

#[test]
fn rapid_recoil_recovery_never_overshoots_below_rest() {
    let cases = [
        (WeaponViewmodelClass::Smg, WeaponManufacturerFeel::Vladof, 18),
        (WeaponViewmodelClass::AssaultRifle, WeaponManufacturerFeel::Dahl, 12),
        (WeaponViewmodelClass::Pistol, WeaponManufacturerFeel::Jakobs, 10),
    ];

    for (class, mfr, shots) in cases {
        let mut spring = MuzzleKickSpring::new(class, mfr);
        assert!(spring.has_settled());
        assert_eq!(spring.class(), class);
        assert_eq!(spring.manufacturer(), mfr);

        for i in 0..shots {
            spring.on_shot(if i % 2 == 0 { 0.0 } else { 0.6 });
            for _ in 0..3 {
                let (pos, rot) = spring.step(0.016);
                assert_finite_pair((pos, rot));
                assert!(pos[0] <= 0.0, "recoil x overshot forward: {}", pos[0]);
                assert!(rot[0] >= 0.0, "recoil pitch overshot below rest: {}", rot[0]);
            }
        }

        // Recover cleanly to exact rest with zero overshoot.
        for _ in 0..180 {
            let (pos, rot) = spring.step(0.016);
            assert_finite_pair((pos, rot));
            assert!(pos[0] <= 0.0, "recoil x overshot forward during recovery: {}", pos[0]);
            assert!(rot[0] >= 0.0, "recoil pitch overshot below rest during recovery: {}", rot[0]);
        }
        assert!(spring.has_settled(), "{:?}/{:?} failed to settle", class, mfr);
    }
}
