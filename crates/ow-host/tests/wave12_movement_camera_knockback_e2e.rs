//! Wave 12 #2 — End-to-End Verification for Smooth Crouch Eye-Height Lerp,
//! Damped Landing Camera Dip (Zero Fall Damage), and Bounded Radial Knockback
//! (Bullymong Boulders, Captain Flynt Melee Slam & Big Bertha Cannon Shells).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! All fixtures are 100% synthetic (`AGENTS.md` Rule 9). Host camera and knockback tunings are
//! `UNVERIFIED` against live `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::Simulation;

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor box brush")
}

fn synth_collision_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-4000.0, -4000.0, -64.0],
        [4000.0, 4000.0, 0.0],
        1,
    )])
}

fn synth_play_world(z: f64) -> PlayWorld {
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, z], Rotator::new(0, 0, 0));
    PlayWorld::new(
        synth_collision_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Glacial_P")
}

#[test]
fn crouch_eye_lerp_is_smooth_and_framerate_consistent_across_60_144_240_hz() {
    let duration_sec = 0.25_f64;

    // 1. Stepping into crouch must interpolate smoothly (never snap to 1.0 on frame 1).
    let mut w_step = synth_play_world(96.0);
    w_step.reset_move_camera_feel();
    let s0 = w_step.move_camera_feel();
    assert_eq!(s0.crouch_eye_blend, 0.0);
    assert_eq!(w_step.combined_move_eye_offset_uu(), 0.0);

    let s1 = w_step.step_move_camera_feel(true, 1.0 / 60.0);
    assert!(
        s1.crouch_eye_blend > 0.0 && s1.crouch_eye_blend < 0.5,
        "crouch blend should ease smoothly rather than snapping; got {}",
        s1.crouch_eye_blend
    );
    assert!(w_step.combined_move_eye_offset_uu() < 0.0);

    // 2. Compare 60 Hz, 144 Hz, and 240 Hz over the same 0.25 s window.
    let rates = [60usize, 144, 240];
    let mut results = Vec::new();
    for hz in rates {
        let mut w = synth_play_world(96.0);
        w.reset_move_camera_feel();
        let dt = 1.0 / (hz as f64);
        let steps = (duration_sec * (hz as f64)).round() as usize;
        for _ in 0..steps {
            let _ = w.step_move_camera_feel(true, dt);
        }
        results.push(w.move_camera_feel().crouch_eye_blend);
    }
    for pair in results.windows(2) {
        assert!(
            (pair[0] - pair[1]).abs() < 0.02,
            "crouch blend must stay frame-rate consistent across 60/144/240 Hz: {results:?}"
        );
    }

    // 3. Reset clears crouch blend cleanly back to standing neutral (0.0).
    w_step.reset_move_camera_feel();
    assert_eq!(w_step.move_camera_feel().crouch_eye_blend, 0.0);
    assert_eq!(w_step.combined_move_eye_offset_uu(), 0.0);

    // 4. NaN / negative dt must be ignored safely without corrupting state.
    let _ = w_step.step_move_camera_feel(true, 1.0 / 60.0);
    let before = w_step.move_camera_feel().crouch_eye_blend;
    let after_nan = w_step.step_move_camera_feel(true, f64::NAN);
    let after_neg = w_step.step_move_camera_feel(true, -0.5);
    assert_eq!(after_nan.crouch_eye_blend, before);
    assert_eq!(after_neg.crouch_eye_blend, before);
}

#[test]
fn landing_camera_dip_is_bounded_recovers_smoothly_and_deals_zero_fall_damage() {
    let mut w = synth_play_world(96.0);
    w.reset_move_camera_feel();

    // Gentle landing above threshold (-220 uu/s) produces zero dip.
    assert_eq!(w.trigger_landing_camera_dip(-150.0), 0.0);
    assert_eq!(w.trigger_landing_camera_dip(f64::NAN), 0.0);
    assert_eq!(w.trigger_landing_camera_dip(f64::NEG_INFINITY), 0.0);
    assert_eq!(w.move_camera_feel().landing_dip_uu, 0.0);

    // Moderate landing (-710 uu/s) triggers a bounded negative dip.
    let mod_dip = w.trigger_landing_camera_dip(-710.0);
    assert!(
        mod_dip < 0.0 && mod_dip > -18.0,
        "moderate drop should produce partial negative dip; got {mod_dip}"
    );

    // Extreme drop (-5000 uu/s) saturates cleanly at -18.0 uu.
    let max_dip = w.trigger_landing_camera_dip(-5000.0);
    assert!(
        (max_dip - (-18.0)).abs() < 1e-6,
        "extreme drop must cap dip at -18.0 uu; got {max_dip}"
    );
    assert!((w.move_camera_feel().landing_dip_uu - (-18.0)).abs() < 1e-6);

    // Critically damped recovery returns close to 0.0 within ~0.25 s across frame rates.
    let mut recovered_at_hz = Vec::new();
    for hz in [60usize, 144, 240] {
        let mut wh = synth_play_world(96.0);
        wh.reset_move_camera_feel();
        let _ = wh.trigger_landing_camera_dip(-1400.0);
        let dt = 1.0 / (hz as f64);
        let steps = (0.25 * (hz as f64)).round() as usize;
        for _ in 0..steps {
            let _ = wh.step_move_camera_feel(false, dt);
        }
        let rem = wh.move_camera_feel().landing_dip_uu;
        assert!(
            rem <= 0.0 && rem.abs() < 1.2,
            "landing dip should recover near 0.0 within 0.25 s at {hz} Hz; got {rem}"
        );
        recovered_at_hz.push(rem);
    }
    for pair in recovered_at_hz.windows(2) {
        assert!(
            (pair[0] - pair[1]).abs() < 0.2,
            "landing recovery must be frame-rate consistent across 60/144/240 Hz: {recovered_at_hz:?}"
        );
    }

    // Verify BL2 zero fall damage: a full physics drop from high altitude deals 0.0 damage.
    let mut drop_world = synth_play_world(1200.0);
    let hp_before = drop_world.host_health();
    for _ in 0..240 {
        let _ = drop_world.step(&[], Duration::from_micros(16_667));
    }
    assert_eq!(
        drop_world.host_health(),
        hp_before,
        "BL2 zero fall damage must remain strictly 0.0 after a high drop"
    );
    assert!(
        drop_world.mover().location[2] < 200.0,
        "player must actually have fallen and landed; z={}",
        drop_world.mover().location[2]
    );
}

#[test]
fn radial_knockback_applies_bounded_impulse_with_nan_and_menu_guards() {
    let mut w = synth_play_world(96.0);

    // 1. Bullymong boulder direct hit knockback pushing along +X away from (-200, 0, 96).
    let applied = w.apply_radial_player_knockback([-200.0, 0.0, 96.0], 280.0, 130.0, 1100.0);
    assert!(applied, "expected radial knockback to apply while alive and on foot");
    assert!(
        (w.mover().velocity[0] - 280.0).abs() < 1e-3,
        "expected +280 uu/s X push, got {:?}",
        w.mover().velocity
    );
    assert!(
        w.mover().velocity[1].abs() < 1e-3,
        "expected ~0 uu/s Y push, got {:?}",
        w.mover().velocity
    );
    assert!(
        w.mover().velocity[2] >= 130.0,
        "expected upward hop >= 130 uu/s, got {:?}",
        w.mover().velocity
    );

    // 2. Repeated Flynt slam impulses must stay clamped to max_xy_speed_uu_s (never fling through walls).
    for _ in 0..10 {
        let _ = w.apply_radial_player_knockback([-500.0, 0.0, 96.0], 360.0, 180.0, 1200.0);
    }
    assert!(
        w.mover().velocity[0] <= 1200.0,
        "knockback velocity must clamp cleanly at 1200 uu/s; got {}",
        w.mover().velocity[0]
    );
    assert!(w.mover().velocity[2] <= 360.0);

    // 3. Non-finite inputs must be rejected without mutating velocity.
    let v_before = w.mover().velocity;
    assert!(!w.apply_radial_player_knockback([f64::NAN, 0.0, 0.0], 280.0, 130.0, 1100.0));
    assert!(!w.apply_radial_player_knockback([-100.0, 0.0, 0.0], f64::INFINITY, 130.0, 1100.0));
    assert!(!w.apply_radial_player_knockback([-100.0, 0.0, 0.0], 280.0, f64::NAN, 1100.0));
    assert!(!w.apply_radial_player_knockback([-100.0, 0.0, 0.0], -50.0, 130.0, 1100.0));
    assert_eq!(w.mover().velocity, v_before);

    // 4. Open pause menu must suppress knockback completely.
    w.open_pause_options();
    assert!(!w.apply_radial_player_knockback([-100.0, 0.0, 0.0], 280.0, 130.0, 1100.0));
    assert_eq!(w.mover().velocity, v_before);
}

#[test]
fn move_camera_feel_never_leaks_across_dropped_worlds_or_address_reuse() {
    for _ in 0..8 {
        let mut w = synth_play_world(96.0);
        // Fresh world at the exact same stack slot must start completely neutral (no ABA reuse).
        assert_eq!(w.move_camera_feel().crouch_eye_blend, 0.0);
        assert_eq!(w.move_camera_feel().landing_dip_uu, 0.0);
        let _ = w.trigger_landing_camera_dip(-900.0);
        let _ = w.step_move_camera_feel(true, 0.1);
        assert!(w.move_camera_feel().crouch_eye_blend > 0.0);
        assert!(w.move_camera_feel().landing_dip_uu < 0.0);
    }
}
