//! Wave 21B #1 E2E tests for `Ice_P` Outrunner & Bandit Technical driving feel parity:
//! - 4-wheel suspension pitch/roll weight transfer, terrain alignment & landing shock compression
//! - Handbrake powerslide drift, `DryRoad`/`Snow`/`Ice` traction curves & counter-steer recovery
//! - Turbo-boost cadence, speed-proportional FOV kick (`0..=14 deg`), camera lag & exhaust trail
//! - Driver/Gunner `[C]` seat-switch cooldown, turret elevation clamps, heat/cool & lead solver
//! - Speed-threshold roadkill splatter scaling & low-HP chassis damage states
//! - Strict `NaN`/`Inf`/negative/zero-`dt` safety and `Send + Sync` telemetry checks
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). All host driving feel, suspension, drift,
//! boost FOV/trail, seat-swap cooldown, heat, roadkill, and damage-band tunings remain
//! `UNVERIFIED` in the running game (`AGENTS.md` rules 4 & 7).

use std::f64::consts::PI;

use ow_host::vehicles::{
    CHASSIS_BURNING_THRESHOLD, CHASSIS_CRITICAL_EJECT_THRESHOLD, CHASSIS_SMOKING_THRESHOLD,
    COOKED_COAX_AIM_LIMIT_RAD, COOKED_RUNNER_TURRET_MAX_PITCH_RAD,
    COOKED_RUNNER_TURRET_MIN_PITCH_RAD, DEFAULT_SEAT_SWAP_COOLDOWN_SEC, MAX_BOOST_FOV_KICK_DEG,
    MAX_SUSPENSION_BODY_PITCH_RAD, MAX_SUSPENSION_BODY_ROLL_RAD, MAX_SUSPENSION_TRAVEL_UU,
    RAM_IMPACT_MIN_SPEED_UU, ROADKILL_SPLATTER_SPEED_THRESHOLD_UU, VehicleBoostFeel,
    VehicleBoostFeelConfig, VehicleBoostFeelState, VehicleChassisDamageState, VehicleChassisKind,
    VehicleChassisTelemetry, VehicleDriftConfig, VehicleDriftState, VehicleDriftTelemetry,
    VehicleInstance, VehicleRoadkillResult, VehicleSeatRole, VehicleSeatSwitchState,
    VehicleSurfaceGrip, VehicleSuspensionFeelInput, VehicleSuspensionState,
    VehicleSuspensionTelemetry, VehicleTurretElevationLimits, VehicleTurretHeatState,
    VehicleTurretKind, VehicleTurretLeadSolution, evaluate_roadkill_splatter, turret_lead_solution,
};

fn assert_send_sync<T: Send + Sync>() {}

#[test]
fn all_wave21_telemetry_and_state_types_are_send_sync() {
    assert_send_sync::<VehicleSuspensionFeelInput>();
    assert_send_sync::<VehicleSuspensionTelemetry>();
    assert_send_sync::<VehicleSuspensionState>();
    assert_send_sync::<VehicleSurfaceGrip>();
    assert_send_sync::<VehicleDriftConfig>();
    assert_send_sync::<VehicleDriftTelemetry>();
    assert_send_sync::<VehicleDriftState>();
    assert_send_sync::<VehicleBoostFeelConfig>();
    assert_send_sync::<VehicleBoostFeel>();
    assert_send_sync::<VehicleBoostFeelState>();
    assert_send_sync::<VehicleTurretElevationLimits>();
    assert_send_sync::<VehicleSeatSwitchState>();
    assert_send_sync::<VehicleTurretHeatState>();
    assert_send_sync::<VehicleTurretLeadSolution>();
    assert_send_sync::<VehicleChassisDamageState>();
    assert_send_sync::<VehicleRoadkillResult>();
    assert_send_sync::<VehicleChassisTelemetry>();
}

#[test]
fn suspension_equilibrium_weight_transfer_slope_and_landing_shock() {
    let mut susp = VehicleSuspensionState::for_chassis(VehicleChassisKind::LightRunner);

    // 1. Level equilibrium stays at zero.
    let eq = susp.step_with_feel(
        VehicleSuspensionFeelInput {
            ground_normal: Some([0.0, 0.0, 1.0]),
            ..VehicleSuspensionFeelInput::default()
        },
        VehicleChassisKind::LightRunner,
        0.05,
    );
    assert!(eq.wheel_compression_uu.iter().all(|v| v.abs() < 1e-6));
    assert!(eq.body_pitch_rad.abs() < 1e-6);
    assert!(eq.body_roll_rad.abs() < 1e-6);
    assert!(eq.terrain_pitch_rad.abs() < 1e-6);
    assert!(eq.terrain_roll_rad.abs() < 1e-6);
    assert_eq!(eq.bottomed_out_mask, 0);

    // 2. Hard forward acceleration squats the rear (positive body pitch).
    let mut accel_telem = VehicleSuspensionTelemetry::default();
    for _ in 0..25 {
        accel_telem = susp.step_with_feel(
            VehicleSuspensionFeelInput {
                longitudinal_accel_uu_s2: 2200.0,
                ground_normal: Some([0.0, 0.0, 1.0]),
                ..VehicleSuspensionFeelInput::default()
            },
            VehicleChassisKind::LightRunner,
            0.03,
        );
    }
    assert!(accel_telem.body_pitch_rad > 0.01, "accel should squat rear: {accel_telem:?}");
    assert!(accel_telem.body_pitch_rad <= MAX_SUSPENSION_BODY_PITCH_RAD);

    // 3. Hard braking dives the nose (negative body pitch).
    let mut brake_telem = VehicleSuspensionTelemetry::default();
    for _ in 0..35 {
        brake_telem = susp.step_with_feel(
            VehicleSuspensionFeelInput {
                longitudinal_accel_uu_s2: -2800.0,
                ground_normal: Some([0.0, 0.0, 1.0]),
                ..VehicleSuspensionFeelInput::default()
            },
            VehicleChassisKind::LightRunner,
            0.03,
        );
    }
    assert!(brake_telem.body_pitch_rad < -0.01, "braking should dive nose: {brake_telem:?}");
    assert!(brake_telem.body_pitch_rad >= -MAX_SUSPENSION_BODY_PITCH_RAD);

    // 4. Hard cornering rolls body laterally and clamps within bounds.
    let mut turn_telem = VehicleSuspensionTelemetry::default();
    for _ in 0..30 {
        turn_telem = susp.step_with_feel(
            VehicleSuspensionFeelInput {
                lateral_accel_uu_s2: 2400.0,
                ground_normal: Some([0.0, 0.0, 1.0]),
                ..VehicleSuspensionFeelInput::default()
            },
            VehicleChassisKind::LightRunner,
            0.03,
        );
    }
    assert!(turn_telem.body_roll_rad.abs() > 0.01, "hard turn should roll chassis: {turn_telem:?}");
    assert!(turn_telem.body_roll_rad.abs() <= MAX_SUSPENSION_BODY_ROLL_RAD);

    // 5. Tilted ground normal reports finite non-zero terrain pitch/roll.
    let slope_telem = susp.step_with_feel(
        VehicleSuspensionFeelInput {
            ground_normal: Some([-0.25, 0.20, 0.94]),
            yaw_rad: 0.0,
            ..VehicleSuspensionFeelInput::default()
        },
        VehicleChassisKind::BanditTechnical,
        0.02,
    );
    assert!(slope_telem.terrain_pitch_rad > 0.0);
    assert!(slope_telem.terrain_roll_rad > 0.0);

    // 6. Jump landing shock compresses all four wheels downward and then recovers cleanly.
    let mut lander = VehicleSuspensionState::for_chassis(VehicleChassisKind::BanditTechnical);
    let land = lander.step_with_feel(
        VehicleSuspensionFeelInput {
            landing_impact_speed_uu_s: 960.0,
            ..VehicleSuspensionFeelInput::default()
        },
        VehicleChassisKind::BanditTechnical,
        0.04,
    );
    assert!(land.landing_shock_01 > 0.5 && land.landing_shock_01 <= 1.0);
    assert!(
        land.wheel_compression_uu.iter().all(|&c| c > 0.0 && c <= MAX_SUSPENSION_TRAVEL_UU),
        "landing shock must compress all wheels positively: {land:?}"
    );
    for _ in 0..80 {
        let _ = lander.step_with_feel(
            VehicleSuspensionFeelInput::default(),
            VehicleChassisKind::BanditTechnical,
            0.04,
        );
    }
    assert!(
        lander.compression_uu.iter().all(|&c| c.abs() < 0.2),
        "suspension should settle back to equilibrium: {:?}",
        lander.compression_uu
    );
}

#[test]
fn handbrake_drift_slip_ice_traction_and_counter_steer_recovery() {
    let mut dry = VehicleDriftState::with_surface(VehicleSurfaceGrip::DryRoad);
    let mut snow = VehicleDriftState::with_surface(VehicleSurfaceGrip::Snow);
    let mut ice = VehicleDriftState::with_surface(VehicleSurfaceGrip::Ice);

    let mut dry_t = VehicleDriftTelemetry::default();
    let mut snow_t = VehicleDriftTelemetry::default();
    let mut ice_t = VehicleDriftTelemetry::default();

    for _ in 0..20 {
        dry_t = dry.step(1150.0, 140.0, 1.0, true, VehicleChassisKind::LightRunner, 0.04);
        snow_t = snow.step(1150.0, 140.0, 1.0, true, VehicleChassisKind::LightRunner, 0.04);
        ice_t = ice.step(1150.0, 140.0, 1.0, true, VehicleChassisKind::LightRunner, 0.04);
    }

    assert!(dry_t.drifting && snow_t.drifting && ice_t.drifting);
    assert!(dry_t.skid_intensity_01 > 0.0 && dry_t.skid_intensity_01 <= 1.0);
    assert!(ice_t.skid_intensity_01 > 0.0 && ice_t.skid_intensity_01 <= 1.0);
    assert!(ice_t.lateral_traction < snow_t.lateral_traction);
    assert!(snow_t.lateral_traction < dry_t.lateral_traction);
    assert!(ice_t.slip_angle_rad.abs() >= dry_t.slip_angle_rad.abs());
    let runner_max_slip = VehicleDriftConfig::for_chassis(VehicleChassisKind::LightRunner).max_slip_angle_rad;
    assert!(ice_t.slip_angle_rad.abs() <= runner_max_slip + 1e-9);
    assert!(ice_t.yaw_rate_scale > 1.0);

    // Counter-steering stabilizes slip faster than releasing steering neutral.
    let mut with_counter = ice;
    let mut no_counter = ice;
    let c_t = with_counter.step(1000.0, 0.0, -1.0, false, VehicleChassisKind::LightRunner, 0.06);
    let n_t = no_counter.step(1000.0, 0.0, 0.0, false, VehicleChassisKind::LightRunner, 0.06);
    assert!(c_t.counter_steering, "steering opposite slip should flag counter_steering");
    assert!(
        c_t.slip_angle_rad.abs() < n_t.slip_angle_rad.abs(),
        "counter-steer should recover slip faster: counter={} vs neutral={}",
        c_t.slip_angle_rad,
        n_t.slip_angle_rad
    );

    // Full recovery back to zero slip and zero skid after handbrake release.
    for _ in 0..80 {
        dry_t = dry.step(900.0, 0.0, 0.0, false, VehicleChassisKind::LightRunner, 0.05);
    }
    assert!(!dry_t.drifting);
    assert_eq!(dry_t.slip_angle_rad, 0.0);
    assert_eq!(dry_t.skid_intensity_01, 0.0);
    assert!((dry_t.lateral_traction - 1.0).abs() < 0.01);
}

#[test]
fn turbo_boost_cycle_fov_kick_camera_lag_and_exhaust_trail() {
    let cfg = VehicleBoostFeelConfig::for_chassis(VehicleChassisKind::LightRunner);
    let mut state = VehicleBoostFeelState::new();
    let boost_top = VehicleChassisKind::LightRunner.boost_speed_uu();

    // 1. High-speed boost produces larger FOV kick & exhaust trail than slow boost, bounded <= 14 deg.
    let mut slow_state = VehicleBoostFeelState::new();
    let mut slow_feel = VehicleBoostFeel::default();
    let mut fast_feel = VehicleBoostFeel::default();
    for _ in 0..20 {
        slow_feel = slow_state.step(true, 400.0, boost_top, 0.05, &cfg);
        fast_feel = state.step(true, boost_top, boost_top, 0.05, &cfg);
    }
    assert!(fast_feel.active);
    assert!(fast_feel.fov_kick_deg > slow_feel.fov_kick_deg);
    assert!(fast_feel.fov_kick_deg <= MAX_BOOST_FOV_KICK_DEG);
    assert!(fast_feel.fov_kick_deg <= 14.0);
    assert!(fast_feel.camera_lag_offset_uu > slow_feel.camera_lag_offset_uu);
    assert!(fast_feel.flame_intensity_01 > 0.7);
    assert!(fast_feel.exhaust_trail_length_uu > slow_feel.exhaust_trail_length_uu);
    assert!(fast_feel.exhaust_heat_tint_01 > 0.8);

    // 2. Burn out tank completely -> locked out with recharge delay penalty.
    let mut burn_feel = fast_feel;
    for _ in 0..80 {
        burn_feel = state.step(true, boost_top, boost_top, 0.05, &cfg);
        if burn_feel.burned_out {
            break;
        }
    }
    assert!(!burn_feel.active);
    assert!(burn_feel.burned_out);
    assert_eq!(burn_feel.fuel_01, 0.0);
    assert!(burn_feel.recharge_delay_remaining_sec > cfg.curve.recharge_delay_sec);

    // 3. Releasing boost decays FOV kick, camera lag, and flame back to 0.0 while waiting out delay.
    let mut cool_feel = burn_feel;
    for _ in 0..40 {
        cool_feel = state.step(false, 900.0, boost_top, 0.05, &cfg);
    }
    assert!(cool_feel.fov_kick_deg < 0.05);
    assert!(cool_feel.camera_lag_offset_uu < 0.5);
    assert!(cool_feel.flame_intensity_01 < 0.05);
    assert!(cool_feel.fuel_01 > 0.0, "fuel should start refilling after recharge delay");

    // 4. Full tank refill completes cleanly.
    for _ in 0..100 {
        cool_feel = state.step(false, 600.0, boost_top, 0.05, &cfg);
    }
    assert!((cool_feel.fuel_01 - 1.0).abs() < 1e-4);
    assert!(!cool_feel.burned_out);
}

#[test]
fn seat_switching_cooldown_turret_clamps_heat_and_lead_solution() {
    let mut runner = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        0,
        10,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner.enter_driver());

    // 1. `[C]` seat-switch cooldown prevents double-tap flicker.
    let mut seat_state = VehicleSeatSwitchState::new(VehicleSeatRole::Driver);
    assert_eq!(
        runner.swap_driver_gunner_with_cooldown(&mut seat_state),
        Some(VehicleSeatRole::Gunner)
    );
    assert_eq!(seat_state.swap_count, 1);
    assert!(seat_state.cooldown_remaining_sec > 0.0);
    assert_eq!(runner.swap_driver_gunner_with_cooldown(&mut seat_state), None);

    // Advance half the cooldown -> still blocked.
    seat_state.step(DEFAULT_SEAT_SWAP_COOLDOWN_SEC * 0.5);
    assert!(!seat_state.can_swap());
    assert_eq!(runner.swap_driver_gunner_with_cooldown(&mut seat_state), None);

    // Finish cooldown -> swaps cleanly back to Driver.
    seat_state.step(DEFAULT_SEAT_SWAP_COOLDOWN_SEC);
    assert!(seat_state.can_swap());
    assert!((seat_state.transition_progress_01 - 1.0).abs() < 1e-5);
    assert_eq!(
        runner.swap_driver_gunner_with_cooldown(&mut seat_state),
        Some(VehicleSeatRole::Driver)
    );

    // 2. Elevation & yaw clamps prevent barrel clipping into chassis.
    let coax = VehicleTurretElevationLimits::for_seat(VehicleChassisKind::LightRunner, VehicleSeatRole::Driver);
    let (cy, cp) = coax.clamp_aim(0.0, PI, 2.0);
    assert!((cy - COOKED_COAX_AIM_LIMIT_RAD).abs() < 1e-6);
    assert!((cp - COOKED_COAX_AIM_LIMIT_RAD).abs() < 1e-6);

    let gunner = VehicleTurretElevationLimits::for_seat(VehicleChassisKind::LightRunner, VehicleSeatRole::Gunner);
    let (gy, gp_hi) = gunner.clamp_aim(0.0, 2.5, 2.0);
    let (_, gp_lo) = gunner.clamp_aim(0.0, 2.5, -2.0);
    assert!((gy - 2.5).abs() < 1e-6);
    assert!((gp_hi - COOKED_RUNNER_TURRET_MAX_PITCH_RAD).abs() < 1e-6);
    assert!((gp_lo - COOKED_RUNNER_TURRET_MIN_PITCH_RAD).abs() < 1e-6);

    // 3. MG & Rocket turret heat buildup -> overheat lockout -> cooldown recovery.
    let mut rocket_heat = VehicleTurretHeatState::for_turret(VehicleTurretKind::RocketLauncher);
    let mut fired = 0;
    for _ in 0..8 {
        if rocket_heat.register_shot() {
            fired += 1;
        }
    }
    assert!(fired >= 4 && fired <= 5, "unexpected rocket shots before overheat: {fired}");
    assert!(rocket_heat.overheated);
    assert!(!rocket_heat.can_fire());

    for _ in 0..90 {
        rocket_heat.step(0.05);
    }
    assert!(!rocket_heat.overheated);
    assert!(rocket_heat.can_fire());
    assert!(rocket_heat.heat_01 < 0.01);

    // 4. Predictive lead helper aims ahead of a moving target and flags clamped coax shots.
    let lead = runner.compute_seat_turret_lead(
        VehicleSeatRole::Gunner,
        [1200.0, 0.0, 120.0],
        [0.0, 500.0, 0.0],
    );
    assert!(lead.aim_point[1] > 0.0, "gunner lead should aim ahead in +Y: {lead:?}");
    assert!(lead.time_of_flight_sec > 0.0);
    assert!(!lead.was_clamped);

    let coax_behind = turret_lead_solution(
        [0.0, 0.0, 80.0],
        [-1000.0, 0.0, 80.0],
        [0.0, 0.0, 0.0],
        5200.0,
        0.0,
        coax,
        2.5,
    );
    assert!(coax_behind.was_clamped, "rear target must clamp driver coax mount");
}

#[test]
fn roadkill_splatter_scaling_and_chassis_damage_states() {
    // 1. Below speed threshold produces no impact.
    let gentle = evaluate_roadkill_splatter(
        VehicleChassisKind::LightRunner,
        10,
        [RAM_IMPACT_MIN_SPEED_UU as f64 - 20.0, 0.0, 0.0],
        0.0,
        [120.0, 0.0, 0.0],
        RAM_IMPACT_MIN_SPEED_UU,
    );
    assert!(!gentle.triggered);
    assert!(!gentle.splatter);
    assert_eq!(gentle.damage, 0.0);
    assert_eq!(gentle.knockback_impulse_uu, [0.0, 0.0, 0.0]);

    // 2. Moderate speed triggers normal ram without bonus splatter flag.
    let mid_ram = evaluate_roadkill_splatter(
        VehicleChassisKind::LightRunner,
        10,
        [600.0, 0.0, 0.0],
        0.0,
        [100.0, 0.0, 0.0],
        RAM_IMPACT_MIN_SPEED_UU,
    );
    assert!(mid_ram.triggered);
    assert!(!mid_ram.splatter);
    assert!(mid_ram.damage > 0.0);

    // 3. High-speed roadkill triggers splatter bonus with higher damage, lift, hitstop & shake.
    let runner_splat = evaluate_roadkill_splatter(
        VehicleChassisKind::LightRunner,
        10,
        [ROADKILL_SPLATTER_SPEED_THRESHOLD_UU as f64 + 350.0, 0.0, 0.0],
        0.0,
        [100.0, 0.0, 0.0],
        RAM_IMPACT_MIN_SPEED_UU,
    );
    assert!(runner_splat.triggered);
    assert!(runner_splat.splatter);
    assert!(runner_splat.damage > mid_ram.damage * 2.0);
    assert!(runner_splat.knockback_impulse_uu[2] > mid_ram.knockback_impulse_uu[2]);
    assert!(runner_splat.hitstop_sec > mid_ram.hitstop_sec);
    assert!(runner_splat.camera_shake_01 > mid_ram.camera_shake_01);

    let tech_splat = evaluate_roadkill_splatter(
        VehicleChassisKind::BanditTechnical,
        10,
        [ROADKILL_SPLATTER_SPEED_THRESHOLD_UU as f64 + 350.0, 0.0, 0.0],
        0.0,
        [100.0, 0.0, 0.0],
        RAM_IMPACT_MIN_SPEED_UU,
    );
    assert!(tech_splat.damage > runner_splat.damage);

    // 4. Chassis damage states strictly match Healthy / Smoking <= 50% / Burning <= 20% / CriticalEject.
    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(1.0, false),
        VehicleChassisDamageState::Healthy
    );
    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(CHASSIS_SMOKING_THRESHOLD + 0.01, false),
        VehicleChassisDamageState::Healthy
    );
    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(CHASSIS_SMOKING_THRESHOLD, false),
        VehicleChassisDamageState::Smoking
    );
    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(CHASSIS_BURNING_THRESHOLD + 0.01, false),
        VehicleChassisDamageState::Smoking
    );
    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(CHASSIS_BURNING_THRESHOLD, false),
        VehicleChassisDamageState::Burning
    );
    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(CHASSIS_CRITICAL_EJECT_THRESHOLD, false),
        VehicleChassisDamageState::CriticalEject
    );
    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(0.80, true),
        VehicleChassisDamageState::CriticalEject
    );
    assert!(VehicleChassisDamageState::CriticalEject.should_warn_eject());
    assert!(!VehicleChassisDamageState::Smoking.should_warn_eject());

    // Unified VehicleInstance telemetry check.
    let mut veh = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        8,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(veh.enter_driver());
    veh.velocity = [1200.0, 0.0, 0.0];
    veh.speed_uu = 1200.0;
    assert!(veh.evaluate_roadkill_splatter_against([90.0, 0.0, 20.0], RAM_IMPACT_MIN_SPEED_UU).splatter);
    let _ = veh.apply_damage(veh.max_health * 0.85); // 15% HP -> Burning
    let snap = veh.build_chassis_telemetry(
        VehicleSuspensionTelemetry::default(),
        VehicleDriftTelemetry::default(),
        VehicleBoostFeel::default(),
    );
    assert_eq!(snap.damage_state, VehicleChassisDamageState::Burning);
    assert!(snap.smoke_intensity_01 > 0.5);
    assert!(snap.fire_intensity_01 > 0.0);
    assert_eq!(snap.active_seat, Some(VehicleSeatRole::Driver));
}

#[test]
fn nan_inf_negative_and_zero_dt_safety_across_all_wave21_helpers() {
    let mut susp = VehicleSuspensionState::new();
    let s = susp.step_with_feel(
        VehicleSuspensionFeelInput {
            longitudinal_accel_uu_s2: f64::NAN,
            lateral_accel_uu_s2: f64::INFINITY,
            ground_normal: Some([f64::NAN, f64::NEG_INFINITY, 0.0]),
            yaw_rad: f64::NAN,
            landing_impact_speed_uu_s: f64::INFINITY,
            wheel_ground_offsets_uu: [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -9999.0],
        },
        VehicleChassisKind::LightRunner,
        0.0,
    );
    assert!(s.wheel_compression_uu.iter().all(|v| v.is_finite()));
    assert!(s.body_pitch_rad.is_finite() && s.body_roll_rad.is_finite());
    assert!(s.terrain_pitch_rad.is_finite() && s.terrain_roll_rad.is_finite());
    assert!(s.landing_shock_01.is_finite());

    let mut drift = VehicleDriftState::with_surface(VehicleSurfaceGrip::Ice);
    drift.slip_angle_rad = f64::NAN;
    drift.skid_intensity_01 = f32::INFINITY;
    drift.lateral_traction = f64::NEG_INFINITY;
    let d = drift.step(f64::NAN, f64::INFINITY, f32::NAN, true, VehicleChassisKind::LightRunner, -0.1);
    assert!(d.slip_angle_rad.is_finite() && d.skid_intensity_01.is_finite() && d.lateral_traction.is_finite());

    let mut boost = VehicleBoostFeelState::new();
    boost.fov_kick_deg = f32::NAN;
    boost.camera_lag_offset_uu = f64::INFINITY;
    boost.flame_intensity_01 = f32::NEG_INFINITY;
    let b = boost.step(true, f32::NAN, f32::INFINITY, 0.0, &VehicleBoostFeelConfig::default());
    assert!(b.fov_kick_deg.is_finite() && b.fov_kick_deg >= 0.0 && b.fov_kick_deg <= 14.0);
    assert!(b.camera_lag_offset_uu.is_finite());
    assert!(b.flame_intensity_01.is_finite() && b.exhaust_trail_length_uu.is_finite());

    let mut seat = VehicleSeatSwitchState::new(VehicleSeatRole::Driver);
    seat.cooldown_remaining_sec = f32::NAN;
    seat.transition_progress_01 = f32::INFINITY;
    seat.step(0.05);
    assert!(seat.cooldown_remaining_sec.is_finite() && seat.transition_progress_01.is_finite());

    let mut heat = VehicleTurretHeatState::for_turret(VehicleTurretKind::MachineGun);
    heat.heat_01 = f32::NAN;
    heat.step(0.05);
    assert!(heat.heat_01.is_finite());

    let lead = turret_lead_solution(
        [f64::NAN; 3],
        [f64::INFINITY; 3],
        [f64::NEG_INFINITY; 3],
        f64::NAN,
        f64::NAN,
        VehicleTurretElevationLimits::for_seat(VehicleChassisKind::LightRunner, VehicleSeatRole::Driver),
        f64::NAN,
    );
    assert!(lead.aim_point.iter().all(|v| v.is_finite()));
    assert!(lead.aim_yaw_rad.is_finite() && lead.aim_pitch_rad.is_finite() && lead.time_of_flight_sec.is_finite());

    let rk = evaluate_roadkill_splatter(
        VehicleChassisKind::BanditTechnical,
        255,
        [f64::NAN, f64::INFINITY, f64::NEG_INFINITY],
        f64::NAN,
        [f64::NAN; 3],
        f32::NAN,
    );
    assert!(!rk.triggered);
    assert!(rk.damage.is_finite() && rk.knockback_impulse_uu.iter().all(|v| v.is_finite()));

    assert_eq!(
        VehicleChassisDamageState::from_health_fraction(f32::NAN, false),
        VehicleChassisDamageState::CriticalEject
    );
}
