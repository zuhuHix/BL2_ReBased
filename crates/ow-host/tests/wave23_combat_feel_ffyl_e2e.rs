//! Wave 23 #1 E2E tests: first-hour camera/movement tactile feel & FFYL diminishing-returns /
//! Second Wind recovery pulse / co-op revive progress.
//!
//! AI-assisted (Antigravity / Gemini Helium). All curves and thresholds under test are
//! **UNVERIFIED** host feel stand-ins (never claiming running-game parity).

use ow_core::units::Rotator;
use ow_host::camera::{
    CRIT_CONFIRM_MAX_INTENSITY, CritConfirmCameraPulse, EYE_HEIGHT_SPRING_CROUCH_UU,
    EYE_HEIGHT_SPRING_STANDING_UU, EyeHeightSpring, FFYL_CAMERA_LOW_EYE_OFFSET_UU,
    FFYL_CAMERA_TILT_ROLL_DEG, FfylCameraPose,
};
use ow_host::down::{
    FfylDiminishingReturns, ReviveProgressState, ReviveTickOutcome, SecondWindRecoveryPulse,
};
use ow_host::movement::{
    KNOCKBACK_STATE_MAX_SPEED_UU_S, KNOCKBACK_STATE_MAX_UP_UU_S, KnockbackImpulseState,
    SPRINT_TO_FIRE_MIN_SPEED_MULT, SprintFireTransition, SurfaceTractionKind,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn all_wave23_types_are_send_and_sync() {
    assert_send_sync::<EyeHeightSpring>();
    assert_send_sync::<CritConfirmCameraPulse>();
    assert_send_sync::<FfylCameraPose>();
    assert_send_sync::<KnockbackImpulseState>();
    assert_send_sync::<SurfaceTractionKind>();
    assert_send_sync::<SprintFireTransition>();
    assert_send_sync::<FfylDiminishingReturns>();
    assert_send_sync::<SecondWindRecoveryPulse>();
    assert_send_sync::<ReviveProgressState>();
    assert_send_sync::<ReviveTickOutcome>();
}

#[test]
fn eye_height_spring_smooth_crouch_dip_stand_recovery_and_zero_pop() {
    let mut spring = EyeHeightSpring::standing_and_crouch();
    assert_eq!(spring.current_uu(), EYE_HEIGHT_SPRING_STANDING_UU);
    assert!(spring.is_settled());

    // Entering crouch must not pop instantaneously.
    spring.set_crouched(true);
    assert_eq!(spring.target_uu(), EYE_HEIGHT_SPRING_CROUCH_UU);
    assert!(!spring.is_settled());

    let mut prev = spring.current_uu();
    let mut first_step = true;
    for _ in 0..80 {
        let cur = spring.tick(1.0 / 60.0);
        assert!(cur.is_finite());
        if first_step {
            assert!(cur < EYE_HEIGHT_SPRING_STANDING_UU && cur > EYE_HEIGHT_SPRING_CROUCH_UU);
            first_step = false;
        }
        // Critically damped spring must descend monotonically without overshooting below crouch.
        assert!(cur <= prev + 1e-4, "expected monotonic crouch dip: {cur} vs {prev}");
        assert!(cur >= EYE_HEIGHT_SPRING_CROUCH_UU - 1e-3, "overshot crouch target: {cur}");
        prev = cur;
    }
    assert!(spring.is_settled());
    assert!((spring.current_uu() - EYE_HEIGHT_SPRING_CROUCH_UU).abs() < 1e-2);

    // Standing back up recovers smoothly without overshooting above standing eye height.
    spring.set_crouched(false);
    let mut prev_up = spring.current_uu();
    for _ in 0..80 {
        let cur = spring.tick(1.0 / 60.0);
        assert!(cur >= prev_up - 1e-4, "expected monotonic stand recovery: {cur} vs {prev_up}");
        assert!(cur <= EYE_HEIGHT_SPRING_STANDING_UU + 1e-3, "overshot stand target: {cur}");
        prev_up = cur;
    }
    assert!(spring.is_settled());
    assert!((spring.current_uu() - EYE_HEIGHT_SPRING_STANDING_UU).abs() < 1e-2);

    // Mid-transition reversal keeps continuous velocity and position.
    spring.set_crouched(true);
    let mid = spring.tick(0.05);
    assert!(mid < EYE_HEIGHT_SPRING_STANDING_UU && mid > EYE_HEIGHT_SPRING_CROUCH_UU);
    spring.set_crouched(false);
    assert_eq!(spring.current_uu(), mid, "toggling stand mid-dip must not pop");

    // NaN/Inf/zero-dt guards.
    spring.set_target_uu(f32::NAN);
    spring.set_target_uu(f32::INFINITY);
    assert_eq!(spring.target_uu(), EYE_HEIGHT_SPRING_STANDING_UU);
    assert_eq!(spring.tick(0.0), mid);
    assert_eq!(spring.tick(-0.2), mid);
    assert_eq!(spring.tick(f32::NAN), mid);
    assert_eq!(spring.tick(f32::INFINITY), mid);
}

#[test]
fn crit_confirm_camera_pulse_stacks_caps_alternates_roll_and_decays() {
    let mut pulse = CritConfirmCameraPulse::new();
    assert!(!pulse.is_active());
    assert!(!pulse.sample().is_active());

    pulse.trigger_default();
    assert!(pulse.is_active());
    let s0 = pulse.sample();
    assert!(s0.is_finite() && s0.is_active());
    assert!(s0.pitch_offset_deg > 0.0);
    assert!(s0.fov_offset_deg > 0.0);
    let first_roll_sign = s0.roll_offset_deg.signum();

    // Consecutive crit flips roll sign and stacks within cap.
    let s1 = pulse.tick(0.03);
    assert!(s1.intensity < s0.intensity);
    pulse.trigger(5.0);
    let s_capped = pulse.sample();
    assert!(s_capped.intensity <= CRIT_CONFIRM_MAX_INTENSITY + 1e-6);
    assert_eq!(s_capped.roll_offset_deg.signum(), -first_roll_sign);

    // Invalid triggers & non-finite ticks are safe no-ops.
    pulse.trigger(f32::NAN);
    pulse.trigger(f32::INFINITY);
    pulse.trigger(-2.0);
    pulse.trigger(0.0);
    let s_same = pulse.tick(f32::NAN);
    assert_eq!(s_same, s_capped);
    assert_eq!(pulse.tick(0.0), s_capped);
    assert_eq!(pulse.tick(-0.1), s_capped);

    // Decays smoothly to exact zero.
    let s_done = pulse.tick(0.25);
    assert!(!pulse.is_active());
    assert!(!s_done.is_active());
    assert_eq!(s_done.pitch_offset_deg, 0.0);
    assert_eq!(s_done.roll_offset_deg, 0.0);
    assert_eq!(s_done.fov_offset_deg, 0.0);
}

#[test]
fn ffyl_camera_pose_tilts_lowers_sways_and_intensifies_bleedout_vignette() {
    let mut pose = FfylCameraPose::new();
    assert!(!pose.is_active());
    assert!(pose.is_finite());

    // Blend smoothly into FFYL.
    let start = pose.update(true, 1.0, 0.05);
    assert!(start.is_active());
    assert!(start.blend > 0.0 && start.blend < 1.0);
    assert!(start.roll_deg > 0.0);
    assert!(start.eye_offset_uu < 0.0);
    assert!(start.bleedout_vignette > 0.0 && start.bleedout_vignette <= 1.0);

    // Settle fully downed and check sway + low eye offset.
    for _ in 0..30 {
        pose.update(true, 1.0, 0.05);
    }
    assert!((pose.blend - 1.0).abs() < 1e-3);
    assert!((pose.eye_offset_uu - FFYL_CAMERA_LOW_EYE_OFFSET_UU).abs() < 0.1);
    let roll_a = pose.roll_deg;
    pose.update(true, 1.0, 0.25);
    assert!((pose.roll_deg - roll_a).abs() > 0.1, "expected slow sway while downed");

    // Vignette strictly rises as bleedout fraction drops toward expiration.
    let vig_full = FfylCameraPose::evaluate(true, 1.0, 0.0).bleedout_vignette;
    let vig_mid = FfylCameraPose::evaluate(true, 0.5, 0.0).bleedout_vignette;
    let vig_low = FfylCameraPose::evaluate(true, 0.05, 0.0).bleedout_vignette;
    assert!(vig_mid > vig_full);
    assert!(vig_low > vig_mid);
    assert!(vig_low <= 1.0);

    // Applying to rotator tilts roll while keeping pitch safely bounded.
    let rot = pose.apply_to_rotator(Rotator::new(15500, 1024, 0));
    assert!(rot.roll.abs() > 0);
    assert!(rot.pitch <= 16000);
    assert!(FFYL_CAMERA_TILT_ROLL_DEG > 0.0);

    // NaN/Inf/zero-dt guards.
    let snap = pose.update(true, f32::NAN, f32::INFINITY);
    assert!(snap.is_finite());
    assert!(snap.bleedout_vignette >= 0.0 && snap.bleedout_vignette <= 1.0);

    // Blend back upright cleanly.
    for _ in 0..40 {
        pose.update(false, 1.0, 0.05);
    }
    assert!(!pose.is_active());
    assert_eq!(pose.roll_deg, 0.0);
    assert_eq!(pose.eye_offset_uu, 0.0);
    assert_eq!(pose.bleedout_vignette, 0.0);
}

#[test]
fn knockback_impulse_accumulates_caps_decays_and_guards_non_finite() {
    let mut kb = KnockbackImpulseState::new();
    assert!(!kb.is_active());

    // Reject non-finite & near-zero impulses.
    assert!(!kb.add_impulse([f64::NAN, 0.0, 0.0]));
    assert!(!kb.add_impulse([0.0, f64::INFINITY, 0.0]));
    assert!(!kb.add_impulse([0.0, 0.0, -f64::INFINITY]));
    assert!(!kb.add_impulse([0.0, 0.0, 0.0]));
    assert!(!kb.is_active());

    // Multiple hits accumulate and clamp to horizontal/vertical speed caps.
    assert!(kb.add_impulse([1500.0, 0.0, 700.0]));
    assert!(kb.add_impulse([1800.0, 1200.0, 900.0]));
    assert!(kb.horiz_speed_uu_s() <= KNOCKBACK_STATE_MAX_SPEED_UU_S + 1e-6);
    assert!(kb.velocity_uu_s()[2] <= KNOCKBACK_STATE_MAX_UP_UU_S + 1e-6);

    // Ground decays faster than air.
    let mut kb_ground = kb;
    let mut kb_air = kb;
    kb_ground.tick(true, 0.1);
    kb_air.tick(false, 0.1);
    assert!(kb_ground.speed_uu_s() < kb_air.speed_uu_s());

    // Zero/negative/NaN dt leaves velocity unchanged.
    let before = kb_ground.velocity_uu_s();
    assert_eq!(kb_ground.tick(true, 0.0), before);
    assert_eq!(kb_ground.tick(true, -0.5), before);
    assert_eq!(kb_ground.tick(true, f64::NAN), before);
    assert_eq!(kb_ground.tick(true, f64::INFINITY), before);

    // Eventually snaps cleanly to zero.
    for _ in 0..20 {
        kb_ground.tick(true, 0.15);
    }
    assert!(!kb_ground.is_active());
    assert_eq!(kb_ground.velocity_uu_s(), [0.0, 0.0, 0.0]);

    // Radial blast pushes away from origin with falloff.
    let mut blast = KnockbackImpulseState::new();
    assert!(blast.add_radial_blast([200.0, 0.0, 0.0], [0.0, 0.0, 0.0], 1000.0, 1000.0, 300.0));
    assert!(blast.velocity_uu_s()[0] > 0.0);
    assert!(blast.velocity_uu_s()[2] > 0.0);
    assert!(!blast.add_radial_blast([1200.0, 0.0, 0.0], [0.0, 0.0, 0.0], 1000.0, 1000.0, 300.0));
}

#[test]
fn snow_and_ice_surface_traction_slow_deceleration_and_glide_knockback() {
    assert!(SurfaceTractionKind::Dry.decel_multiplier() > SurfaceTractionKind::Snow.decel_multiplier());
    assert!(SurfaceTractionKind::Snow.decel_multiplier() > SurfaceTractionKind::Ice.decel_multiplier());
    assert!(SurfaceTractionKind::Dry.accel_multiplier() > SurfaceTractionKind::Snow.accel_multiplier());
    assert!(SurfaceTractionKind::Snow.accel_multiplier() > SurfaceTractionKind::Ice.accel_multiplier());

    // After identical braking tick, ice keeps highest speed, snow middle, dry lowest.
    let v_dry = SurfaceTractionKind::Dry.apply_deceleration(440.0, 1000.0, 0.2);
    let v_snow = SurfaceTractionKind::Snow.apply_deceleration(440.0, 1000.0, 0.2);
    let v_ice = SurfaceTractionKind::Ice.apply_deceleration(440.0, 1000.0, 0.2);
    assert!(v_dry < v_snow && v_snow < v_ice);

    // Overshoot clamps cleanly to zero; non-finite velocity becomes zero.
    assert_eq!(SurfaceTractionKind::Dry.apply_deceleration(100.0, 5000.0, 0.2), 0.0);
    assert_eq!(SurfaceTractionKind::Ice.apply_deceleration(-100.0, 5000.0, 0.2), 0.0);
    assert_eq!(SurfaceTractionKind::Snow.apply_deceleration(f64::NAN, 1000.0, 0.1), 0.0);
    assert_eq!(SurfaceTractionKind::Ice.effective_friction(f64::NAN), 0.0);

    // Knockback decays slower on snow and slowest on ice.
    let mut kb_dry = KnockbackImpulseState::new();
    let mut kb_snow = KnockbackImpulseState::new();
    let mut kb_ice = KnockbackImpulseState::new();
    let _ = kb_dry.add_impulse([900.0, 0.0, 0.0]);
    let _ = kb_snow.add_impulse([900.0, 0.0, 0.0]);
    let _ = kb_ice.add_impulse([900.0, 0.0, 0.0]);
    kb_dry.tick_with_traction(true, SurfaceTractionKind::Dry, 0.1);
    kb_snow.tick_with_traction(true, SurfaceTractionKind::Snow, 0.1);
    kb_ice.tick_with_traction(true, SurfaceTractionKind::Ice, 0.1);
    assert!(kb_dry.speed_uu_s() < kb_snow.speed_uu_s());
    assert!(kb_snow.speed_uu_s() < kb_ice.speed_uu_s());
}

#[test]
fn sprint_to_fire_transition_blends_smoothly_and_ignores_invalid_dt() {
    let mut tr = SprintFireTransition::new();
    assert!(tr.is_ready_to_fire());
    assert_eq!(tr.weapon_ready_blend(), 1.0);

    // Firing while sprinting starts the transition.
    let b0 = tr.tick(true, true, 0.0);
    assert!(tr.is_active());
    assert!(!tr.is_ready_to_fire());
    assert_eq!(b0, 0.0);
    assert!((tr.fire_speed_multiplier() - SPRINT_TO_FIRE_MIN_SPEED_MULT).abs() < 1e-6);

    // Non-finite / negative dt keeps timer intact.
    let rem_before = tr.remaining_sec();
    assert_eq!(tr.tick(false, false, f64::NAN), 0.0);
    assert_eq!(tr.tick(false, false, -0.05), 0.0);
    assert_eq!(tr.remaining_sec(), rem_before);

    // Progress rises smoothly to ready-to-fire.
    let b_mid = tr.tick(false, false, 0.09);
    assert!(b_mid > 0.0 && b_mid < 1.0);
    assert!(tr.is_active());

    let b_end = tr.tick(false, false, 0.20);
    assert_eq!(b_end, 1.0);
    assert!(tr.is_ready_to_fire());
    assert!(!tr.is_active());
    assert_eq!(tr.fire_speed_multiplier(), 1.0);
}

#[test]
fn ffyl_diminishing_returns_shortens_down_to_floor_and_recovers_smoothly() {
    let mut dr = FfylDiminishingReturns::new();
    let d1 = dr.register_down();
    let d2 = dr.register_down();
    let d3 = dr.register_down();
    let d4 = dr.register_down();
    let d5 = dr.register_down();
    assert_eq!(d1, 12.0);
    assert!(d2 < d1);
    assert!(d3 < d2);
    assert_eq!(d4, 4.5);
    assert_eq!(d5, 4.0);
    assert_eq!(dr.consecutive_downs(), 5);

    // Non-finite/zero upright ticks do not alter penalty.
    let pen_before = dr.active_penalty_sec();
    dr.tick_upright(0.0);
    dr.tick_upright(-10.0);
    dr.tick_upright(f32::NAN);
    dr.tick_upright(f32::INFINITY);
    assert_eq!(dr.active_penalty_sec(), pen_before);

    // Partial upright time smoothly increases next bleedout duration.
    dr.tick_upright(22.5);
    assert!(dr.current_bleedout_duration_sec() > 4.0);
    assert!(dr.current_bleedout_duration_sec() < 12.0);

    // Full recovery window restores full base duration and clears consecutive down count.
    dr.tick_upright(22.5);
    assert_eq!(dr.consecutive_downs(), 0);
    assert_eq!(dr.active_penalty_sec(), 0.0);
    assert_eq!(dr.current_bleedout_duration_sec(), 12.0);

    // Classic BL2 grace-down profile: 12 / 12 / 8 / 4 / 1.
    let mut bl2 = FfylDiminishingReturns::bl2_classic();
    assert_eq!(bl2.register_down(), 12.0);
    assert_eq!(bl2.register_down(), 12.0);
    assert_eq!(bl2.register_down(), 8.0);
    assert_eq!(bl2.register_down(), 4.0);
    assert_eq!(bl2.register_down(), 1.0);
    bl2.reset();
    assert_eq!(bl2.current_bleedout_duration_sec(), 12.0);

    // Regression: upright ticks between downs within the 30.0 s window must NOT wipe
    // consecutive_downs when grace_downs >= 1 (keeps 12.0 -> 12.0 -> 8.0 cadence).
    let mut bl2_live = FfylDiminishingReturns::bl2_classic();
    assert_eq!(bl2_live.register_down(), 12.0);
    assert_eq!(bl2_live.consecutive_downs(), 1);
    bl2_live.tick_upright(0.016);
    assert_eq!(bl2_live.consecutive_downs(), 1);
    assert_eq!(bl2_live.register_down(), 12.0);
    assert_eq!(bl2_live.consecutive_downs(), 2);
    bl2_live.tick_upright(0.016);
    assert_eq!(bl2_live.consecutive_downs(), 2);
    assert!((bl2_live.register_down() - 8.0).abs() < 0.02);
    // Staying upright for the full 30.0 s window resets consecutive_downs cleanly.
    bl2_live.tick_upright(30.0);
    assert_eq!(bl2_live.consecutive_downs(), 0);
    assert_eq!(bl2_live.current_bleedout_duration_sec(), 12.0);
}

#[test]
fn second_wind_recovery_pulse_grants_invuln_and_full_shield_restore() {
    let mut sw = SecondWindRecoveryPulse::new();
    assert!(!sw.is_invulnerable());
    assert!(!sw.is_pulse_active());

    let (hp, shield) = sw.apply_restore(400.0, 250.0);
    assert_eq!(hp, 100.0);
    assert_eq!(shield, 250.0);
    assert_eq!(sw.apply_restore(f32::NAN, -5.0), (0.0, 0.0));

    sw.trigger();
    assert!(sw.is_invulnerable());
    assert!(sw.is_pulse_active());
    assert_eq!(sw.pulse_intensity(), 1.0);

    // Non-finite/zero ticks leave timers intact.
    let inv_before = sw.invuln_remaining_sec();
    sw.tick(0.0);
    sw.tick(-1.0);
    sw.tick(f32::NAN);
    sw.tick(f32::INFINITY);
    assert_eq!(sw.invuln_remaining_sec(), inv_before);

    // Pulse fades before invulnerability ends, then both reach zero cleanly.
    sw.tick(0.9);
    assert!(!sw.is_pulse_active());
    assert_eq!(sw.pulse_intensity(), 0.0);
    assert!(sw.is_invulnerable());

    sw.tick(1.0);
    assert!(!sw.is_invulnerable());
    assert_eq!(sw.invuln_remaining_sec(), 0.0);
}

#[test]
fn revive_progress_state_tracks_hold_range_decay_completion_and_reset() {
    let mut rv = ReviveProgressState::new();
    assert_eq!(rv.progress(), 0.0);
    assert!(!rv.is_being_revived());
    assert!(!rv.is_completed());

    // Out-of-range ally does not advance revive.
    assert_eq!(rv.tick(true, 400.0, true, 1.0), ReviveTickOutcome::Idle);
    assert_eq!(rv.progress(), 0.0);

    // In-range ally advances smoothly.
    let o1 = rv.tick(true, 120.0, true, 1.5);
    assert_eq!(o1, ReviveTickOutcome::InProgress(0.5));
    assert!(rv.is_being_revived());
    assert!((rv.remaining_sec() - 1.5).abs() < 1e-4);

    // Releasing interact decays progress smoothly.
    let o2 = rv.tick(false, 120.0, true, 0.5);
    match o2 {
        ReviveTickOutcome::Paused(p) => assert!(p < 0.5 && p > 0.0),
        other => panic!("expected Paused, got {other:?}"),
    }
    assert!(!rv.is_being_revived());

    // Non-finite/zero dt preserves progress cleanly.
    let p_saved = rv.progress();
    assert_eq!(rv.tick(true, 100.0, true, f32::NAN), ReviveTickOutcome::InProgress(p_saved));
    assert_eq!(rv.tick(true, 100.0, true, 0.0), ReviveTickOutcome::InProgress(p_saved));

    // Completing revive emits Completed and stays latched until target stands up.
    assert_eq!(rv.tick(true, 100.0, true, 3.0), ReviveTickOutcome::Completed);
    assert!(rv.is_completed());
    assert_eq!(rv.progress(), 1.0);
    assert_eq!(rv.tick(false, 500.0, true, 1.0), ReviveTickOutcome::Completed);

    // Once target is upright again, state resets cleanly to Idle.
    assert_eq!(rv.tick(false, 0.0, false, 0.1), ReviveTickOutcome::Idle);
    assert!(!rv.is_completed());
    assert_eq!(rv.progress(), 0.0);
}
