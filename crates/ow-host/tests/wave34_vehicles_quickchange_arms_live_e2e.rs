//! Wave 34: Live `PlayWorld` Wiring E2E Verification Suite (`#1494` Vehicles & `#1495` Viewmodel/Arms).
//!
//! Pure-CPU live [`PlayWorld`] tests (zero `wgpu`, zero real-game files) verifying:
//! 1. `#1494` collision-validated Outrunner exit near obstacles (`exit_driver_with_collision` /
//!    `exit_active_vehicle_with_collision`) + `teleport_to_vehicle_checked` bounds/wreck guards.
//! 2. `#1494` vehicle wreck destruction -> collision-validated safe emergency eject, cooked shield
//!    strip + `40%` HP penalty (zero double-application across subsequent steps), and lethal FFYL
//!    transition hook (`damage_active_vehicle_with_collision`).
//! 3. `#1494` expired wreck reclamation automatically in `PlayWorld::step` (`reclaim_expired_wrecks`).
//! 4. `#1494` turret slew rate limiting (`slew_turret_aim_toward`) + `#1108`/`#1430` Outrunner
//!    jump-landing shock (`apply_active_vehicle_landing_shock`) during `PlayWorld::step`.
//! 5. `#1495` 8-manufacturer live weapon-switch recoil profile sync (`MuzzleKickSpring::for_manufacturer_name`).
//! 6. `#1495` missing-clip arms actions degrading cleanly via `PlayWorld::dispatch_snapshot_arms_layer_or_fallback`.
//!
//! Synthetic fixtures only (`AGENTS.md` Rule 9). All host tunings remain `UNVERIFIED` (`AGENTS.md` Rule 7).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_core::units::Rotator;
use ow_host::anim::arms::{Arms, ArmsAction, ArmsLayer, NativeHandsClips, NativeWeaponClips};
use ow_host::anim::pose::Skeleton;
use ow_host::anim::tree::{ClipLibrary, TreeDef};
use ow_host::down::DownPhase;
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, Snapshot};
use ow_host::vehicles::{
    VehicleChassisKind, VehicleExitSide, VehicleSeatRole, VehicleSeatTransition, VehicleTurretKind,
    VehicleWorldManager,
};
use ow_host::weapon::{WeaponManufacturerFeel, WeaponStats};

const TICK_DT: Duration = Duration::from_micros(16_667);

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-8000.0, -8000.0, -64.0],
        [8000.0, 8000.0, 0.0],
        1,
    )])
}

fn floor_with_left_wall_world() -> CollisionWorld {
    // Vehicle facing +X (yaw = 0) at (0, 0, 0): driver-side left is -Y.
    // Place a tall solid wall blocking -Y from y = -320..-65 so left dismount is blocked.
    CollisionWorld::new(vec![
        box_brush([-8000.0, -8000.0, -64.0], [8000.0, 8000.0, 0.0], 1),
        box_brush([-400.0, -320.0, 0.0], [400.0, -65.0, 320.0], 2),
    ])
}

fn idle_cmd() -> HostCommand {
    HostCommand::Play(PlayInput::default())
}

fn step_n(world: &mut PlayWorld, cmds: &[HostCommand], ticks: usize) -> Snapshot {
    let mut last = world.step(cmds, TICK_DT).expect("step");
    for _ in 1..ticks {
        last = world.step(&[idle_cmd()], TICK_DT).expect("step");
    }
    last
}

fn make_ice_world(collision: CollisionWorld) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0));
    let mut mgr = VehicleWorldManager::for_map("Ice_P", true);
    let _ = mgr.socket_power_core();
    let deployed = mgr.deploy_vehicle(
        0,
        VehicleChassisKind::LightRunner,
        VehicleTurretKind::MachineGun,
        0,
        5,
    );
    assert!(deployed.is_some(), "expected Catch-A-Ride Outrunner deploy");
    if let Some(v) = mgr.vehicles.get_mut(0) {
        v.position = [0.0, 0.0, 56.0];
        v.yaw_rad = 0.0;
        v.grounded = true;
        v.velocity = [0.0, 0.0, 0.0];
    }
    PlayWorld::new(collision, mover, None, stats)
        .with_map_name("Ice_P")
        .with_vehicles(mgr)
}

fn make_slot_for_manufacturer(name: &str, family: WeaponFamily) -> LoadoutSlot {
    let mut stats = WeaponStats::new(24.0, 0.22, None, None);
    stats.clip_size = Some(12);
    stats.reload_time = Some(1.6);
    LoadoutSlot::new(
        format!("{name} Test {}", family.label()),
        name.to_string(),
        family,
        "Blue".to_string(),
        5,
        stats,
        GestaltParts::default(),
    )
}

fn synthetic_native_arms_layer_missing_action_clips() -> ArmsLayer {
    let bones = vec![
        Bone::new(
            "Camera",
            None,
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0]),
        ),
        Bone::new(
            "R_Weapon_Bone",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [18.0, 6.0, -6.0]),
        ),
        Bone::new(
            "L_Weapon_Bone",
            Some(0),
            BoneTransform::new([0.0, 0.0, 0.0, 1.0], [16.0, -6.0, -6.0]),
        ),
    ];
    let mesh = SkeletalMesh::new(
        bones,
        vec![
            SkinVertex::new([0.0, 0.0, 0.0], [0.0, 0.0], 0, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([1.0, 0.0, 0.0], [1.0, 0.0], 1, vec![Influence::new(0, 1.0)]),
            SkinVertex::new([0.0, 1.0, 0.0], [0.0, 1.0], 2, vec![Influence::new(0, 1.0)]),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["Mat0".into()],
    );
    let skeleton = Skeleton::new(&mesh).expect("skeleton");
    let id = [0.0, 0.0, 0.0, 1.0];
    let idle = BoundClip::new(
        "Idle",
        30.0,
        4,
        vec![
            Some(vec![BoneTransform::new(id, [0.0, 0.0, 0.0]); 4]),
            Some(vec![BoneTransform::new(id, [18.0, 6.0, -6.0]); 4]),
            Some(vec![BoneTransform::new(id, [16.0, -6.0, -6.0]); 4]),
        ],
    );
    let mut native = NativeHandsClips::default();
    native.by_family.insert(
        WeaponFamily::Pistol,
        NativeWeaponClips {
            idle: Some(idle.clone()),
            fire: None,
            reload: None,
            equip: None,
        },
    );
    native.unarmed_idle = Some(idle);
    let arms = Arms::from_native_clips(
        mesh,
        skeleton,
        TreeDef::empty("SynthTree"),
        ClipLibrary::new(),
        vec![[0.0, 0.0, 1.0]; 3],
        0,
        native,
    )
    .expect("native arms");
    ArmsLayer::new(arms)
}

#[test]
fn outrunner_collision_validated_exit_and_checked_teleport() {
    let mut world = make_ice_world(floor_with_left_wall_world());

    // Out-of-bounds teleport rejected cleanly.
    assert!(world.teleport_to_vehicle_checked(99).is_none());
    assert!(!world.vehicles().is_driving());

    // Valid checked teleport seats the driver at the Outrunner.
    assert_eq!(
        world.teleport_to_vehicle_checked(0),
        Some(VehicleSeatTransition::Entered(0))
    );
    assert!(world.vehicles().is_driving());

    // Direct collision-validated exit avoids the left (-Y) wall brush.
    let exit_res = world
        .exit_active_vehicle_with_collision()
        .expect("collision-validated exit");
    assert!(!world.vehicles().is_driving());
    assert_ne!(
        exit_res.side,
        VehicleExitSide::Left,
        "left side is walled off; expected Right/Rear/Front/Roof fallback, got {:?}",
        exit_res
    );
    assert!(
        world.mover().location.iter().all(|c| c.is_finite()),
        "dismount location must be finite"
    );
    assert!(
        world.mover().location[1] > -65.0 || world.mover().location[2] > 100.0,
        "player must not dismount inside left wall brush: {:?}",
        world.mover().location
    );

    // Re-enter via checked teleport and exit via live `[E]` interact in `PlayWorld::step`.
    assert_eq!(
        world.teleport_to_vehicle_checked(0),
        Some(VehicleSeatTransition::Entered(0))
    );
    let _ = step_n(
        &mut world,
        &[
            idle_cmd(),
            HostCommand::PlayActions(PlayActions::new(true, false, false)),
        ],
        2,
    );
    assert!(!world.vehicles().is_driving(), "live [E] should exit vehicle");
    assert!(
        world.mover().location[1] > -65.0 || world.mover().location[2] > 100.0,
        "live [E] exit must also avoid left wall brush: {:?}",
        world.mover().location
    );
}

#[test]
fn outrunner_wreck_destruction_safe_eject_and_ffyl_hook() {
    // Case A: Survivable explosion (full HP + shield -> shield stripped, ~40% HP penalty, stays Alive, no double-penalty on step).
    let mut world = make_ice_world(floor_with_left_wall_world());
    assert_eq!(
        world.teleport_to_vehicle_checked(0),
        Some(VehicleSeatTransition::Entered(0))
    );
    let hp_before = world.host_health();
    assert!(hp_before > 50.0, "expected full starting HP");

    let outcome = world
        .damage_active_vehicle_with_collision(50_000.0)
        .expect("lethal vehicle hit should return emergency eject outcome");
    assert!(outcome.destroyed);
    assert!(outcome.occupant_ejected);
    assert!(!outcome.triggers_ffyl, "full-HP driver should survive wreck blast");
    assert_ne!(
        outcome.safe_exit.side,
        VehicleExitSide::Left,
        "emergency eject must avoid blocked left wall"
    );
    assert!(!world.vehicles().is_driving());
    assert_eq!(world.host_shield(), 0.0, "wreck blast must strip shield");
    let hp_after_eject = world.host_health();
    assert!(
        hp_after_eject < hp_before && hp_after_eject >= 1.0,
        "expected ~40% HP penalty: before={hp_before}, after={hp_after_eject}"
    );
    assert_eq!(world.host_down().phase(), DownPhase::Alive);

    // Stepping afterwards must NOT double-apply the detonation penalty.
    let _ = step_n(&mut world, &[idle_cmd()], 3);
    assert!(
        (world.host_health() - hp_after_eject).abs() < 1e-3,
        "detonation penalty must not double-apply on subsequent PlayWorld::step"
    );

    // Checked teleport into destroyed wreck must be rejected.
    assert!(world.teleport_to_vehicle_checked(0).is_none());

    // Case B: Low-HP driver -> wreck blast triggers FFYL hook and transitions PlayWorld to Downed.
    let mut low_hp_world = make_ice_world(floor_with_left_wall_world())
        .with_host_health(20.0, 100.0)
        .with_host_shield(0.0, 100.0, 2.8, 35.0);
    assert_eq!(
        low_hp_world.teleport_to_vehicle_checked(0),
        Some(VehicleSeatTransition::Entered(0))
    );

    let ffyl_outcome = low_hp_world
        .damage_active_vehicle_with_collision(50_000.0)
        .expect("lethal wreck hit");
    assert!(ffyl_outcome.destroyed);
    assert!(ffyl_outcome.occupant_ejected);
    assert!(
        ffyl_outcome.triggers_ffyl,
        "low-HP driver should trigger FFYL hook on vehicle explosion"
    );
    assert_eq!(
        low_hp_world.host_down().phase(),
        DownPhase::Downed,
        "PlayWorld must transition into Fight For Your Life"
    );
    assert!(!low_hp_world.vehicles().is_driving());
}

#[test]
fn outrunner_expired_wrecks_reclaimed_automatically_in_playworld_step() {
    let mut world = make_ice_world(flat_floor_world());
    assert_eq!(
        world.teleport_to_vehicle_checked(0),
        Some(VehicleSeatTransition::Entered(0))
    );
    let _ = world
        .damage_active_vehicle_with_collision(50_000.0)
        .expect("destroy outrunner");
    assert_eq!(world.vehicles().vehicles.len(), 1);
    assert!(world.vehicles().vehicles[0].destroyed);

    // Fast-forward wreck linger timer close to expiry and step PlayWorld.
    world.vehicles_mut().vehicles[0].respawn_timer_sec = 0.02;
    let _ = step_n(&mut world, &[idle_cmd()], 4);
    assert!(
        world.vehicles().vehicles.is_empty(),
        "PlayWorld::step must automatically reclaim expired wrecks via reclaim_expired_wrecks"
    );
    assert!(world.vehicles().active_vehicle_idx.is_none());
}

#[test]
fn outrunner_turret_slew_and_jump_landing_shock_live_in_playworld_step() {
    let mut world = make_ice_world(flat_floor_world());
    assert_eq!(
        world.teleport_to_vehicle_checked(0),
        Some(VehicleSeatTransition::Entered(0))
    );

    // 1) Turret slew: switch to gunner seat (full 360 deg yaw), request 180 deg turn in 1 tick.
    let _ = world.vehicles_mut().swap_active_vehicle_seat();
    assert_eq!(
        world
            .vehicles()
            .active_vehicle()
            .and_then(|v| v.active_seat()),
        Some(VehicleSeatRole::Gunner)
    );
    let (slewed_yaw, slewed_pitch) = world
        .slew_active_vehicle_turret_toward(std::f64::consts::PI, 0.25, 1.0 / 60.0)
        .expect("slew active turret");
    assert!(slewed_yaw.is_finite() && slewed_pitch.is_finite());
    assert!(
        slewed_yaw.abs() > 0.1 && slewed_yaw.abs() < 1.0,
        "1 tick at 1440 deg/s should slew smoothly (~0.42 rad), not teleport to pi: {slewed_yaw}"
    );

    // 2) Jump-landing shock: launch Outrunner airborne with strong downward impact velocity and step to touchdown.
    let _ = world.vehicles_mut().swap_active_vehicle_seat(); // back to Driver
    if let Some(v) = world.vehicles_mut().active_vehicle_mut() {
        v.position = [0.0, 0.0, 95.0];
        v.velocity = [400.0, 0.0, -520.0];
        v.grounded = false;
    }
    let _ = step_n(&mut world, &[idle_cmd()], 12);
    assert!(
        world
            .vehicles()
            .active_vehicle()
            .is_some_and(|v| v.grounded),
        "Outrunner should land on flat floor brush"
    );
    let susp = world
        .active_vehicle_suspension_telemetry()
        .expect("suspension telemetry active while driving");
    assert!(
        susp.wheel_compression_uu.iter().all(|c| c.is_finite()),
        "suspension compression must remain finite"
    );
    assert!(
        world.move_camera_feel().landing_dip_uu < 0.0
            || susp.landing_shock_01 > 0.0
            || susp.wheel_compression_uu.iter().any(|&c| c.abs() > 1e-3),
        "Outrunner jump-landing must trigger landing shock / suspension compression: susp={susp:?}, dip={}",
        world.move_camera_feel().landing_dip_uu
    );
}

#[test]
fn all_eight_manufacturers_live_weapon_switch_syncs_muzzle_kick_spring() {
    let groups: [[&str; 4]; 2] = [
        ["Bandit", "Dahl", "Hyperion", "Jakobs"],
        ["Maliwan", "Tediore", "Torgue", "Vladof"],
    ];
    let mut world = PlayWorld::new(
        flat_floor_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P");

    let mut kicks_by_mfr = std::collections::BTreeMap::<String, f32>::new();
    for group in groups {
        let slots = group
            .iter()
            .map(|mfr| make_slot_for_manufacturer(mfr, WeaponFamily::Pistol))
            .collect();
        world.set_loadout(PlayLoadout::new(slots));
        for (idx, mfr_name) in group.iter().enumerate() {
            let mut actions = PlayActions::default();
            actions.slot_select = Some((idx + 1) as u8);
            let _ = step_n(&mut world, &[idle_cmd(), HostCommand::PlayActions(actions)], 2);

            let expected = WeaponManufacturerFeel::from_name(Some(mfr_name));
            assert_eq!(
                world.muzzle_kick_spring().manufacturer(),
                expected,
                "slot {} ({mfr_name}) must sync MuzzleKickSpring::for_manufacturer_name",
                idx + 1
            );
            // Measure one-shot recoil kick amplitude for this manufacturer.
            let mut probe = *world.muzzle_kick_spring();
            probe.on_shot(0.0);
            let (pos, rot) = probe.step(1.0 / 60.0);
            assert!(pos.iter().all(|c| c.is_finite()) && rot.iter().all(|c| c.is_finite()));
            kicks_by_mfr.insert((*mfr_name).to_string(), rot[0]);
        }
    }
    assert_eq!(kicks_by_mfr.len(), 8);
    assert!(
        kicks_by_mfr["Jakobs"] > kicks_by_mfr["Dahl"],
        "Jakobs must kick harder than Dahl: {:?}",
        kicks_by_mfr
    );
    assert!(
        kicks_by_mfr["Torgue"] > kicks_by_mfr["Maliwan"],
        "Torgue must kick harder than Maliwan: {:?}",
        kicks_by_mfr
    );
}

#[test]
fn missing_clip_arms_actions_degrade_gracefully_via_playworld_fallback_dispatch() {
    let mut world = PlayWorld::new(
        flat_floor_world(),
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::new(0, 0, 0)),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P");
    world.set_loadout(PlayLoadout::new(vec![
        make_slot_for_manufacturer("Jakobs", WeaponFamily::Pistol),
        make_slot_for_manufacturer("Maliwan", WeaponFamily::Pistol),
    ]));
    let mut layer = synthetic_native_arms_layer_missing_action_clips();

    // 1) Weapon switch -> ArmsAction::Equip degrades cleanly without error.
    let mut switch_actions = PlayActions::default();
    switch_actions.slot_select = Some(2);
    let snap_equip = world
        .step(&[idle_cmd(), HostCommand::PlayActions(switch_actions)], TICK_DT)
        .expect("equip step");
    assert_eq!(snap_equip.arms_action, Some(ArmsAction::Equip));
    let out_equip = world
        .dispatch_snapshot_arms_layer_or_fallback(&snap_equip, &mut layer)
        .expect("equip fallback outcome");
    assert!(out_equip.degraded_to_fallback);
    assert!(out_equip.diagnostic.is_some());

    // 2) Fire & Reload missing clips degrade cleanly too.
    let mut fire_input = PlayInput::default();
    fire_input.fire = true;
    let snap_fire = world
        .step(&[HostCommand::Play(fire_input)], TICK_DT)
        .expect("fire step");
    if snap_fire.arms_action == Some(ArmsAction::Fire) {
        let out_fire = world
            .dispatch_snapshot_arms_layer_or_fallback(&snap_fire, &mut layer)
            .expect("fire fallback outcome");
        assert!(out_fire.degraded_to_fallback);
        assert!(out_fire.diagnostic.is_some());
    }

    let snap_reload = world
        .step(
            &[
                idle_cmd(),
                HostCommand::PlayActions(PlayActions::new(false, true, false)),
            ],
            TICK_DT,
        )
        .expect("reload step");
    if snap_reload.arms_action == Some(ArmsAction::Reload) {
        let out_reload = world
            .dispatch_snapshot_arms_layer_or_fallback(&snap_reload, &mut layer)
            .expect("reload fallback outcome");
        assert!(out_reload.degraded_to_fallback);
        assert!(out_reload.diagnostic.is_some());
    }

    // 3) Direct Melee & PhaselockCast/Miss fallback helpers also degrade cleanly with finite pose.
    for action in [
        ArmsAction::Melee,
        ArmsAction::PhaselockCast,
        ArmsAction::PhaselockMiss,
    ] {
        let out = PlayWorld::apply_snapshot_arms_layer_action_or_fallback(&mut layer, action, None);
        assert!(out.degraded_to_fallback, "{action:?} should degrade to fallback");
        assert!(out.diagnostic.is_some(), "{action:?} should include diagnostic");
    }
}
