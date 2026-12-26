//! Wave 32 E2E regression tests: Chapters 1-4 campaign pacing, Kismet live-authority
//! determinism, VO/subtitle placeholder scrubbing, and anti-softlock reload invariants.
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! All tests use purely synthetic invented fixtures (`AGENTS.md` Rule 9). Host pacing rules and
//! progression invariants remain `UNVERIFIED` against `Borderlands2.exe` (`AGENTS.md` Rule 7).

use ow_assets::localization::GameTextCatalog;
use ow_assets::scene::ExportKey;
use ow_assets::wwise::fnv1_32;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_KNUCKLE_DRAGGER,
    DOOR_TAG_BOOM_BEWM_GATE, DOOR_TAG_FLYNT_ELEVATOR, DOOR_TAG_GLACIAL_BACK_EXIT,
    DOOR_TAG_GLACIAL_COURTYARD_GATE, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
    DOOR_TAG_GLACIAL_DOGGY_DOOR, DOOR_TAG_GLACIAL_FRONT_DOOR, DOOR_TAG_GLACIAL_GATE,
    DOOR_TAG_GLACIAL_SIDE_DOOR, DOOR_TAG_LIARS_BERG_BARRIER, DOOR_TAG_SANCTUARY_OUTER_GATE,
    EarlyCampaignController, FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS, FLAG_CATCH_A_RIDE_ACTIVATED,
    FLAG_CLAPTRAP_EYE_PICKED_UP, FLAG_EYE_RIP_COMPLETED, FLAG_GLACIAL_EXIT_UNLOCKED,
    FLAG_GLACIAL_GATE_UNLOCKED, FLAG_GOT_FIRST_GUN, FLAG_POWER_CORE_COLLECTED,
    FLAG_REISS_BANDITS_DEFEATED, FLAG_SANCTUARY_GATE_POWERED,
    INTERACTABLE_FLYNT_ELEVATOR_LEVER, INTERACTABLE_SANCTUARY_POWER_SOCKET,
    MISSION_BEST_MINION_EVER, VO_EP1_EYE_RECOVERED, VO_EP1_INTRO_DIG,
    VO_EP2_BOOM_BEWM_ENCOUNTER, VO_EP2_FLYNT_DEFEAT, VO_EP2_LIARS_BERG_ARRIVAL,
    VO_EP3_ARRIVAL_SCOOTER, VO_EP3_CATCH_A_RIDE_ONLINE, VO_EP3_POWER_CORE_PICKUP,
    VO_EP3_REISS_DISTRESS, VO_EP3_SANCTUARY_GATE_POWERED, VO_SANCTUARY_FIRST_ARRIVAL,
};
use ow_host::fast_travel_station::{LevelTravelPortal, LevelTravelPortalSet};
use ow_host::vehicles::VehicleWorldManager;
use ow_save::{CampaignChapter, CampaignSaveState, MissionSaveStatus};

fn step_doors_dt(doors: &mut DoorsState, dt: f32, player_pos: [f32; 3]) {
    let shape = ow_assets::movement::collide::Shape::Cylinder {
        radius: 34.0,
        half_height: 88.0,
    };
    let _ = doors.step(
        dt,
        [
            f64::from(player_pos[0]),
            f64::from(player_pos[1]),
            f64::from(player_pos[2]) + 88.0,
        ],
        &shape,
    );
}

fn locked_door(export: i32, tag: &str, pos: [f32; 3]) -> Door {
    Door::synthetic_sliding(
        ExportKey { level: 0, export },
        tag,
        pos,
        [0.0, 0.0, 220.0],
        0.2,
        DoorLockState::LockedByStory {
            reason: "Story locked".to_string(),
        },
        Some(tag.to_string()),
        None,
    )
}

fn glacial_doors() -> DoorsState {
    DoorsState::from_doors(vec![
        locked_door(1, DOOR_TAG_GLACIAL_FRONT_DOOR, [120.0, 0.0, 0.0]),
        locked_door(2, DOOR_TAG_GLACIAL_SIDE_DOOR, [180.0, 120.0, 0.0]),
        locked_door(3, DOOR_TAG_GLACIAL_GATE, [220.0, -120.0, 0.0]),
        locked_door(4, DOOR_TAG_GLACIAL_DOGGY_DOOR, [300.0, 0.0, 0.0]),
        locked_door(5, DOOR_TAG_GLACIAL_COURTYARD_GATE, [560.0, 0.0, 0.0]),
        locked_door(6, DOOR_TAG_GLACIAL_BACK_EXIT, [820.0, 0.0, 0.0]),
        locked_door(7, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, [1120.0, 0.0, 0.0]),
        locked_door(8, "windshear_exit_gate", [1750.0, 0.0, 0.0]),
    ])
}

fn southern_shelf_doors() -> DoorsState {
    DoorsState::from_doors(vec![
        locked_door(10, DOOR_TAG_LIARS_BERG_BARRIER, [650.0, 0.0, 0.0]),
        locked_door(11, DOOR_TAG_BOOM_BEWM_GATE, [1450.0, 0.0, 0.0]),
        locked_door(12, DOOR_TAG_FLYNT_ELEVATOR, [2250.0, 0.0, 0.0]),
    ])
}

fn three_horns_doors() -> DoorsState {
    DoorsState::from_doors(vec![locked_door(
        20,
        DOOR_TAG_SANCTUARY_OUTER_GATE,
        [2400.0, 0.0, 0.0],
    )])
}

fn sanctuary_doors() -> DoorsState {
    DoorsState::from_doors(
        [
            "sanctuary_gate",
            "SanctuaryGate",
            "InterpActor_42",
            "InterpActor_43",
            "scooter_garage",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, tag)| locked_door(30 + i as i32, tag, [i as f32 * 100.0, 0.0, 0.0]))
        .collect(),
    )
}

fn assert_clean_subtitles(context: &str, dialogs: &[ow_host::audio::DialogLineRequest]) {
    for req in dialogs {
        let upper = req.subtitle_text.to_ascii_uppercase();
        assert!(
            req.subtitle_text.is_empty(),
            "{context}: unlocalized dialog for {:?} leaked subtitle {:?}",
            req.event_name,
            req.subtitle_text
        );
        assert!(!upper.contains("[UNVERIFIED]"));
        assert!(!upper.contains("PLACEHOLDER"));
        assert!(!upper.contains("TODO:"));
    }
}

#[test]
fn wave32_glacial_mid_beat_blind_exit_reload_never_softlocks() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = glacial_doors();
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag("hud_booted");
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);

    // Reload mid-beat right after pistol pickup (BlindExitStage::ToDoggyDoor):
    // DoggyDoor -> CourtyardGate -> BackExit -> CrevasseContainer must advance monotonically.
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        save.clone(),
        LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
            "GlacialToWaterfront",
            "Southern Shelf",
            "Glacial_P",
            "SouthernShelf_P",
            "FromGlacial",
            [1850.0, 0.0, 0.0],
            200.0,
            true,
            Some(FLAG_GLACIAL_EXIT_UNLOCKED.to_string()),
        )]),
    );
    for _ in 0..40 {
        let ct = ctrl.actor_position("claptrap").unwrap_or(origin);
        let f = ctrl.step(0.15, ct, 0.0, &mut doors);
        assert_clean_subtitles("Glacial blind exit", &f.dialog_requests);
        step_doors_dt(&mut doors, 0.25, ct);
    }
    assert!(
        ctrl.save_state().has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED),
        "blind exit sequence must unlock glacial gate without stalling"
    );
    assert!(
        doors
            .door_by_tag(DOOR_TAG_GLACIAL_DOGGY_DOOR)
            .is_some_and(|d| !d.is_locked() && d.phase.is_open_or_opening()),
        "Doggy Door must be unlocked and opening"
    );
    assert!(
        doors
            .door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE)
            .is_some_and(|d| !d.is_locked() && d.phase.is_open_or_opening()),
        "Courtyard Gate must be unlocked and opening"
    );
    assert!(
        doors
            .door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT)
            .is_some_and(|d| !d.is_locked() && d.phase.is_open_or_opening()),
        "Back Exit must be unlocked and opening"
    );

    // Mid-beat reload when CrevasseContainer is still closed keeps progression intact & idempotent.
    let mut mid_doors = glacial_doors();
    for tag in [
        DOOR_TAG_GLACIAL_DOGGY_DOOR,
        DOOR_TAG_GLACIAL_COURTYARD_GATE,
        DOOR_TAG_GLACIAL_BACK_EXIT,
    ] {
        mid_doors.unlock_by_tag(tag);
        let _ = mid_doors.set_open_by_tag(tag, true);
    }
    step_doors_dt(&mut mid_doors, 1.0, origin);
    let mut reloaded = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        ctrl.save_state().clone(),
        LevelTravelPortalSet::empty(),
    );
    let _ = reloaded.sanitize_for_reload(&mut mid_doors);
    assert_eq!(reloaded.sanitize_for_reload(&mut mid_doors), 0);
    for _ in 0..30 {
        let ct = reloaded.actor_position("claptrap").unwrap_or(origin);
        let f = reloaded.step(0.25, ct, 0.0, &mut mid_doors);
        assert_clean_subtitles("Glacial reloaded crevasse", &f.dialog_requests);
        step_doors_dt(&mut mid_doors, 0.25, ct);
    }
    assert!(
        mid_doors
            .door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER)
            .is_some_and(|d| !d.is_locked() && d.phase.is_open_or_opening()),
        "reloaded blind exit must still unlock and open HyperionContainerDoor"
    );
}

#[test]
fn wave32_live_kismet_authority_handoff_and_cross_chapter_short_id_correlation() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = glacial_doors();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );

    // While live Kismet owns authority, host white fade is suppressed (0.0) while raw fade stays active.
    ctrl.set_kismet_live_authority(true);
    assert!(ctrl.opening_white_fade_alpha_raw() > 0.95);
    assert_eq!(ctrl.fade_from_white_alpha(), 0.0);

    // Live Kismet fires VO_EP1_INTRO_DIG via Wwise ShortId -> correlates with event name immediately.
    let dig_sid = fnv1_32(&VO_EP1_INTRO_DIG.to_ascii_lowercase());
    assert!(ctrl.mark_live_kismet_vo_short_id_fired(dig_sid));
    assert!(!ctrl.mark_live_kismet_vo_fired(VO_EP1_INTRO_DIG));
    assert!(ctrl.was_live_kismet_vo_fired(VO_EP1_INTRO_DIG));
    assert!(ctrl.is_vo_already_fired(&format!("id:{dig_sid}")));

    // Releasing authority restores host fade and never double-emits VO_EP1_INTRO_DIG.
    ctrl.set_kismet_live_authority(false);
    assert!(ctrl.fade_from_white_alpha() > 0.9);
    let f = ctrl.step(0.6, origin, 0.0, &mut doors);
    assert!(
        !f.dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)),
        "VO_EP1_INTRO_DIG fired by live Kismet must stay suppressed after release"
    );

    // Cross-chapter ShortId <-> event-name correlation covers Ch2, Ch3, and Ch4 cooked events.
    for ev in [
        VO_EP2_LIARS_BERG_ARRIVAL,
        VO_EP2_BOOM_BEWM_ENCOUNTER,
        VO_EP2_FLYNT_DEFEAT,
        VO_EP3_ARRIVAL_SCOOTER,
        VO_EP3_CATCH_A_RIDE_ONLINE,
        VO_EP3_REISS_DISTRESS,
        VO_EP3_POWER_CORE_PICKUP,
        VO_EP3_SANCTUARY_GATE_POWERED,
        VO_SANCTUARY_FIRST_ARRIVAL,
    ] {
        let stripped = ev.to_ascii_lowercase();
        let stripped = stripped.strip_prefix("ak_").unwrap_or(&stripped);
        let sid = fnv1_32(stripped);
        assert!(
            ctrl.mark_live_kismet_vo_short_id_fired(sid),
            "ShortId correlation should accept first firing for {ev}"
        );
        assert!(
            ctrl.was_live_kismet_vo_fired(ev),
            "ShortId {sid} must correlate back to {ev}"
        );
    }
}

#[test]
fn wave32_all_four_chapters_emit_zero_placeholder_subtitles_and_keep_vo_events() {
    let origin = [0.0_f32, 0.0, 0.0];

    // Chapter 1: empty catalog scrubs stand-ins while keeping Wwise event names.
    let mut ch1_doors = glacial_doors();
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_text_catalog(GameTextCatalog::default());
    let f1 = ch1.step(0.05, origin, 0.0, &mut ch1_doors);
    assert!(
        f1.dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG))
    );
    assert_clean_subtitles("Ch1 arrival", &f1.dialog_requests);

    // Chapter 2: arrival + all story beat VOs.
    let mut ch2_doors = southern_shelf_doors();
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_text_catalog(GameTextCatalog::default());
    let f2 = ch2.step(0.05, origin, 0.0, &mut ch2_doors);
    assert_clean_subtitles("Ch2 arrival", &f2.dialog_requests);
    for beat in [
        "liars_berg_welcome",
        "eye_repair",
        "berg_cleared",
        "shield_gift",
        "fuse_box",
        "boom_bewm_defeat",
        "flynt_elevator",
        "board_boat",
    ] {
        assert!(ch2.trigger_chapter2_story_beat_vo(beat));
        let fb = ch2.step(0.05, origin, 0.0, &mut ch2_doors);
        assert_clean_subtitles(beat, &fb.dialog_requests);
        assert!(fb.dialog_requests.iter().all(|d| d.event_name.is_some()));
    }

    // Chapter 3: locked Catch-A-Ride Scooter prompt (`three_horns.rs:528`), beats & gate power.
    let mut ch3_doors = three_horns_doors();
    let mut vehicles = VehicleWorldManager::for_map("Ice_P", true);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_text_catalog(GameTextCatalog::default());
    assert_eq!(ch3.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles), 0);
    let f3 = ch3.step(0.05, origin, 0.0, &mut ch3_doors);
    let scooter = f3
        .dialog_requests
        .iter()
        .find(|d| d.event_name.as_deref() == Some(VO_EP3_ARRIVAL_SCOOTER))
        .expect("Scooter Catch-A-Ride VO must still fire");
    assert!(scooter.subtitle_text.is_empty());
    assert_clean_subtitles("Ch3 locked Catch-A-Ride", &f3.dialog_requests);
    assert!(
        ch3.save_state().has_story_flag("ep3_arrival_vo_played"),
        "early locked Catch-A-Ride VO must persist one-shot flag across reload"
    );
    for beat in ["arrival_angel", "bridge_collapse", "sanctuary_gate_davis"] {
        assert!(ch3.trigger_chapter3_story_beat_vo(beat));
        let fb = ch3.step(0.05, origin, 0.0, &mut ch3_doors);
        assert_clean_subtitles(beat, &fb.dialog_requests);
        assert!(fb.dialog_requests.iter().all(|d| d.event_name.is_some()));
    }

    // Chapter 4: all 7 arrival triggers + all 11 NPC intro VOs.
    let mut ch4_doors = sanctuary_doors();
    let mut ch4 = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_text_catalog(GameTextCatalog::default());
    let f4 = ch4.step(0.05, origin, 0.0, &mut ch4_doors);
    assert_clean_subtitles("Ch4 arrival", &f4.dialog_requests);
    for trig in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        let _ = ch4.advance_sanctuary_arrival_trigger(trig, &mut ch4_doors);
        let ft = ch4.step(0.05, origin, 0.0, &mut ch4_doors);
        assert_clean_subtitles(trig, &ft.dialog_requests);
    }
    for npc in [
        "lt_davis",
        "roland",
        "scooter",
        "dr_zed",
        "tannis",
        "marcus",
        "moxxi",
        "crazy_earl",
        "lilith",
        "sir_hammerlock",
        "claptrap",
    ] {
        assert!(ch4.trigger_sanctuary_npc_intro_vo(npc));
        let fn_out = ch4.step(0.05, origin, 0.0, &mut ch4_doors);
        assert_clean_subtitles(npc, &fn_out.dialog_requests);
    }
}

#[test]
fn wave32_chapters_1_to_4_continuous_transitions_and_reload_idempotency() {
    let origin = [0.0_f32, 0.0, 0.0];

    // Chapter 1 -> Chapter 2
    let mut ch1_doors = glacial_doors();
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    assert!(ch1.validate_first_hour_transition_readiness().is_err());
    let mut s1 = ch1.save_state().clone();
    s1.mark_story_flag(FLAG_GOT_FIRST_GUN);
    s1.record_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER);
    s1.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
    s1.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
    ch1 = EarlyCampaignController::for_map("Glacial_P", origin, s1, LevelTravelPortalSet::empty());
    assert!(ch1.sanitize_for_reload(&mut ch1_doors) > 0);
    assert_eq!(ch1.sanitize_for_reload(&mut ch1_doors), 0);
    assert_eq!(
        ch1.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::SouthernShelf))
    );
    // Reloading completed Ch1 must never re-emit VO_EP1_EYE_RECOVERED or VO_EP1_INTRO_DIG.
    let f1r = ch1.step(0.05, origin, 0.0, &mut ch1_doors);
    assert!(
        !f1r.dialog_requests.iter().any(|d| {
            matches!(
                d.event_name.as_deref(),
                Some(VO_EP1_INTRO_DIG | VO_EP1_EYE_RECOVERED)
            )
        })
    );

    // Chapter 2: out-of-order Flynt defeat must monotonically complete `MISSION_BEST_MINION_EVER`
    // and unlock Boom & Bewm + Flynt elevator gates.
    let mut ch2_doors = southern_shelf_doors();
    let mut s2 = ch1.save_state().clone();
    s2.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED_ALIAS);
    let mut ch2 =
        EarlyCampaignController::for_map("SouthernShelf_P", origin, s2, LevelTravelPortalSet::empty());
    assert!(ch2.sanitize_for_reload(&mut ch2_doors) > 0);
    assert_eq!(ch2.sanitize_for_reload(&mut ch2_doors), 0);
    assert_eq!(
        ch2.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Completed
    );
    assert!(ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
    assert!(ch2.save_state().is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT));
    assert!(
        ch2.interactables()
            .get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
            .is_some()
    );
    assert_eq!(
        ch2.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::ThreeHornsDivide))
    );

    // Chapter 3 -> Chapter 4: Power Core + gate open unlocks Sanctuary transition cleanly.
    let mut ch3_doors = three_horns_doors();
    let mut vehicles = VehicleWorldManager::for_map("Ice_P", true);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        ch2.save_state().clone(),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(ch3.sync_chapter3_catch_a_ride_lock(&mut vehicles), 0);
    assert!(vehicles.is_station_locked(0));
    let mut s3 = ch3.save_state().clone();
    s3.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
    ch3 = EarlyCampaignController::for_map("Ice_P", origin, s3, LevelTravelPortalSet::empty());
    assert_eq!(ch3.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles), 1);
    assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    assert!(ch3.open_chapter3_sanctuary_main_gate(&mut ch3_doors));
    assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(
        ch3.interactables()
            .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
            .is_some()
    );
    assert_eq!(ch3.sanitize_for_reload(&mut ch3_doors), 0);
    assert_eq!(
        ch3.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::Sanctuary))
    );

    // Reload completed Ch3: zero duplicate Scooter / Roland one-shot VO.
    let mut ch3_reloaded = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        ch3.save_state().clone(),
        LevelTravelPortalSet::empty(),
    );
    let f3r = ch3_reloaded.step(0.05, origin, 0.0, &mut ch3_doors);
    assert!(!f3r.dialog_requests.iter().any(|d| {
        matches!(
            d.event_name.as_deref(),
            Some(VO_EP3_ARRIVAL_SCOOTER | VO_EP3_SANCTUARY_GATE_POWERED)
        )
    }));

    // Chapter 4 Sanctuary arrival -> HQ free roam -> idempotent reload.
    let mut ch4_doors = sanctuary_doors();
    let mut ch4 = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        ch3.save_state().clone(),
        LevelTravelPortalSet::empty(),
    );
    let _ = ch4.advance_sanctuary_arrival_trigger("CrimsonRaidersHQ", &mut ch4_doors);
    assert_eq!(ch4.sanitize_for_reload(&mut ch4_doors), 0);
    assert_eq!(ch4.validate_first_hour_transition_readiness(), Ok(None));
    assert!(ch4.advance_sanctuary_arrival_trigger("WillowTrigger_12", &mut ch4_doors).is_empty());
}
