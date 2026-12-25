//! Synthetic E2E verification for the iconic first-time Sanctuary arrival trigger chain
//! (`Sanctuary_P` / `Sanctuary_Dynamic.upk`).
//! AI-assisted (Antigravity / Gemini Helium Medium).
//!
//! All tests are synthetic and read zero game files (`AGENTS.md` rule 9). Cooked anchor values
//! asserted here match the static read-only `Sanctuary_P` / `Sanctuary_Dynamic` observations
//! recorded during Wave 1 audit; live-game runtime parity remains **`UNVERIFIED`**.
//!
//! Run:
//! `cargo test -p ow-host --test sanctuary_arrival_e2e -- --nocapture`

use ow_assets::story_cast::StoryActorArchetype;
use ow_host::doors::DoorsState;
use ow_host::early_campaign::{
    CookedAnchorPose, CookedSanctuaryAnchors, EarlyCampaignController, MISSION_ROAD_TO_SANCTUARY,
    VO_SANCTUARY_FIRST_ARRIVAL, VO_SANCTUARY_HAMMERLOCK_GREET, VO_SANCTUARY_MARCUS_GREET,
    VO_SANCTUARY_SCOOTER_GREET,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_save::campaign::FLAG_SANCTUARY_POWER_CORE_INSTALLED;
use ow_save::{CampaignChapter, CampaignSaveState, MissionSaveStatus};

fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

fn approx_vec3(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
    approx_eq(a[0], b[0], eps) && approx_eq(a[1], b[1], eps) && approx_eq(a[2], b[2], eps)
}

#[test]
fn sanctuary_cooked_arrival_anchors_match_observed_coordinates() {
    let (spawn_pos, spawn_yaw) = EarlyCampaignController::sanctuary_arrival_spawn();
    assert!(approx_vec3(spawn_pos, [-4558.0, -10646.3, 2525.2], 0.01));
    let expected_yaw = 9280.0_f32 * (std::f32::consts::TAU / 65536.0);
    assert!(approx_eq(spawn_yaw, expected_yaw, 1e-5));

    let (station_pos, dest_pos, exit_13_pos) =
        EarlyCampaignController::sanctuary_arrival_station_anchors();
    assert!(approx_vec3(station_pos, [-4584.7, -10814.2, 2423.1], 0.01));
    assert!(approx_vec3(dest_pos, [-4584.7, -10814.2, 2473.1], 0.01));
    assert!(approx_vec3(exit_13_pos, [-4425.9, -10753.4, 2523.9], 0.01));

    let (respawn_pos, respawn_yaw) = EarlyCampaignController::sanctuary_respawn_spawn();
    assert!(approx_vec3(respawn_pos, [-2257.6, -9872.5, 2671.4], 0.01));
    assert!(approx_eq(
        respawn_yaw,
        27328.0_f32 * (std::f32::consts::TAU / 65536.0),
        1e-5
    ));

    let (ft_pos, ft_yaw) = EarlyCampaignController::sanctuary_fast_travel_spawn();
    assert!(approx_vec3(ft_pos, [8194.2, 2782.6, 3678.3], 0.01));
    assert!(approx_eq(
        ft_yaw,
        16384.0_f32 * (std::f32::consts::TAU / 65536.0),
        1e-5
    ));

    assert!(approx_vec3(
        EarlyCampaignController::sanctuary_lt_davis_location(),
        [-554.7, -6762.9, 2803.7],
        0.01
    ));
    assert!(approx_vec3(
        EarlyCampaignController::sanctuary_gate_io_location(),
        [-98.9, -6960.9, 2748.0],
        0.01
    ));
    assert!(approx_eq(
        EarlyCampaignController::sanctuary_scooter_garage_door_duration_sec(),
        3.0,
        1e-5
    ));
}

#[test]
fn sanctuary_first_arrival_trigger_chain_to_free_roam_is_complete_and_idempotent() {
    let mut save = CampaignSaveState::default();
    save.chapter = CampaignChapter::Sanctuary;
    save.start_mission(MISSION_ROAD_TO_SANCTUARY, true);
    save.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);

    let (spawn_pos, spawn_yaw) = EarlyCampaignController::sanctuary_arrival_spawn();
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Sanctuary_P",
        spawn_pos,
        save,
        LevelTravelPortalSet::empty(),
    );

    assert!(!ctrl.is_sanctuary_free_roam_ready());
    let f0 = ctrl.step(0.016, spawn_pos, spawn_yaw, &mut doors);
    assert_eq!(ctrl.active_chapter(), CampaignChapter::Sanctuary);
    assert_eq!(
        f0.world_discovery.as_ref().map(|w| w.area_name.as_str()),
        Some("SANCTUARY")
    );

    // Core hub NPCs + Lt. Davis are immediately available and friendly.
    let npcs = ctrl.sanctuary_hub_npcs_available();
    for required in [
        "lt_davis",
        "marcus",
        "scooter",
        "sir_hammerlock",
        "dr_zed",
        "moxxi",
        "claptrap",
    ] {
        assert!(
            npcs.contains(&required),
            "expected Sanctuary NPC {required} to be available, got {npcs:?}"
        );
    }

    // 1. Entry trigger (`WillowTrigger_12`).
    let _ = ctrl.advance_sanctuary_arrival_trigger("WillowTrigger_12", &mut doors);
    assert_eq!(
        ctrl.save_state().mission_status("welcome_to_sanctuary"),
        MissionSaveStatus::Active
    );

    // 2. Lt. Davis moonshots callout (`WillowTrigger_25`).
    let _ = ctrl.advance_sanctuary_arrival_trigger("DavisMoonshots", &mut doors);
    let f_davis = ctrl.step(0.05, spawn_pos, spawn_yaw, &mut doors);
    assert!(
        f_davis
            .dialog_requests
            .iter()
            .any(|d| d.speaker == "Lt. Davis" && !d.is_echo),
        "DavisMoonshots must emit Lt. Davis callout"
    );

    // 3. Main Sanctuary gate open (`WillowTrigger_7` / `Opengate`).
    let gate_unlocked = ctrl.advance_sanctuary_arrival_trigger("Opengate", &mut doors);
    assert!(gate_unlocked.iter().any(|t| t == "sanctuary_gate"));
    assert!(gate_unlocked.iter().any(|t| t == "SanctuaryGate"));

    // 4. Welcome trigger (`WillowTrigger_27`) emits Hammerlock welcome (Angel may already have
    // fired on map entry).
    let _ = ctrl.advance_sanctuary_arrival_trigger("Welcome", &mut doors);
    let f_welcome = ctrl.step(0.05, spawn_pos, spawn_yaw, &mut doors);
    assert!(
        f_welcome
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_SANCTUARY_HAMMERLOCK_GREET)),
        "Welcome trigger must emit Hammerlock greeting ({VO_SANCTUARY_HAMMERLOCK_GREET})"
    );
    let _ = VO_SANCTUARY_FIRST_ARRIVAL;

    // 5. Handsome Jack arrival broadcast (`WillowTrigger_28`).
    let _ = ctrl.advance_sanctuary_arrival_trigger("Jack", &mut doors);
    let f_jack = ctrl.step(0.05, spawn_pos, spawn_yaw, &mut doors);
    assert!(
        f_jack
            .dialog_requests
            .iter()
            .any(|d| d.speaker == "Handsome Jack" && d.is_echo),
        "Jack trigger must emit Handsome Jack ECHO broadcast"
    );

    // 6. Scooter's garage doors (`WillowTrigger_15` / `Overhere`).
    let scooter_doors = ctrl.advance_sanctuary_arrival_trigger("Overhere", &mut doors);
    assert!(scooter_doors.iter().any(|t| t == "InterpActor_42"));
    assert!(scooter_doors.iter().any(|t| t == "InterpActor_43"));
    let f_scooter = ctrl.step(0.05, spawn_pos, spawn_yaw, &mut doors);
    assert!(
        f_scooter
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_SANCTUARY_SCOOTER_GREET)),
        "Overhere trigger must emit Scooter garage callout"
    );

    // 7. Crimson Raiders HQ (`WillowTrigger_17`) completes Welcome to Sanctuary & hands off to
    // free roam without locking any doors.
    let hq_doors = ctrl.advance_sanctuary_arrival_trigger("CrimsonRaidersHQ", &mut doors);
    assert!(hq_doors.iter().any(|t| t == "sanctuary_gate"));
    assert!(hq_doors.iter().any(|t| t == "InterpActor_42"));
    assert!(hq_doors.iter().any(|t| t == "InterpActor_43"));
    let f_hq = ctrl.step(0.05, spawn_pos, spawn_yaw, &mut doors);
    assert!(ctrl.is_sanctuary_free_roam_ready());
    assert_eq!(
        ctrl.save_state().mission_status("welcome_to_sanctuary"),
        MissionSaveStatus::Completed
    );
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY),
        MissionSaveStatus::Completed
    );
    assert!(
        f_hq.dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_SANCTUARY_MARCUS_GREET)),
        "HQ handoff must cue Marcus free-roam welcome"
    );

    // Every trigger stage is recorded complete.
    for (stage, done) in ctrl.sanctuary_arrival_stage_summary() {
        assert!(done, "expected arrival stage {stage} to be complete");
    }

    // Re-firing every intro trigger (including after save/reload) is strictly idempotent.
    let saved = ctrl.save_state().clone();
    let mut reloaded = EarlyCampaignController::for_map(
        "Sanctuary_P",
        spawn_pos,
        saved,
        LevelTravelPortalSet::empty(),
    );
    assert!(reloaded.is_sanctuary_free_roam_ready());
    for trigger in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        let again = reloaded.advance_sanctuary_arrival_trigger(trigger, &mut doors);
        assert!(
            again.is_empty(),
            "re-firing {trigger} after reload must not re-run door transitions"
        );
    }
    let f_reload = reloaded.step(0.05, spawn_pos, spawn_yaw, &mut doors);
    assert!(
        f_reload.dialog_requests.is_empty(),
        "re-firing intro triggers after reload must emit zero duplicate dialog lines, got {:?}",
        f_reload.dialog_requests
    );
}

#[test]
fn sanctuary_cooked_anchors_populate_optional_hq_and_hub_npcs() {
    let mut anchors = CookedSanctuaryAnchors::default();
    anchors.roland = Some(CookedAnchorPose::new([100.0, 200.0, 300.0], 0.5));
    anchors.lilith = Some(CookedAnchorPose::new([150.0, 210.0, 300.0], 1.0));
    anchors.tannis = Some(CookedAnchorPose::new([200.0, 220.0, 300.0], 1.5));
    anchors.crazy_earl = Some(CookedAnchorPose::new([250.0, 230.0, 300.0], 2.0));

    let (spawn_pos, spawn_yaw) = EarlyCampaignController::sanctuary_arrival_spawn();
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Sanctuary_P",
        spawn_pos,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_sanctuary_anchors(anchors);

    let frame = ctrl.step(0.016, spawn_pos, spawn_yaw, &mut doors);
    for (id, arch) in [
        ("roland", StoryActorArchetype::Roland),
        ("lilith", StoryActorArchetype::Lilith),
        ("tannis", StoryActorArchetype::Tannis),
        ("crazy_earl", StoryActorArchetype::CrazyEarl),
    ] {
        assert!(
            frame
                .actors
                .iter()
                .any(|a| a.id == id && a.archetype == arch && !a.hostile),
            "expected cooked Sanctuary NPC {id} ({arch:?}) to be present"
        );
    }
}
