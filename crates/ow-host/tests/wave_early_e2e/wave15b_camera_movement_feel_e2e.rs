//! Wave 15B #3 E2E tests for camera trauma/shake, FOV blending, jump assist (coyote-time +
//! jump buffer with anti-double-jump proof), and alternating footstep cadence.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! All tested host feel constants and curves are labeled **UNVERIFIED** in the running game.

use ow_core::units::Rotator;
use ow_host::camera::{
    CameraTraumaSample, CameraTraumaState, FOV_BLEND_MAX_DEG, FOV_BLEND_MIN_DEG,
    FOV_VEHICLE_BOOST_MAX_DEG, FovBlendController, FovBlendInput, PITCH_LIMIT,
    SPRINT_FOV_KICK_DEG, TRAUMA_FLINCH_MAX_DEG, TRAUMA_MAX_PITCH_DEG, TRAUMA_MAX_ROLL_DEG,
    TRAUMA_MAX_YAW_DEG, USER_BASE_FOV_MAX_DEG, USER_BASE_FOV_MIN_DEG,
};
use ow_host::movement::{
    FOOTSTEP_STRIDE_CROUCH_UU, FOOTSTEP_STRIDE_SPRINT_UU, FOOTSTEP_STRIDE_WALK_UU, FootSide,
    FootStance, FootstepCadenceTracker, FootstepImpulse, JUMP_ASSIST_BUFFER_SEC,
    JUMP_ASSIST_COYOTE_SEC, JumpAssistWindow,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn wave15b_types_are_send_and_sync() {
    assert_send_sync::<CameraTraumaState>();
    assert_send_sync::<CameraTraumaSample>();
    assert_send_sync::<FovBlendController>();
    assert_send_sync::<FovBlendInput>();
    assert_send_sync::<JumpAssistWindow>();
    assert_send_sync::<FootStance>();
    assert_send_sync::<FootSide>();
    assert_send_sync::<FootstepImpulse>();
    assert_send_sync::<FootstepCadenceTracker>();
}

#[test]
fn camera_trauma_accumulates_quadratically_clamps_and_decays_exponentially() {
    let mut trauma = CameraTraumaState::new();
    assert!(!trauma.is_active());
    assert_eq!(trauma.trauma(), 0.0);
    assert_eq!(trauma.intensity(), 0.0);

    // Quadratic intensity check: trauma = 0.5 -> intensity = 0.25.
    let added = trauma.add_trauma(0.5);
    assert!((added - 0.5).abs() < 1e-6);
    assert!((trauma.trauma() - 0.5).abs() < 1e-6);
    assert!((trauma.intensity() - 0.25).abs() < 1e-6);

    // Non-finite / negative trauma inputs are rejected cleanly.
    assert_eq!(trauma.add_trauma(f32::NAN), 0.0);
    assert_eq!(trauma.add_trauma(f32::INFINITY), 0.0);
    assert_eq!(trauma.add_trauma(-0.3), 0.0);

    // Explosion shake adds quadratic-falloff trauma and clamps total to 1.0.
    let exp_added = trauma.add_explosion_shake(250.0, 500.0, 0.8);
    assert!((exp_added - 0.2).abs() < 1e-5, "exp_added={exp_added}");
    let _ = trauma.add_boss_slam_shake(0.0, 1000.0, 1.0);
    assert_eq!(trauma.trauma(), 1.0);
    assert_eq!(trauma.intensity(), 1.0);

    // Deterministic continuous sample across ticks stays within max angular clamps.
    let mut a = CameraTraumaState::new();
    let mut b = CameraTraumaState::new();
    a.add_explosion_shake(100.0, 1000.0, 0.9);
    b.add_explosion_shake(100.0, 1000.0, 0.9);
    let pitch_cap = TRAUMA_MAX_PITCH_DEG + TRAUMA_FLINCH_MAX_DEG + 1e-4;
    let roll_cap = TRAUMA_MAX_ROLL_DEG + TRAUMA_FLINCH_MAX_DEG + 1e-4;
    let yaw_cap = TRAUMA_MAX_YAW_DEG + 1e-4;

    let mut prev_t = a.trauma();
    for _ in 0..30 {
        let sa = a.tick(1.0 / 60.0);
        let sb = b.tick(1.0 / 60.0);
        assert_eq!(sa, sb, "shake must be bit-exact deterministic");
        assert!(sa.is_finite());
        assert!(sa.pitch_offset_deg.abs() <= pitch_cap);
        assert!(sa.yaw_offset_deg.abs() <= yaw_cap);
        assert!(sa.roll_offset_deg.abs() <= roll_cap);
        assert!(sa.trauma <= prev_t + 1e-6);
        prev_t = sa.trauma;
    }

    // Non-finite and non-positive dt leave state unchanged.
    let snap = a.sample();
    for bad_dt in [0.0, -0.016, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(a.tick(bad_dt), snap, "bad_dt={bad_dt:?}");
    }

    // Exponential decay eventually clears trauma completely.
    for _ in 0..240 {
        a.tick(1.0 / 60.0);
    }
    assert_eq!(a.trauma(), 0.0);
    assert!(!a.is_active());

    // apply_to_rotator clamps extreme pitch cleanly.
    let rot = snap.apply_to_rotator(Rotator::new(15990, 0, 0));
    assert!(rot.pitch <= PITCH_LIMIT as i32 && rot.pitch >= -(PITCH_LIMIT as i32));
}

#[test]
fn camera_trauma_accessibility_scale_zero_disables_all_offsets() {
    let mut off = CameraTraumaState::with_shake_scale(0.0);
    assert_eq!(off.shake_scale(), 0.0);
    off.add_explosion_shake(0.0, 1000.0, 1.0);
    off.add_boss_slam_shake(50.0, 1200.0, 1.0);
    off.add_damage_flinch([1.0, 1.0, 0.0], 1.0);
    let s_off = off.tick(0.016);
    assert_eq!(s_off.pitch_offset_deg, 0.0);
    assert_eq!(s_off.yaw_offset_deg, 0.0);
    assert_eq!(s_off.roll_offset_deg, 0.0);

    // Non-finite shake_scale is ignored and preserves current value.
    off.set_shake_scale(f32::NAN);
    assert_eq!(off.shake_scale(), 0.0);

    // Half scale produces exactly half the angular offsets of full scale.
    let mut full = CameraTraumaState::with_shake_scale(1.0);
    let mut half = CameraTraumaState::with_shake_scale(0.5);
    full.add_damage_flinch([0.0, 1.0, 0.0], 0.8);
    half.add_damage_flinch([0.0, 1.0, 0.0], 0.8);
    let sf = full.tick(0.016);
    let sh = half.tick(0.016);
    assert!((sh.pitch_offset_deg - sf.pitch_offset_deg * 0.5).abs() < 1e-5);
    assert!((sh.yaw_offset_deg - sf.yaw_offset_deg * 0.5).abs() < 1e-5);
    assert!((sh.roll_offset_deg - sf.roll_offset_deg * 0.5).abs() < 1e-5);
}

#[test]
fn camera_trauma_damage_flinch_is_directional_and_bounded() {
    let mut right = CameraTraumaState::new();
    let mut left = CameraTraumaState::new();
    right.add_damage_flinch([0.0, 1.0, 0.0], 1.0);
    left.add_damage_flinch([0.0, -1.0, 0.0], 1.0);
    let sr = right.sample();
    let sl = left.sample();
    assert!(sr.roll_offset_deg < -1.0, "hit from right should roll negative: {sr:?}");
    assert!(sl.roll_offset_deg > 1.0, "hit from left should roll positive: {sl:?}");
    assert!((sr.roll_offset_deg + sl.roll_offset_deg).abs() < 1e-4);

    let mut front = CameraTraumaState::new();
    let mut back = CameraTraumaState::new();
    front.add_damage_flinch([1.0, 0.0, 0.0], 1.0);
    back.add_damage_flinch([-1.0, 0.0, 0.0], 1.0);
    assert!(front.sample().pitch_offset_deg > 1.0);
    assert!(back.sample().pitch_offset_deg < -1.0);

    // Zero or non-finite direction never produces NaN/Inf.
    let mut non_dir = CameraTraumaState::new();
    non_dir.add_damage_flinch([f32::NAN, f32::INFINITY, 0.0], 0.6);
    let sn = non_dir.sample();
    assert!(sn.is_finite());
    // Roll contains only the small trauma shake (zero directional roll flinch).
    assert!(sn.roll_offset_deg.abs() <= TRAUMA_MAX_ROLL_DEG * sn.intensity + 1e-5);
    assert!(sn.pitch_offset_deg > 0.0);
}

#[test]
fn fov_blend_controller_clamps_combines_ads_sprint_boost_and_is_framerate_independent() {
    // Target clamping across extremes.
    let min_target = FovBlendController::target_for_input(&FovBlendInput {
        base_fov_deg: 50.0, // clamped to 70.0
        is_sprinting: true,
        ads_zoom_factor: 10.0, // clamped to 8.0x -> 70 / 8 = 8.75 -> clamped to 12.0
        vehicle_boost_deg: 0.0,
    });
    assert_eq!(min_target, FOV_BLEND_MIN_DEG);

    let max_target = FovBlendController::target_for_input(&FovBlendInput {
        base_fov_deg: 140.0, // clamped to 110.0
        is_sprinting: true,  // +5.0
        ads_zoom_factor: 1.0,
        vehicle_boost_deg: 25.0, // clamped to 12.0 -> 110 + 5 + 12 = 127.0 <= 130.0
    });
    assert!(
        (max_target - (USER_BASE_FOV_MAX_DEG + SPRINT_FOV_KICK_DEG + FOV_VEHICLE_BOOST_MAX_DEG))
            .abs()
            < 1e-4
    );
    assert!(max_target <= FOV_BLEND_MAX_DEG);

    // ADS scope suppresses sprint FOV kick: 90 / 4 = 22.5 deg even with is_sprinting=true.
    let ads_target = FovBlendController::target_for_input(&FovBlendInput {
        base_fov_deg: 90.0,
        is_sprinting: true,
        ads_zoom_factor: 4.0,
        vehicle_boost_deg: 0.0,
    });
    assert!((ads_target - 22.5).abs() < 1e-4);

    // Zero overshoot when zooming in and widening out.
    let mut fov = FovBlendController::new(90.0);
    let ads_in = FovBlendInput {
        base_fov_deg: 90.0,
        is_sprinting: false,
        ads_zoom_factor: 3.0,
        vehicle_boost_deg: 0.0,
    };
    let mut prev = fov.current_fov_deg();
    for _ in 0..120 {
        let cur = fov.tick(&ads_in, 1.0 / 60.0);
        assert!(cur >= 30.0 - 1e-4 && cur <= prev + 1e-5, "zoom overshoot: prev={prev} cur={cur}");
        prev = cur;
    }
    assert!((fov.current_fov_deg() - 30.0).abs() < 1e-3);

    // Frame-rate independence: 30 Hz, 60 Hz, and 120 Hz reach the same FOV after 0.1 s.
    let sprint_in = FovBlendInput {
        base_fov_deg: USER_BASE_FOV_MIN_DEG + 20.0,
        is_sprinting: true,
        ads_zoom_factor: 1.0,
        vehicle_boost_deg: 8.0,
    };
    let run_hz = |steps: usize| -> f32 {
        let mut c = FovBlendController::new(90.0);
        let dt = 0.1_f32 / steps as f32;
        for _ in 0..steps {
            c.tick(&sprint_in, dt);
        }
        c.current_fov_deg()
    };
    let f30 = run_hz(3);
    let f60 = run_hz(6);
    let f120 = run_hz(12);
    assert!((f30 - f60).abs() < 1e-3, "f30={f30} f60={f60}");
    assert!((f60 - f120).abs() < 1e-3, "f60={f60} f120={f120}");

    // Non-finite inputs/dt never poison state.
    let before = fov.current_fov_deg();
    assert_eq!(fov.tick(&sprint_in, f32::NAN), before);
    assert_eq!(fov.tick(&sprint_in, -0.5), before);
    assert_eq!(fov.tick(&sprint_in, 0.0), before);
    assert!(fov.tick(
        &FovBlendInput {
            base_fov_deg: f32::NAN,
            is_sprinting: false,
            ads_zoom_factor: f32::INFINITY,
            vehicle_boost_deg: f32::NEG_INFINITY,
        },
        0.016,
    )
    .is_finite());
}

#[test]
fn jump_assist_coyote_time_buffer_and_anti_double_jump_proof() {
    // 1. Coyote-time permits jumping within 0.085 s after walking off a ledge.
    let mut ja = JumpAssistWindow::new();
    assert!(!ja.update(false, false, 0.04));
    assert!((ja.coyote_remaining_sec() - (JUMP_ASSIST_COYOTE_SEC - 0.04)).abs() < 1e-6);
    assert!(ja.update(false, true, 0.016), "should fire coyote jump within 0.085 s");

    // ANTI-DOUBLE-JUMP PROOF: pressing jump again mid-air (even with dt=0.0!) NEVER fires.
    assert!(ja.has_jumped_since_ground());
    assert_eq!(ja.coyote_remaining_sec(), 0.0);
    assert!(!ja.update(false, true, 0.0));
    assert!(!ja.update(false, true, 0.016));
    assert!(!ja.update(false, true, 0.016));

    // 2. Expired coyote-time (> 0.085 s) rejects airborne jump.
    let mut expired = JumpAssistWindow::new();
    assert!(!expired.update(false, false, 0.05));
    assert!(!expired.update(false, false, 0.04));
    assert_eq!(expired.coyote_remaining_sec(), 0.0);
    assert!(!expired.update(false, true, 0.016));
    // That late press should buffer for landing (0.095 s).
    assert!((expired.buffer_remaining_sec() - JUMP_ASSIST_BUFFER_SEC).abs() < 1e-6);

    // 3. Jump buffer fires cleanly on landing if still within 0.095 s.
    assert!(!expired.update(false, false, 0.05));
    assert!(expired.buffer_remaining_sec() > 0.0);
    assert!(expired.update(true, false, 0.016), "buffered jump must fire on landing");
    assert!(!expired.update(false, true, 0.016), "no double-jump after buffered jump");

    // 4. Expired jump buffer (> 0.095 s) does not fire on landing.
    let mut late = JumpAssistWindow::new();
    assert!(late.update(true, true, 0.016)); // normal grounded jump
    assert!(!late.update(false, true, 0.016)); // buffer while airborne
    assert!(!late.update(false, false, 0.06));
    assert!(!late.update(false, false, 0.05)); // expired
    assert_eq!(late.buffer_remaining_sec(), 0.0);
    assert!(!late.update(true, false, 0.016), "expired buffer must not jump on landing");

    // 5. NaN / Inf / negative dt safety.
    let mut safe = JumpAssistWindow::new();
    assert!(!safe.update(false, false, f64::NAN));
    assert!(!safe.update(false, false, f64::INFINITY));
    assert!(!safe.update(false, false, -1.0));
    assert!(safe.coyote_remaining_sec().is_finite());
}

#[test]
fn footstep_cadence_alternates_left_right_across_stances_and_guards_nan() {
    let mut tracker = FootstepCadenceTracker::new();
    let collect = |t: &mut FootstepCadenceTracker, speed: f64, stance: FootStance, ticks: usize| -> Vec<FootstepImpulse> {
        let mut out = Vec::new();
        for _ in 0..ticks {
            if let Some(step) = t.tick(speed, true, stance, 1.0 / 60.0) {
                out.push(step);
            }
        }
        out
    };

    // Walk at 440 uu/s for 2.0 s -> 880 uu / 130 uu ~= 6 steps alternating L, R, L, R...
    let walk_steps = collect(&mut tracker, 440.0, FootStance::Walk, 120);
    assert!(walk_steps.len() >= 6, "walk_steps={}", walk_steps.len());
    for (i, s) in walk_steps.iter().enumerate() {
        let expected = if i % 2 == 0 { FootSide::Left } else { FootSide::Right };
        assert_eq!(s.side, expected);
        assert_eq!(s.stance, FootStance::Walk);
        assert_eq!(s.stride_uu, FOOTSTEP_STRIDE_WALK_UU);
        assert_eq!(s.step_index, i as u64);
    }

    // Crouch vs Walk vs Sprint cadence counts over 2.0 s at canonical speeds (220 / 440 / 594).
    let mut c_t = FootstepCadenceTracker::new();
    let mut w_t = FootstepCadenceTracker::new();
    let mut s_t = FootstepCadenceTracker::new();
    let c_n = collect(&mut c_t, 220.0, FootStance::Crouch, 120).len();
    let w_n = collect(&mut w_t, 440.0, FootStance::Walk, 120).len();
    let s_n = collect(&mut s_t, 594.0, FootStance::Sprint, 120).len();
    assert!(c_n < w_n && w_n < s_n, "expected crouch < walk < sprint cadence: c={c_n} w={w_n} s={s_n}");
    assert_eq!(FootstepCadenceTracker::stride_for_stance(FootStance::Crouch), FOOTSTEP_STRIDE_CROUCH_UU);
    assert_eq!(FootstepCadenceTracker::stride_for_stance(FootStance::Walk), FOOTSTEP_STRIDE_WALK_UU);
    assert_eq!(FootstepCadenceTracker::stride_for_stance(FootStance::Sprint), FOOTSTEP_STRIDE_SPRINT_UU);

    // Airborne, stationary, and NaN/Inf/zero-dt emit no footsteps.
    let mut g = FootstepCadenceTracker::new();
    assert!(g.tick(594.0, false, FootStance::Sprint, 0.2).is_none());
    assert!(g.tick(0.0, true, FootStance::Walk, 0.2).is_none());
    assert!(g.tick(f64::NAN, true, FootStance::Walk, 0.2).is_none());
    assert!(g.tick(f64::INFINITY, true, FootStance::Walk, 0.2).is_none());
    assert!(g.tick(440.0, true, FootStance::Walk, f64::NAN).is_none());
    assert!(g.tick(440.0, true, FootStance::Walk, 0.0).is_none());
    assert_eq!(g.step_count(), 0);
}
