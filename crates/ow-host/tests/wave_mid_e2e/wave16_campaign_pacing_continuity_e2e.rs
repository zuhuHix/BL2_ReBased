//! Wave 16 #2 — First-Hour 4-Map Campaign Continuity Audit, Anti-Softlock Recovery & 3D Mission
//! Marker Anchor Descriptor E2E Suite (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! Synthetic fixtures and invented coordinates only (`AGENTS.md` Rules 1 & 9).
//! Unverified host campaign timings, offsets, and progression predicates remain `UNVERIFIED`.
//! AI-assisted (Antigravity / remote zuhuPC worker).

use ow_assets::scene::ExportKey;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_KNUCKLE_DRAGGER, DOOR_TAG_BOOM_BEWM_GATE,
    DOOR_TAG_FLYNT_ELEVATOR, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, DOOR_TAG_GLACIAL_GATE,
    DOOR_TAG_LIARS_BERG_BARRIER, DOOR_TAG_SANCTUARY_OUTER_GATE, EarlyCampaignController,
    FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_CLAPTRAP_EYE_PICKED_UP, FLAG_FLYNT_ELEVATOR_ACTIVATED,
    FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GLACIAL_GATE_UNLOCKED, FLAG_GOT_FIRST_GUN,
    FLAG_HAMMERLOCK_MET, FLAG_ICE_SANCTUARY_GATE_UNLOCKED, FLAG_LIARS_BERG_CLEARED,
    FLAG_POWER_CORE_COLLECTED, FLAG_REISS_BANDITS_DEFEATED, FLAG_SANCTUARY_GATE_POWERED,
    FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED, MISSION_BLINDSIDED, MISSION_ROAD_TO_SANCTUARY,
};
use ow_host::fast_travel_station::{LevelTravelPortal, LevelTravelPortalSet};
use ow_host::overlay::{MAX_WORLD_MISSION_MARKERS, WorldMissionMarker, WorldMissionMarkerKind};
use ow_save::campaign::{
    FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED, FLAG_CLAPTRAP_EYE_RETURNED,
    FLAG_HUD_BOOTED, FLAG_KNUCKLE_DRAGGER_DEFEATED, FLAG_LIARS_BERG_POWER_ON,
    FLAG_SANCTUARY_POWER_CORE_INSTALLED,
};
use ow_save::{CampaignChapter, CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

fn make_locked_door(export: i32, path: &str, pos: [f32; 3], tag: &str) -> Door {
    Door::synthetic_sliding(
        ExportKey { level: 0, export },
        path,
        pos,
        [0.0, 0.0, 260.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Story locked".to_string(),
        },
        Some(tag.to_string()),
        None,
    )
}

fn roundtrip_save(save: &CampaignSaveState) -> CampaignSaveState {
    let kv = encode_campaign_kv(save);
    decode_campaign_kv(&kv).expect("round-trip [campaign] KV save")
}

fn make_portal(
    id: &str,
    source_map: &str,
    dest_map: &str,
    dest_station: &str,
    pos: [f32; 3],
) -> LevelTravelPortalSet {
    LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        id,
        id,
        source_map,
        dest_map,
        dest_station,
        pos,
        200.0,
        true,
        None,
    )])
}

fn assert_markers_valid(markers: &[WorldMissionMarker], context: &str) {
    assert!(
        !markers.is_empty(),
        "{context}: expected at least one 3D mission marker"
    );
    assert!(
        markers.len() <= MAX_WORLD_MISSION_MARKERS,
        "{context}: marker count {} exceeds MAX_WORLD_MISSION_MARKERS ({MAX_WORLD_MISSION_MARKERS})",
        markers.len()
    );
    for m in markers {
        assert!(
            m.world_pos.iter().all(|v| v.is_finite()),
            "{context}: non-finite marker world_pos {:?}",
            m.world_pos
        );
        assert!(
            m.distance_uu.is_finite() && m.distance_uu >= 0.0,
            "{context}: invalid marker distance_uu {}",
            m.distance_uu
        );
        assert!(
            m.bob_phase_sec.is_finite(),
            "{context}: non-finite bob_phase_sec {}",
            m.bob_phase_sec
        );
        assert!(
            m.label.as_ref().is_some_and(|s| !s.is_empty()),
            "{context}: marker missing non-empty label"
        );
    }
}

fn has_label(markers: &[WorldMissionMarker], needle: &str) -> bool {
    markers
        .iter()
        .any(|m| m.label.as_deref().is_some_and(|l| l.contains(needle)))
}

fn is_door_unlocked(doors: &DoorsState, tag: &str) -> bool {
    doors
        .door_by_tag(tag)
        .is_some_and(|d| matches!(d.lock_state, DoorLockState::Unlocked))
}

#[test]
fn wave16_four_map_continuity_markers_and_handoff_audit() {
    let origin = [0.0_f32, 0.0, 100.0];

    // ---------------- Chapter 1: Glacial_P ----------------
    let mut save = CampaignSaveState::default();
    let mut doors_ch1 = DoorsState::from_doors(vec![
        make_locked_door(1, "SynGlacial.Gate", [820.0, 0.0, 100.0], DOOR_TAG_GLACIAL_GATE),
        make_locked_door(2, "SynGlacial.Container", [2100.0, 0.0, 100.0], DOOR_TAG_GLACIAL_CREVASSE_CONTAINER),
        make_locked_door(3, "SynGlacial.BargeExit", [2600.0, 0.0, 100.0], "windshear_exit_gate"),
    ]);
    let portals_ch1 = make_portal(
        "GlacialToWaterfront",
        "Glacial_P",
        "SouthernShelf_P",
        "Station_LiarsBerg",
        [2700.0, 0.0, 100.0],
    );

    let mut ch1 = EarlyCampaignController::for_map("Glacial_P", origin, save, portals_ch1);
    assert_eq!(ch1.first_hour_next_chapter(), Some(CampaignChapter::SouthernShelf));
    assert!(!ch1.is_first_hour_chapter_ready_for_handoff());
    let blockers_ch1 = ch1
        .validate_first_hour_transition_readiness()
        .expect_err("fresh Glacial_P should have handoff blockers");
    assert!(blockers_ch1.contains(&"first_gun_not_looted"));
    assert!(blockers_ch1.contains(&"knuckle_dragger_not_defeated"));

    // Wave 44 opening-act / pre-HUD contract: no 3D world markers before ECHO HUD bootup completes.
    let ch1_pre_boot_markers = ch1.active_chapter_world_mission_markers(origin, 0.25);
    assert!(
        ch1_pre_boot_markers.is_empty(),
        "Glacial_P pre-boot opening must suppress 3D mission markers until HUD boot completes"
    );

    // Once opening + `p1.init` HUD boot completes, emit ONLY the single active objective marker
    // ("Claptrap") without spoiling downstream Pistol Cabinet / Knuckle Dragger / Southern Shelf Exit.
    let mut booted_save = ch1.save_state().clone();
    booted_save.mark_story_flag(FLAG_HUD_BOOTED);
    let ch1_booted = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        booted_save,
        LevelTravelPortalSet::empty(),
    );
    let ch1_markers = ch1_booted.active_chapter_world_mission_markers(origin, 0.25);
    assert_markers_valid(&ch1_markers, "Glacial_P post-opening");
    assert_eq!(ch1_markers.len(), 1);
    assert!(has_label(&ch1_markers, "Claptrap"));
    assert!(!has_label(&ch1_markers, "Pistol Cabinet"));
    assert!(!has_label(&ch1_markers, "Knuckle Dragger"));
    assert!(!has_label(&ch1_markers, "Southern Shelf Exit"));

    // Verify non-finite player position and bob phase stay finite.
    let nan_markers =
        ch1_booted.chapter1_world_mission_markers([f32::NAN, 0.0, f32::INFINITY], f32::NAN);
    assert_markers_valid(&nan_markers, "Glacial_P non-finite input");

    // Simulate out-of-order / mid-mission save reload: eye returned without earlier flags set.
    let mut dirty_ch1 = ch1.save_state().clone();
    dirty_ch1.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    dirty_ch1 = roundtrip_save(&dirty_ch1);
    let portals_ch1_reload = make_portal(
        "GlacialToWaterfront",
        "Glacial_P",
        "SouthernShelf_P",
        "Station_LiarsBerg",
        [2700.0, 0.0, 100.0],
    );
    ch1 = EarlyCampaignController::for_map("Glacial_P", origin, dirty_ch1, portals_ch1_reload);
    let _repairs_ch1_first = ch1.sanitize_for_reload(&mut doors_ch1);
    assert_eq!(
        ch1.sanitize_for_reload(&mut doors_ch1),
        0,
        "Glacial_P sanitize_for_reload must be idempotent"
    );
    assert!(is_door_unlocked(&doors_ch1, DOOR_TAG_GLACIAL_GATE));
    assert!(is_door_unlocked(&doors_ch1, "windshear_exit_gate"));
    assert!(is_door_unlocked(&doors_ch1, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER));
    assert!(ch1.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
    assert!(ch1.save_state().is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER));
    assert!(ch1.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));
    assert_eq!(
        ch1.save_state().mission_status(MISSION_BLINDSIDED),
        MissionSaveStatus::Completed
    );
    assert_eq!(
        ch1.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::SouthernShelf))
    );
    save = roundtrip_save(ch1.save_state());

    // ---------------- Chapter 2: SouthernShelf_P ----------------
    let mut doors_ch2 = DoorsState::from_doors(vec![
        make_locked_door(10, "SynSS.LiarsBerg", [1280.0, 0.0, 100.0], DOOR_TAG_LIARS_BERG_BARRIER),
        make_locked_door(11, "SynSS.BoomGate", [2250.0, 0.0, 100.0], DOOR_TAG_BOOM_BEWM_GATE),
        make_locked_door(12, "SynSS.FlyntLift", [2680.0, 0.0, 100.0], DOOR_TAG_FLYNT_ELEVATOR),
    ]);
    let portals_ch2 = make_portal(
        "WaterfrontToIce",
        "SouthernShelf_P",
        "Ice_P",
        "Station_ThreeHornsDivide",
        [3400.0, 0.0, 100.0],
    );

    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, save, portals_ch2);
    assert_eq!(ch2.first_hour_next_chapter(), Some(CampaignChapter::ThreeHornsDivide));
    assert!(ch2.validate_first_hour_transition_readiness().is_err());

    let ch2_markers = ch2.active_chapter_world_mission_markers(origin, 0.5);
    assert_markers_valid(&ch2_markers, "SouthernShelf_P initial");
    assert!(has_label(&ch2_markers, "Sir Hammerlock"));
    assert!(has_label(&ch2_markers, "Claptrap"));
    assert!(has_label(&ch2_markers, "Liar's Berg Bounty Board"));
    assert!(has_label(&ch2_markers, "Boom Bewm"));
    assert!(has_label(&ch2_markers, "Captain Flynt"));
    assert!(has_label(&ch2_markers, "Claptrap's Barge"));

    // Simulate out-of-order Flynt kill before Hammerlock / Fuse / Boom Bewm flags.
    let mut dirty_ch2 = ch2.save_state().clone();
    dirty_ch2.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
    dirty_ch2 = roundtrip_save(&dirty_ch2);
    let portals_ch2_reload = make_portal(
        "WaterfrontToIce",
        "SouthernShelf_P",
        "Ice_P",
        "Station_ThreeHornsDivide",
        [3400.0, 0.0, 100.0],
    );
    ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, dirty_ch2, portals_ch2_reload);
    let _repairs_ch2_first = ch2.sanitize_for_reload(&mut doors_ch2);
    assert_eq!(
        ch2.sanitize_for_reload(&mut doors_ch2),
        0,
        "SouthernShelf_P sanitize_for_reload must be idempotent"
    );
    assert!(is_door_unlocked(&doors_ch2, DOOR_TAG_LIARS_BERG_BARRIER));
    assert!(is_door_unlocked(&doors_ch2, DOOR_TAG_BOOM_BEWM_GATE));
    assert!(is_door_unlocked(&doors_ch2, DOOR_TAG_FLYNT_ELEVATOR));
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    assert!(ch2.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
    assert!(ch2.save_state().has_story_flag(FLAG_BOOM_BEWM_DEFEATED));
    assert!(ch2.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
    assert!(ch2.save_state().is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT));
    assert!(ch2.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));
    assert_eq!(
        ch2.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::ThreeHornsDivide))
    );

    let ss_sides = ch2.first_hour_side_mission_unlocks();
    assert!(ss_sides.contains(&("Symbiosis", true)));
    assert!(ss_sides.contains(&("Shielded Favors", true)));
    assert!(ss_sides.contains(&("Handsome Jack Here!", true)));
    assert!(ss_sides.contains(&("Rock, Paper, Genocide", false)));
    save = roundtrip_save(ch2.save_state());

    // ---------------- Chapter 3: Ice_P ----------------
    let mut doors_ch3 = DoorsState::from_doors(vec![make_locked_door(
        20,
        "SynIce.SanctuaryGate",
        [2500.0, 0.0, 100.0],
        DOOR_TAG_SANCTUARY_OUTER_GATE,
    )]);
    let portals_ch3 = make_portal(
        "IceToSanctuary",
        "Ice_P",
        "Sanctuary_P",
        "Station_Sanctuary",
        [2600.0, 0.0, 100.0],
    );

    let mut ch3 = EarlyCampaignController::for_map("Ice_P", origin, save, portals_ch3);
    assert_eq!(ch3.first_hour_next_chapter(), Some(CampaignChapter::Sanctuary));
    assert!(ch3.validate_first_hour_transition_readiness().is_err());

    let ch3_markers = ch3.active_chapter_world_mission_markers(origin, 0.75);
    assert_markers_valid(&ch3_markers, "Ice_P initial");
    assert!(has_label(&ch3_markers, "Catch-A-Ride Terminal"));
    assert!(has_label(&ch3_markers, "Power Core"));
    assert!(has_label(&ch3_markers, "Corporal Reiss"));
    assert!(has_label(&ch3_markers, "Sanctuary Gate Speaker"));

    // Simulate reload with outer gate powered & Catch-A-Ride active.
    let mut dirty_ch3 = ch3.save_state().clone();
    dirty_ch3.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
    dirty_ch3.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
    dirty_ch3 = roundtrip_save(&dirty_ch3);
    let portals_ch3_reload = make_portal(
        "IceToSanctuary",
        "Ice_P",
        "Sanctuary_P",
        "Station_Sanctuary",
        [2600.0, 0.0, 100.0],
    );
    ch3 = EarlyCampaignController::for_map("Ice_P", origin, dirty_ch3, portals_ch3_reload);
    let _repairs_ch3_first = ch3.sanitize_for_reload(&mut doors_ch3);
    assert_eq!(
        ch3.sanitize_for_reload(&mut doors_ch3),
        0,
        "Ice_P sanitize_for_reload must be idempotent"
    );
    assert!(is_door_unlocked(&doors_ch3, DOOR_TAG_SANCTUARY_OUTER_GATE));
    assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(ch3.save_state().has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED));
    assert_eq!(
        ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY),
        MissionSaveStatus::Completed
    );
    assert_eq!(
        ch3.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::Sanctuary))
    );
    save = roundtrip_save(ch3.save_state());

    // ---------------- Chapter 4: Sanctuary_P ----------------
    let mut doors_ch4 = DoorsState::from_doors(vec![
        make_locked_door(30, "SynSanc.MainGate", [-98.9, -6960.9, 2748.0], "sanctuary_gate"),
        make_locked_door(31, "SynSanc.ScooterL", [0.0, 0.0, 0.0], "InterpActor_42"),
        make_locked_door(32, "SynSanc.ScooterR", [0.0, 0.0, 0.0], "InterpActor_43"),
    ]);
    let mut ch4 = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        save,
        LevelTravelPortalSet::new(Vec::new()),
    );
    assert_eq!(ch4.first_hour_next_chapter(), None);
    assert!(ch4.validate_first_hour_transition_readiness().is_err());

    let ch4_markers_pre = ch4.active_chapter_world_mission_markers(origin, 1.0);
    assert_markers_valid(&ch4_markers_pre, "Sanctuary_P arrival");
    for npc in [
        "Roland",
        "Marcus",
        "Dr. Zed",
        "Moxxi",
        "Scooter",
        "Lilith",
        "Tannis",
        "Claptrap",
        "Sanctuary Bounty Board",
    ] {
        assert!(
            has_label(&ch4_markers_pre, npc),
            "Sanctuary_P missing expected marker for {npc}"
        );
    }

    // Complete arrival sequence & verify no duplicate trigger replays.
    for trig in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        let _ = ch4.advance_sanctuary_arrival_trigger(trig, &mut doors_ch4);
    }
    assert!(ch4.advance_sanctuary_arrival_trigger("CrimsonRaidersHQ", &mut doors_ch4).is_empty());
    assert_eq!(
        ch4.sanitize_for_reload(&mut doors_ch4),
        0,
        "Sanctuary_P sanitize_for_reload must be idempotent after full arrival"
    );
    assert!(is_door_unlocked(&doors_ch4, "sanctuary_gate"));
    assert!(is_door_unlocked(&doors_ch4, "InterpActor_42"));
    assert!(is_door_unlocked(&doors_ch4, "InterpActor_43"));
    assert_eq!(ch4.validate_first_hour_transition_readiness(), Ok(None));

    let ch4_markers_post = ch4.active_chapter_world_mission_markers(origin, 1.25);
    assert_markers_valid(&ch4_markers_post, "Sanctuary_P free-roam");
    assert!(ch4_markers_post.iter().any(|m| {
        m.label.as_deref() == Some("Sanctuary Bounty Board")
            && m.kind == WorldMissionMarkerKind::AvailableGiver
    }));

    let progress = ch4.first_hour_chapter_progress_summary();
    assert!(progress.iter().all(|(_, done)| *done), "all 4 chapters should be complete: {progress:?}");

    let sides = ch4.first_hour_side_mission_unlocks();
    for quest in [
        "Symbiosis",
        "Shielded Favors",
        "Handsome Jack Here!",
        "Do No Harm",
        "Rock, Paper, Genocide",
    ] {
        assert!(
            sides.contains(&(quest, true)),
            "expected side mission {quest} unlocked after Sanctuary arrival: {sides:?}"
        );
    }
}

#[test]
fn wave16_ch1_eye_picked_up_marker_switches_to_turn_in() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut save = CampaignSaveState::default();
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
    save.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);

    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        save,
        LevelTravelPortalSet::new(Vec::new()),
    );
    let mut doors = DoorsState::from_doors(vec![make_locked_door(
        1,
        "SynGlacial.Gate",
        [820.0, 0.0, 0.0],
        DOOR_TAG_GLACIAL_GATE,
    )]);
    let _ = ch1.sanitize_for_reload(&mut doors);
    assert_eq!(ch1.sanitize_for_reload(&mut doors), 0);

    let markers = ch1.chapter1_world_mission_markers(origin, 0.0);
    assert_markers_valid(&markers, "Glacial_P turn-in");
    assert!(markers.iter().any(|m| {
        m.label.as_deref() == Some("Claptrap (Return Eye)")
            && m.kind == WorldMissionMarkerKind::ReadyTurnIn
    }));
}
