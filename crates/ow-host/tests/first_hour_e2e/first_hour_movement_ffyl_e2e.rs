//! Synthetic end-to-end tests for First-Hour Player Movement Feel, Camera Juice, Nav & FFYL/Second Wind
//! (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).
//! All synthetic fixtures use invented coordinates/values (`AGENTS.md` Rule 9). Host movement, camera,
//! nav, and FFYL feel constants tested here remain **UNVERIFIED** in the running game unless explicitly
//! cited in `docs/verification/`.

use ow_core::units::Rotator;
use ow_host::camera::{
    BIG_BERTHA_SHAKE_INTENSITY, BIG_BERTHA_SHAKE_RADIUS_UU, BONUS_PACKAGE_MIRV_SHAKE_INTENSITY,
    BONUS_PACKAGE_MIRV_SHAKE_RADIUS_UU, CameraFeelInput, CameraFeelState, CombatCameraFeel,
    DAMAGE_FLINCH_MAX_DEG, FLYNT_LEAP_SHAKE_INTENSITY, FLYNT_LEAP_SHAKE_RADIUS_UU,
    LANDING_DIP_MAX_UU, SPRINT_FOV_KICK_DEG,
};
use ow_host::down::{
    DownPhase, HOST_PLAY_SECOND_WIND_INVULN_SEC, HostPlayDownConfig, HostPlayDownRuntime,
    SECOND_WIND_HEALTH_FRACTION, compute_new_u_fee, compute_new_u_fee_floored_i64,
};
use ow_host::movement::geom::V3;
use ow_host::movement::mover::{MoveInput, Physics};
use ow_host::movement::{
    BL2_GROUND_SPEED_UU_S, BL2_SPRINT_SPEED_MULTIPLIER, Brush, COYOTE_TIME_WINDOW_SEC,
    CollisionWorld, PlayerMovementController, PlayerMovementInput, PlayerMovementMode,
};
use ow_host::nav::{
    AStarConfig, AiMoveNodeGraph, NavStuckDetector, PathSteeringConfig, PatrolCursor,
    StuckRecoveryAction, StuckRecoveryConfig, clamp_terrain_z_step, find_path_astar,
    steer_along_path,
};

fn box_brush(lo: V3, hi: V3) -> Brush {
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    match Brush::from_hull(&pts, &[], 0) {
        Ok(b) => b,
        Err(e) => panic!("synthetic test brush must build: {e:?}"),
    }
}

#[test]
fn first_hour_sprint_accel_coyote_jump_landing_dip_and_flinch_feel() {
    // Synthetic Liar's Berg ledge + lower snow deck so we can test sprint, ledge-drop coyote jump,
    // and landing dip scaled to fall speed with zero NaN or teleport spikes.
    let upper_ledge = box_brush([-1000.0, -500.0, 200.0], [300.0, 500.0, 300.0]);
    let lower_deck = box_brush([-1000.0, -500.0, -100.0], [2000.0, 500.0, 0.0]);
    let world = CollisionWorld::new(vec![upper_ledge, lower_deck]);
    let dt = 1.0 / 60.0;
    let dt_f32 = 1.0_f32 / 60.0;

    let mut ctrl = PlayerMovementController::spawn_maya([0.0, 0.0, 390.0], Rotator::default());
    let mut cam = CameraFeelState::new(90.0);

    // Settle onto the upper ledge.
    for _ in 0..45 {
        ctrl.step(&world, &PlayerMovementInput::default(), dt);
    }
    assert_eq!(ctrl.mover.physics, Physics::Walking);
    assert!((ctrl.coyote_time_remaining_sec() - COYOTE_TIME_WINDOW_SEC).abs() < 1e-6);

    // 1. Smooth sprint acceleration (440 -> 594 uu/s) + smooth sprint FOV kick (+5.0 deg).
    let mut move_in = PlayerMovementInput {
        move_input: MoveInput::new(1.0, 0.0, false, 0, 0),
        sprint_pressed: true,
        ..Default::default()
    };
    let mut prev_fov = 90.0_f32;
    for tick in 0..25 {
        if tick > 0 {
            move_in.sprint_pressed = false;
        }
        let rep = ctrl.step(&world, &move_in, dt);
        assert_eq!(rep.mode, PlayerMovementMode::Sprinting);
        let cam_s = cam.tick(
            &CameraFeelInput {
                base_fov_deg: 90.0,
                is_sprinting: rep.sprint.is_sprinting,
                is_ads: false,
                ads_zoom_fov_deg: 48.0,
            },
            dt_f32,
        );
        assert!(cam_s.is_finite());
        assert!(cam_s.effective_fov_deg >= prev_fov - 1e-5);
        prev_fov = cam_s.effective_fov_deg;
    }
    let sprint_target = BL2_GROUND_SPEED_UU_S * BL2_SPRINT_SPEED_MULTIPLIER;
    assert!(
        (ctrl.mover.velocity[0] - sprint_target).abs() < 2.0,
        "expected smooth sprint speed near {sprint_target}, got {}",
        ctrl.mover.velocity[0]
    );
    assert!(
        prev_fov > 92.0 && prev_fov <= 90.0 + SPRINT_FOV_KICK_DEG + 1e-4,
        "sprint FOV should widen smoothly without snapping: {prev_fov}"
    );

    // 2. Run off the ledge at x=300 and trigger a coyote-time jump 3 frames (~0.05 s < 0.12 s) after leaving ground.
    let mut left_ledge_ticks = 0u32;
    let mut coyote_jump_triggered = false;
    for _ in 0..120 {
        let mut inp = PlayerMovementInput {
            move_input: MoveInput::new(1.0, 0.0, false, 0, 0),
            ..Default::default()
        };
        if ctrl.mover.physics == Physics::Falling {
            left_ledge_ticks += 1;
            if left_ledge_ticks == 3 {
                assert!(
                    ctrl.coyote_time_remaining_sec() > 0.0,
                    "coyote window must still be open 3 ticks after ledge drop"
                );
                inp.move_input.jump = true;
            }
        }
        let rep = ctrl.step(&world, &inp, dt);
        if left_ledge_ticks == 3 {
            assert!(
                rep.tick_events.left_ground && ctrl.mover.velocity[2] > 500.0,
                "coyote jump must launch upward cleanly: vz={}",
                ctrl.mover.velocity[2]
            );
            assert_eq!(
                ctrl.coyote_time_remaining_sec(),
                0.0,
                "coyote jump must consume window to prevent double-jump"
            );
            coyote_jump_triggered = true;
            break;
        }
    }
    assert!(coyote_jump_triggered, "player must run off ledge and trigger coyote jump");

    // 3. Fall all the way to the lower snow deck: zero fall damage + soft camera landing dip.
    let mut landed_impact = 0.0_f32;
    let mut peak_dip_uu = 0.0_f32;
    for _ in 0..300 {
        let rep = ctrl.step(&world, &PlayerMovementInput::default(), dt);
        assert_eq!(rep.fall_damage_applied, 0.0, "BL2 players take zero fall damage");
        if rep.telemetry.landing_impact_speed_uu_s > 0.0 {
            landed_impact = rep.telemetry.landing_impact_speed_uu_s;
            let dip_target = cam.consume_movement_telemetry(&rep.telemetry);
            assert!(dip_target > 4.0 && dip_target <= LANDING_DIP_MAX_UU);
        }
        let s = cam.tick(&CameraFeelInput::default(), dt_f32);
        assert!(s.is_finite());
        assert!(s.landing_z_offset_uu <= 0.0 && s.landing_z_offset_uu >= -LANDING_DIP_MAX_UU - 1e-3);
        peak_dip_uu = peak_dip_uu.max(-s.landing_z_offset_uu);
    }
    assert!(landed_impact > 500.0, "expected substantial drop impact, got {landed_impact}");
    assert!(peak_dip_uu > 5.0 && peak_dip_uu <= LANDING_DIP_MAX_UU + 1e-3, "peak_dip={peak_dip_uu}");

    // 4. Directional damage flinch stays strictly bounded (<= 2.5 deg) and finite.
    cam.trigger_damage_flinch(1.0, 0.2, 1.0);
    let flinched = cam.tick(&CameraFeelInput::default(), 0.032);
    assert!(flinched.is_finite());
    assert!(flinched.flinch_roll_offset_deg < -1.0);
    assert!(flinched.flinch_roll_offset_deg.abs() <= DAMAGE_FLINCH_MAX_DEG + 1e-3);
}

#[test]
fn first_hour_big_bertha_bonus_package_and_flynt_explosion_shake_falloff_and_nan_rejection() {
    let mut cam = CameraFeelState::new(90.0);
    let mut combat = CombatCameraFeel::new();

    // NaN / Inf / negative distance / zero radius / out-of-range inputs are strictly rejected.
    for (dist, rad, inten) in [
        (f32::NAN, BIG_BERTHA_SHAKE_RADIUS_UU, BIG_BERTHA_SHAKE_INTENSITY),
        (200.0, f32::NAN, BIG_BERTHA_SHAKE_INTENSITY),
        (200.0, BIG_BERTHA_SHAKE_RADIUS_UU, f32::INFINITY),
        (-50.0, BIG_BERTHA_SHAKE_RADIUS_UU, BIG_BERTHA_SHAKE_INTENSITY),
        (200.0, 0.0, BIG_BERTHA_SHAKE_INTENSITY),
        (200.0, BIG_BERTHA_SHAKE_RADIUS_UU, 0.0),
        (BIG_BERTHA_SHAKE_RADIUS_UU, BIG_BERTHA_SHAKE_RADIUS_UU, BIG_BERTHA_SHAKE_INTENSITY),
        (BIG_BERTHA_SHAKE_RADIUS_UU + 250.0, BIG_BERTHA_SHAKE_RADIUS_UU, BIG_BERTHA_SHAKE_INTENSITY),
    ] {
        assert_eq!(cam.add_explosion_shake(dist, rad, inten), 0.0);
        assert_eq!(combat.add_explosion_shake(dist, rad, inten), 0.0);
    }
    assert_eq!(cam.explosion_trauma(), 0.0);
    assert_eq!(combat.trauma(), 0.0);

    // Quadratic falloff verification for Boom's Big Bertha cannonball:
    // At half radius: (1 - 0.5)^2 * 0.95 = 0.2375.
    let mid_bertha = cam.add_explosion_shake(
        BIG_BERTHA_SHAKE_RADIUS_UU * 0.5,
        BIG_BERTHA_SHAKE_RADIUS_UU,
        BIG_BERTHA_SHAKE_INTENSITY,
    );
    let expected_mid = BIG_BERTHA_SHAKE_INTENSITY * 0.25;
    assert!((mid_bertha - expected_mid).abs() < 1e-5, "mid_bertha={mid_bertha}");

    // Near blast (10% radius) adds strictly more trauma than mid-range blast.
    let mut cam_near = CameraFeelState::new(90.0);
    let near_bertha = cam_near.add_explosion_shake(
        BIG_BERTHA_SHAKE_RADIUS_UU * 0.1,
        BIG_BERTHA_SHAKE_RADIUS_UU,
        BIG_BERTHA_SHAKE_INTENSITY,
    );
    assert!(near_bertha > mid_bertha * 3.0);

    // Bewm's Bonus Package MIRV cluster + Captain Flynt's fiery leap clamp cleanly at trauma 1.0.
    let mirv = combat.add_explosion_shake(
        200.0,
        BONUS_PACKAGE_MIRV_SHAKE_RADIUS_UU,
        BONUS_PACKAGE_MIRV_SHAKE_INTENSITY,
    );
    let flynt = combat.add_explosion_shake(
        150.0,
        FLYNT_LEAP_SHAKE_RADIUS_UU,
        FLYNT_LEAP_SHAKE_INTENSITY,
    );
    assert!(mirv > 0.3 && flynt > 0.5);
    assert_eq!(combat.trauma(), 1.0);

    // Tick both controllers: non-zero finite multi-axis shake offsets, then clean decay to 0.0.
    let s_cam = cam_near.tick(&CameraFeelInput::default(), 0.05);
    assert!(s_cam.is_finite());
    assert!(
        s_cam.shake_pitch_offset_deg.abs() > 0.0
            || s_cam.shake_yaw_offset_deg.abs() > 0.0
            || s_cam.shake_roll_offset_deg.abs() > 0.0
    );
    for _ in 0..30 {
        let s = cam_near.tick(&CameraFeelInput::default(), 0.05);
        assert!(s.is_finite());
    }
    assert_eq!(cam_near.explosion_trauma(), 0.0);
    assert_eq!(cam_near.sample().shake_pitch_offset_deg, 0.0);
}

#[test]
fn first_hour_ffyl_repeat_down_acceleration_second_wind_grace_and_new_u_fee() {
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::bl2_live_timings());
    rt.set_respawn_station([4200.0, -1800.0, 260.0], Rotator::new(0, 16384, 0));

    let max_hp = 120.0_f32;
    let max_shield = 80.0_f32;
    let mut hp = max_hp;
    let mut shield = max_shield;

    // 1. Repeat-down bleed-out acceleration (BL2 live curve: 12.0 -> 12.0 -> 8.0 -> 4.0 -> 1.0).
    for (idx, expected_dur) in [12.0_f32, 12.0, 8.0, 4.0, 1.0].into_iter().enumerate() {
        let down_ev = rt.apply_incoming_damage(500.0, &mut shield, &mut hp, max_hp);
        assert!(down_ev.entered_ffyl, "down #{idx} must enter FFYL");
        assert_eq!(rt.phase(), DownPhase::Downed);
        assert!(
            (rt.ffyl_total_sec() - expected_dur).abs() < 1e-5,
            "down #{idx} expected {expected_dur}s, got {}",
            rt.ffyl_total_sec()
        );

        // 2. Crisp Second Wind recovery: full shield + 25% HP + invulnerability grace frame.
        let sw_ev = rt.apply_second_wind_recovery(&mut hp, max_hp, &mut shield, max_shield);
        assert!(sw_ev.second_wind.is_some());
        assert_eq!(rt.phase(), DownPhase::Alive);
        assert!((hp - max_hp * SECOND_WIND_HEALTH_FRACTION).abs() < 1e-4);
        assert!((shield - max_shield).abs() < 1e-4);
        assert!(rt.is_second_wind_invulnerable());
        assert!((rt.second_wind_invuln_remaining_sec() - HOST_PLAY_SECOND_WIND_INVULN_SEC).abs() < 1e-5);

        // Immediate follow-up hit during grace frame is blocked cleanly.
        let blocked = rt.apply_incoming_damage(999.0, &mut shield, &mut hp, max_hp);
        assert!(!blocked.entered_ffyl);
        assert_eq!(rt.phase(), DownPhase::Alive);
        assert!((shield - max_shield).abs() < 1e-4);

        // Advance past invulnerability grace frame (still inside 30s repeat-down decay window).
        let _ = rt.step(HOST_PLAY_SECOND_WIND_INVULN_SEC + 0.1);
        assert!(!rt.is_second_wind_invulnerable());
    }

    // 3. Bleed out completely -> New-U respawn resets repeat-down counter & charges 7% cash fee.
    rt.set_respawn_cash_before_fee(1500);
    let _ = rt.apply_incoming_damage(500.0, &mut shield, &mut hp, max_hp);
    assert_eq!(rt.phase(), DownPhase::Downed);
    let bleed_ev = rt.step(1.5);
    assert!(bleed_ev.bled_out);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);

    // Step through death camera (5.76 s) + holding-cell tunnel (3.0 s) -> Alive at New-U station.
    let respawn_ev = rt.step(9.0);
    let handoff = match respawn_ev.respawn_handoff {
        Some(h) => h,
        None => panic!("respawn handoff must be emitted after tunnel"),
    };
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert_eq!(rt.recent_downs(), 0, "New-U respawn must reset repeat-down decay");
    assert_eq!(handoff.respawn_fee, Some(105)); // 7% of 1500 = 105
    assert!((rt.next_ffyl_duration_sec() - 12.0).abs() < 1e-5);

    // 4. New-U 7% cash fee invariants (both half-up u32 and safely floored i64).
    assert_eq!(compute_new_u_fee(0), 0);
    assert_eq!(compute_new_u_fee(100), 7);
    assert_eq!(compute_new_u_fee(1500), 105);
    assert_eq!(compute_new_u_fee_floored_i64(-500), 0);
    assert_eq!(compute_new_u_fee_floored_i64(0), 0);
    assert_eq!(compute_new_u_fee_floored_i64(14), 0); // floor(0.98) == 0
    assert_eq!(compute_new_u_fee_floored_i64(15), 1); // floor(1.05) == 1
    assert_eq!(compute_new_u_fee_floored_i64(1000), 70);
    let huge_fee = compute_new_u_fee_floored_i64(i64::MAX);
    assert!(huge_fee > 0 && huge_fee <= i64::MAX);
}

#[test]
fn first_hour_nav_stairs_ramps_unreachable_bound_and_stuck_recovery_nudge() {
    // Synthetic Liar's Berg / Flynt's ship ramp graph:
    // Node 0 (dock) -> Node 1 (ramp bottom) -> Node 2 (mid-ramp, +60 uu) -> Node 3 (deck, +120 uu)
    // Direct cliff shortcut 0 -> 3 jumps +200 uu (> 120 uu steep-climb threshold) so A* must pick the ramp!
    // Node 4 is an isolated unreachable island across the ice sea.
    let positions = vec![
        [0.0, 0.0, 0.0],     // 0: dock
        [100.0, 0.0, 20.0],  // 1: ramp base
        [220.0, 0.0, 100.0], // 2: ramp mid
        [340.0, 0.0, 200.0], // 3: upper ship deck
        [900.0, 900.0, 0.0], // 4: disconnected island
    ];
    let edges = vec![(0, 1), (1, 2), (2, 3), (0, 3)];
    let graph = AiMoveNodeGraph::from_edges(&positions, &edges, true);
    let cfg = AStarConfig::default();

    // 1. A* routes up the ramp (0 -> 1 -> 2 -> 3) instead of teleporting up the +200 uu cliff (0 -> 3).
    let ramp_path = find_path_astar(&graph, 0, 3, &cfg);
    assert!(ramp_path.reached_goal);
    assert!(!ramp_path.partial_fallback);
    assert_eq!(ramp_path.node_indices, vec![0, 1, 2, 3]);

    // 2. Unreachable target terminates cleanly in bounded expansions with partial_fallback = true.
    let unreachable = find_path_astar(&graph, 0, 4, &cfg);
    assert!(!unreachable.reached_goal);
    assert!(unreachable.partial_fallback);
    assert!(unreachable.expanded_nodes <= 4);
    assert!(!unreachable.waypoints.is_empty());

    // 3. Smooth steering up the ramp keeps Z transitions bounded (no vertical spikes).
    let steer_cfg = PathSteeringConfig {
        move_speed_uu: 220.0,
        arrival_radius_uu: 32.0,
        ..PathSteeringConfig::default()
    };
    let mut pos = positions[0];
    let mut yaw = 0.0;
    let mut cursor = PatrolCursor::new(0);
    for _ in 0..180 {
        let out = steer_along_path(
            &ramp_path.waypoints,
            cursor,
            pos,
            yaw,
            None,
            &[],
            [0.0, 0.0],
            &steer_cfg,
            1.0 / 30.0,
        );
        assert!(out.position.iter().all(|c| c.is_finite()));
        assert!((out.position[2] - pos[2]).abs() <= 35.0 + 1e-6);
        pos = out.position;
        yaw = out.yaw_rad;
        cursor = out.cursor;
        if cursor.completed {
            break;
        }
    }
    assert!(cursor.completed, "companion must traverse ramp cleanly to upper deck");
    let z_clamped = clamp_terrain_z_step(100.0, 350.0, 35.0, 45.0, 180.0, 0.1);
    assert!((z_clamped - 118.0).abs() < 1e-6);

    // 4. Stuck-detection & recovery nudge: alternating lateral nudges -> repath -> unreachable abort.
    let mut stuck = NavStuckDetector::new();
    let stuck_cfg = StuckRecoveryConfig {
        stuck_window_sec: 0.5,
        min_progress_uu: 18.0,
        nudge_speed_uu_s: 120.0,
        max_nudges: 2,
    };
    let blocked_pos = [120.0, 10.0, 20.0];

    // First 0.2 s: Clear (anchor initialized, still within window).
    assert_eq!(
        stuck.update(blocked_pos, [1.0, 0.0], true, &stuck_cfg, 0.2),
        StuckRecoveryAction::Clear
    );
    // Advance past 0.5 s without progress -> Nudge #1 (+Y perpendicular to +X).
    let mut nudge1_vy = 0.0;
    for _ in 0..5 {
        if let StuckRecoveryAction::Nudge { velocity_xy, attempt } =
            stuck.update(blocked_pos, [1.0, 0.0], true, &stuck_cfg, 0.15)
        {
            assert_eq!(attempt, 1);
            assert!(velocity_xy[0].abs() < 1e-6);
            nudge1_vy = velocity_xy[1];
            break;
        }
    }
    assert!(nudge1_vy.abs() > 100.0, "first nudge must be lateral: {nudge1_vy}");

    // Still stuck -> Nudge #2 alternates to opposite lateral sign (-nudge1_vy).
    let mut nudge2_vy = 0.0;
    for _ in 0..5 {
        if let StuckRecoveryAction::Nudge { velocity_xy, attempt } =
            stuck.update(blocked_pos, [1.0, 0.0], true, &stuck_cfg, 0.15)
        {
            assert_eq!(attempt, 2);
            nudge2_vy = velocity_xy[1];
            break;
        }
    }
    assert!((nudge1_vy + nudge2_vy).abs() < 1e-6, "nudges must alternate sides");

    // Exhausting nudges requests a repath first, then aborts cleanly (zero infinite loops).
    let mut saw_repath = false;
    for _ in 0..5 {
        if stuck.update(blocked_pos, [1.0, 0.0], true, &stuck_cfg, 0.15)
            == StuckRecoveryAction::RepathRequested
        {
            saw_repath = true;
            break;
        }
    }
    assert!(saw_repath, "must escalate to RepathRequested after max_nudges");

    let mut saw_abort = false;
    for _ in 0..20 {
        if stuck.update(blocked_pos, [1.0, 0.0], true, &stuck_cfg, 0.15)
            == StuckRecoveryAction::UnreachableAbort
        {
            saw_abort = true;
            break;
        }
    }
    assert!(saw_abort, "must terminate with UnreachableAbort instead of looping forever");

    // Making real planar progress (> min_progress_uu) resets stuck state cleanly.
    assert_eq!(
        stuck.update([200.0, 10.0, 20.0], [1.0, 0.0], true, &stuck_cfg, 0.1),
        StuckRecoveryAction::Clear
    );
    assert_eq!(stuck.nudge_attempts(), 0);
    assert_eq!(stuck.repath_attempts(), 0);

    // Non-finite inputs never poison state.
    assert_eq!(
        stuck.update([f64::NAN, 0.0, 0.0], [f64::INFINITY, 0.0], true, &stuck_cfg, f64::NAN),
        StuckRecoveryAction::Clear
    );
}
