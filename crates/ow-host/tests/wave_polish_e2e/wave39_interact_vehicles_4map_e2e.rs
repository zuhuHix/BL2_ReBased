//! Wave 39: First-hour interaction prompt disambiguation & Catch-A-Ride Outrunner / Bandit Technical
//! vehicle physics hardening (pure-CPU synthetic CI suite; zero `wgpu`, zero raw trig, zero N6 formatters).
//!
//! AI-assisted (Antigravity / Gemini Helium). Lane `lane/swarm-w39-interact-vehicles`.
//!
//! All interact priority weights, range/cone constants, boost/turret/ram/roadkill thresholds, and
//! safe-exit probes tested here are **UNVERIFIED** clean-room host stand-ins pending live bl-sdk confirmation.

use ow_assets::movement::Brush;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_host::interact::{
    InteractActionability, InteractArbiterConfig, InteractCandidate, InteractCandidateKind,
    InteractFocusCache, InteractFocusUpdate, InteractHoldHint, InteractPromptArbiter,
    InteractPromptMode, InteractTargetCandidate, LootContainerOpenState, pick_best_interact_target,
    select_best_interact_target,
};
use ow_host::movement::collide::CollisionWorld;
use ow_host::vehicles::{
    COOKED_COAX_AIM_LIMIT_RAD, COOKED_RUNNER_TURRET_MAX_PITCH_RAD,
    COOKED_RUNNER_TURRET_MIN_PITCH_RAD, MAX_VEHICLE_PLANAR_SPEED_UU, RAM_IMPACT_MIN_SPEED_UU,
    ROADKILL_SPLATTER_SPEED_THRESHOLD_UU,
    VehicleBoostFeelConfig, VehicleBoostFeelState, VehicleChassisKind, VehicleControlInput,
    VehicleDamageStage, VehicleExitSide, VehicleInstance, VehicleRamTarget, VehicleSeatRole,
    VehicleTurretElevationLimits, VehicleTurretKind, evaluate_roadkill_splatter,
};

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Result<Brush, String> {
    let pts = [
        [lo[0], lo[1], lo[2]],
        [hi[0], lo[1], lo[2]],
        [hi[0], hi[1], lo[2]],
        [lo[0], hi[1], lo[2]],
        [lo[0], lo[1], hi[2]],
        [hi[0], lo[1], hi[2]],
        [hi[0], hi[1], hi[2]],
        [lo[0], hi[1], hi[2]],
    ];
    Brush::from_hull(&pts, &[], source).map_err(|e| format!("synthetic box brush failed: {e}"))
}

#[test]
fn sanctuary_overlap_disambiguates_vendor_quickchange_fasttravel_chest_and_loot() {
    let eye = [0.0_f32, 0.0, 64.0];
    let cfg = InteractArbiterConfig::default();

    let vendor = InteractCandidate::new(10, InteractCandidateKind::Vendor, [150.0, -32.0, 64.0])
        .with_subject_label("Marcus Munitions");
    let quick_change =
        InteractCandidate::new(20, InteractCandidateKind::QuickChange, [150.0, 0.0, 64.0])
            .with_subject_label("Quick-Change");
    let fast_travel =
        InteractCandidate::new(30, InteractCandidateKind::FastTravel, [150.0, 32.0, 64.0])
            .with_subject_label("Fast Travel");
    let chest =
        InteractCandidate::new(40, InteractCandidateKind::LootContainer, [150.0, 62.0, 64.0])
            .with_subject_label("Weapon Chest");
    let loot = InteractCandidate::new(50, InteractCandidateKind::LootPickup, [150.0, -62.0, 64.0])
        .with_subject_label("Pistol")
        .with_secondary_hold(InteractHoldHint::equip_weapon());
    let cluster = [vendor, quick_change, fast_travel, chest, loot];

    // Direct reticle aim selects each Sanctuary interactable cleanly.
    let targets = [
        ([150.0_f32, -32.0, 0.0], 10_u64, InteractCandidateKind::Vendor),
        ([150.0, 0.0, 0.0], 20, InteractCandidateKind::QuickChange),
        ([150.0, 32.0, 0.0], 30, InteractCandidateKind::FastTravel),
        ([150.0, 62.0, 0.0], 40, InteractCandidateKind::LootContainer),
        ([150.0, -62.0, 0.0], 50, InteractCandidateKind::LootPickup),
    ];
    for (dir, expected_id, expected_kind) in targets {
        let sel_opt = select_best_interact_target(eye, dir, &cluster, &cfg);
        assert!(sel_opt.is_some(), "expected interact target {expected_id} to be selected");
        if let Some(sel) = sel_opt {
            assert_eq!(sel.id, expected_id);
            assert_eq!(sel.kind, expected_kind);
            assert!(sel.score.is_finite());
            assert!(sel.aim_dot.is_finite());
            assert!(sel.cone_angle_rad.is_finite());
            if expected_id == 50 {
                assert!(matches!(sel.prompt_mode, InteractPromptMode::TapOrHold { .. }));
            }
        }
    }

    // Exact co-located overlap obeys deterministic UNVERIFIED priority tie-break:
    // FastTravel / QuickChange (0.025) > Vendor (0.02) > LootContainer (0.01) > LootPickup (0.0).
    let colocated = [
        InteractCandidate::new(500, InteractCandidateKind::LootPickup, [150.0, 0.0, 64.0]),
        InteractCandidate::new(400, InteractCandidateKind::LootContainer, [150.0, 0.0, 64.0]),
        InteractCandidate::new(300, InteractCandidateKind::Vendor, [150.0, 0.0, 64.0]),
        InteractCandidate::new(200, InteractCandidateKind::FastTravel, [150.0, 0.0, 64.0]),
    ];
    let winner_opt = select_best_interact_target(eye, [1.0, 0.0, 0.0], &colocated, &cfg);
    assert!(winner_opt.is_some(), "expected colocated Sanctuary winner");
    if let Some(winner) = winner_opt {
        assert_eq!(winner.id, 200);
        assert_eq!(winner.kind, InteractCandidateKind::FastTravel);
    }

    // Stateful arbiter hysteresis keeps focus across a slight boundary nudge, yet yields cleanly
    // when the player deliberately turns onto the neighboring station.
    let mut arbiter = InteractPromptArbiter::with_config(cfg);
    let pair = [
        InteractCandidate::new(1, InteractCandidateKind::Vendor, [150.0, -14.0, 64.0]),
        InteractCandidate::new(2, InteractCandidateKind::QuickChange, [150.0, 14.0, 64.0]),
    ];
    let first = arbiter.select(eye, [150.0, -14.0, 0.0], &pair);
    assert_eq!(first.as_ref().map(|r| r.id), Some(1));
    let slight = arbiter.select(eye, [150.0, 2.0, 0.0], &pair);
    assert_eq!(slight.as_ref().map(|r| r.id), Some(1));
    assert_eq!(slight.as_ref().map(|r| r.retained_via_hysteresis), Some(true));
    let deliberate = arbiter.select(eye, [150.0, 14.0, 0.0], &pair);
    assert_eq!(deliberate.as_ref().map(|r| r.id), Some(2));
}

#[test]
fn southernshelf_npc_talk_vs_fur_sample_and_open_chest_perched_loot() {
    let eye = [0.0_f32, 0.0, 64.0];
    let cfg = InteractArbiterConfig::default();

    // Exact co-located NPC vs fur-sample loot pickup: NpcTalk wins tie-break (0.03 vs 0.0).
    let colocated = [
        InteractCandidate::new(90, InteractCandidateKind::LootPickup, [140.0, 0.0, 64.0])
            .with_subject_label("Bullymong Fur"),
        InteractCandidate::new(10, InteractCandidateKind::NpcTalk, [140.0, 0.0, 64.0])
            .with_subject_label("Sir Hammerlock"),
    ];
    let npc_win_opt = select_best_interact_target(eye, [1.0, 0.0, 0.0], &colocated, &cfg);
    assert!(npc_win_opt.is_some(), "expected NpcTalk to win colocated overlap");
    if let Some(npc_win) = npc_win_opt {
        assert_eq!(npc_win.id, 10);
        assert_eq!(npc_win.kind, InteractCandidateKind::NpcTalk);
    }

    // Direct aim at an offset fur sample cleanly overrides the NPC tie-break bias.
    let offset = [
        InteractCandidate::new(10, InteractCandidateKind::NpcTalk, [140.0, -35.0, 64.0]),
        InteractCandidate::new(90, InteractCandidateKind::LootPickup, [140.0, 35.0, 64.0]),
    ];
    let fur_win_opt = select_best_interact_target(eye, [140.0, 35.0, 0.0], &offset, &cfg);
    assert!(fur_win_opt.is_some(), "expected direct aim to select fur sample");
    if let Some(fur_win) = fur_win_opt {
        assert_eq!(fur_win.id, 90);
        assert_eq!(fur_win.kind, InteractCandidateKind::LootPickup);
    }

    // Open loot chest must never steal [E] focus from perched weapon loot inside its tray.
    let open_chest =
        InteractTargetCandidate::new(100, InteractCandidateKind::LootContainer, [140.0, 0.0, 64.0])
            .with_container_open_state(LootContainerOpenState::Open);
    let perched_gun =
        InteractTargetCandidate::new(101, InteractCandidateKind::LootPickup, [140.0, 2.0, 64.0])
            .with_actionability(InteractActionability::High)
            .with_perched_in_container(true)
            .with_equippable_gear(true);
    let closed_chest =
        InteractTargetCandidate::new(102, InteractCandidateKind::LootContainer, [140.0, 18.0, 64.0])
            .with_container_open_state(LootContainerOpenState::Closed);

    let pick_opt = pick_best_interact_target(
        eye,
        [1.0, 0.0, 0.0],
        &[open_chest, perched_gun, closed_chest],
        &cfg,
        None,
    );
    assert!(pick_opt.is_some(), "expected perched loot pick");
    if let Some(pick) = pick_opt {
        assert_eq!(pick.scored.id, 101);
        assert!(pick.scored.total_score.is_finite());
    }
}

#[test]
fn ice_p_catch_a_ride_order_independence_focus_cache_and_non_finite_safety() {
    let eye = [0.0_f32, 0.0, 64.0];
    let mut cfg = InteractArbiterConfig::default();

    // Catch-A-Ride console beats co-located VehicleEnter and ground loot cleanly.
    let a = InteractCandidate::new(30, InteractCandidateKind::CatchARide, [180.0, 0.0, 64.0])
        .with_subject_label("Catch-A-Ride");
    let b = InteractCandidate::new(20, InteractCandidateKind::VehicleEnter, [180.0, 0.0, 64.0]);
    let c = InteractCandidate::new(10, InteractCandidateKind::LootPickup, [180.0, 0.0, 64.0]);
    let perms = [
        [a.clone(), b.clone(), c.clone()],
        [a.clone(), c.clone(), b.clone()],
        [b.clone(), a.clone(), c.clone()],
        [b.clone(), c.clone(), a.clone()],
        [c.clone(), a.clone(), b.clone()],
        [c, b, a],
    ];
    for perm in &perms {
        let sel_opt = select_best_interact_target(eye, [1.0, 0.0, 0.0], perm, &cfg);
        assert!(sel_opt.is_some(), "expected Catch-A-Ride winner across all permutations");
        if let Some(sel) = sel_opt {
            assert_eq!(sel.id, 30);
            assert_eq!(sel.kind, InteractCandidateKind::CatchARide);
        }
    }

    // Near-tied IDs with identical geometry must be strictly independent of slice order.
    let t1 = InteractCandidate::new(11, InteractCandidateKind::CatchARide, [180.0, 0.0, 64.0]);
    let t2 = InteractCandidate::new(22, InteractCandidateKind::CatchARide, [180.0, 0.0, 64.0]);
    let t3 = InteractCandidate::new(33, InteractCandidateKind::CatchARide, [180.0, 0.0, 64.0]);
    let w_fwd = select_best_interact_target(eye, [1.0, 0.0, 0.0], &[t1.clone(), t2.clone(), t3.clone()], &cfg);
    let w_rev = select_best_interact_target(eye, [1.0, 0.0, 0.0], &[t3, t2, t1], &cfg);
    assert_eq!(w_fwd.as_ref().map(|w| w.id), Some(11));
    assert_eq!(w_rev.as_ref().map(|w| w.id), Some(11));

    // Non-finite eye/forward and poisoned candidate geometry must never panic or poison output.
    let bad_cands = [
        InteractCandidate::new(1, InteractCandidateKind::Vendor, [f32::NAN, 0.0, 64.0]),
        InteractCandidate::new(2, InteractCandidateKind::Vendor, [100.0, 0.0, 64.0])
            .with_interact_radius(-5.0),
        InteractCandidate::new(3, InteractCandidateKind::Vendor, [100.0, 0.0, 64.0])
            .with_interact_radius(f32::INFINITY),
        InteractCandidate::new(4, InteractCandidateKind::Vendor, [100.0, 0.0, 64.0])
            .with_aim_height_offset(f32::NAN),
        InteractCandidate::new(5, InteractCandidateKind::Vendor, [100.0, 0.0, 64.0])
            .with_max_range(f32::INFINITY),
        InteractCandidate::new(6, InteractCandidateKind::Vendor, [100.0, 0.0, 64.0])
            .with_min_cone_dot(f32::NAN),
    ];
    let mut arbiter = InteractPromptArbiter::with_config(cfg);
    assert!(select_best_interact_target(eye, [1.0, 0.0, 0.0], &bad_cands, &cfg).is_none());
    assert!(arbiter.select(eye, [1.0, 0.0, 0.0], &bad_cands).is_none());
    assert!(select_best_interact_target([f32::NAN, 0.0, 64.0], [1.0, 0.0, 0.0], &bad_cands, &cfg).is_none());
    assert!(arbiter.select(eye, [0.0, 0.0, 0.0], &bad_cands).is_none());

    // Extreme global_max_range_uu must still produce finite results.
    cfg.global_max_range_uu = f32::MAX;
    let good = [InteractCandidate::new(77, InteractCandidateKind::CatchARide, [180.0, 0.0, 64.0])];
    if let Some(sel) = select_best_interact_target(eye, [1.0, 0.0, 0.0], &good, &cfg) {
        assert!(sel.distance_uu.is_finite());
        assert!(sel.score.is_finite());
        assert!(sel.cone_angle_rad.is_finite());
    }

    // InteractFocusCache rebuilds prompts only on target/revision changes.
    let mut cache = InteractFocusCache::new().with_candidate_capacity(8);
    cache.begin_frame();
    cache.push_candidate(InteractTargetCandidate::new(
        77,
        InteractCandidateKind::CatchARide,
        [180.0, 0.0, 64.0],
    ));
    let u1 = cache.resolve_focus_with_prompt(eye, [1.0, 0.0, 0.0], 1, |_pick, pri, sec, subj| {
        pri.push_str("[E] Catch-A-Ride");
        sec.clear();
        subj.push_str("Three Horns Divide");
    });
    assert!(matches!(u1, InteractFocusUpdate::Changed(_)));
    let mut prompt_calls = 0_usize;
    let u2 = cache.resolve_focus_with_prompt(eye, [1.0, 0.0, 0.0], 1, |_pick, _pri, _sec, _subj| {
        prompt_calls += 1;
    });
    assert_eq!(prompt_calls, 0, "prompt builder must not run on Unchanged frame");
    assert!(matches!(u2, InteractFocusUpdate::Unchanged(_)));
    assert_eq!(cache.prompt_rebuilds(), 1);
}

#[test]
fn outrunner_and_bandit_technical_drive_boost_recharge_and_nan_recovery() {
    for (chassis, turret) in [
        (VehicleChassisKind::LightRunner, VehicleTurretKind::RocketLauncher),
        (VehicleChassisKind::BanditTechnical, VehicleTurretKind::SawbladeLauncher),
    ] {
        let mut v =
            VehicleInstance::new_cooked_calibrated(chassis, turret, 0, 12, [0.0, 0.0, 0.0], 0.0);
        assert!(v.enter_driver());

        let normal_in = VehicleControlInput {
            throttle: 1.0,
            steer: 0.0,
            boost: false,
            handbrake: false,
            turret_yaw_rad: 0.0,
            turret_pitch_rad: 0.0,
            fire_turret: false,
        };
        for _ in 0..180 {
            v.step(normal_in, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        let cruise_speed = v.speed_uu;
        assert!(cruise_speed > 200.0);

        let boost_in = VehicleControlInput {
            boost: true,
            ..normal_in
        };
        for _ in 0..90 {
            v.step(boost_in, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        assert!(v.speed_uu > cruise_speed);
        assert!(v.boost_fuel < 1.0);

        // Drain boost completely and verify delayed recharge brings fuel back up.
        for _ in 0..360 {
            v.step(boost_in, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        let drained = v.boost_fuel;
        for _ in 0..420 {
            v.step(normal_in, Some(0.0), Some([0.0, 0.0, 1.0]), 1.0 / 60.0);
        }
        assert!(v.boost_fuel > drained);

        // Inject non-finite dt, controls, slope normal, and turret angles -> state stays finite.
        let toxic = VehicleControlInput {
            throttle: f32::NAN,
            steer: f32::INFINITY,
            boost: true,
            handbrake: false,
            turret_yaw_rad: f32::NAN,
            turret_pitch_rad: f32::NEG_INFINITY,
            fire_turret: true,
        };
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 999.0] {
            let rep = v.step(
                toxic,
                Some(f64::NAN),
                Some([f64::NAN, f64::INFINITY, 0.0]),
                bad_dt,
            );
            assert!(rep.ram_impulse_speed_uu.is_finite());
            assert!(v.position.iter().all(|c| c.is_finite()));
            assert!(v.velocity.iter().all(|c| c.is_finite()));
            assert!(v.yaw_rad.is_finite() && v.pitch_rad.is_finite() && v.roll_rad.is_finite());
            assert!(v.turret_yaw_rad.is_finite() && v.turret_pitch_rad.is_finite());
            assert!(v.speed_uu.is_finite() && v.boost_fuel.is_finite());
        }
    }

    // Corrupted public fields on VehicleBoostFeelState must still produce a finite snapshot.
    let mut feel = VehicleBoostFeelState::default();
    feel.curve.fuel = f32::NAN;
    feel.curve.cooldown_remaining_sec = f32::INFINITY;
    feel.fov_kick_deg = f32::NAN;
    feel.camera_lag_offset_uu = f64::INFINITY;
    feel.flame_intensity_01 = f32::NAN;
    feel.exhaust_heat_tint_01 = f32::NEG_INFINITY;
    let snap = feel.snapshot(f32::NAN, &VehicleBoostFeelConfig::default());
    assert!(snap.fuel_01.is_finite());
    assert!(snap.recharge_delay_remaining_sec.is_finite());
    assert!(snap.fov_kick_deg.is_finite());
    assert!(snap.camera_lag_offset_uu.is_finite());
    assert!(snap.flame_intensity_01.is_finite());
    assert!(snap.exhaust_trail_length_uu.is_finite());
    assert!(snap.exhaust_heat_tint_01.is_finite());
}

#[test]
fn turret_aim_clamp_slew_and_invalid_elevation_limits() {
    let mut runner = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        0,
        12,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner.enter_driver());

    // Driver coax gun stays clamped inside its limited forward arc.
    let (coax_y, coax_p) = runner.clamp_turret_aim_for_seat(VehicleSeatRole::Driver, 2.5, 1.5);
    assert!(coax_y.abs() <= COOKED_COAX_AIM_LIMIT_RAD + 1e-6);
    assert!(coax_p <= COOKED_COAX_AIM_LIMIT_RAD + 1e-6);

    // Gunner roof turret on Outrunner clamps pitch to cooked runner bounds; slew limits angular step.
    runner.turret_yaw_rad = 0.0;
    runner.turret_pitch_rad = 0.0;
    let (sy, sp) = runner.slew_turret_aim_toward(VehicleSeatRole::Gunner, 2.0, 2.0, 0.01);
    assert!(sy > 0.0 && sy < 2.0);
    assert!(sp > 0.0 && sp <= COOKED_RUNNER_TURRET_MAX_PITCH_RAD + 1e-6);
    let (_, min_p) = runner.clamp_turret_aim_for_seat(VehicleSeatRole::Gunner, 0.0, -2.0);
    assert!((min_p - COOKED_RUNNER_TURRET_MIN_PITCH_RAD).abs() <= 1e-6);

    // Bandit Technical gunner allows full generic pitch range.
    let tech = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::BanditTechnical,
        VehicleTurretKind::BarrelCatapult,
        0,
        12,
        [0.0, 0.0, 0.0],
        0.0,
    );
    let tech_limits =
        VehicleTurretElevationLimits::for_seat(VehicleChassisKind::BanditTechnical, VehicleSeatRole::Gunner);
    let (_, tech_max_p) = tech.clamp_turret_aim_for_seat(VehicleSeatRole::Gunner, 0.0, 2.0);
    let (_, tech_min_p) = tech.clamp_turret_aim_for_seat(VehicleSeatRole::Gunner, 0.0, -2.0);
    assert!((tech_max_p - tech_limits.max_pitch_rad).abs() <= 1e-6);
    assert!((tech_min_p - tech_limits.min_pitch_rad).abs() <= 1e-6);

    // Inverted or non-finite custom elevation limits must never panic.
    let inverted = VehicleTurretElevationLimits {
        min_pitch_rad: 0.8,
        max_pitch_rad: -0.4,
        yaw_half_cone_rad: Some(f64::NAN),
    };
    let (iy, ip) = inverted.clamp_aim(0.0, f64::NAN, 1.5);
    assert!(iy.is_finite() && ip.is_finite() && (-0.4..=0.8).contains(&ip));

    let nan_limits = VehicleTurretElevationLimits {
        min_pitch_rad: f64::NAN,
        max_pitch_rad: f64::INFINITY,
        yaw_half_cone_rad: None,
    };
    let (ny, np) = nan_limits.clamp_aim(0.0, 0.5, 0.25);
    assert!(ny.is_finite() && np.is_finite());
}

#[test]
fn ramming_roadkill_velocity_thresholds_and_extreme_bounds() {
    let mut tech = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::BanditTechnical,
        VehicleTurretKind::SawbladeLauncher,
        0,
        15,
        [0.0, 0.0, 0.0],
        0.0,
    );
    let target = VehicleRamTarget {
        target_id: 42,
        position: [40.0, 0.0, 10.0],
        radius_uu: 30.0,
    };

    // Below minimum ram speed produces no impact.
    tech.velocity = [RAM_IMPACT_MIN_SPEED_UU as f64 - 20.0, 0.0, 0.0];
    tech.speed_uu = RAM_IMPACT_MIN_SPEED_UU - 20.0;
    assert!(tech.evaluate_ramming_impacts(&[target]).is_empty());

    // Above splatter threshold triggers impact once and enforces per-target cooldown.
    let fast = (ROADKILL_SPLATTER_SPEED_THRESHOLD_UU + 200.0) as f64;
    tech.velocity = [fast, 0.0, 0.0];
    tech.speed_uu = fast as f32;
    let first = tech.evaluate_ramming_impacts(&[target]);
    assert_eq!(first.len(), 1);
    assert!(first[0].damage > 0.0 && first[0].damage.is_finite());
    assert!(tech.evaluate_ramming_impacts(&[target]).is_empty());

    // Target with f64::MAX radius far away must NOT falsely hit due to inf > inf.
    let bogus_far = VehicleRamTarget {
        target_id: 99,
        position: [1_000_000.0, 0.0, 10.0],
        radius_uu: f64::MAX,
    };
    assert!(tech.evaluate_ramming_impacts(&[bogus_far]).is_empty());

    // Extreme finite velocity must clamp cleanly to MAX_VEHICLE_PLANAR_SPEED_UU (never overflow to 0).
    let rk = evaluate_roadkill_splatter(
        VehicleChassisKind::BanditTechnical,
        15,
        [1e200, 1e200, 0.0],
        0.0,
        [1e200, 0.0, 0.0],
        RAM_IMPACT_MIN_SPEED_UU,
    );
    assert!(rk.triggered && rk.splatter);
    assert!((rk.impact_speed_uu_s - MAX_VEHICLE_PLANAR_SPEED_UU as f32).abs() <= 1.0);
    assert!(rk.damage.is_finite() && rk.damage > 0.0);
    assert!(rk.knockback_impulse_uu.iter().all(|c| c.is_finite()));

    // Non-finite target position in evaluate_roadkill_splatter_against yields default (no hit).
    let bad_rk = tech.evaluate_roadkill_splatter_against([f64::NAN, 0.0, 0.0], RAM_IMPACT_MIN_SPEED_UU);
    assert!(!bad_rk.triggered);
}

#[test]
fn cliff_wall_ceiling_collision_eject_clearance_and_wreck_detonation() -> Result<(), String> {
    // Floor under vehicle and to the right (+Y), wall blocking driver-side left (-Y),
    // and cliff drop behind (-X) with no floor.
    let floor = box_brush([-120.0, -300.0, -60.0], [500.0, 500.0, 0.0], 1)?;
    let left_wall = box_brush([-160.0, -240.0, 0.0], [160.0, -70.0, 260.0], 2)?;
    let world = CollisionWorld::new(vec![floor, left_wall]);

    let mut v = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        10,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(v.enter_driver());
    let exit = v.exit_driver_with_collision(Some(&world));
    assert!(exit.position.iter().all(|c| c.is_finite()));
    // Left side is walled off, so eject must pick a clear alternative (Right/Rear/Front/Roof).
    assert_ne!(exit.side, VehicleExitSide::Left);

    // Damage stages -> destruction -> single-shot detonation event & occupant penalty.
    assert!(v.enter_driver());
    v.configure_shield(100.0, 3.0, 25.0);
    assert_eq!(v.damage_stage(), VehicleDamageStage::Healthy);
    assert!(v.apply_damage_with_collision(100.0, 100.0, 50.0, Some(&world)).is_none());
    let max_hp = v.max_health;
    assert!(v.apply_damage_with_collision(max_hp * 0.35, 100.0, 50.0, Some(&world)).is_none());
    assert_eq!(v.damage_stage(), VehicleDamageStage::LightSmoke);
    assert!(v.apply_damage_with_collision(max_hp * 0.35, 100.0, 50.0, Some(&world)).is_none());
    assert_eq!(v.damage_stage(), VehicleDamageStage::HeavySmokeBurning);
    assert!(v.apply_damage_with_collision(max_hp * 0.15, 100.0, 50.0, Some(&world)).is_none());
    assert_eq!(v.damage_stage(), VehicleDamageStage::CriticalEjectWarning);

    let eject = v.apply_damage_with_collision(max_hp, 100.0, 50.0, Some(&world));
    assert!(eject.is_some(), "expected emergency eject outcome on lethal hit");
    if let Some(outcome) = eject {
        assert!(outcome.destroyed && outcome.occupant_ejected);
        assert!(outcome.safe_exit.position.iter().all(|c| c.is_finite()));
        assert!(outcome.occupant_penalty.is_some());
    }
    assert_eq!(v.damage_stage(), VehicleDamageStage::Destroyed);

    let events = v.drain_detonation_events();
    assert_eq!(events.len(), 1);
    assert!(events[0].safe_eject_pos.iter().all(|c| c.is_finite()));
    assert!(v.drain_detonation_events().is_empty());

    // Wrecked vehicle refuses re-entry, boost, ramming, and turret fire.
    assert!(!v.enter_driver());
    assert!(!v.boost_active);
    let target = VehicleRamTarget {
        target_id: 7,
        position: [10.0, 0.0, 0.0],
        radius_uu: 30.0,
    };
    assert!(v.evaluate_ramming_impacts(&[target]).is_empty());
    let wreck_step = v.step(
        VehicleControlInput {
            throttle: 1.0,
            steer: 1.0,
            boost: true,
            handbrake: false,
            turret_yaw_rad: 0.5,
            turret_pitch_rad: 0.2,
            fire_turret: true,
        },
        Some(0.0),
        Some([0.0, 0.0, 1.0]),
        1.0 / 60.0,
    );
    assert!(wreck_step.shots_fired.is_empty());
    assert!(!wreck_step.boost_active);

    // Corrupted max_health + health == NaN in apply_damage recovers cleanly to finite values.
    let mut corrupt = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::BanditTechnical,
        VehicleTurretKind::SawbladeLauncher,
        0,
        10,
        [0.0, 0.0, 0.0],
        0.0,
    );
    corrupt.max_health = f32::NAN;
    corrupt.health = f32::NAN;
    let _ = corrupt.apply_damage(10.0);
    assert!(corrupt.max_health.is_finite() && corrupt.max_health > 0.0);
    assert!(corrupt.health.is_finite());

    // Ensure low-ceiling roof fallback stays finite even when enclosed on all sides.
    let roof = box_brush([-300.0, -300.0, 140.0], [300.0, 300.0, 260.0], 3)?;
    let w_back = box_brush([-280.0, -300.0, 0.0], [-70.0, 300.0, 260.0], 4)?;
    let w_front = box_brush([70.0, -300.0, 0.0], [280.0, 300.0, 260.0], 5)?;
    let w_right = box_brush([-280.0, 70.0, 0.0], [280.0, 300.0, 260.0], 6)?;
    let w_left = box_brush([-280.0, -300.0, 0.0], [280.0, -70.0, 260.0], 7)?;
    let enclosed_floor = box_brush([-300.0, -300.0, -60.0], [300.0, 300.0, 0.0], 8)?;
    let enclosed = CollisionWorld::new(vec![enclosed_floor, roof, w_back, w_front, w_right, w_left]);
    let mut boxed = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        10,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(boxed.enter_driver());
    let boxed_exit = boxed.exit_driver_with_collision(Some(&enclosed));
    assert!(boxed_exit.position.iter().all(|c| c.is_finite()));
    assert!(boxed_exit.used_roof_fallback);

    // Quick sanity check that ow_core::num helpers behave as expected in this crate test.
    let unit = sqrt_f64(cos_f64(0.4) * cos_f64(0.4) + sin_f64(0.4) * sin_f64(0.4));
    assert!((unit - 1.0).abs() <= 1e-12);
    Ok(())
}
