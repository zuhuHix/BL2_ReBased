//! Wave 11 #6 E2E tests for live-ready `VehicleDamageTelemetry`, rising-edge
//! `VehicleDamageStageTransition` events, one-shot `512 uu` `VehicleDetonationEvent`,
//! boost FOV kick ramping/decay, Outrunner/Bandit Technical turret cadence & aim bounds,
//! roadkill speed threshold, and NaN/Inf/negative-`dt` resilience.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). Host smoke/fire/pulse curves, FOV kick,
//! detonation base damage, and dismount placement remain `UNVERIFIED` in the running game
//! (`AGENTS.md` rules 4 & 7).

use ow_host::vehicles::{
    COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH, COOKED_VEHICLE_EXPLOSION_RADIUS_UU,
    DEFAULT_BOOST_FOV_KICK_DEG, RAM_IMPACT_MIN_SPEED_UU, VehicleChassisKind, VehicleControlInput,
    VehicleDamageStage, VehicleInstance, VehicleRamTarget, VehicleSeatRole, VehicleTurretKind,
    VehicleWorldManager,
};

#[test]
fn monotonic_damage_stage_transitions_and_pulsing_eject_warning() {
    let mut mgr = VehicleWorldManager::for_map("SynIce_P", true);
    let idx = mgr
        .deploy_vehicle(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            10,
        )
        .expect("deploy runner");
    mgr.vehicles[idx].position = [1200.0, -400.0, 80.0];
    assert!(mgr.vehicles[idx].enter_driver());
    mgr.active_vehicle_idx = Some(idx);

    let max_hp = mgr.vehicles[idx].max_health;
    let t0 = mgr.active_damage_telemetry().expect("telemetry");
    assert_eq!(t0.stage, VehicleDamageStage::Healthy);
    assert!((t0.health_fraction - 1.0).abs() < 1e-4);
    assert!(!t0.eject_warning_active);
    assert_eq!(t0.eject_warning_pulse_01, 0.0);
    assert_eq!(t0.smoke_intensity_01, 0.0);
    assert_eq!(t0.fire_intensity_01, 0.0);
    assert!(mgr.drain_damage_stage_transitions().is_empty());

    // 1.00 -> 0.65 (LightSmoke)
    assert!(!mgr.vehicles[idx].apply_damage(max_hp * 0.35));
    let t_light = mgr.active_damage_telemetry().expect("telemetry");
    assert_eq!(t_light.stage, VehicleDamageStage::LightSmoke);
    assert!(t_light.smoke_intensity_01 > 0.0);
    assert_eq!(t_light.fire_intensity_01, 0.0);
    assert!(!t_light.eject_warning_active);

    // Stepping without crossing a stage must not emit duplicate transitions.
    let _ = mgr.step_active(VehicleControlInput::default(), Some(80.0), None, 0.05);
    let evs = mgr.drain_damage_stage_transitions();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].0, idx);
    assert_eq!(evs[0].1.from, VehicleDamageStage::Healthy);
    assert_eq!(evs[0].1.to, VehicleDamageStage::LightSmoke);

    // 0.65 -> 0.30 (HeavySmokeBurning)
    assert!(!mgr.vehicles[idx].apply_damage(max_hp * 0.35));
    let t_heavy = mgr.active_damage_telemetry().expect("telemetry");
    assert_eq!(t_heavy.stage, VehicleDamageStage::HeavySmokeBurning);
    assert!(t_heavy.smoke_intensity_01 > t_light.smoke_intensity_01);
    assert!(t_heavy.fire_intensity_01 > 0.0);
    assert!(!t_heavy.eject_warning_active);

    let evs = mgr.drain_damage_stage_transitions();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].1.from, VehicleDamageStage::LightSmoke);
    assert_eq!(evs[0].1.to, VehicleDamageStage::HeavySmokeBurning);

    // 0.30 -> 0.15 (CriticalEjectWarning)
    assert!(!mgr.vehicles[idx].apply_damage(max_hp * 0.15));
    let t_crit0 = mgr.active_damage_telemetry().expect("telemetry");
    assert_eq!(t_crit0.stage, VehicleDamageStage::CriticalEjectWarning);
    assert!(t_crit0.eject_warning_active);
    assert!(t_crit0.smoke_intensity_01 > t_heavy.smoke_intensity_01);
    assert!(t_crit0.fire_intensity_01 > t_heavy.fire_intensity_01);

    // Pulse must vary smoothly in [0, 1] across ticks while critical eject warning stays active.
    let mut pulses = Vec::new();
    for _ in 0..12 {
        let _ = mgr.step_active(VehicleControlInput::default(), Some(80.0), None, 0.05);
        let t = mgr.active_damage_telemetry().expect("telemetry");
        assert!(t.eject_warning_active);
        assert!((0.0..=1.0).contains(&t.eject_warning_pulse_01));
        pulses.push(t.eject_warning_pulse_01);
    }
    let min_p = pulses.iter().copied().fold(f32::INFINITY, f32::min);
    let max_p = pulses.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(max_p - min_p > 0.4, "eject pulse should visibly oscillate: {pulses:?}");

    let evs = mgr.drain_damage_stage_transitions();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].1.from, VehicleDamageStage::HeavySmokeBurning);
    assert_eq!(evs[0].1.to, VehicleDamageStage::CriticalEjectWarning);

    // 0.15 -> 0.00 (Destroyed)
    assert!(mgr.vehicles[idx].apply_damage(max_hp * 0.25));
    let evs = mgr.drain_damage_stage_transitions();
    assert_eq!(evs.len(), 1);
    assert_eq!(evs[0].1.from, VehicleDamageStage::CriticalEjectWarning);
    assert_eq!(evs[0].1.to, VehicleDamageStage::Destroyed);

    let t_dead = mgr.vehicles[idx].damage_telemetry();
    assert_eq!(t_dead.stage, VehicleDamageStage::Destroyed);
    assert_eq!(t_dead.health_fraction, 0.0);
    assert!(!t_dead.eject_warning_active);
    assert_eq!(t_dead.eject_warning_pulse_01, 0.0);
    assert_eq!(t_dead.boost_fov_kick_deg, 0.0);
    assert_eq!(t_dead.speed_kmh_display, 0.0);
}

#[test]
fn destruction_emits_exactly_one_detonation_event_with_cooked_radius_and_safe_eject() {
    let mut mgr = VehicleWorldManager::for_map("SynIce_P", true);
    let idx = mgr
        .deploy_vehicle(
            0,
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            1,
            15,
        )
        .expect("deploy technical");
    let wreck_pos = [2500.0, -900.0, 120.0];
    mgr.vehicles[idx].position = wreck_pos;
    mgr.vehicles[idx].yaw_rad = 0.0;
    assert!(mgr.vehicles[idx].enter_driver());
    mgr.active_vehicle_idx = Some(idx);

    let max_hp = mgr.vehicles[idx].max_health;
    assert!(mgr.vehicles[idx].apply_damage(max_hp * 2.0));
    // Further damage / stepping on the wreck must NOT emit another detonation event.
    assert!(!mgr.vehicles[idx].apply_damage(500.0));
    let _ = mgr.step_all(VehicleControlInput::default(), Some(120.0), None, 0.1);

    let dets = mgr.drain_detonation_events();
    assert_eq!(dets.len(), 1, "vehicle destruction must emit exactly one detonation event");
    let (ev_idx, det) = dets[0];
    assert_eq!(ev_idx, idx);
    assert_eq!(det.position, wreck_pos);
    assert!((det.explosion_radius_uu - COOKED_VEHICLE_EXPLOSION_RADIUS_UU).abs() < 1e-4);
    assert!((det.explosion_radius_uu - 512.0).abs() < 1e-4);
    assert!(det.explosion_damage.is_finite() && det.explosion_damage > 0.0);
    assert!(
        (det.occupant_hp_fraction_penalty - COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH).abs()
            < 1e-4
    );
    assert!(det.occupant_shield_depleted);
    assert!(det.safe_eject_pos.iter().all(|v| v.is_finite()));

    let dx = det.safe_eject_pos[0] - wreck_pos[0];
    let dy = det.safe_eject_pos[1] - wreck_pos[1];
    let clearance = ow_core::num::sqrt_f64(dx * dx + dy * dy);
    let half_width = f64::from(VehicleChassisKind::BanditTechnical.half_extents_uu()[1]);
    assert!(
        clearance > half_width + 10.0,
        "safe_eject_pos must clear chassis width ({half_width}), got {clearance}"
    );

    // Draining again stays empty.
    assert!(mgr.drain_detonation_events().is_empty());
}

#[test]
fn boost_fov_kick_ramps_smoothly_and_decays_to_zero_on_release_and_empty_fuel() {
    let mut runner = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        5,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner.enter_driver());
    assert_eq!(runner.damage_telemetry().boost_fov_kick_deg, 0.0);

    // Ramp up during active boost.
    let mut prev_fov = 0.0;
    for _ in 0..10 {
        let _ = runner.step(
            VehicleControlInput {
                throttle: 1.0,
                boost: true,
                ..VehicleControlInput::default()
            },
            Some(0.0),
            None,
            0.05,
        );
        let t = runner.damage_telemetry();
        assert!(t.boost_fov_kick_deg > prev_fov, "boost FOV kick must ramp up");
        assert!(t.boost_fov_kick_deg <= DEFAULT_BOOST_FOV_KICK_DEG + 1e-4);
        assert!(t.speed_kmh_display > 0.0);
        prev_fov = t.boost_fov_kick_deg;
    }

    // Release boost -> decays smoothly toward 0.0.
    let peak = prev_fov;
    for _ in 0..30 {
        let _ = runner.step(
            VehicleControlInput {
                throttle: 1.0,
                boost: false,
                ..VehicleControlInput::default()
            },
            Some(0.0),
            None,
            0.05,
        );
    }
    let after_release = runner.damage_telemetry().boost_fov_kick_deg;
    assert!(after_release < peak);
    assert!(after_release < 0.05, "expected decay back to ~0.0, got {after_release}");

    // Fuel exhaustion also decays boost FOV kick back to 0.0 cleanly.
    runner.boost_fuel = 0.02;
    for _ in 0..40 {
        let _ = runner.step(
            VehicleControlInput {
                throttle: 1.0,
                boost: true,
                ..VehicleControlInput::default()
            },
            Some(0.0),
            None,
            0.05,
        );
    }
    assert_eq!(runner.boost_fuel, 0.0);
    assert!(!runner.boost_active);
    assert!(runner.damage_telemetry().boost_fov_kick_deg < 0.05);
}

#[test]
fn roadkill_threshold_turret_cooldown_aim_bounds_and_non_finite_resilience() {
    // 1. Roadkill minimum speed threshold prevents gentle brushing from dealing damage.
    let mut tech = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::BanditTechnical,
        VehicleTurretKind::SawbladeLauncher,
        0,
        12,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(tech.enter_driver());
    let target = VehicleRamTarget {
        target_id: 42,
        position: [60.0, 0.0, 40.0],
        radius_uu: 38.0,
    };

    tech.speed_uu = RAM_IMPACT_MIN_SPEED_UU - 10.0;
    tech.velocity = [f64::from(tech.speed_uu), 0.0, 0.0];
    assert!(
        tech.evaluate_ramming_impacts(&[target]).is_empty(),
        "gentle brush below threshold must not trigger roadkill damage"
    );

    tech.speed_uu = 950.0;
    tech.velocity = [950.0, 0.0, 0.0];
    let impacts = tech.evaluate_ramming_impacts(&[target]);
    assert_eq!(impacts.len(), 1);
    assert!(impacts[0].damage > 0.0 && impacts[0].damage.is_finite());

    // 2. Cooked gunner turret cooldown & aim clamping (Runner MG vs Rocket, Tech Sawblade).
    let mut runner_rocket = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        0,
        10,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner_rocket.enter_driver());
    assert_eq!(runner_rocket.swap_seat(), Some(VehicleSeatRole::Gunner));
    let (clamped_yaw, clamped_pitch) =
        runner_rocket.clamp_turret_aim_for_seat(VehicleSeatRole::Gunner, 1.5, 5.0);
    assert!(clamped_yaw.is_finite());
    assert!(clamped_pitch <= (30.0 * std::f64::consts::PI / 180.0) + 1e-6);

    let r1 = runner_rocket.step(
        VehicleControlInput {
            fire_turret: true,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            ..VehicleControlInput::default()
        },
        Some(0.0),
        None,
        0.05,
    );
    assert_eq!(r1.shots_fired.len(), 1);
    let r2 = runner_rocket.step(
        VehicleControlInput {
            fire_turret: true,
            ..VehicleControlInput::default()
        },
        Some(0.0),
        None,
        0.05,
    );
    assert!(r2.shots_fired.is_empty(), "rocket launcher must respect cooldown");

    // 3. Sawblade launcher triggers reload after 1-round clip.
    assert_eq!(tech.swap_seat(), Some(VehicleSeatRole::Gunner));
    let s1 = tech.step(
        VehicleControlInput {
            fire_turret: true,
            ..VehicleControlInput::default()
        },
        Some(0.0),
        None,
        0.05,
    );
    assert_eq!(s1.shots_fired.len(), 1);
    assert!(tech.gunner_turret_weapon().is_reloading());

    // 4. NaN / Inf / negative-dt resilience across damage, step, and telemetry.
    assert!(!runner_rocket.apply_damage(f32::NAN));
    assert!(!runner_rocket.apply_damage(f32::INFINITY));
    assert!(!runner_rocket.apply_damage(-100.0));
    runner_rocket.position = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    runner_rocket.velocity = [f64::INFINITY, f64::NAN, f64::NEG_INFINITY];
    let _ = runner_rocket.step(
        VehicleControlInput {
            throttle: f32::NAN,
            steer: f32::INFINITY,
            boost: true,
            turret_yaw_rad: f32::NAN,
            turret_pitch_rad: f32::NEG_INFINITY,
            ..VehicleControlInput::default()
        },
        Some(f64::NAN),
        Some([f64::NAN, 0.0, 1.0]),
        -0.5,
    );
    let t_safe = runner_rocket.damage_telemetry();
    assert!(t_safe.health_fraction.is_finite());
    assert!(t_safe.smoke_intensity_01.is_finite());
    assert!(t_safe.fire_intensity_01.is_finite());
    assert!(t_safe.eject_warning_pulse_01.is_finite());
    assert!(t_safe.boost_fov_kick_deg.is_finite());
    assert!(t_safe.speed_kmh_display.is_finite());
    assert!(runner_rocket.position.iter().all(|v| v.is_finite()));
}
