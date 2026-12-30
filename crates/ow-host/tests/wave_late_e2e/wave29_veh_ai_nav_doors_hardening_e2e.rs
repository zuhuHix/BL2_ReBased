//! Wave 29 pure-CPU hardening regression tests across vehicles, AI, nav, doors, interact,
//! and Fast Travel station animators/procedural textures.
//!
//! AI-assisted (Antigravity / swarm worker w29-veh-ai-nav).
//! Zero `wgpu::Instance`/`request_device`, zero Gearbox payloads, synthetic fixtures only.

use ow_assets::movement::{CollisionWorld, Shape};
use ow_assets::scene::ExportKey;
use ow_core::units::Rotator;
use ow_host::ai::{
    BoulderMaterial, BoulderSpawnSpec, BullymongProjectileCounterplay, CombatBarkCoordinator,
    EnemyCombatBarkKind, SkagPackCoordinator, SkagTier, SquadCoverFlankPlanner,
    WorldEncounterDirector, WorldEnemyKind, WorldEnemySpawnPoint, compute_melee_angular_slot,
};
use ow_host::doors::{Door, DoorLockState, DoorPhase, DoorsState, LockedBounce};
use ow_host::fast_travel_station::{
    FastTravelKioskAnimator, FastTravelKioskVisualState, NewUCheckpointPulse,
    StationProximityAnimator, rasterize_holo_banner_texture,
};
use ow_host::interact::{
    BarrelBlastDescriptor, ElementalBarrelKind, HoldInteractConfig, HoldInteractTracker,
    InteractCandidate, InteractCandidateKind, InteractPromptMode,
};
use ow_host::nav::{
    AStarConfig, AiMoveNode, AiMoveNodeGraph, NavStuckDetector, NavTraversalLimits,
    StuckRecoveryAction, StuckRecoveryConfig, find_path_astar, smooth_nav_path_waypoints,
};
use ow_host::vehicles::{
    BoostCurveConfig, BoostCurveState, VehicleChassisKind, VehicleControlInput,
    VehicleDriftState, VehicleInstance, VehicleRamTarget, VehicleSeatRole,
    VehicleSeatSwitchState, VehicleSurfaceGrip, VehicleSuspensionState, VehicleTurretKind,
};
use ow_host::weapon_firing_data::DamageElement;

#[test]
fn vehicles_nan_inf_inputs_boost_suspension_ram_and_seat_switch_are_safe() {
    let mut v = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        5,
        [f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
        f64::NAN,
    );
    assert!(v.position.iter().all(|c| c.is_finite()));
    assert!(v.yaw_rad.is_finite());

    v.wheel_spin_rad = f32::NAN;
    v.speed_uu = f32::MAX;
    assert!(v.enter_driver());

    // Infinite/max speed must never overflow ram damage to Inf/NaN.
    let ram_dmg = v.ram_damage_at_current_speed();
    assert!(ram_dmg.is_finite() && ram_dmg >= 0.0, "ram_dmg={ram_dmg}");

    // apply_damage rejects NaN/Inf/negative and preserves finite health & shield.
    assert!(!v.apply_damage(f32::NAN));
    assert!(!v.apply_damage(f32::INFINITY));
    assert!(!v.apply_damage(-50.0));
    assert!(!v.apply_damage(25.0));
    assert!(v.health.is_finite() && v.health > 0.0);
    assert!(v.shield().is_finite());

    let toxic_input = VehicleControlInput {
        throttle: f32::NAN,
        steer: f32::INFINITY,
        handbrake: false,
        boost: true,
        fire_turret: true,
        turret_yaw_rad: f32::NAN,
        turret_pitch_rad: f32::NEG_INFINITY,
    };
    let rep = v.step(
        toxic_input,
        Some(f64::NAN),
        Some([f64::NAN, f64::INFINITY, 1.0]),
        f32::INFINITY,
    );
    assert!(v.position.iter().all(|c| c.is_finite()));
    assert!(v.velocity.iter().all(|c| c.is_finite()));
    assert!(v.yaw_rad.is_finite() && v.pitch_rad.is_finite() && v.roll_rad.is_finite());
    assert!(v.wheel_spin_rad.is_finite());
    assert!(v.boost_fuel.is_finite());
    assert!(rep.ram_impulse_speed_uu.is_finite());

    // Zero / negative / NaN / Inf dt leave state finite.
    for bad_dt in [0.0, -1.0, f32::NAN, f32::NEG_INFINITY, f32::INFINITY] {
        let _ = v.step(toxic_input, Some(0.0), None, bad_dt);
        assert!(v.position.iter().all(|c| c.is_finite()));
        assert!(v.wheel_spin_rad.is_finite());
    }

    // Ramming with extreme speed & large target batch always yields finite impacts.
    v.position = [0.0, 0.0, 0.0];
    v.velocity = [1200.0, 0.0, 0.0];
    v.speed_uu = f32::MAX;
    let targets: Vec<VehicleRamTarget> = (1..=600)
        .map(|id| VehicleRamTarget {
            target_id: id,
            position: [0.0, 0.0, 20.0],
            radius_uu: 50.0,
        })
        .collect();
    let impacts = v.evaluate_ramming_impacts(&targets);
    assert!(!impacts.is_empty());
    for imp in &impacts {
        assert!(imp.damage.is_finite() && imp.damage >= 0.0);
        assert!(imp.impact_speed_uu.is_finite());
        assert!(imp.knockback_impulse_uu.iter().all(|c| c.is_finite()));
    }

    // Boost curve, suspension, drift surface grip, and seat-switch cooldown guards.
    let mut boost = BoostCurveState::default();
    let bad_boost_cfg = BoostCurveConfig {
        drain_rate_per_sec: f32::NAN,
        recharge_delay_sec: f32::NEG_INFINITY,
        burnout_penalty_delay_sec: f32::INFINITY,
        base_recharge_rate_per_sec: 0.0,
        full_ramp_multiplier: f32::NAN,
        min_reengage_fuel: f32::INFINITY,
    };
    let snap = boost.step(true, true, f32::INFINITY, &bad_boost_cfg);
    assert!(snap.fuel.is_finite() && (0.0..=1.0).contains(&snap.fuel));
    assert!(snap.cooldown_remaining_sec.is_finite());

    let mut susp = VehicleSuspensionState {
        compression_uu: [f64::NAN, f64::INFINITY, -1e9, 1e9],
        compression_vel_uu: [f64::NEG_INFINITY, f64::NAN, 1e9, -1e9],
        stiffness: 0.0,
        damping: f64::NAN,
    };
    let out = susp.step([f64::NAN, f64::INFINITY, -9999.0, 9999.0], f32::INFINITY);
    assert!(out.iter().all(|c| c.is_finite()));
    assert!(susp.is_all_finite());

    let mut drift = VehicleDriftState::new();
    drift.set_surface(VehicleSurfaceGrip::Snow);
    let dtel = drift.step(
        f64::NAN,
        f64::INFINITY,
        f32::NAN,
        true,
        VehicleChassisKind::BanditTechnical,
        f32::INFINITY,
    );
    assert!(dtel.slip_angle_rad.is_finite());
    assert!(dtel.lateral_traction.is_finite());
    assert!(dtel.skid_intensity_01.is_finite());

    let mut seat_state = VehicleSeatSwitchState::new(VehicleSeatRole::Driver);
    seat_state.cooldown_duration_sec = 0.0;
    seat_state.cooldown_remaining_sec = f32::NAN;
    seat_state.transition_progress_01 = f32::NAN;
    seat_state.step(f32::INFINITY);
    assert!(seat_state.cooldown_remaining_sec.is_finite());
    assert!(seat_state.transition_progress_01.is_finite());
    assert!(v.swap_driver_gunner_with_cooldown(&mut seat_state).is_some());
}

#[test]
fn ai_director_boulders_barks_skag_pack_and_flank_bounds_and_non_finite_guards() {
    // Melee angular slot: 0/1/many slots & non-finite inputs never divide by zero or emit NaN.
    assert!(compute_melee_angular_slot([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 0, 0, 120.0).is_none());
    assert!(compute_melee_angular_slot([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], 0, 3, 120.0).is_none());
    assert!(compute_melee_angular_slot([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 1, 4, 0.0).is_none());
    let slot = compute_melee_angular_slot([0.0, 0.0, 0.0], [200.0, 0.0, 0.0], 2, 4, 150.0);
    assert!(slot.is_some_and(|p| p.iter().all(|c| c.is_finite())));

    // Boulder queue enforces strict cap and rejects non-finite specs.
    let mut boulders = BullymongProjectileCounterplay::new();
    let bad_spec = BoulderSpawnSpec {
        attacker_id: 1,
        material: BoulderMaterial::Rubble,
        start_pos: [f64::NAN, 0.0, 0.0],
        initial_velocity: [100.0, 0.0, 100.0],
        gravity_uu_s2: 980.0,
        flight_time_sec: 1.0,
        hitbox_radius_uu: 24.0,
        hp: 40.0,
        impact_damage: 30.0,
        blast_radius_uu: 80.0,
    };
    assert!(boulders.spawn_boulder(bad_spec).is_none());
    for i in 0..40 {
        let _ = boulders.spawn_boulder(BoulderSpawnSpec {
            attacker_id: i,
            material: BoulderMaterial::Ice,
            start_pos: [0.0, 0.0, 50.0],
            initial_velocity: [300.0, 0.0, 200.0],
            gravity_uu_s2: 980.0,
            flight_time_sec: 2.0,
            hitbox_radius_uu: 24.0,
            hp: 40.0,
            impact_damage: 30.0,
            blast_radius_uu: 80.0,
        });
    }
    assert!(boulders.active_boulders().len() <= 16);
    let _ = boulders.try_shoot_boulder([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], f64::NAN, f32::INFINITY);
    let _ = boulders.step(f64::INFINITY, Some([f64::NAN, 0.0, 0.0]), Some(f64::NEG_INFINITY));

    // Skag pack & flank planner reject invalid limits/positions cleanly.
    let mut pack = SkagPackCoordinator::new().with_max_slots(0);
    let _ = pack.register_skag(1, SkagTier::Pup, f64::NAN);
    pack.step(f64::INFINITY);

    let flank = SquadCoverFlankPlanner::new()
        .with_max_flank_slots(0)
        .with_max_per_side(0)
        .with_max_vertical_reach_uu(f64::NAN);
    assert!(flank.assignments().is_empty());

    // Bark coordinator rejects non-finite cooldowns and bounds dt.
    let mut barks = CombatBarkCoordinator::new();
    assert!(!barks.set_cooldowns(f32::NAN, 1.0));
    assert!(!barks.set_cooldowns(1.0, -0.5));
    barks.tick(f32::INFINITY);
    barks.tick(f32::NAN);
    assert!(barks.sim_time_sec().is_finite());

    // Director damage & SFX capping under extreme synthetic inputs.
    let spawns = vec![
        WorldEnemySpawnPoint {
            id: "den_a".to_string(),
            level_name: "Synth_P".to_string(),
            location: [0.0, 0.0, 0.0],
            yaw_deg: f32::NAN,
            archetype: WorldEnemyKind::BossKnuckleDragger,
            den_radius_uu: f32::NAN,
            max_active: 1,
            respawn_delay_sec: f32::NEG_INFINITY,
            is_boss: true,
            blueprint: None,
        },
        WorldEnemySpawnPoint {
            id: "bad_den".to_string(),
            level_name: "Synth_P".to_string(),
            location: [f64::NAN, 0.0, 0.0],
            yaw_deg: 0.0,
            archetype: WorldEnemyKind::MarauderRanged,
            den_radius_uu: 100.0,
            max_active: 1,
            respawn_delay_sec: 10.0,
            is_boss: false,
            blueprint: None,
        },
    ];
    let mut director = WorldEncounterDirector::new(spawns, 42);
    // NaN/Inf/huge dt step must not hang or corrupt state.
    let _ = director.step([f64::NAN, 0.0, 0.0], 0.1);
    let _ = director.step([0.0, 0.0, 0.0], f32::INFINITY);
    let rep = director.step([100.0, 0.0, 0.0], 0.25);
    assert!(rep.player_melee_damage.is_finite());
    assert!(!director.emit_combat_bark_for_enemy(999_999, EnemyCombatBarkKind::AggroSpotted));

    // Extreme finite damage (f32::MAX) must never produce NaN/Inf outcomes.
    let active_ids: Vec<u64> = director.enemies().keys().copied().collect();
    if let Some(&eid) = active_ids.first()
        && let Some(out) = director.apply_damage(eid, f32::MAX, None)
    {
        assert!(out.shield_damage.is_finite());
        assert!(out.health_damage.is_finite());
        assert!(out.total_damage.is_finite());
    }
}

#[test]
fn nav_astar_smoothing_and_stuck_watchdog_are_bounded_and_finite() {
    // Disconnected / toxic graph nodes never hang or emit NaN.
    let graph = AiMoveNodeGraph::new(vec![
        AiMoveNode {
            position: [0.0, 0.0, 0.0],
            neighbors: vec![1, 999],
            wall_clearance_uu: 64.0,
        },
        AiMoveNode {
            position: [f64::NAN, 100.0, 0.0],
            neighbors: vec![0, 2],
            wall_clearance_uu: 64.0,
        },
        AiMoveNode {
            position: [200.0, 0.0, 0.0],
            neighbors: vec![1],
            wall_clearance_uu: 64.0,
        },
    ]);
    let (n0, n2) = (0usize, 2usize);
    let res = find_path_astar(&graph, n0, n2, &AStarConfig::default());
    assert!(!res.reached_goal);
    assert!(res.total_cost_uu.is_finite());

    // Path smoothing drops non-finite waypoints and preserves bounded output.
    let limits = NavTraversalLimits {
        max_step_up_uu: f64::NAN,
        max_drop_down_uu: -5.0,
        walkable_floor_z: f64::INFINITY,
        max_expansions: 0,
    };
    let raw_pts = vec![
        [0.0, 0.0, 0.0],
        [f64::NAN, 0.0, 0.0],
        [100.0, 0.0, 0.0],
        [f64::INFINITY, 0.0, 0.0],
        [200.0, 0.0, 0.0],
    ];
    let smoothed = smooth_nav_path_waypoints(&raw_pts, &limits, f64::NAN);
    assert!(!smoothed.is_empty());
    assert!(smoothed.iter().all(|p| p.iter().all(|c| c.is_finite())));

    // Claptrap / pawn unstuck watchdog handles zero/NaN/Inf direction and dt safely.
    let mut stuck = NavStuckDetector::new()
        .with_replan_cooldown_sec(f64::NAN)
        .with_max_repaths(2);
    let cfg = StuckRecoveryConfig {
        stuck_window_sec: 0.25,
        min_progress_uu: 16.0,
        nudge_speed_uu_s: 120.0,
        max_nudges: 1,
    };
    let _ = stuck.update([f64::NAN, 0.0, 0.0], [f64::NAN, 0.0], true, &cfg, 0.5);
    let _ = stuck.update([0.0, 0.0, 0.0], [0.0, 0.0], true, &cfg, f64::INFINITY);
    let act1 = stuck.update([0.0, 0.0, 0.0], [0.0, 0.0], true, &cfg, 0.5);
    let mut saw_nudge_or_repath = matches!(act1, StuckRecoveryAction::Nudge { .. });
    for _ in 0..8 {
        let act = stuck.update([0.0, 0.0, 0.0], [f64::INFINITY, f64::NAN], true, &cfg, 0.5);
        match act {
            StuckRecoveryAction::Nudge { velocity_xy, .. } => {
                assert!(velocity_xy.iter().all(|c| c.is_finite()));
                saw_nudge_or_repath = true;
            }
            StuckRecoveryAction::RepathRequested { .. }
            | StuckRecoveryAction::UnreachableAbort { .. } => {
                saw_nudge_or_repath = true;
            }
            StuckRecoveryAction::Clear => {}
        }
        stuck.tick_cooldown(f64::INFINITY);
    }
    assert!(saw_nudge_or_repath);

    let self_res = find_path_astar(&graph, n0, n0, &AStarConfig::default());
    assert!(self_res.reached_goal);
}

#[test]
fn doors_interact_and_fast_travel_handle_zero_durations_and_non_finite_values() {
    // Doors: zero/NaN travel duration & corrupted Opening(NaN)/Closing(NaN) phases never panic/NaN.
    let mut d = Door::synthetic_sliding(
        ExportKey { level: 0, export: 1 },
        "synth_door",
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 120.0],
        0.0,
        DoorLockState::Unlocked,
        Some("gate_a".to_string()),
        None,
    );
    d.travel_seconds = 0.0;
    d.phase = DoorPhase::Opening(f32::NAN);
    d.progress = f32::NAN;
    let mut doors = DoorsState::from_doors(vec![d]);
    let world = CollisionWorld::new(Vec::new());
    let _ = doors.update_aim(&world, [f64::NAN, 0.0, 0.0], Rotator::new(0, 0, 0));
    let _ = doors.update_aim(&world, [-50.0, 0.0, 0.0], Rotator::new(0, 0, 0));
    let res = doors.step_with_rider_carry(
        0.2,
        [0.0, 0.0, 0.0],
        &Shape::Capsule { radius: 20.0, half_height: 40.0 },
    );
    assert!(res.rider_carry_delta.iter().all(|c| c.is_finite()));
    assert!(doors.doors()[0].progress.is_finite());

    let mut bounce = LockedBounce::trigger();
    assert!(!bounce.step(f32::NAN));
    assert!(!bounce.step(-1.0));
    assert!(bounce.sample_factor().is_finite());

    // Interact: hold progress, barrel blast knockback, and prompt mode handle zero/NaN/Inf safely.
    let mut cand = InteractCandidate::new(1, InteractCandidateKind::ReviveAlly, [100.0, 0.0, 0.0]);
    cand.max_range_uu = Some(f32::NAN);
    cand.min_cone_dot = Some(f32::INFINITY);
    cand.action_label = "Revive".to_string();
    let mode = InteractPromptMode::from_candidate(&cand, f32::NAN);
    match mode {
        InteractPromptMode::HoldOnly { hold_progress, .. }
        | InteractPromptMode::TapOrHold { hold_progress, .. } => {
            assert!(hold_progress.is_finite() && (0.0..=1.0).contains(&hold_progress));
        }
        InteractPromptMode::Tap { .. } | _ => {}
    }

    let tracker = HoldInteractTracker::with_config(HoldInteractConfig {
        tap_max_sec: f32::NAN,
        hold_threshold_sec: -1.0,
        vacuum_radius_uu: f32::INFINITY,
    });
    assert!(tracker.held_sec().is_finite());

    let blast = BarrelBlastDescriptor {
        barrel_id: 1,
        kind: ElementalBarrelKind::Explosive,
        pos: [0.0, 0.0, 0.0],
        radius_uu: 300.0,
        element: DamageElement::Explosive,
        base_damage: 100.0,
        dot_chance: 0.25,
        knockback_uu_s: 400.0,
        chain_depth: 0,
        spawns_hazard_pool: false,
    };
    let kb = blast.knockback_velocity_to([f32::NAN, 0.0, 0.0]);
    assert!(kb.iter().all(|c| c.is_finite()));
    assert_eq!(blast.damage_at_distance(f32::NAN), 0.0);

    // Fast Travel station animators & procedural banner rasterizer.
    let mut anim = StationProximityAnimator::new(f32::NAN).with_timings(0.0, -2.0, f32::INFINITY);
    let _ = anim.begin_teleport_charge();
    for bad_dt in [f32::NAN, f32::NEG_INFINITY, 0.0, -0.5, f32::INFINITY] {
        let frame = anim.step(bad_dt, f32::NAN);
        assert!(frame.phase_progress.is_finite());
        assert!(frame.emissive_intensity.is_finite());
        assert!(frame.spin_speed_rad_per_sec.is_finite());
    }

    let mut kiosk = FastTravelKioskAnimator::new(FastTravelKioskVisualState::Idle);
    let kout = kiosk.advance(f32::INFINITY);
    assert!(kout.ring_rotation_rad.is_finite());

    let mut pulse = NewUCheckpointPulse::new().with_config(0.0, f32::NAN);
    let _ = pulse.trigger("synth_station", "Synth Outpost");
    let _ = pulse.step(f32::INFINITY);
    assert!(pulse.progress_01().is_finite());
    assert!(pulse.emissive_pulse().is_finite());
    assert!(pulse.ring_radius_uu().is_finite());

    let tex = rasterize_holo_banner_texture("synth_banner", "SANCTUARY");
    assert_eq!(tex.path, "synth_banner");
}
