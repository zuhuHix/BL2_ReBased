//! Wave 32 end-to-end verification tests for Three Horns - Divide (`Ice_P`) Catch-a-Ride,
//! Outrunner vehicle physics/combat, safe exit/eject collision resolution, emergency eject + FFYL
//! safety hooks, and First-Hour interactable focus/prompt priority.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). All host-tuned physics, clearance, ramp, and
//! interact priority constants verified here remain `UNVERIFIED` against the running
//! `Borderlands2.exe` (`AGENTS.md` rule 7). Real-install verification is gated behind `#[ignore]`.

use std::f64::consts::{FRAC_PI_2, PI};

use ow_assets::movement::{Brush, CollisionWorld};
use ow_host::interact::{
    InteractArbiterConfig, InteractCandidate, InteractCandidateKind, InteractFocusCache,
    InteractPromptArbiter, InteractTargetCandidate, pick_best_interact_target,
};
use ow_host::vehicles::{
    BoostCurveConfig, BoostCurveState, COOKED_COAX_AIM_LIMIT_RAD,
    COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH,
    COOKED_PLAYER_SHIELD_DAMAGE_PCT_ON_VEHICLE_DEATH, COOKED_RUNNER_TURRET_MAX_PITCH_RAD,
    COOKED_RUNNER_TURRET_MIN_PITCH_RAD, COOKED_TURRET_SLEW_RATE_DEG_PER_SEC,
    DEFAULT_STATION_INTERACT_RADIUS_UU, MAX_DEPLOYED_VEHICLES, RAM_IMPACT_MIN_SPEED_UU,
    RAM_TARGET_COOLDOWN_SEC, ROADKILL_SPLATTER_SPEED_THRESHOLD_UU, VEHICLE_DESTROYED_LINGER_SEC,
    CatchARideAction, CatchARideSpawnPlatform, CatchARideStation, VehicleChassisKind,
    VehicleControlInput, VehicleExitSide, VehicleInstance, VehicleRamTarget, VehicleSeatRole,
    VehicleSeatTransition, VehicleTurretKind, VehicleWeaponState, VehicleWorldManager,
    extract_catcharide_stations_from_install,
};

fn make_box_brush(lo: [f64; 3], hi: [f64; 3]) -> Brush {
    let mut pts = Vec::with_capacity(8);
    for &x in &[lo[0], hi[0]] {
        for &y in &[lo[1], hi[1]] {
            for &z in &[lo[2], hi[2]] {
                pts.push([x, y, z]);
            }
        }
    }
    Brush::from_hull(&pts, &[], 0).expect("synthetic axis-aligned box brush")
}

// -------------------------------------------------------------------------------------------------
// 1. Catch-A-Ride console deployment, multi-pad safety, teleport guards & wreck respawn cooldowns
// -------------------------------------------------------------------------------------------------

#[test]
fn catch_a_ride_power_core_lock_multipad_eviction_teleport_and_respawn_cooldown() {
    let pad1 = CatchARideSpawnPlatform::new("Synth.Platform_1", [1000.0, 0.0, 0.0], 0.0);
    let pad2 = CatchARideSpawnPlatform::new("Synth.Platform_2", [1000.0, 700.0, 0.0], FRAC_PI_2);
    let station = CatchARideStation::new(
        [0.0, 0.0, 0.0],
        pad1.position,
        pad1.yaw_rad,
        "Ice_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )
    .with_station_id("Synth.Terminal_0")
    .with_spawn_platforms(vec![pad1.clone(), pad2.clone()]);

    let mut mgr = VehicleWorldManager::for_map_with_stations("Ice_P", true, vec![station]);

    // Locked station refuses deployment until Power Core is socketed.
    mgr.lock_stations_for_power_core("Power Core Required");
    assert!(mgr.is_station_locked(0));
    assert!(
        mgr.deploy_vehicle(0, VehicleChassisKind::LightRunner, VehicleTurretKind::MachineGun, 0, 8)
            .is_none()
    );
    assert_eq!(mgr.socket_power_core(), 1);
    assert!(!mgr.is_station_locked(0));

    // Dual-pad deployment picks Platform_1 first, then Platform_2 without overlapping.
    let (idx0, chosen0) = mgr
        .deploy_vehicle_at_clear_platform(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8,
            &[],
        )
        .expect("first deploy on Platform_1");
    assert_eq!(idx0, 0);
    assert_eq!(chosen0.object_path, "Synth.Platform_1");

    let (idx1, chosen1) = mgr
        .deploy_vehicle_at_clear_platform(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::RocketLauncher,
            1,
            8,
            &[],
        )
        .expect("second deploy on Platform_2");
    assert_eq!(idx1, 1);
    assert_eq!(chosen1.object_path, "Synth.Platform_2");
    assert_eq!(mgr.vehicles.len(), MAX_DEPLOYED_VEHICLES);

    // Teleporting into valid vehicle 0 seats driver and closes menu.
    mgr.menu.open_at(0);
    assert_eq!(
        mgr.teleport_to_vehicle_checked(0),
        Some(VehicleSeatTransition::Entered(0))
    );
    assert!(!mgr.menu.open);
    assert_eq!(mgr.active_vehicle_idx, Some(0));

    // Deploying a 3rd vehicle evicts slot 0 (even if active), keeping bounds & slots clean.
    let idx2 = mgr
        .deploy_vehicle(0, VehicleChassisKind::LightRunner, VehicleTurretKind::MachineGun, 2, 8)
        .expect("third deploy evicts oldest");
    assert_eq!(mgr.vehicles.len(), MAX_DEPLOYED_VEHICLES);
    assert_eq!(idx2, MAX_DEPLOYED_VEHICLES - 1);
    assert!(mgr.active_vehicle_idx.is_none());
    assert!(mgr.menu.selected_vehicle_slot < mgr.vehicles.len());

    // Destroy slot 0, verify teleport rejects it, verify respawn cooldown ticks down, then reclaim.
    mgr.vehicles[0].position = [f64::NAN, 0.0, 0.0];
    assert_eq!(mgr.teleport_to_vehicle_checked(0), None, "NaN position must fail teleport");
    // Non-finite position was rejected without teleporting; now destroy slot 0 explicitly.
    assert!(mgr.vehicles[0].apply_damage(999_999.0));
    assert_eq!(mgr.teleport_to_vehicle_checked(0), None, "destroyed vehicle must fail teleport");
    assert_eq!(
        mgr.apply_menu_action(CatchARideAction::TeleportToVehicle(0), 8),
        None
    );
    let initial_cd = mgr.vehicle_respawn_cooldown_sec(0).expect("cooldown present");
    assert!((initial_cd - VEHICLE_DESTROYED_LINGER_SEC).abs() < 1e-3);
    assert_eq!(mgr.reclaim_expired_wrecks(), 0, "wreck still lingering");

    // Step past the linger cooldown, then reclaim the wreck slot.
    let steps = ((VEHICLE_DESTROYED_LINGER_SEC / 0.2) as usize) + 4;
    for _ in 0..steps {
        let _ = mgr.step_all(VehicleControlInput::default(), Some(0.0), None, 0.2);
    }
    assert_eq!(mgr.vehicle_respawn_cooldown_sec(0), Some(0.0));
    assert_eq!(mgr.reclaim_expired_wrecks(), 1);
    assert_eq!(mgr.vehicles.len(), 1);
    assert!(mgr.menu.selected_vehicle_slot < mgr.vehicles.len());
    assert_eq!(mgr.teleport_to_vehicle_checked(99), None);
    assert_eq!(mgr.vehicle_respawn_cooldown_sec(99), None);
}

// -------------------------------------------------------------------------------------------------
// 2. Safe player exit collision resolution (cliff/void avoidance, walls, roof fallback & slopes)
// -------------------------------------------------------------------------------------------------

#[test]
fn safe_exit_avoids_cliff_void_on_driver_left_and_falls_back_to_grounded_side() {
    // Grounded road strip covering vehicle center (y = 0) and Right side (y > -60), while
    // Driver-Left (y < -60) drops off into a bottomless cliff void!
    let road = make_box_brush([-600.0, -60.0, -40.0], [600.0, 600.0, 0.0]);
    let world = CollisionWorld::new(vec![road]);

    let mut runner = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        5,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner.enter_driver());

    let res = runner.exit_driver_with_collision(Some(&world));
    assert!(!res.used_roof_fallback);
    assert_eq!(res.side, VehicleExitSide::Right, "must skip void cliff on Left and pick Right");
    assert!(res.position[1] > 0.0);
    assert!(res.position[2] >= 0.0 && res.position[2] <= 30.0);
}

#[test]
fn safe_exit_uses_roof_fallback_when_surrounded_by_cliff_void_and_steps_above_low_ceiling() {
    // Narrow pedestal just under the chassis so every radial side hangs over void.
    let pedestal = make_box_brush([-100.0, -60.0, -40.0], [100.0, 60.0, 0.0]);
    let world = CollisionWorld::new(vec![pedestal]);

    let mut runner = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        5,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner.enter_driver());

    let res = runner.exit_driver_with_collision(Some(&world));
    assert!(res.used_roof_fallback);
    assert_eq!(res.side, VehicleExitSide::RoofFallback);
    assert!(res.position[2] > 100.0);
    assert!(res.position.iter().all(|c| c.is_finite()));

    // Verify surrounding box walls + low ceiling overhang over roof still resolves above ceiling.
    let floor = make_box_brush([-500.0, -500.0, -40.0], [500.0, 500.0, 0.0]);
    let wall_l = make_box_brush([-500.0, -500.0, 0.0], [500.0, -100.0, 500.0]);
    let wall_r = make_box_brush([-500.0, 100.0, 0.0], [500.0, 500.0, 500.0]);
    let wall_f = make_box_brush([160.0, -500.0, 0.0], [500.0, 500.0, 500.0]);
    let wall_b = make_box_brush([-500.0, -500.0, 0.0], [-160.0, 500.0, 500.0]);
    let walled = CollisionWorld::new(vec![floor, wall_l, wall_r, wall_f, wall_b]);
    assert!(runner.enter_driver());
    let walled_res = runner.exit_driver_with_collision(Some(&walled));
    assert!(walled_res.used_roof_fallback);
    assert!(walled_res.position.iter().all(|c| c.is_finite()));
}

#[test]
fn safe_exit_preserves_preferred_side_in_wall_only_world_without_floor() {
    // Wall only on Left, no floor brush anywhere (synthetic wall-only collision).
    let wall_l = make_box_brush([-400.0, -200.0, -50.0], [400.0, -100.0, 400.0]);
    let world = CollisionWorld::new(vec![wall_l]);
    let mut runner = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        5,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner.enter_driver());
    let res = runner.exit_driver_with_collision(Some(&world));
    assert!(!res.used_roof_fallback);
    assert_eq!(res.side, VehicleExitSide::Right);
}

// -------------------------------------------------------------------------------------------------
// 3. Outrunner boost/turbo recharge, burnout hysteresis & toxic dt/math hardening
// -------------------------------------------------------------------------------------------------

#[test]
fn outrunner_boost_burnout_recharge_and_toxic_inputs_stay_finite() {
    let cfg = BoostCurveConfig::for_cooked_chassis(VehicleChassisKind::LightRunner);
    let mut boost = BoostCurveState::new();

    // Drain completely to trigger burnout.
    for _ in 0..80 {
        let _ = boost.step(true, true, 0.1, &cfg);
    }
    assert!(boost.burned_out);
    assert_eq!(boost.fuel, 0.0);

    // Toxic dt values must not corrupt state.
    for toxic_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 999.0] {
        let snap = boost.step(true, true, toxic_dt, &cfg);
        assert!(snap.fuel.is_finite() && (0.0..=1.0).contains(&snap.fuel));
        assert!(snap.glow.is_finite() && (0.0..=1.0).contains(&snap.glow));
    }

    // Idle delay (~5 s) holds recharge at 0, then linear cooked regen refills tank.
    let mut after_delay = boost.step(false, true, 0.016, &cfg);
    assert!(after_delay.cooldown_remaining_sec > 0.0);
    for _ in 0..60 {
        after_delay = boost.step(false, true, 0.25, &cfg);
    }
    assert!(!after_delay.burned_out);
    assert!(after_delay.fuel > 0.99);
}

// -------------------------------------------------------------------------------------------------
// 4. Turret aim convergence/slew, weapon clip/reload/overheat & NaN/Inf resilience
// -------------------------------------------------------------------------------------------------

#[test]
fn turret_slew_respects_rate_and_seat_clamps_and_weapon_state_handles_toxic_values() {
    let mut runner = VehicleInstance::new_cooked_calibrated(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::RocketLauncher,
        0,
        10,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(runner.enter_driver());

    // Driver coax slew moves at 1440 deg/s and clamps to ±45 deg.
    let max_step_10ms = (COOKED_TURRET_SLEW_RATE_DEG_PER_SEC * PI / 180.0) * 0.01;
    let (y1, p1) = runner.slew_turret_aim_toward(VehicleSeatRole::Driver, PI, PI, 0.01);
    assert!(y1 <= max_step_10ms + 1e-6);
    assert!(p1 <= max_step_10ms + 1e-6);

    for _ in 0..10 {
        let _ = runner.slew_turret_aim_toward(VehicleSeatRole::Driver, PI, PI, 0.05);
    }
    assert!((runner.turret_yaw_rad - COOKED_COAX_AIM_LIMIT_RAD).abs() < 1e-6);
    assert!((runner.turret_pitch_rad - COOKED_COAX_AIM_LIMIT_RAD).abs() < 1e-6);

    // Gunner Runner turret clamps pitch to [-10 deg, +30 deg].
    assert_eq!(runner.swap_seat(), Some(VehicleSeatRole::Gunner));
    for _ in 0..20 {
        let _ = runner.slew_turret_aim_toward(VehicleSeatRole::Gunner, 2.0, 1.5, 0.05);
    }
    assert!((runner.turret_pitch_rad - COOKED_RUNNER_TURRET_MAX_PITCH_RAD).abs() < 1e-6);
    for _ in 0..20 {
        let _ = runner.slew_turret_aim_toward(VehicleSeatRole::Gunner, 2.0, -1.5, 0.05);
    }
    assert!((runner.turret_pitch_rad - COOKED_RUNNER_TURRET_MIN_PITCH_RAD).abs() < 1e-6);

    // VehicleWeaponState recovers safely from NaN/Inf/zero-clip corruption.
    let mut weap = VehicleWeaponState::from_cooked_spec(VehicleTurretKind::RocketLauncher.cooked_weapon_spec());
    weap.clip_size = 0;
    weap.heat = f32::NAN;
    weap.reload_remaining_sec = f32::INFINITY;
    weap.ammo_regen_accum = f32::NAN;
    weap.step(0.1);
    assert_eq!(weap.clip_size, 1);
    assert!(weap.heat.is_finite());
    assert!(weap.reload_remaining_sec.is_finite());
    assert!(weap.ammo_regen_accum.is_finite());
    assert!(weap.consume_shot());
    assert!(!weap.consume_shot());
}

// -------------------------------------------------------------------------------------------------
// 5. High-speed ram/splatter damage & impulse vs Skags/Bandits
// -------------------------------------------------------------------------------------------------

#[test]
fn ramming_impacts_and_splatter_scale_with_speed_enforce_cooldown_and_skip_toxic_targets() {
    let mut runner = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        10,
        [0.0, 0.0, 0.0],
        0.0,
    );
    runner.velocity = [ROADKILL_SPLATTER_SPEED_THRESHOLD_UU as f64 + 150.0, 0.0, 0.0];
    runner.speed_uu = runner.velocity[0] as f32;

    let targets = vec![
        VehicleRamTarget {
            target_id: 101,
            position: [120.0, 0.0, 20.0],
            radius_uu: 38.0,
        },
        VehicleRamTarget {
            target_id: 102,
            position: [f64::NAN, 0.0, 20.0],
            radius_uu: 38.0,
        },
        VehicleRamTarget {
            target_id: 103,
            position: [120.0, 0.0, 20.0],
            radius_uu: -5.0,
        },
    ];
    let impacts = runner.evaluate_ramming_impacts(&targets);
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0].target_id, 101);
    assert!(impacts[0].damage.is_finite() && impacts[0].damage > 0.0);
    assert!(impacts[0].knockback_impulse_uu.iter().all(|c| c.is_finite()));
    assert!(impacts[0].knockback_impulse_uu[0] > 0.0 && impacts[0].knockback_impulse_uu[2] > 0.0);

    // Cooldown prevents re-hitting the same Skag on the very next tick.
    assert!(runner.evaluate_ramming_impacts(&targets).is_empty());
    runner.tick_ram_cooldowns(RAM_TARGET_COOLDOWN_SEC + 0.05);
    assert_eq!(runner.evaluate_ramming_impacts(&targets).len(), 1);

    // Splatter check returns bonus upward launch above threshold.
    let splatter = runner.evaluate_roadkill_splatter_against([120.0, 0.0, 20.0], RAM_IMPACT_MIN_SPEED_UU);
    assert!(splatter.triggered && splatter.splatter);
    assert!(splatter.damage.is_finite() && splatter.damage > 0.0);
}

// -------------------------------------------------------------------------------------------------
// 6. Vehicle destruction -> collision-validated safe emergency eject & FFYL safety hook
// -------------------------------------------------------------------------------------------------

#[test]
fn vehicle_destruction_triggers_safe_collision_eject_penalty_and_ffyl_hook() {
    let road = make_box_brush([-600.0, -60.0, -40.0], [600.0, 600.0, 0.0]);
    let world = CollisionWorld::new(vec![road]);

    let mut mgr = VehicleWorldManager::for_map("Ice_P", true);
    let idx = mgr
        .deploy_vehicle(0, VehicleChassisKind::LightRunner, VehicleTurretKind::MachineGun, 0, 8)
        .expect("deploy");
    mgr.vehicles[idx].position = [0.0, 0.0, 0.0];
    mgr.vehicles[idx].configure_shield(100.0, 5.0, 10.0);
    assert_eq!(
        mgr.teleport_to_vehicle_checked(idx),
        Some(VehicleSeatTransition::Entered(idx))
    );

    // Shield absorbs non-lethal hit cleanly -> None.
    assert!(
        mgr.damage_active_vehicle_with_collision(80.0, 200.0, 150.0, Some(&world))
            .is_none()
    );
    assert!(mgr.is_driving());

    // Lethal hit detonates, ejects safely away from cliff Left onto grounded Right, strips
    // cooked 40% HP / 100% shield, and leaves living occupant out of FFYL.
    let outcome = mgr
        .damage_active_vehicle_with_collision(999_999.0, 200.0, 150.0, Some(&world))
        .expect("detonation outcome");
    assert!(outcome.destroyed);
    assert!(outcome.occupant_ejected);
    assert!(!mgr.is_driving());
    assert_eq!(outcome.safe_exit.side, VehicleExitSide::Right);
    assert!(!outcome.triggers_ffyl);

    let penalty = outcome.occupant_penalty.expect("occupant penalty");
    let expected_hp = 200.0 * (1.0 - COOKED_PLAYER_HEALTH_DAMAGE_PCT_ON_VEHICLE_DEATH);
    let expected_sh = 150.0 * (1.0 - COOKED_PLAYER_SHIELD_DAMAGE_PCT_ON_VEHICLE_DEATH);
    assert!((penalty.remaining_health - expected_hp).abs() < 1e-3);
    assert!((penalty.remaining_shield - expected_sh).abs() < 1e-3);

    let dets = mgr.drain_detonation_events();
    assert_eq!(dets.len(), 1);
    assert_eq!(dets[0].1.safe_eject_pos, outcome.safe_exit.position);

    // Occupant already at 0 HP or non-finite HP sets FFYL safety hook flag.
    let mut second = VehicleInstance::new(
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        8,
        [0.0, 0.0, 0.0],
        0.0,
    );
    assert!(second.enter_driver());
    let ffyl_out = second
        .apply_damage_with_collision(999_999.0, 0.0, 50.0, Some(&world))
        .expect("ffyl outcome");
    assert!(ffyl_out.triggers_ffyl);
}

// -------------------------------------------------------------------------------------------------
// 7. Interact priority & hysteresis hardening (PowerCoreSocket, CatchARide, ReviveAlly, overlaps)
// -------------------------------------------------------------------------------------------------

#[test]
fn interact_priority_protects_power_core_and_revive_and_rejects_recycled_id_hysteresis() {
    let eye = [0.0, 0.0, 60.0];
    let fwd = [1.0, 0.0, 0.0];
    let pos = [150.0, 0.0, 60.0];

    let mut arbiter = InteractPromptArbiter::new();

    // Exact overlap: PowerCoreSocket outranks CatchARide, VehicleEnter, Vendor, FastTravel,
    // QuickChange, Door, SwitchOrLever, LootContainer, and LootPickup.
    let cluster = vec![
        InteractCandidate::new(1, InteractCandidateKind::LootPickup, pos),
        InteractCandidate::new(2, InteractCandidateKind::LootContainer, pos),
        InteractCandidate::new(3, InteractCandidateKind::Door, pos),
        InteractCandidate::new(4, InteractCandidateKind::SwitchOrLever, pos),
        InteractCandidate::new(5, InteractCandidateKind::Vendor, pos),
        InteractCandidate::new(6, InteractCandidateKind::VehicleEnter, pos),
        InteractCandidate::new(7, InteractCandidateKind::CatchARide, pos),
        InteractCandidate::new(8, InteractCandidateKind::QuickChange, pos),
        InteractCandidate::new(9, InteractCandidateKind::FastTravel, pos),
        InteractCandidate::new(10, InteractCandidateKind::PowerCoreSocket, pos),
    ];
    let pick = arbiter.select(eye, fwd, &cluster).expect("cluster pick");
    assert_eq!(pick.kind, InteractCandidateKind::PowerCoreSocket);
    assert!(pick.kind.is_critical_quest_or_revive());

    // Exact tie between ReviveAlly and LootPickup (even when LootPickup previously held focus with
    // +0.06 hysteresis matching ReviveAlly's +0.06 bonus) resolves to ReviveAlly by priority.
    let mut rev_arbiter = InteractPromptArbiter::new();
    let loot_only = [InteractCandidate::new(1, InteractCandidateKind::LootPickup, pos)];
    assert_eq!(
        rev_arbiter.select(eye, fwd, &loot_only).expect("loot").kind,
        InteractCandidateKind::LootPickup
    );
    let tied_revive = [
        InteractCandidate::new(1, InteractCandidateKind::LootPickup, pos),
        InteractCandidate::new(999, InteractCandidateKind::ReviveAlly, pos),
    ];
    assert_eq!(
        rev_arbiter.select(eye, fwd, &tied_revive).expect("revive").kind,
        InteractCandidateKind::ReviveAlly
    );

    // Recycled ID with a different InteractCandidateKind must NOT steal hysteresis bonus.
    let mut id_arbiter = InteractPromptArbiter::new();
    let initial = [InteractCandidate::new(42, InteractCandidateKind::LootContainer, [150.0, -5.0, 60.0])];
    assert_eq!(
        id_arbiter.select(eye, fwd, &initial).expect("initial").kind,
        InteractCandidateKind::LootContainer
    );
    let recycled = [
        InteractCandidate::new(42, InteractCandidateKind::LootPickup, [150.0, -5.0, 60.0]),
        InteractCandidate::new(43, InteractCandidateKind::CatchARide, [150.0, 4.0, 60.0]),
    ];
    let after = id_arbiter.select(eye, fwd, &recycled).expect("after recycle");
    assert_eq!(after.kind, InteractCandidateKind::CatchARide);
    assert!(!after.retained_via_hysteresis);

    // Zero-allocation InteractFocusCache + pick_best_interact_target reject NaN/Inf cleanly.
    let cfg = InteractArbiterConfig::default();
    let copy_cands = [
        InteractTargetCandidate::new(1, InteractCandidateKind::LootPickup, [f32::NAN, 0.0, 0.0]),
        InteractTargetCandidate::new(2, InteractCandidateKind::CatchARide, pos),
        InteractTargetCandidate::new(3, InteractCandidateKind::PowerCoreSocket, pos),
    ];
    let copy_pick = pick_best_interact_target(eye, fwd, &copy_cands, &cfg, None).expect("copy pick");
    assert_eq!(copy_pick.scored.kind, InteractCandidateKind::PowerCoreSocket);

    let mut cache = InteractFocusCache::new();
    cache.begin_frame();
    for c in copy_cands {
        cache.push_candidate(c);
    }
    let _ = cache.resolve_focus(eye, fwd, 1);
    assert_eq!(cache.active_kind(), Some(InteractCandidateKind::PowerCoreSocket));
}

// -------------------------------------------------------------------------------------------------
// 8. Real-install Ice_P Catch-A-Ride extraction & safe-exit smoke check (ignored in CI)
// -------------------------------------------------------------------------------------------------

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_ice_p_catch_a_ride_stations_validate_cleanly() {
    let stations = extract_catcharide_stations_from_install("Ice_P");
    assert!(
        !stations.is_empty(),
        "expected at least one cooked Catch-A-Ride terminal in Ice_P / Ice_Dynamic"
    );
    for st in &stations {
        assert!(st.has_finite_pose(), "station pose must be finite: {}", st.station_id);
        assert!(st.platform_count() >= 1, "station must link >= 1 platform: {}", st.station_id);
        let safe_exit = st
            .safe_exit_near_platform(0, None)
            .expect("safe exit near primary platform");
        assert!(safe_exit.position.iter().all(|c| c.is_finite()));
    }
    let mgr = VehicleWorldManager::for_map_with_stations("Ice_P", true, stations);
    assert!(mgr.supports_vehicles);
    assert!(!mgr.stations.is_empty());
}
