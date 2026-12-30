//! Wave 5 (`w5-vehicles-nav`) end-to-end verification for Three Horns Outrunner driving feel,
//! Catch-A-Ride Power Core unlock + digistruct spawn animation, first-person movement polish
//! (coyote-jump, jump-buffer, crouch, stair step-up, steep slope, zero fall damage), and 4-map
//! bounded A* + `NavStuckDetector` recovery.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).
//! Synthetic fixtures only (`AGENTS.md` rule 9). Host tunings are `UNVERIFIED` until live `bl-sdk`
//! confirmation (`AGENTS.md` rule 7).

use std::f64::consts::PI;

use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_host::movement::{
    BL2_CROUCHED_PCT, BL2_GROUND_SPEED_UU_S, BL2_SPRINT_SPEED_MULTIPLIER, Brush,
    COYOTE_TIME_WINDOW_SEC, CollisionWorld, JUMP_BUFFER_WINDOW_SEC, MoveInput, Physics,
    PlayerMovementController, PlayerMovementInput, PlayerMovementMode, geom,
};
use ow_host::nav::{
    AStarConfig, AiMoveNode, AiMoveNodeGraph, NavStuckDetector, PatrolCursor, PatrolLoopConfig,
    PatrolLoopState, PatrolNode, PathSteeringConfig, SeparationAgent, SeparationConfig,
    StuckRecoveryAction, StuckRecoveryConfig, WallClearanceHint, compute_local_separation_xy,
    find_path_astar, steer_along_path,
};
use ow_host::vehicles::{
    BanditTechnicalAiConfig, BanditTechnicalAiController, BanditTechnicalAiMode,
    BoostCurveConfig, BoostCurveState, COOKED_COAX_AIM_LIMIT_RAD,
    COOKED_RUNNER_TURRET_MAX_PITCH_RAD, COOKED_RUNNER_TURRET_MIN_PITCH_RAD, MAX_DEPLOYED_VEHICLES,
    MAX_SUSPENSION_TRAVEL_UU, RAM_IMPACT_MIN_SPEED_UU, VEHICLE_DIGISTRUCT_DURATION_SEC,
    VehicleChassisKind, VehicleControlInput, VehicleExitSide, VehicleInstance, VehicleRamTarget,
    VehicleSeatRole, VehicleSeatTransition, VehicleTurretKind, VehicleWorldManager,
    compute_turret_lead_point, extract_catcharide_stations_from_cooked_dir,
};

fn box_brush(lo: geom::V3, hi: geom::V3) -> Brush {
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 1 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 4 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&pts, &[], 0).expect("synthetic box brush")
}

fn ramp_brush(x0: f64, run: f64, rise: f64, y_half: f64) -> Brush {
    let pts = [
        [x0, -y_half, 0.0],
        [x0, y_half, 0.0],
        [x0 + run, -y_half, 0.0],
        [x0 + run, y_half, 0.0],
        [x0 + run, -y_half, rise],
        [x0 + run, y_half, rise],
    ];
    Brush::from_hull(&pts, &[], 1).expect("synthetic ramp brush")
}

#[test]
fn outrunner_boost_drift_hill_suspension_turret_clamp_roadkill_and_safe_exit() {
    // Arctic hill terrain: flat approach [-1500..400], gentle climb [400..3600, rise 640 uu (~11.3 deg)],
    // and a solid wall along the left side (y = -240..-160) to force safe exit to the right.
    let flat = box_brush([-1500.0, -1200.0, -100.0], [4000.0, 1200.0, 0.0]);
    let arctic_hill = ramp_brush(400.0, 3200.0, 640.0, 900.0);
    let left_wall = box_brush([-1500.0, -240.0, 0.0], [4000.0, -160.0, 320.0]);
    let world = CollisionWorld::new(vec![flat, arctic_hill, left_wall]);
    let dt = 1.0 / 60.0;

    // 1. Cooked-calibrated LightRunner driving onto arctic hill + boost + suspension compression.
    let mut runner = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        0,
        7,
        [0.0, 0.0, 2.0],
        0.0,
    );
    assert!(runner.enter_driver());

    let boost_drive = VehicleControlInput {
        throttle: 1.0,
        boost: true,
        ..VehicleControlInput::default()
    };
    let mut saw_boost_active = false;
    let mut max_speed = 0.0f32;
    let mut saw_hill_pitch = false;
    let mut saw_suspension_response = false;
    for _ in 0..90 {
        let rep = runner.step_with_collision(boost_drive, None, None, dt, Some(&world));
        if rep.boost_active {
            saw_boost_active = true;
        }
        max_speed = max_speed.max(runner.speed_uu);
        if runner.position[0] > 500.0 && runner.pitch_rad > 0.05 {
            saw_hill_pitch = true;
        }
        let comp = runner.wheel_compression_uu();
        if comp.iter().any(|c| c.abs() > 0.05) {
            saw_suspension_response = true;
        }
        assert!(comp.iter().all(|c| c.is_finite() && c.abs() <= MAX_SUSPENSION_TRAVEL_UU + 1e-6));
    }
    assert!(saw_boost_active, "afterburner boost must activate");
    assert!(max_speed > 1800.0, "boosted Outrunner should exceed 1800 uu/s, got {max_speed}");
    assert!(runner.boost_fuel < 1.0, "boost fuel must drain while boosting");
    assert!(runner.grounded, "Outrunner should remain grounded on gentle arctic slope");
    assert!(saw_hill_pitch, "Outrunner should pitch nose-up climbing arctic hill");
    assert!(saw_suspension_response, "4-wheel suspension should react to hill slope");

    // 2. Boost burnout & curved recharge curve verification (`BoostCurveState`).
    let mut boost_curve = BoostCurveState::new();
    let cfg = BoostCurveConfig::for_cooked_chassis(VehicleChassisKind::LightRunner);
    for _ in 0..250 {
        boost_curve.step(true, true, dt, &cfg);
    }
    assert!(boost_curve.burned_out && boost_curve.fuel <= 1e-5);
    assert!(boost_curve.cooldown_remaining_sec > 0.0);
    // After cooldown elapses, boost recharges cleanly and clears burnout lock.
    for _ in 0..420 {
        boost_curve.step(false, true, dt, &cfg);
    }
    assert!(!boost_curve.burned_out && boost_curve.fuel > 0.35);

    // 3. Handbrake drift increases yaw rotation vs normal steering at speed.
    let mut normal_turn = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        7,
        [0.0, 200.0, 0.0],
        0.0,
    );
    let mut drift_turn = normal_turn.clone();
    assert!(normal_turn.enter_driver());
    assert!(drift_turn.enter_driver());
    for _ in 0..60 {
        let gas = VehicleControlInput { throttle: 1.0, ..Default::default() };
        normal_turn.step(gas, Some(0.0), Some([0.0, 0.0, 1.0]), dt);
        drift_turn.step(gas, Some(0.0), Some([0.0, 0.0, 1.0]), dt);
    }
    for _ in 0..20 {
        normal_turn.step(
            VehicleControlInput { throttle: 1.0, steer: 1.0, handbrake: false, ..Default::default() },
            Some(0.0),
            Some([0.0, 0.0, 1.0]),
            dt,
        );
        drift_turn.step(
            VehicleControlInput { throttle: 1.0, steer: 1.0, handbrake: true, ..Default::default() },
            Some(0.0),
            Some([0.0, 0.0, 1.0]),
            dt,
        );
    }
    assert!(
        drift_turn.yaw_rad.abs() > normal_turn.yaw_rad.abs(),
        "handbrake drift must turn sharper: drift={} normal={}",
        drift_turn.yaw_rad,
        normal_turn.yaw_rad
    );

    // 4. Seat 0 coax MG (±45 deg yaw & pitch clamp) vs Seat 1 Gunner turret (360 deg yaw, -10..+30 deg pitch).
    let mut combat_runner = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        0,
        7,
        [0.0, 300.0, 0.0],
        0.0,
    );
    assert!(combat_runner.enter_driver());
    assert_eq!(combat_runner.active_seat(), Some(VehicleSeatRole::Driver));

    // Try aiming Seat 0 coax MG straight backwards (PI rad) and steep downward (-1.2 rad).
    let coax_rep = combat_runner.step(
        VehicleControlInput {
            fire_turret: true,
            turret_yaw_rad: PI as f32,
            turret_pitch_rad: -1.2,
            ..Default::default()
        },
        Some(0.0),
        Some([0.0, 0.0, 1.0]),
        dt,
    );
    assert_eq!(coax_rep.shots_fired.len(), 1);
    assert_eq!(coax_rep.shots_fired[0].turret, VehicleTurretKind::MachineGun);
    assert!(
        combat_runner.turret_yaw_rad.abs() <= COOKED_COAX_AIM_LIMIT_RAD + 1e-5,
        "Seat 0 coax yaw must clamp to +-45 deg, got {}",
        combat_runner.turret_yaw_rad
    );
    let muzzle_driver = combat_runner.turret_muzzle_pose();
    assert!(
        (muzzle_driver.pitch_rad - (-COOKED_COAX_AIM_LIMIT_RAD)).abs() < 1e-4,
        "Seat 0 coax pitch must honor -45 deg without legacy -0.35 clipping, got {}",
        muzzle_driver.pitch_rad
    );

    // Swap to Seat 1 Gunner: 360-degree yaw allowed, pitch clamped to [-10 deg, +30 deg].
    assert_eq!(combat_runner.swap_seat(), Some(VehicleSeatRole::Gunner));
    combat_runner.turret_cooldown_sec = 0.0;
    let gunner_rep = combat_runner.step(
        VehicleControlInput {
            fire_turret: true,
            turret_yaw_rad: PI as f32,
            turret_pitch_rad: 1.4,
            ..Default::default()
        },
        Some(0.0),
        Some([0.0, 0.0, 1.0]),
        dt,
    );
    assert_eq!(gunner_rep.shots_fired.len(), 1);
    assert_eq!(gunner_rep.shots_fired[0].turret, VehicleTurretKind::RocketLauncher);
    assert!(
        (combat_runner.turret_pitch_rad - COOKED_RUNNER_TURRET_MAX_PITCH_RAD).abs() < 1e-4,
        "Gunner pitch must clamp to +30 deg, got {}",
        combat_runner.turret_pitch_rad
    );
    let _ = combat_runner.step(
        VehicleControlInput {
            turret_yaw_rad: PI as f32,
            turret_pitch_rad: -1.4,
            ..Default::default()
        },
        Some(0.0),
        Some([0.0, 0.0, 1.0]),
        dt,
    );
    assert!(
        (combat_runner.turret_pitch_rad - COOKED_RUNNER_TURRET_MIN_PITCH_RAD).abs() < 1e-4,
        "Gunner pitch must clamp to -10 deg, got {}",
        combat_runner.turret_pitch_rad
    );

    // 5. Roadkill threshold & Bandit Technical mass multiplier + per-target cooldown.
    let slow_target = [VehicleRamTarget {
        target_id: 42,
        position: [60.0, 300.0, 0.0],
        radius_uu: 34.0,
    }];
    combat_runner.speed_uu = RAM_IMPACT_MIN_SPEED_UU - 20.0;
    combat_runner.velocity = [f64::from(combat_runner.speed_uu), 0.0, 0.0];
    assert!(
        combat_runner.evaluate_ramming_impacts(&slow_target).is_empty(),
        "below RAM_IMPACT_MIN_SPEED_UU must deal zero roadkill impacts"
    );

    combat_runner.speed_uu = 1200.0;
    combat_runner.velocity = [1200.0, 0.0, 0.0];
    let impacts = combat_runner.evaluate_ramming_impacts(&slow_target);
    assert_eq!(impacts.len(), 1);
    assert!(impacts[0].damage > 0.0 && impacts[0].knockback_impulse_uu[2] > 0.0);
    // Immediate re-evaluation hits per-target cooldown so a single pass does not multi-hit.
    assert!(combat_runner.evaluate_ramming_impacts(&slow_target).is_empty());

    // 6. Wall-avoiding safe exit placement: vehicle parked next to left_wall at y = -160 exits Right.
    let mut walled_runner = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        7,
        [100.0, -40.0, 0.0],
        0.0,
    );
    assert!(walled_runner.enter_driver());
    let exit = walled_runner.exit_driver_with_collision(Some(&world));
    assert_eq!(
        exit.side,
        VehicleExitSide::Right,
        "left side is blocked by wall, must dismount safely to Right"
    );
    assert!(!exit.used_roof_fallback);
    assert!(exit.position[1] > 50.0, "dismount must clear chassis on +Y side: {:?}", exit.position);
    assert!(exit.position[2] >= 0.0 && exit.position[2] <= 24.0, "dismount feet should ground cleanly: {:?}", exit.position);

    // 7. Strict NaN/Inf/extreme-dt guard on VehicleInstance.
    let toxic = VehicleControlInput {
        throttle: f32::NAN,
        steer: f32::INFINITY,
        handbrake: true,
        boost: true,
        fire_turret: true,
        turret_yaw_rad: f32::NEG_INFINITY,
        turret_pitch_rad: f32::NAN,
    };
    let _ = walled_runner.step_with_collision(toxic, Some(f64::NAN), Some([f64::NAN; 3]), 999.0, Some(&world));
    assert!(walled_runner.position.iter().all(|c| c.is_finite()));
    assert!(walled_runner.velocity.iter().all(|c| c.is_finite()));
    assert!(walled_runner.yaw_rad.is_finite() && walled_runner.pitch_rad.is_finite() && walled_runner.roll_rad.is_finite());
    assert!(walled_runner.suspension_state().is_all_finite());
}

#[test]
fn catch_a_ride_power_core_lock_unlock_and_digistruct_spawn_animation() {
    let mut mgr = VehicleWorldManager::for_map("Ice_P", true);
    assert_eq!(mgr.stations.len(), 1);

    // Initially lock station awaiting the Reiss Power Core in Three Horns - Divide.
    mgr.lock_stations_for_power_core("Insert Power Core");
    assert!(mgr.is_station_locked(0));
    let locked_prompt = mgr.station_prompt(0).expect("station prompt");
    assert!(locked_prompt.contains("[LOCKED]"), "prompt={locked_prompt}");
    assert!(
        mgr.deploy_vehicle(0, VehicleChassisKind::LightRunner, VehicleTurretKind::MachineGun, 0, 7)
            .is_none(),
        "locked Catch-A-Ride must refuse vehicle deployment"
    );

    // Socket Reiss Power Core -> station unlocks and digistructs Outrunner.
    assert_eq!(mgr.socket_power_core(), 1);
    assert!(!mgr.is_station_locked(0));
    assert_eq!(mgr.station_prompt(0).as_deref(), Some("[E] Catch-A-Ride"));

    let entered = mgr.spawn_and_enter_at_station(
        0,
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        1,
        7,
    );
    assert_eq!(entered, Some(VehicleSeatTransition::Entered(0)));
    assert!(mgr.is_driving());

    // Freshly deployed vehicle starts digistruct materialization at 0.0 and ramps smoothly to 1.0.
    let v0 = mgr.active_vehicle().expect("active vehicle");
    assert_eq!(v0.digistruct_progress(), 0.0);
    assert!(v0.is_digistructing());

    let mut mid_pulse = 0.0f32;
    let total_ticks = ((VEHICLE_DIGISTRUCT_DURATION_SEC * 60.0).ceil() as usize) + 5;
    for _ in 0..total_ticks {
        let _ = mgr.step_active(VehicleControlInput::default(), Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        if let Some(v) = mgr.active_vehicle() {
            mid_pulse = mid_pulse.max(v.digistruct_emissive_pulse());
        }
    }
    let v_done = mgr.active_vehicle().expect("active vehicle after digistruct");
    assert!(!v_done.is_digistructing());
    assert!((v_done.digistruct_progress() - 1.0).abs() < 1e-5);
    assert_eq!(v_done.digistruct_emissive_pulse(), 0.0);
    assert!(mid_pulse > 0.9, "digistruct emissive pulse should peak near 1.0, got {mid_pulse}");

    // Deploying beyond MAX_DEPLOYED_VEHICLES evicts the oldest vehicle cleanly.
    let _ = mgr.deploy_vehicle(0, VehicleChassisKind::BanditTechnical, VehicleTurretKind::SawbladeLauncher, 2, 7);
    let _ = mgr.deploy_vehicle(0, VehicleChassisKind::LightRunner, VehicleTurretKind::RocketLauncher, 3, 7);
    assert_eq!(mgr.vehicles.len(), MAX_DEPLOYED_VEHICLES);
}

#[test]
fn first_person_movement_coyote_jump_buffer_crouch_stairs_steep_slope_and_nan_guards() {
    let floor = box_brush([-3000.0, -3000.0, -100.0], [3000.0, 3000.0, 0.0]);
    let ledge = box_brush([-400.0, -300.0, 0.0], [0.0, 300.0, 140.0]);
    let stair_32 = box_brush([400.0, -300.0, 0.0], [1150.0, 300.0, 32.0]);
    let icy_steep = ramp_brush(1400.0, 100.0, 260.0, 400.0); // ~69 deg non-walkable
    let world = CollisionWorld::new(vec![floor, ledge, stair_32, icy_steep]);
    let dt = 1.0 / 60.0;

    // 1. Coyote-time jump after stepping off a 140 uu ledge within COYOTE_TIME_WINDOW_SEC.
    let mut ctrl = PlayerMovementController::spawn_maya([-60.0, 0.0, 230.0], Rotator::default());
    for _ in 0..45 {
        ctrl.step(&world, &PlayerMovementInput::default(), dt);
    }
    assert_eq!(ctrl.mover.physics, Physics::Walking);

    let run_fwd = PlayerMovementInput {
        move_input: MoveInput::new(1.0, 0.0, false, 0, 0),
        ..Default::default()
    };
    let mut stepped_off = false;
    for _ in 0..40 {
        ctrl.step(&world, &run_fwd, dt);
        if ctrl.mover.physics == Physics::Falling {
            stepped_off = true;
            break;
        }
    }
    assert!(stepped_off, "player should walk off the ledge");
    assert!(
        ctrl.coyote_time_remaining_sec() > 0.0 && ctrl.coyote_time_remaining_sec() <= COYOTE_TIME_WINDOW_SEC,
        "coyote window must be active right after ledge drop"
    );

    // Wait 2 ticks (~33 ms < 120 ms coyote window), then jump!
    ctrl.step(&world, &run_fwd, dt);
    ctrl.step(&world, &run_fwd, dt);
    let coyote_rep = ctrl.step(
        &world,
        &PlayerMovementInput {
            move_input: MoveInput::new(1.0, 0.0, true, 0, 0),
            ..Default::default()
        },
        dt,
    );
    assert!(coyote_rep.tick_events.left_ground, "coyote jump must launch cleanly");
    assert!(ctrl.mover.velocity[2] > 500.0, "coyote jump must impart JumpZ velocity");
    assert_eq!(ctrl.coyote_time_remaining_sec(), 0.0, "coyote jump must not allow double-jump");

    // 2. Jump-buffer timing: press jump ~50 ms before landing, release before touchdown -> launches on touchdown!
    let mut landed_vz = None;
    let mut buffered_rejump = false;
    let mut saw_buffer_set = false;
    for _ in 0..240 {
        let near_floor = ctrl.mover.physics == Physics::Falling
            && ctrl.mover.velocity[2] < -100.0
            && ctrl.mover.location[2] < 125.0
            && !saw_buffer_set;
        let inp = PlayerMovementInput {
            move_input: MoveInput::new(0.0, 0.0, near_floor, 0, 0),
            ..Default::default()
        };
        let rep = ctrl.step(&world, &inp, dt);
        assert_eq!(rep.fall_damage_applied, 0.0, "BL2 players take zero fall damage");
        if near_floor {
            saw_buffer_set = true;
            assert!(
                ctrl.jump_buffer_remaining_sec() > 0.0
                    && ctrl.jump_buffer_remaining_sec() <= JUMP_BUFFER_WINDOW_SEC
            );
        }
        if let Some(vz) = rep.tick_events.landed {
            landed_vz = Some(vz);
        } else if landed_vz.is_some() && rep.tick_events.left_ground && ctrl.mover.velocity[2] > 500.0 {
            buffered_rejump = true;
            break;
        }
    }
    assert!(saw_buffer_set, "jump buffer must arm while descending near ground");
    assert!(landed_vz.is_some(), "player must touch down with landing telemetry");
    assert!(buffered_rejump, "buffered jump must fire automatically upon landing");

    // 3. Walk/sprint/crouch speed parity + smooth 32 uu stair step-up + NaN/Inf input guards.
    let mut flat_ctrl = PlayerMovementController::spawn_maya([240.0, 0.0, 90.0], Rotator::default());
    for _ in 0..40 {
        flat_ctrl.step(&world, &PlayerMovementInput::default(), dt);
    }
    let crouch_in = PlayerMovementInput {
        move_input: MoveInput::new(1.0, 0.0, false, 0, 0),
        crouch_requested: true,
        ..Default::default()
    };
    for _ in 0..30 {
        flat_ctrl.step(&world, &crouch_in, dt);
    }
    assert_eq!(flat_ctrl.mode, PlayerMovementMode::Crouching);
    assert!(
        (flat_ctrl.mover.velocity[0] - BL2_GROUND_SPEED_UU_S * BL2_CROUCHED_PCT).abs() < 1.0,
        "crouch speed={}",
        flat_ctrl.mover.velocity[0]
    );

    // Sprint up the 32 uu stair riser.
    let sprint_press = PlayerMovementInput {
        move_input: MoveInput::new(1.0, 0.0, false, 0, 0),
        sprint_pressed: true,
        ..Default::default()
    };
    flat_ctrl.step(&world, &sprint_press, dt);
    let sprint_hold = PlayerMovementInput {
        move_input: MoveInput::new(1.0, 0.0, false, 0, 0),
        sprint_held: true,
        ..Default::default()
    };
    let mut total_stepped = 0.0;
    for _ in 0..60 {
        let rep = flat_ctrl.step(&world, &sprint_hold, dt);
        total_stepped += rep.tick_events.stepped_up;
    }
    assert_eq!(flat_ctrl.mode, PlayerMovementMode::Sprinting);
    assert!(
        (flat_ctrl.mover.velocity[0] - BL2_GROUND_SPEED_UU_S * BL2_SPRINT_SPEED_MULTIPLIER).abs() < 2.0
    );
    assert!(total_stepped > 28.0, "must smoothly step up 32 uu stair: stepped={total_stepped}");

    // Toxic NaN/Inf inputs & huge hitch dt never produce non-finite coordinates or velocities.
    let toxic = PlayerMovementInput {
        move_input: MoveInput::new(f64::NAN, f64::INFINITY, true, 0, 0),
        ..Default::default()
    };
    let _ = flat_ctrl.step(&world, &toxic, 999.0);
    assert!(flat_ctrl.mover.location.iter().all(|c| c.is_finite()));
    assert!(flat_ctrl.mover.velocity.iter().all(|c| c.is_finite()));
}

#[test]
fn four_map_bounded_astar_narrow_doorway_and_stuck_detector_recovery() {
    // 1. Glacial_P (Claptrap escort): steep cliff shortcut (dz = 220 uu) vs walkable ramp,
    //    plus narrow doorway wall-clearance steering and NavStuckDetector recovery.
    let glacial_graph = AiMoveNodeGraph::new(vec![
        AiMoveNode::new([0.0, 0.0, 0.0], vec![1, 2]),
        AiMoveNode::new([120.0, 0.0, 220.0], vec![3]), // steep cliff shortcut (+220 uu > 120 uu threshold)
        AiMoveNode::new([120.0, 120.0, 60.0], vec![4]), // gentle ramp leg 1
        AiMoveNode::new([260.0, 0.0, 220.0], vec![]),  // goal at Claptrap's doorway
        AiMoveNode::new([220.0, 80.0, 140.0], vec![3]), // gentle ramp leg 2
    ]);
    let glacial_res = find_path_astar(&glacial_graph, 0, 3, &AStarConfig::default());
    assert!(glacial_res.reached_goal);
    assert_eq!(
        glacial_res.node_indices,
        vec![0, 2, 4, 3],
        "Claptrap escort A* must prefer walkable ramp over steep +220 uu cliff"
    );

    // Narrow doorway centering: left wall closer (d = 6 uu) than right wall (d = 24 uu) pushes pawn +Y toward center.
    let doorway_walls = [
        WallClearanceHint::new([0.0, 1.0], 6.0),
        WallClearanceHint::new([0.0, -1.0], 24.0),
    ];
    let steer_out = steer_along_path(
        &glacial_res.waypoints,
        PatrolCursor::new(1),
        [120.0, 110.0, 60.0],
        0.0,
        Some(60.0),
        &doorway_walls,
        [0.0, 0.0],
        &PathSteeringConfig::default(),
        1.0 / 30.0,
    );
    assert!(steer_out.wall_clearance_xy[1] > 0.0, "narrow doorway must push pawn away from closer wall");
    assert!(steer_out.position.iter().all(|c| c.is_finite()));

    // NavStuckDetector: wedge -> alternating lateral nudges -> RepathRequested -> UnreachableAbort (zero infinite loop).
    let mut detector = NavStuckDetector::new();
    let stuck_cfg = StuckRecoveryConfig {
        stuck_window_sec: 0.4,
        min_progress_uu: 18.0,
        nudge_speed_uu_s: 140.0,
        max_nudges: 2,
    };
    let wedged_pos = [120.0, 110.0, 60.0];
    let mut nudges = Vec::new();
    let mut saw_repath = false;
    let mut saw_abort = false;
    for _ in 0..80 {
        match detector.update(wedged_pos, [1.0, 0.0], true, &stuck_cfg, 0.1) {
            StuckRecoveryAction::Clear => {}
            StuckRecoveryAction::Nudge { velocity_xy, attempt } => {
                nudges.push((velocity_xy, attempt));
                assert!(detector.is_stalled());
            }
            StuckRecoveryAction::RepathRequested => saw_repath = true,
            StuckRecoveryAction::UnreachableAbort => {
                saw_abort = true;
                break;
            }
        }
    }
    assert!(nudges.len() >= 2, "must emit lateral recovery nudges before repathing");
    assert!(
        nudges[0].0[1] * nudges[1].0[1] < 0.0,
        "consecutive recovery nudges must alternate left/right"
    );
    assert!(saw_repath, "must escalate to RepathRequested once nudges exhaust");
    assert!(saw_abort, "must terminate cleanly with UnreachableAbort instead of looping forever");

    // 2. SouthernShelf_P (Hammerlock / Liar's Berg): Bullymong pack local separation avoids stacking.
    let pack_neighbors = [
        SeparationAgent::new([16.0, 0.0, 0.0], 30.0),
        SeparationAgent::new([0.0, 16.0, 0.0], 30.0),
    ];
    let sep = compute_local_separation_xy([0.0, 0.0, 0.0], 30.0, &pack_neighbors, &SeparationConfig::default());
    let sep_mag = sqrt_f64(sep[0] * sep[0] + sep[1] * sep[1]);
    assert!(sep[0] < 0.0 && sep[1] < 0.0 && sep_mag > 50.0, "pack must separate cleanly: {sep:?}");

    // 3. Ice_P (Corporal Reiss / bandits): disconnected component & bounded max_expansions fallback.
    let ice_graph = AiMoveNodeGraph::from_edges(
        &[
            [0.0, 0.0, 0.0],
            [150.0, 0.0, 0.0],
            [300.0, 0.0, 10.0],
            [900.0, 0.0, 40.0], // disconnected bandit cliff perch
        ],
        &[(0, 1), (1, 2)],
        true,
    );
    let ice_res = find_path_astar(
        &ice_graph,
        0,
        3,
        &AStarConfig { max_expansions: 16, ..AStarConfig::default() },
    );
    assert!(!ice_res.reached_goal && ice_res.partial_fallback);
    assert_eq!(ice_res.node_indices, vec![0, 1, 2], "must return closest reachable node to Reiss/bandits");
    assert!(ice_res.expanded_nodes <= 16);

    // 4. Sanctuary_P: closed citizen patrol loop wraps laps cleanly with idle dwells.
    let sanctuary_nodes = vec![
        PatrolNode::new([0.0, 0.0, 0.0], 0.2).with_arrival_radius(24.0),
        PatrolNode::new([140.0, 0.0, 0.0], 0.0).with_arrival_radius(24.0),
        PatrolNode::new([140.0, 140.0, 0.0], 0.2).with_arrival_radius(24.0),
        PatrolNode::new([0.0, 140.0, 0.0], 0.0).with_arrival_radius(24.0),
    ];
    let mut patrol = PatrolLoopState::new(sanctuary_nodes, [0.0, 0.0, 0.0], 0.0);
    let patrol_cfg = PatrolLoopConfig {
        walk_speed_uu: 220.0,
        max_turn_rate_rad_per_sec: 6.0,
        closed_loop: true,
        ..PatrolLoopConfig::default()
    };
    for _ in 0..300 {
        let step = patrol.step(&patrol_cfg, Some(0.0), [0.0, 0.0], 1.0 / 30.0);
        assert!(step.position.iter().all(|c| c.is_finite()));
    }
    assert!(patrol.laps_completed >= 1, "Sanctuary citizen patrol must complete at least 1 closed lap");
}

#[test]
fn bandit_technical_ai_e2e_patrol_pursuit_dodge_lead_and_detonation() {
    let floor = box_brush([-4000.0, -4000.0, -100.0], [4000.0, 4000.0, 0.0]);
    let left_wall = box_brush([-1200.0, -260.0, 0.0], [1200.0, -180.0, 320.0]);
    let world = CollisionWorld::new(vec![floor, left_wall]);
    let dt = 1.0 / 60.0;

    let road_loop = vec![
        [1000.0, 400.0, 0.0],
        [1400.0, 1400.0, 0.0],
        [0.0, 1400.0, 0.0],
        [0.0, 400.0, 0.0],
    ];
    let mut ai = BanditTechnicalAiController::new(
        road_loop,
        BanditTechnicalAiConfig {
            arrival_radius_uu: 300.0,
            aggro_radius_uu: 2600.0,
            leash_radius_uu: 4000.0,
            fire_range_uu: 3000.0,
            default_projectile_speed_uu: 2400.0,
            ..BanditTechnicalAiConfig::default()
        },
    )
    .with_crew(4);

    let mut tech = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::BanditTechnical,
        VehicleTurretKind::MachineGun,
        0,
        9,
        [0.0, 400.0, 0.0],
        0.0,
    );
    assert!(tech.enter_driver());

    // 1. Patrol loop advances smoothly along road waypoints.
    for _ in 0..360 {
        let out = ai.step(&tech, None, None, false, Some(&world), dt);
        assert_eq!(out.mode, BanditTechnicalAiMode::Patrol);
        let _ = tech.step_with_collision(out.input, None, None, dt, Some(&world));
    }
    assert!(
        ai.waypoint_index() > 0 || ai.laps_completed() > 0,
        "Bandit Technical must progress around road patrol loop"
    );

    // 2. Obstacle cue triggers bounded ram-dodge reverse + steer reversal.
    let dodge = ai.step(&tech, None, None, true, Some(&world), dt);
    assert!(dodge.ram_dodge_triggered);
    assert_eq!(dodge.mode, BanditTechnicalAiMode::RamDodge);
    assert!(dodge.input.throttle < 0.0);
    assert!(dodge.input.steer.abs() > 0.5);
    // Let dodge expire cleanly.
    for _ in 0..80 {
        let _ = ai.step(&tech, None, None, false, Some(&world), dt);
    }

    // 3. Pursuit + predictive turret-lead aiming with NaN/zero-speed guards.
    let target_pos = [tech.position[0] + 1200.0, tech.position[1] + 200.0, 80.0];
    let target_vel = [0.0, 500.0, 0.0];
    let pursuit = ai.step(&tech, Some(target_pos), Some(target_vel), false, Some(&world), dt);
    assert_eq!(pursuit.mode, BanditTechnicalAiMode::Pursuit);
    let aim = pursuit.aim_point.expect("pursuit must compute predictive lead point");
    assert!(aim[1] > target_pos[1], "predictive turret lead must aim ahead of target velocity: {aim:?}");
    let exact_lead = compute_turret_lead_point(tech.position, target_pos, target_vel, 2400.0, 2.5);
    assert!((aim[1] - exact_lead[1]).abs() < 1e-4);
    assert_eq!(ai.lead_target_point(target_pos, target_vel, 0.0), target_pos);
    assert_eq!(ai.lead_target_point(target_pos, [f64::INFINITY, 0.0, 0.0], 2400.0), target_pos);

    // 4. Detonation dismounts all 4 surviving bandits once with finite, separated poses (#1367).
    assert!(tech.apply_damage(tech.max_health));
    let det = ai.step(&tech, Some(target_pos), Some(target_vel), false, Some(&world), dt);
    assert_eq!(det.mode, BanditTechnicalAiMode::Detonated);
    assert_eq!(det.dismounted.len(), 4);
    assert_eq!(ai.active_crew_count(), 0);
    assert!(ai.has_dismounted_on_death());
    for m in &det.dismounted {
        assert!(m.position.iter().all(|c| c.is_finite()));
        assert!(m.yaw_rad.is_finite());
        assert!(m.hp_fraction_remaining > 0.0 && m.hp_fraction_remaining < 1.0);
        assert!(m.shield_depleted);
    }
    let repeat = ai.step(&tech, None, None, false, Some(&world), dt);
    assert!(repeat.dismounted.is_empty(), "detonation dismount must not duplicate");
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_ice_p_catch_a_ride_bays_and_bandit_technical_mix() {
    use std::path::PathBuf;
    use ow_package::package::Package;

    let cooked_dir = std::env::var("BL2_COOKED")
        .map(PathBuf::from)
        .or_else(|_| {
            std::env::var("BL2_ROOT")
                .map(|r| PathBuf::from(r).join("WillowGame").join("CookedPCConsole"))
        })
        .unwrap_or_else(|_| {
            PathBuf::from("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole")
        });
    assert!(
        cooked_dir.is_dir(),
        "CookedPCConsole dir not found: {}",
        cooked_dir.display()
    );

    // 1. Audit cooked Catch-A-Ride bays & spawn platforms in Ice_P / Ice_Dynamic.
    let stations = extract_catcharide_stations_from_cooked_dir(&cooked_dir, "Ice_P");
    let total_platforms: usize = stations.iter().map(|s| s.platform_count()).sum();
    println!(
        "Ice_P Catch-A-Ride stations={} total_spawn_platforms={}",
        stations.len(),
        total_platforms
    );
    for s in &stations {
        println!(
            "  station id={} pos={:?} spawn_pad={:?} platforms={}",
            s.station_id,
            s.position,
            s.spawn_pad,
            s.platform_count()
        );
    }
    assert!(
        !stations.is_empty(),
        "expected >= 1 cooked Catch-A-Ride station in Ice_P / Ice_Dynamic"
    );

    // 2. Audit PopDef_BanditTechnical_Mix & BanditTechnical references across Ice_Dynamic / Ice_P.
    let mut popdef_mix_hits = 0usize;
    let mut bandit_tech_name_hits = 0usize;
    let mut vehicle_pop_hits = 0usize;
    for pkg_name in ["Ice_Dynamic.upk", "Ice_P.upk"] {
        let pkg_path = cooked_dir.join(pkg_name);
        if !pkg_path.is_file() {
            continue;
        }
        let pkg = Package::load(&pkg_path).expect("load Ice package");
        let mut pkg_mix = 0usize;
        let mut pkg_btech = 0usize;
        let mut pkg_vpop = 0usize;
        for name in &pkg.names {
            let lower = name.to_ascii_lowercase();
            if lower.contains("popdef_bandittechnical_mix") {
                pkg_mix += 1;
            }
            if lower.contains("bandittechnical") {
                pkg_btech += 1;
            }
            if lower.contains("popdef_") && (lower.contains("technical") || lower.contains("vehicle") || lower.contains("runner")) {
                pkg_vpop += 1;
            }
        }
        println!(
            "Package {pkg_name}: names={} PopDef_BanditTechnical_Mix={pkg_mix} BanditTechnical={pkg_btech} vehicle_popdefs={pkg_vpop}",
            pkg.names.len()
        );
        popdef_mix_hits += pkg_mix;
        bandit_tech_name_hits += pkg_btech;
        vehicle_pop_hits += pkg_vpop;
    }
    println!(
        "TOTAL Ice_P+Ice_Dynamic: PopDef_BanditTechnical_Mix={popdef_mix_hits} BanditTechnical={bandit_tech_name_hits} vehicle_popdefs={vehicle_pop_hits}"
    );
    assert!(
        popdef_mix_hits > 0,
        "expected PopDef_BanditTechnical_Mix in Ice_Dynamic.upk / Ice_P.upk"
    );
}
