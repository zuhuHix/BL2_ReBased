//! Wave 8A — Synthetic unit & end-to-end tests for context-specific door/elevator/lever
//! interaction verbs and edge-triggered, Matinee-synced door audio events.
//!
//! All coordinates, keys, and placements are invented synthetic fixtures (`AGENTS.md` Rule 9).
//! Host-tuned prompts and edge-audio bindings remain **UNVERIFIED** against the running game.

use ow_assets::movement::geom::V3;
use ow_assets::movement::collide::Shape;
use ow_assets::scene::ExportKey;
use ow_host::doors::{
    BOOM_DRAWBRIDGE_DURATION_SEC, Door, DoorAudioCue, DoorEdgeAudioEvent, DoorInteractivityClass,
    DoorLockState, DoorPhase, DoorToggleOutcome, DoorsState, FLYNT_ELEVATOR_DURATION_SEC,
    FLYNT_ELEVATOR_TRAVEL_UU, MAX_DOOR_STEP_DT_SEC, MAX_PENDING_EDGE_AUDIO_EVENTS,
    StoryInteractable, THREE_HORNS_SANCTUARY_GATE_DURATION_SEC,
};
use ow_host::early_campaign::EarlyCampaignController;
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_save::campaign::CampaignSaveState;

fn synth_key(export: i32) -> ExportKey {
    ExportKey { level: 0, export }
}

fn player_cylinder() -> Shape {
    Shape::Cylinder {
        radius: 42.0,
        half_height: 82.0,
    }
}

#[test]
fn all_six_context_interact_verb_families() {
    // 1. Elevator (`WillowElevator_*` / `DoorInteractivityClass::Elevator`).
    let mut elevator = Door::synthetic_elevator(
        synth_key(10),
        "SynSS.PersistentLevel.WillowElevator_1",
        [0.0, 0.0, 100.0],
        [140.0, 140.0],
        16.0,
        FLYNT_ELEVATOR_TRAVEL_UU,
        FLYNT_ELEVATOR_DURATION_SEC,
        Some("flynt_elevator".to_string()),
        Some(10),
    );
    assert_eq!(elevator.context_prompt_text(), "[E] Activate Elevator");
    elevator.phase = DoorPhase::Opening(0.4);
    assert_eq!(elevator.context_prompt_text(), "Elevator Moving");
    elevator.phase = DoorPhase::Open;
    assert_eq!(elevator.context_prompt_text(), "[E] Call Elevator");

    // 2. Switches / Levers / Buttons / Circuit Breakers.
    let lever_door = Door::synthetic_sliding(
        synth_key(11),
        "SynSS.PersistentLevel.HoistLever_0",
        [200.0, 0.0, 0.0],
        [0.0, 0.0, 40.0],
        0.5,
        DoorLockState::Unlocked,
        None,
        None,
    );
    assert_eq!(lever_door.context_prompt_text(), "[E] Pull Lever");

    let button_door = Door::synthetic_sliding(
        synth_key(12),
        "SynSS.PersistentLevel.CallButton_0",
        [220.0, 0.0, 0.0],
        [0.0, 0.0, 40.0],
        0.5,
        DoorLockState::Unlocked,
        None,
        None,
    );
    assert_eq!(button_door.context_prompt_text(), "[E] Press Button");

    let switch_door = Door::synthetic_sliding(
        synth_key(13),
        "SynGL.PersistentLevel.PowerSwitch_0",
        [240.0, 0.0, 0.0],
        [0.0, 0.0, 40.0],
        0.5,
        DoorLockState::Unlocked,
        None,
        None,
    );
    assert_eq!(switch_door.context_prompt_text(), "[E] Flip Switch");

    // StoryInteractable verb mapping for lever, switch, button, and power-core socket.
    let lever_item = StoryInteractable::power_switch(
        "flynt_elevator_lever",
        "Hoist Lever",
        [100.0, 0.0, 60.0],
        Some("flynt_elevator".to_string()),
    );
    assert_eq!(lever_item.prompt_text().as_deref(), Some("[E] Pull Hoist Lever"));

    let button_item = StoryInteractable::power_switch(
        "dock_call_button",
        "Call Button",
        [120.0, 0.0, 60.0],
        None,
    );
    assert_eq!(button_item.prompt_text().as_deref(), Some("[E] Press Call Button"));

    let switch_item = StoryInteractable::power_switch(
        "liars_berg_breaker",
        "Circuit Breaker",
        [140.0, 0.0, 60.0],
        None,
    );
    assert_eq!(switch_item.prompt_text().as_deref(), Some("[E] Flip Circuit Breaker"));

    let socket_item = StoryInteractable::power_switch(
        "sanctuary_power_core_socket",
        "Power Core Conduit",
        [160.0, 0.0, 60.0],
        None,
    );
    assert_eq!(socket_item.prompt_text().as_deref(), Some("[E] Insert Power Core"));

    // 3. Power-core socket on Door.
    let power_socket = Door::synthetic_sliding(
        synth_key(14),
        "SynIce.PersistentLevel.SanctuaryPowerCoreSocket_0",
        [300.0, 0.0, 0.0],
        [0.0, 0.0, 40.0],
        0.5,
        DoorLockState::Unlocked,
        None,
        None,
    );
    assert_eq!(power_socket.context_prompt_text(), "[E] Insert Power Core");

    // 4. Claptrap's ship transition (`SouthernShelf_P` -> `Ice_P`).
    let ship_portal = Door::synthetic_sliding(
        synth_key(15),
        "SynSS.PersistentLevel.SouthernShelfShipToIce",
        [400.0, 0.0, 0.0],
        [0.0, 0.0, 40.0],
        0.5,
        DoorLockState::Unlocked,
        None,
        None,
    );
    assert_eq!(ship_portal.context_prompt_text(), "[E] Board Ship");

    // Verify spawn-anchored SouthernShelf -> Ice portal label in EarlyCampaignController.
    let ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::default(),
        LevelTravelPortalSet::new(vec![]),
    );
    let portal = ch2
        .portals()
        .find_portal("SouthernShelfShipToIce")
        .expect("SouthernShelfShipToIce portal present");
    assert_eq!(portal.label, "Board Ship");

    // 5. Level travel gate/portal & locked reason formatting.
    let mut travel_gate = Door::synthetic_sliding(
        synth_key(16),
        "SynIce.PersistentLevel.IceToSanctuary",
        [500.0, 0.0, 0.0],
        [0.0, 0.0, 200.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Install Sanctuary Power Core".to_string(),
        },
        Some("ice_to_sanctuary".to_string()),
        Some(16),
    );
    travel_gate.display_name = "Travel to Sanctuary".to_string();
    assert_eq!(
        travel_gate.context_prompt_text(),
        "[E] Locked \u{2014} Install Sanctuary Power Core"
    );
    travel_gate.lock_state = DoorLockState::Unlocked;
    assert_eq!(travel_gate.context_prompt_text(), "[E] Travel to Sanctuary");

    // 6. Standard doors / gates / drawbridges / cabinets.
    let mut cabinet = Door::synthetic_sliding(
        synth_key(17),
        "SynGL.PersistentLevel.WeaponCabinet_0",
        [600.0, 0.0, 0.0],
        [0.0, 0.0, 90.0],
        0.8,
        DoorLockState::Unlocked,
        None,
        None,
    );
    cabinet.mesh = "Prop_Containers.Meshes.WeaponCabinet".to_string();
    assert_eq!(cabinet.context_prompt_text(), "[E] Open Cabinet");
    cabinet.phase = DoorPhase::Opening(0.25);
    assert_eq!(cabinet.context_prompt_text(), "Opening...");
    cabinet.phase = DoorPhase::Open;
    assert_eq!(cabinet.context_prompt_text(), "[E] Close Cabinet");
    cabinet.phase = DoorPhase::Closing(0.5);
    assert_eq!(cabinet.context_prompt_text(), "Closing...");

    let mut drawbridge = Door::synthetic_sliding(
        synth_key(18),
        "SynSS.PersistentLevel.BoomDrawbridge_0",
        [700.0, 0.0, 0.0],
        [0.0, 0.0, 300.0],
        BOOM_DRAWBRIDGE_DURATION_SEC,
        DoorLockState::Unlocked,
        None,
        None,
    );
    drawbridge.mesh = "SouthernShelf.Meshes.Drawbridge".to_string();
    assert_eq!(drawbridge.context_prompt_text(), "[E] Lower Drawbridge");
    drawbridge.phase = DoorPhase::Open;
    assert_eq!(drawbridge.context_prompt_text(), "[E] Raise Drawbridge");
}

#[test]
fn flynt_elevator_292_uu_carry_and_edge_audio_no_spam() {
    let key = synth_key(101);
    let lift = Door::synthetic_elevator(
        key,
        "SynSS.PersistentLevel.WillowElevator_1",
        [1000.0, 200.0, 100.0],
        [140.0, 140.0],
        16.0,
        FLYNT_ELEVATOR_TRAVEL_UU,
        FLYNT_ELEVATOR_DURATION_SEC,
        Some("flynt_elevator".to_string()),
        Some(101),
    );
    let mut doors = DoorsState::from_doors(vec![lift]);
    assert_eq!(
        doors.door_interactivity_class(0),
        Some(DoorInteractivityClass::Elevator)
    );
    assert!(doors.drain_edge_audio_events().is_empty());

    // Start upward ride: emits exactly one ElevatorStart edge event.
    assert_eq!(
        doors.set_open_by_tag("flynt_elevator", true),
        vec![DoorAudioCue::Open]
    );
    assert_eq!(
        doors.drain_edge_audio_events(),
        vec![(key, DoorEdgeAudioEvent::ElevatorStart)]
    );

    // Repeating set_open_by_tag(true) while moving emits zero cues.
    assert!(doors.set_open_by_tag("flynt_elevator", true).is_empty());
    assert!(doors.drain_edge_audio_events().is_empty());

    // Step across the full 2.01 s Matinee duration at 60 Hz; mid-travel emits zero edge events.
    let shape = player_cylinder();
    let mut player_pos: V3 = [1000.0, 200.0, 182.0];
    let mut arrivals = Vec::new();
    let mut total_carry_z = 0.0_f64;
    let dt = 1.0_f32 / 60.0;
    for _ in 0..140 {
        let res = doors.step_with_rider_carry(dt, player_pos, &shape);
        player_pos[2] += res.rider_carry_delta[2];
        total_carry_z += res.rider_carry_delta[2];
        arrivals.extend(doors.drain_edge_audio_events());
        assert!(
            res.updates.iter().all(|u| u.collision_enabled),
            "elevator collision stays enabled across full travel"
        );
    }

    assert_eq!(doors.doors()[0].phase, DoorPhase::Open);
    assert!(
        (total_carry_z - f64::from(FLYNT_ELEVATOR_TRAVEL_UU)).abs() < 1.0,
        "rider must be carried +292 uu (got {total_carry_z})"
    );
    assert_eq!(arrivals, vec![(key, DoorEdgeAudioEvent::ElevatorArrive)]);

    // Hitch clamp check: a huge 2.0 s stall clamps to MAX_DOOR_STEP_DT_SEC (0.25 s) on elevators.
    assert_eq!(
        doors.set_open_by_tag("flynt_elevator", false),
        vec![DoorAudioCue::Close]
    );
    assert_eq!(
        doors.drain_edge_audio_events(),
        vec![(key, DoorEdgeAudioEvent::ElevatorStart)]
    );
    let _ = doors.step_with_rider_carry(2.0, player_pos, &shape);
    assert!(
        doors.doors()[0].progress > 0.0,
        "elevator dt clamp must prevent instant 1-frame teleportation"
    );
    let expected_step = MAX_DOOR_STEP_DT_SEC / FLYNT_ELEVATOR_DURATION_SEC;
    assert!((doors.doors()[0].progress - (1.0 - expected_step)).abs() < 1e-3);
    assert!(doors.drain_edge_audio_events().is_empty());
}

#[test]
fn boom_drawbridge_and_sanctuary_gate_matinee_durations_edge_cues() {
    let bridge_key = synth_key(201);
    let gate_key = synth_key(202);
    let bridge = Door::synthetic_sliding(
        bridge_key,
        "SynSS.PersistentLevel.BoomDrawbridge_0",
        [500.0, 0.0, 0.0],
        [0.0, 0.0, 320.0],
        BOOM_DRAWBRIDGE_DURATION_SEC,
        DoorLockState::Unlocked,
        Some("boom_drawbridge".to_string()),
        Some(201),
    );
    let sanctuary_gate = Door::synthetic_sliding(
        gate_key,
        "SynIce.PersistentLevel.SanctuaryOuterGate_0",
        [1500.0, 0.0, 0.0],
        [0.0, 0.0, 260.0],
        THREE_HORNS_SANCTUARY_GATE_DURATION_SEC,
        DoorLockState::Unlocked,
        Some("sanctuary_outer_gate".to_string()),
        Some(202),
    );
    let mut doors = DoorsState::from_doors(vec![bridge, sanctuary_gate]);
    let shape = player_cylinder();

    // Open both doors: exactly one DoorOpen cue each.
    assert_eq!(
        doors.set_open_by_tag("boom_drawbridge", true),
        vec![DoorAudioCue::Open]
    );
    assert_eq!(
        doors.set_open_by_tag("sanctuary_outer_gate", true),
        vec![DoorAudioCue::Open]
    );
    assert_eq!(
        doors.drain_edge_audio_events(),
        vec![
            (bridge_key, DoorEdgeAudioEvent::DoorOpen),
            (gate_key, DoorEdgeAudioEvent::DoorOpen),
        ]
    );

    // At t = 6.0 s, Sanctuary gate is open while Boom drawbridge (12.05 s) is still halfway.
    for _ in 0..6 {
        let _ = doors.step(1.0, [0.0, 0.0, 82.0], &shape);
        assert!(
            doors.drain_edge_audio_events().is_empty(),
            "non-elevator doors must not spam edge cues while moving"
        );
    }
    assert_eq!(doors.doors()[1].phase, DoorPhase::Open);
    assert!(doors.doors()[0].phase.is_moving());

    // Remaining 7 s completes Boom drawbridge with zero spam.
    for _ in 0..7 {
        let _ = doors.step(1.0, [0.0, 0.0, 82.0], &shape);
        assert!(doors.drain_edge_audio_events().is_empty());
    }
    assert_eq!(doors.doors()[0].phase, DoorPhase::Open);

    // Closing emits exactly one DoorClose per door.
    assert_eq!(
        doors.set_open_by_tag("boom_drawbridge", false),
        vec![DoorAudioCue::Close]
    );
    assert_eq!(
        doors.set_open_by_tag("sanctuary_outer_gate", false),
        vec![DoorAudioCue::Close]
    );
    assert_eq!(
        doors.drain_edge_audio_events(),
        vec![
            (bridge_key, DoorEdgeAudioEvent::DoorClose),
            (gate_key, DoorEdgeAudioEvent::DoorClose),
        ]
    );
}

#[test]
fn locked_door_attempt_emits_single_rattle_without_moving() {
    let key = synth_key(301);
    let locked = Door::synthetic_sliding(
        key,
        "SynGL.PersistentLevel.ClaptrapPlaceDoor_0",
        [300.0, 0.0, 0.0],
        [0.0, 0.0, 180.0],
        0.85,
        DoorLockState::LockedByStory {
            reason: "Power Required".to_string(),
        },
        Some("claptrap_place_door".to_string()),
        Some(301),
    );
    let mut doors = DoorsState::from_doors(vec![locked]);

    assert_eq!(doors.try_toggle_index(0), Some(DoorToggleOutcome::Locked));
    assert_eq!(doors.doors()[0].phase, DoorPhase::Closed);
    assert_eq!(doors.doors()[0].progress, 0.0);
    assert!(doors.doors()[0].collision_enabled);
    assert_eq!(
        doors.drain_edge_audio_events(),
        vec![(key, DoorEdgeAudioEvent::LockedRattle)]
    );
    // Draining again returns empty (no phantom repeat).
    assert!(doors.drain_edge_audio_events().is_empty());

    // Queue cap: repeated locked attempts without draining never exceed MAX_PENDING_EDGE_AUDIO_EVENTS.
    for _ in 0..(MAX_PENDING_EDGE_AUDIO_EVENTS + 20) {
        assert_eq!(doors.try_toggle_index(0), Some(DoorToggleOutcome::Locked));
    }
    assert_eq!(
        doors.peek_edge_audio_events().len(),
        MAX_PENDING_EDGE_AUDIO_EVENTS
    );
    let drained = doors.drain_edge_audio_events();
    assert_eq!(drained.len(), MAX_PENDING_EDGE_AUDIO_EVENTS);
    assert!(drained.iter().all(|(k, e)| *k == key && *e == DoorEdgeAudioEvent::LockedRattle));
    assert!(doors.peek_edge_audio_events().is_empty());
}

#[test]
fn non_finite_and_negative_dt_are_safely_ignored() {
    let key = synth_key(401);
    let lift = Door::synthetic_elevator(
        key,
        "SynSS.PersistentLevel.WillowElevator_1",
        [0.0, 0.0, 100.0],
        [100.0, 100.0],
        12.0,
        FLYNT_ELEVATOR_TRAVEL_UU,
        FLYNT_ELEVATOR_DURATION_SEC,
        Some("flynt_elevator".to_string()),
        Some(401),
    );
    let mut doors = DoorsState::from_doors(vec![lift]);
    let _ = doors.set_open_by_tag("flynt_elevator", true);
    let _ = doors.drain_edge_audio_events();

    let shape = player_cylinder();
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        let res = doors.step_with_rider_carry(bad_dt, [0.0, 0.0, 182.0], &shape);
        assert!(res.updates.is_empty());
        assert_eq!(res.rider_carry_delta, [0.0, 0.0, 0.0]);
        assert!(doors.doors()[0].progress.is_finite());
        assert_eq!(doors.doors()[0].progress, 0.0);
        assert!(doors.drain_edge_audio_events().is_empty());
    }
}
