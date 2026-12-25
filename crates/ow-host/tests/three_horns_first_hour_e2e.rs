//! Comprehensive synthetic E2E playthrough tests for Chapter 3 (`Ice_P` / Three Horns Divide):
//! *The Road to Sanctuary* (`M_Ep3_CatchARide` / `M_Ep3_Sanctuary`), verifying all 4 story beats
//! end-to-end with zero stuck states.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).
//!
//! Synthetic fixtures and invented coordinates only (`AGENTS.md` Rules 1 & 9).
//! Unverified host tunings and beat helpers remain explicitly labelled `UNVERIFIED`.

use std::sync::atomic::{AtomicU64, Ordering};

use ow_assets::scene::{ExportKey, Scene, SceneAssets};
use ow_object::prefix::PropertyPrefix;
use ow_package::testkit::{Export, PackageBuilder};
use ow_save::campaign::FLAG_SANCTUARY_POWER_CORE_INSTALLED;
use ow_save::{CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

use ow_host::doors::{Door, DoorLockState, DoorPhase, DoorsState};
use ow_host::early_campaign::{
    CookedChapter3Anchors, DOOR_TAG_SANCTUARY_OUTER_GATE, EarlyCampaignController,
    EarlyCampaignInteractKind, FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_ICE_SANCTUARY_GATE_UNLOCKED,
    FLAG_POWER_CORE_COLLECTED, FLAG_POWER_CORE_RECOVERED, FLAG_REISS_BANDITS_DEFEATED,
    FLAG_SANCTUARY_GATE_POWERED, INTERACTABLE_REISS_POWER_CORE,
    INTERACTABLE_SANCTUARY_POWER_SOCKET, INTERACTABLE_THREE_HORNS_CATCH_A_RIDE,
    MISSION_ROAD_TO_SANCTUARY, VO_EP3_ARRIVAL_SCOOTER, VO_EP3_CATCH_A_RIDE_ONLINE,
    VO_EP3_POWER_CORE_PICKUP, VO_EP3_REISS_BANDITS_CLEARED, VO_EP3_REISS_BANDITS_CLEARED_SCOOTER,
    VO_EP3_REISS_DISTRESS, VO_EP3_SANCTUARY_GATE_POWERED, discover_cooked_chapter3_anchors,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::vehicles::{
    CatchARideStation, DEFAULT_STATION_INTERACT_RADIUS_UU, VehicleChassisKind,
    VehicleControlInput, VehicleSeatTransition, VehicleTurretKind, VehicleWorldManager,
};

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn vec3_le_bytes(v: [f32; 3]) -> Vec<u8> {
    v.iter().flat_map(|c| c.to_le_bytes()).collect()
}

fn make_sanctuary_outer_gate_door(gate_pos: [f32; 3]) -> Door {
    Door::synthetic_sliding(
        ExportKey {
            level: 0,
            export: 901,
        },
        "SynIce.PersistentLevel.SanctuaryOuterGate_0",
        gate_pos,
        [0.0, 0.0, 280.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Install Sanctuary Power Core".to_string(),
        },
        Some(DOOR_TAG_SANCTUARY_OUTER_GATE.to_string()),
        None,
    )
}

fn make_vehicle_manager_at(station_pos: [f32; 3], pad_pos: [f32; 3]) -> VehicleWorldManager {
    let mut mgr = VehicleWorldManager::for_map("Ice_P", true);
    mgr.stations = vec![CatchARideStation::new(
        [
            f64::from(station_pos[0]),
            f64::from(station_pos[1]),
            f64::from(station_pos[2]),
        ],
        [
            f64::from(pad_pos[0]),
            f64::from(pad_pos[1]),
            f64::from(pad_pos[2]),
        ],
        0.0,
        "Ice_P",
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    )];
    mgr
}

#[test]
fn three_horns_anchor_discovery_supports_network_interface_roland_soldier_and_gate_priority() {
    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let eng_pkg = b.add_import("Core", "Package", 0, "Engine");
    let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
    let cls_pawn = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
    let cls_travel = b.add_import("Core", "Class", core_pkg, "LevelTravelStation");
    let cls_interp = b.add_import("Core", "Class", eng_pkg, "InterpActor");

    let def_pkg = b.add_import("Core", "Package", 0, "SynEp3Defs");
    let def_socket = b.add_import(
        "WillowGame",
        "InteractiveObjectDefinition",
        def_pkg,
        "MO_Ep3_NetworkInterfaceInstall",
    );
    let arch_reiss = b.add_import(
        "WillowGame",
        "WillowAIPawn",
        def_pkg,
        "GD_RolandSoldier.Character.Pawn_RolandSoldier",
    );
    let def_hole = b.add_import(
        "WillowGame",
        "LevelTravelStationDefinition",
        def_pkg,
        "IceToSanctuaryHole",
    );
    let def_exit = b.add_import(
        "WillowGame",
        "LevelTravelStationDefinition",
        def_pkg,
        "IceToSanctuary",
    );
    let mesh_gate = b.add_import("Engine", "StaticMesh", def_pkg, "TransitionWallBase");

    // 1. Power Core socket fallback (`MO_Ep3_NetworkInterfaceInstall`) when terminal is absent.
    let syn_socket = [310.0f32, -480.0, 55.0];
    let mut sock_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    sock_pl.extend(b.struct_tag("Location", "Vector", &vec3_le_bytes(syn_socket)));
    sock_pl.extend(b.object_tag("InteractiveObjectDefinition", def_socket));
    sock_pl.extend(b.none());
    b.add_export_with(Export::new(cls_io, "WillowInteractiveObject_SynSocket", sock_pl));

    // 2. Corporal Reiss fallback (`Pawn_RolandSoldier`) when ambush den is absent.
    let syn_reiss = [1420.0f32, 620.0, 95.0];
    let mut reiss_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    reiss_pl.extend(b.struct_tag("Location", "Vector", &vec3_le_bytes(syn_reiss)));
    reiss_pl.extend(b.none());
    let mut reiss_exp = Export::new(cls_pawn, "WillowAIPawn_SynReiss", reiss_pl);
    reiss_exp.archetype = arch_reiss;
    b.add_export_with(reiss_exp);

    // 3. `IceToSanctuaryHole` & `TransitionWallBase` must lose to primary `IceToSanctuary`.
    let syn_hole = [3800.0f32, -900.0, 120.0];
    let mut hole_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    hole_pl.extend(b.struct_tag("Location", "Vector", &vec3_le_bytes(syn_hole)));
    hole_pl.extend(b.object_tag("StationDefinition", def_hole));
    hole_pl.extend(b.none());
    b.add_export_with(Export::new(cls_travel, "LevelTravelStation_Hole", hole_pl));

    let syn_wall = [3950.0f32, -910.0, 130.0];
    let mut wall_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    wall_pl.extend(b.struct_tag("Location", "Vector", &vec3_le_bytes(syn_wall)));
    wall_pl.extend(b.object_tag("StaticMesh", mesh_gate));
    wall_pl.extend(b.none());
    b.add_export_with(Export::new(cls_interp, "InterpActor_SynGateWall", wall_pl));

    let syn_exit = [4200.0f32, -920.0, 145.0];
    let mut exit_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    exit_pl.extend(b.struct_tag("Location", "Vector", &vec3_le_bytes(syn_exit)));
    exit_pl.extend(b.object_tag("StationDefinition", def_exit));
    exit_pl.extend(b.none());
    b.add_export_with(Export::new(cls_travel, "LevelTravelStation_Main", exit_pl));

    let bytes = b.build();
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_dir =
        std::env::temp_dir().join(format!("ow_three_horns_e2e_{}_{}", std::process::id(), seq));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).expect("create synthetic package dir");
    std::fs::write(tmp_dir.join("SynIceFallback_P.upk"), &bytes).expect("write synthetic package");

    let scene = Scene::empty("SynIceFallback_P", SceneAssets::new(&tmp_dir));
    let discovered = discover_cooked_chapter3_anchors(&scene);
    let _ = std::fs::remove_dir_all(&tmp_dir);

    assert!(discovered.is_complete());
    assert_eq!(discovered.catch_a_ride_terminal, Some(syn_socket));
    assert_eq!(discovered.reiss_camp, Some(syn_reiss));
    assert_eq!(discovered.sanctuary_gate, Some(syn_exit));
}

#[test]
fn three_horns_four_beat_first_hour_e2e_playthrough_with_vehicles_and_save_reload() {
    // Synthetic invented coordinates only (`AGENTS.md` Rule 9).
    let dock_origin = [0.0f32, 0.0, 0.0];
    let syn_car = [580.0f32, -240.0, 20.0];
    let syn_pad = [690.0f32, -160.0, 20.0];
    let syn_reiss = [1850.0f32, 460.0, 45.0];
    let syn_gate = [4600.0f32, -520.0, 85.0];
    let anchors = CookedChapter3Anchors {
        catch_a_ride_terminal: Some(syn_car),
        reiss_camp: Some(syn_reiss),
        sanctuary_gate: Some(syn_gate),
    };
    assert!(anchors.is_complete());

    let mut doors = DoorsState::from_doors(vec![make_sanctuary_outer_gate_door(syn_gate)]);
    let mut vehicles = make_vehicle_manager_at(syn_car, syn_pad);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        dock_origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(anchors);

    // =========================================================================
    // BEAT 1: Arrive at Three Horns dock -> Catch-A-Ride is locked (no Power Core)
    // =========================================================================
    assert_eq!(ch3.chapter3_story_beat(), 1);
    let f1 = ch3.step(0.05, dock_origin, 0.0, &mut doors);
    assert!(
        f1.dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_ARRIVAL_SCOOTER)),
        "Beat 1 arrival must emit Scooter arrival VO"
    );
    assert_eq!(
        ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY),
        MissionSaveStatus::Active
    );

    // Sync Catch-A-Ride lock: must lock station until Corporal Reiss's Power Core is recovered.
    assert_eq!(ch3.sync_chapter3_catch_a_ride_lock(&mut vehicles), 0);
    assert!(vehicles.is_station_locked(0));
    assert!(
        vehicles
            .deploy_vehicle(
                0,
                VehicleChassisKind::LightRunner,
                VehicleTurretKind::MachineGun,
                0,
                8,
            )
            .is_none(),
        "locked Catch-A-Ride must refuse Outrunner deployment before Power Core is socketed"
    );

    // Trying to socket Power Core early must refuse and keep station locked.
    assert_eq!(
        ch3.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles),
        0
    );
    assert!(vehicles.is_station_locked(0));
    assert!(!ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    assert!(!ch3.trigger_chapter3_bridge_collapse_beat());

    // Sanctuary gate and portal must stay strictly locked during Beat 1.
    let gate_door = doors
        .door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE)
        .expect("Sanctuary Outer Gate bound");
    assert!(gate_door.is_locked() && gate_door.phase == DoorPhase::Closed);
    assert!(!ch3.open_chapter3_sanctuary_main_gate(&mut doors));
    let locked_portal = ch3
        .interact(syn_gate, [1.0, 0.0, 0.0], &mut doors)
        .expect("locked Sanctuary_P portal response");
    assert_eq!(locked_portal.kind, EarlyCampaignInteractKind::PortalLocked);

    // =========================================================================
    // BEAT 2: Reiss distress call -> defeat ambush -> talk to Reiss -> pick up Power Core
    // =========================================================================
    let f_distress = ch3.step(
        0.05,
        [syn_reiss[0] - 720.0, syn_reiss[1], syn_reiss[2]],
        0.0,
        &mut doors,
    );
    assert!(
        f_distress
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_DISTRESS)),
        "Beat 2 approach must emit one-shot Corporal Reiss distress VO"
    );
    assert_eq!(ch3.chapter3_story_beat(), 2);

    // Talk to Corporal Reiss during ambush.
    let reiss_pos = ch3
        .actor_position("corporal_reiss")
        .expect("Corporal Reiss spawned");
    let talk_pre = ch3
        .interact(
            [reiss_pos[0] - 45.0, reiss_pos[1], reiss_pos[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("talk to Corporal Reiss during ambush");
    assert_eq!(talk_pre.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert_eq!(talk_pre.target_id, "corporal_reiss");

    // Clear Reiss bandit ambush (`Den_60` wave).
    let ambush_positions: Vec<[f32; 3]> = f_distress
        .actors
        .iter()
        .filter(|a| a.id.starts_with("reiss_bandit_") && a.alive)
        .map(|a| a.feet_pos_uu)
        .collect();
    assert_eq!(ambush_positions.len(), 2);
    for pos in ambush_positions {
        let dmg = ch3.apply_weapon_damage_at(pos, 90.0, 500.0, &mut doors);
        assert!(!dmg.defeated_actor_ids.is_empty());
    }
    assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));

    let f_cleared = ch3.step(0.05, syn_reiss, 0.0, &mut doors);
    assert!(
        f_cleared
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_BANDITS_CLEARED)),
        "clearing ambush must emit Reiss cleared VO"
    );
    assert!(
        f_cleared
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_BANDITS_CLEARED_SCOOTER)),
        "clearing ambush must emit Scooter follow-up VO"
    );

    // Talk to dying Corporal Reiss after ambush -> directs player to Power Core.
    let talk_post = ch3
        .interact(
            [reiss_pos[0] + 35.0, reiss_pos[1], reiss_pos[2]],
            [-1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("talk to dying Corporal Reiss");
    assert_eq!(talk_post.kind, EarlyCampaignInteractKind::TalkedToNpc);

    // Pick up Sanctuary Power Core (`INTERACTABLE_REISS_POWER_CORE`).
    let core_pos = ch3
        .interactables()
        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
        .expect("Reiss Power Core spawned")
        .position_uu;
    let pick_core = ch3
        .interact(
            [core_pos[0] - 35.0, core_pos[1], core_pos[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("pick up Sanctuary Power Core");
    assert_eq!(
        pick_core.kind,
        EarlyCampaignInteractKind::CollectedStoryPickup
    );
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_RECOVERED));
    assert_eq!(ch3.chapter3_story_beat(), 3);

    let f_core = ch3.step(0.05, core_pos, 0.0, &mut doors);
    assert!(
        f_core
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_POWER_CORE_PICKUP)),
        "Power Core pickup must emit VO_EP3_POWER_CORE_PICKUP"
    );

    // Mid-Beat-3 save/reload check: before socketing, Catch-A-Ride & Sanctuary Gate stay locked.
    let mid_save =
        decode_campaign_kv(&encode_campaign_kv(ch3.save_state())).expect("decode mid-Beat-3 save");
    let mut mid_vehicles = make_vehicle_manager_at(syn_car, syn_pad);
    let mut mid_doors = DoorsState::from_doors(vec![make_sanctuary_outer_gate_door(syn_gate)]);
    let mut mid_ctrl = EarlyCampaignController::for_map(
        "Ice_P",
        dock_origin,
        mid_save,
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(anchors);
    let _ = mid_ctrl.step(0.05, dock_origin, 0.0, &mut mid_doors);
    assert_eq!(mid_ctrl.chapter3_story_beat(), 3);
    assert_eq!(
        mid_ctrl.sync_chapter3_catch_a_ride_lock(&mut mid_vehicles),
        0
    );
    assert!(mid_vehicles.is_station_locked(0));
    assert!(
        mid_doors
            .door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE)
            .expect("mid-reload gate bound")
            .is_locked()
    );

    // =========================================================================
    // BEAT 3: Socket Power Core -> Unlock Catch-A-Ride -> Spawn Outrunner -> Bridge Collapse
    // =========================================================================
    let unlocked_stations = ch3.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles);
    assert_eq!(unlocked_stations, 1);
    assert!(!vehicles.is_station_locked(0));
    assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    assert_eq!(
        ch3.interactables()
            .get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE)
            .expect("Catch-A-Ride interactable")
            .position_uu,
        syn_car
    );

    let f_socketed = ch3.step(0.05, syn_car, 0.0, &mut doors);
    assert!(
        f_socketed
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_CATCH_A_RIDE_ONLINE)),
        "socketing Power Core must emit Scooter Catch-A-Ride online VO"
    );
    assert!(
        !f_socketed.world_sfx_events.is_empty(),
        "socketing Power Core must emit confirmation SFX"
    );

    // Deploy and drive Outrunner across Three Horns Divide.
    let seat = vehicles
        .spawn_and_enter_at_station(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8,
        )
        .expect("deploy & enter Outrunner after Power Core socketed");
    assert_eq!(seat, VehicleSeatTransition::Entered(0));
    assert!(vehicles.is_driving());
    ch3.notify_vehicle_entered();

    let start_x = vehicles
        .active_vehicle()
        .expect("active Outrunner")
        .position[0];
    let drive_input = VehicleControlInput {
        throttle: 1.0,
        steer: 0.0,
        boost: true,
        handbrake: false,
        fire_turret: false,
        turret_yaw_rad: 0.0,
        turret_pitch_rad: 0.0,
    };
    for _ in 0..20 {
        let _ = vehicles.step_active(drive_input, None, None, 0.05);
    }
    let end_x = vehicles
        .active_vehicle()
        .expect("active Outrunner after driving")
        .position[0];
    assert!(
        end_x > start_x + 100.0,
        "Outrunner must accelerate across Three Horns Divide (start={start_x}, end={end_x})"
    );

    // Bridge collapse one-shot beat (`Episode03.SeqAct_Interp_0`).
    assert!(ch3.trigger_chapter3_bridge_collapse_beat());
    assert!(
        !ch3.trigger_chapter3_bridge_collapse_beat(),
        "bridge collapse beat must be strictly one-shot"
    );
    assert!(
        ch3.save_state()
            .has_story_flag("ep3_bridge_collapse_triggered")
    );

    // =========================================================================
    // BEAT 4: Sanctuary Outer Gate -> Open Main Gate -> Travel to `Sanctuary_P`
    // =========================================================================
    let socket_pos = ch3
        .interactables()
        .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
        .expect("Sanctuary Power Socket present")
        .position_uu;
    let install_out = ch3
        .interact(
            [socket_pos[0] - 35.0, socket_pos[1], socket_pos[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("install Power Core at Sanctuary Outer Gate");
    assert_eq!(install_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(
        install_out
            .unlocked_door_tags
            .iter()
            .any(|t| t == DOOR_TAG_SANCTUARY_OUTER_GATE)
    );
    assert_eq!(ch3.chapter3_story_beat(), 4);
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(
        ch3.save_state()
            .has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
    );
    assert!(
        ch3.save_state()
            .has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED)
    );
    assert_eq!(
        ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY),
        MissionSaveStatus::Completed
    );

    let open_gate = doors
        .door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE)
        .expect("Sanctuary Outer Gate present");
    assert!(!open_gate.is_locked() && open_gate.phase.is_open_or_opening());

    let f_gate = ch3.step(0.05, socket_pos, 0.0, &mut doors);
    assert!(
        f_gate
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_SANCTUARY_GATE_POWERED)),
        "Beat 4 gate power-up must emit Roland VO_EP3_SANCTUARY_GATE_POWERED"
    );

    // Travel through `IceToSanctuary` -> `Sanctuary_P`.
    let travel = ch3
        .interact(syn_gate, [1.0, 0.0, 0.0], &mut doors)
        .expect("activate unlocked IceToSanctuary portal")
        .level_travel
        .expect("Sanctuary_P travel target");
    assert_eq!(travel.destination_map, "Sanctuary_P");
    assert!(
        travel
            .campaign_save
            .has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED)
    );

    // Post-completion save/reload check: zero stuck states, Catch-A-Ride & Sanctuary Gate unlocked.
    let done_save =
        decode_campaign_kv(&travel.serialized_campaign_kv).expect("decode post-Beat-4 save");
    let mut done_doors = DoorsState::from_doors(vec![make_sanctuary_outer_gate_door(syn_gate)]);
    let mut done_vehicles = make_vehicle_manager_at(syn_car, syn_pad);
    done_vehicles.lock_stations_for_power_core("reloaded locked");
    let mut reloaded = EarlyCampaignController::for_map(
        "Ice_P",
        dock_origin,
        done_save,
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(anchors);
    let _ = reloaded.step(0.05, dock_origin, 0.0, &mut done_doors);
    assert_eq!(reloaded.chapter3_story_beat(), 4);
    assert_eq!(
        reloaded.sync_chapter3_catch_a_ride_lock(&mut done_vehicles),
        1
    );
    assert!(!done_vehicles.is_station_locked(0));
    assert!(!reloaded.trigger_chapter3_bridge_collapse_beat());
    let rel_gate = done_doors
        .door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE)
        .expect("reloaded gate bound");
    assert!(!rel_gate.is_locked() && rel_gate.phase.is_open_or_opening());
    let rel_travel = reloaded
        .interact(syn_gate, [1.0, 0.0, 0.0], &mut done_doors)
        .expect("reloaded IceToSanctuary travel");
    assert_eq!(
        rel_travel.kind,
        EarlyCampaignInteractKind::ActivatedLevelTravel
    );
}

#[test]
fn three_horns_direct_sanctuary_gate_helper_is_gated_and_idempotent() {
    let origin = [0.0f32, 0.0, 0.0];
    let syn_gate = [3200.0f32, 180.0, 40.0];
    let mut doors = DoorsState::from_doors(vec![make_sanctuary_outer_gate_door(syn_gate)]);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(CookedChapter3Anchors {
        catch_a_ride_terminal: None,
        reiss_camp: None,
        sanctuary_gate: Some(syn_gate),
    });
    let _ = ch3.step(0.05, origin, 0.0, &mut doors);

    // Refuses before Power Core is collected.
    assert!(!ch3.open_chapter3_sanctuary_main_gate(&mut doors));
    assert!(
        doors
            .door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE)
            .expect("gate bound")
            .is_locked()
    );

    // Defeat ambush & collect Power Core.
    let f = ch3.step(0.05, [1500.0, 0.0, 0.0], 0.0, &mut doors);
    for a in f
        .actors
        .iter()
        .filter(|a| a.id.starts_with("reiss_bandit_") && a.alive)
    {
        let _ = ch3.apply_weapon_damage_at(a.feet_pos_uu, 90.0, 500.0, &mut doors);
    }
    let core_pos = ch3
        .interactables()
        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
        .expect("Power Core dropped")
        .position_uu;
    let _ = ch3
        .interact(
            [core_pos[0] - 30.0, core_pos[1], core_pos[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("collect Power Core");

    // First open succeeds; second call is idempotent (`false`) and keeps gate open.
    assert!(ch3.open_chapter3_sanctuary_main_gate(&mut doors));
    assert!(!ch3.open_chapter3_sanctuary_main_gate(&mut doors));
    assert_eq!(ch3.chapter3_story_beat(), 4);
    let gate = doors
        .door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE)
        .expect("gate present");
    assert!(!gate.is_locked() && gate.phase.is_open_or_opening());
    let f_open = ch3.step(0.05, syn_gate, 0.0, &mut doors);
    assert!(
        f_open
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_SANCTUARY_GATE_POWERED))
    );
}
