//! Wave 23B E2E Verification Suite — Chapters 2–4 First-Hour Side-Quest Beats, Ship/Gate
//! Checkpoints & Sanctuary Hub Tour Progression (`SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! Synthetic fixtures and invented coordinates only (`AGENTS.md` Rules 1 & 9).
//! Clean-room own-words labels; zero verbatim Gearbox dialogue or quest copy.
//! Host checkpoint anchors, reward values, and progression rules remain `UNVERIFIED`.
//! AI-assisted (Antigravity / remote zuhuPC worker).

use ow_assets::scene::ExportKey;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::early_campaign::{
    CookedChapter2Anchors, DOOR_TAG_BOOM_BEWM_GATE, DOOR_TAG_FLYNT_ELEVATOR,
    DOOR_TAG_LIARS_BERG_BARRIER, DOOR_TAG_SANCTUARY_OUTER_GATE, EarlyCampaignController,
};
use ow_host::fast_travel_station::{LevelTravelPortal, LevelTravelPortalSet};
use ow_save::campaign::FLAG_LIARS_BERG_POWER_ON;
use ow_save::{CampaignSaveState, decode_campaign_kv, encode_campaign_kv};

fn assert_send_sync<T: Send + Sync>() {}

fn roundtrip_save(save: &CampaignSaveState) -> CampaignSaveState {
    let kv = encode_campaign_kv(save);
    decode_campaign_kv(&kv).expect("round-trip [campaign] KV save")
}

fn make_locked_door(export: i32, path: &str, pos: [f32; 3], tag: &str) -> Door {
    Door::synthetic_sliding(
        ExportKey { level: 0, export },
        path,
        pos,
        [0.0, 0.0, 240.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "Story locked".to_string(),
        },
        Some(tag.to_string()),
        None,
    )
}

fn make_ch2_doors() -> DoorsState {
    DoorsState::from_doors(vec![
        make_locked_door(10, "SynCh2.Barrier", [1200.0, 0.0, 0.0], DOOR_TAG_LIARS_BERG_BARRIER),
        make_locked_door(11, "SynCh2.BoomGate", [2100.0, 0.0, 0.0], DOOR_TAG_BOOM_BEWM_GATE),
        make_locked_door(12, "SynCh2.Elevator", [2600.0, 0.0, 0.0], DOOR_TAG_FLYNT_ELEVATOR),
    ])
}

fn make_ch3_doors() -> DoorsState {
    DoorsState::from_doors(vec![make_locked_door(
        20,
        DOOR_TAG_SANCTUARY_OUTER_GATE,
        [2400.0, 0.0, 0.0],
        DOOR_TAG_SANCTUARY_OUTER_GATE,
    )])
}

fn make_ch2_portals() -> LevelTravelPortalSet {
    LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "WaterfrontToIce",
        "WaterfrontToIce",
        "SouthernShelf_P",
        "Ice_P",
        "Station_ThreeHornsDivide",
        [3400.0, 120.0, 290.0],
        200.0,
        true,
        None,
    )])
}

#[test]
fn wave23_early_campaign_controller_is_send_sync() {
    assert_send_sync::<EarlyCampaignController>();
}

#[test]
fn wave23_ch2_ship_ascent_checkpoints_respawn_and_reload_idempotency() {
    let origin = [100.0_f32, 200.0, 50.0];
    let cooked = CookedChapter2Anchors {
        boom_bewm_arena: Some([2050.0, 300.0, 60.0]),
        flynt_elevator_lever: Some([2600.0, 350.0, 80.0]),
        captain_flynt_arena: Some([3050.0, 380.0, 372.0]),
        ..CookedChapter2Anchors::default()
    };
    let mut doors = make_ch2_doors();
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        CampaignSaveState::default(),
        make_ch2_portals(),
    )
    .with_cooked_chapter2_anchors(cooked);

    assert_eq!(ctrl.chapter2_ship_ascent_checkpoint(), None);
    assert_eq!(ctrl.chapter2_ship_ascent_step_index(), None);
    assert_eq!(ctrl.chapter2_ship_ascent_respawn_anchor(), None);
    assert!(!ctrl.advance_chapter2_ship_ascent("unknown_stage"));

    let ordered = [
        ("GateBreach", "gate_breach", 0u8),
        ("lower_deck", "lower_deck", 1u8),
        ("UpperDeck", "upper_deck", 2u8),
        ("flynt_arena", "flynt_arena", 3u8),
        ("ClaptrapBoatExit", "claptrap_boat_exit", 4u8),
    ];

    let mut anchors = Vec::new();
    for (token, expected_slug, expected_idx) in ordered {
        assert!(
            ctrl.advance_chapter2_ship_ascent(token),
            "expected forward transition to {token}"
        );
        assert_eq!(ctrl.chapter2_ship_ascent_checkpoint(), Some(expected_slug));
        assert_eq!(ctrl.chapter2_ship_ascent_step_index(), Some(expected_idx));
        // Repeat must be idempotent.
        assert!(
            !ctrl.advance_chapter2_ship_ascent(token),
            "repeating {token} must be a no-op"
        );
        // Regressing to an earlier checkpoint must be rejected.
        assert!(
            !ctrl.advance_chapter2_ship_ascent("GateBreach") || expected_idx == 0,
            "regressing from {token} must return false"
        );
        let anchor = ctrl
            .chapter2_ship_ascent_respawn_anchor()
            .expect("respawn anchor must exist after checkpoint");
        assert!(anchor.iter().all(|v| v.is_finite()), "non-finite anchor: {anchor:?}");
        anchors.push(anchor);
    }

    // Distinct progression anchors across the ship ascent.
    assert_ne!(anchors[0], anchors[1]);
    assert_ne!(anchors[1], anchors[2]);
    assert_ne!(anchors[2], anchors[3]);
    assert_eq!(anchors[4], [3400.0, 120.0, 290.0]);
    assert!(ctrl.chapter2_ship_exit_unlocked());

    let summary = ctrl.chapter2_ship_ascent_summary();
    assert_eq!(summary.len(), 5);
    assert!(summary.iter().all(|(_, reached)| *reached));

    // Save/reload round-trip preserves final checkpoint and idempotency.
    let reloaded_save = roundtrip_save(ctrl.save_state());
    let mut reloaded = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        reloaded_save,
        make_ch2_portals(),
    )
    .with_cooked_chapter2_anchors(cooked);
    assert_eq!(reloaded.chapter2_ship_ascent_checkpoint(), Some("claptrap_boat_exit"));
    assert!(!reloaded.advance_chapter2_ship_ascent("LowerDeck"));
    assert!(!reloaded.advance_chapter2_ship_ascent("ClaptrapBoatExit"));
    let _ = reloaded.sanitize_for_reload(&mut doors);
    assert_eq!(reloaded.sanitize_for_reload(&mut doors), 0);

    // Wrong chapter rejects Ch2 APIs cleanly.
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    assert!(!ch3.advance_chapter2_ship_ascent("GateBreach"));
    assert_eq!(ch3.chapter2_ship_ascent_checkpoint(), None);
    assert!(ch3.chapter2_ship_ascent_summary().is_empty());
}

#[test]
fn wave23_ch2_optional_fur_branch_choice_lock_and_midgemong_idempotency() {
    let origin = [0.0_f32, 0.0, 0.0];

    // Branch A: Turn in to Hammerlock.
    let mut save_a = CampaignSaveState::default();
    save_a.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    let mut ctrl_a = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        save_a,
        make_ch2_portals(),
    );

    assert!(ctrl_a.chapter2_accept_fur_collection());
    assert!(!ctrl_a.chapter2_accept_fur_collection());
    assert_eq!(
        ctrl_a.chapter2_turn_in_fur_collection("hammerlock"),
        Err("fur_samples_incomplete")
    );
    assert_eq!(ctrl_a.chapter2_turn_in_fur_collection("nobody"), Err("invalid_turn_in_target"));

    for expected in 1..=4u8 {
        assert_eq!(ctrl_a.chapter2_collect_fur_sample(), expected);
    }
    // Additional collection caps at 4.
    assert_eq!(ctrl_a.chapter2_collect_fur_sample(), 4);
    assert!(ctrl_a.chapter2_fur_collection_ready());
    assert_eq!(
        ctrl_a.chapter2_turn_in_fur_collection("Hammerlock"),
        Ok("hammerlock_precision_reward")
    );
    assert!(!ctrl_a.chapter2_fur_collection_ready());
    assert_eq!(ctrl_a.chapter2_fur_turn_in_choice(), Some("hammerlock"));
    // Choice is locked against both repeat and alternate recipient.
    assert_eq!(
        ctrl_a.chapter2_turn_in_fur_collection("claptrap"),
        Err("fur_quest_already_turned_in")
    );

    // Midgemong optional cove miniboss idempotency.
    assert!(!ctrl_a.chapter2_midgemong_defeated());
    assert!(ctrl_a.chapter2_record_midgemong_defeat());
    assert!(!ctrl_a.chapter2_record_midgemong_defeat());
    assert!(ctrl_a.chapter2_midgemong_defeated());

    // Round-trip save/reload preserves choice lock and Midgemong clear.
    let mut doors = make_ch2_doors();
    let mut reloaded_a = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        roundtrip_save(ctrl_a.save_state()),
        make_ch2_portals(),
    );
    assert_eq!(reloaded_a.chapter2_fur_turn_in_choice(), Some("hammerlock"));
    assert_eq!(
        reloaded_a.chapter2_turn_in_fur_collection("claptrap"),
        Err("fur_quest_already_turned_in")
    );
    assert!(reloaded_a.chapter2_midgemong_defeated());
    assert!(!reloaded_a.chapter2_record_midgemong_defeat());
    let summary_a = reloaded_a.chapter2_optional_quest_summary();
    assert!(summary_a.contains(&("fur_turned_in_to_hammerlock", true)));
    assert!(summary_a.contains(&("fur_turned_in_to_claptrap", false)));
    assert!(summary_a.contains(&("midgemong_defeated", true)));
    let _ = reloaded_a.sanitize_for_reload(&mut doors);
    assert_eq!(reloaded_a.sanitize_for_reload(&mut doors), 0);

    // Branch B: Turn in to Claptrap.
    let mut ctrl_b = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        make_ch2_portals(),
    );
    for _ in 0..4 {
        let _ = ctrl_b.chapter2_collect_fur_sample();
    }
    assert_eq!(
        ctrl_b.chapter2_turn_in_fur_collection("claptrap"),
        Ok("claptrap_novelty_reward")
    );
    assert_eq!(ctrl_b.chapter2_fur_turn_in_choice(), Some("claptrap"));
    assert_eq!(
        ctrl_b.chapter2_turn_in_fur_collection("hammerlock"),
        Err("fur_quest_already_turned_in")
    );
}

#[test]
fn wave23_ch3_power_core_sequence_and_miniboss_idempotency() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = make_ch3_doors();
    let mut ctrl = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    assert_eq!(ctrl.chapter3_power_core_stage(), None);
    assert_eq!(ctrl.chapter3_power_core_step_index(), None);
    assert!(!ctrl.advance_chapter3_power_core_stage("nonexistent"));

    let ordered = [
        ("CatchARideUnlock", "catch_a_ride_unlock", 0u8),
        ("fuel_cell_retrieved", "fuel_cell_retrieved", 1u8),
        ("ReissAmbush", "reiss_ambush", 2u8),
        ("power_core_looted", "power_core_looted", 3u8),
        ("SanctuaryGatePowered", "sanctuary_gate_powered", 4u8),
        ("city_entered", "city_entered", 5u8),
    ];

    for (token, expected_slug, expected_idx) in ordered {
        assert!(ctrl.advance_chapter3_power_core_stage(token));
        assert_eq!(ctrl.chapter3_power_core_stage(), Some(expected_slug));
        assert_eq!(ctrl.chapter3_power_core_step_index(), Some(expected_idx));
        assert!(!ctrl.advance_chapter3_power_core_stage(token));
        if expected_idx > 0 {
            assert!(!ctrl.advance_chapter3_power_core_stage("CatchARideUnlock"));
        }
    }

    let summary = ctrl.chapter3_power_core_summary();
    assert_eq!(summary.len(), 6);
    assert!(summary.iter().all(|(_, done)| *done));

    // Optional minibosses grant XP + loot tag exactly once each.
    assert_eq!(ctrl.chapter3_record_miniboss_defeat("unknown_boss"), None);
    let sl_reward = ctrl
        .chapter3_record_miniboss_defeat("Savage Lee")
        .expect("first Savage Lee defeat must grant reward");
    assert!(sl_reward.0 > 0);
    assert!(!sl_reward.1.is_empty());
    assert_eq!(ctrl.chapter3_record_miniboss_defeat("savage_lee"), None);
    assert!(ctrl.chapter3_is_miniboss_defeated("savage_lee"));
    assert!(ctrl.chapter3_is_miniboss_reward_claimed("savage_lee"));

    let boll_reward = ctrl
        .chapter3_record_miniboss_defeat("boll")
        .expect("first Boll defeat must grant reward");
    assert!(boll_reward.0 > 0);
    assert!(!boll_reward.1.is_empty());
    assert_eq!(ctrl.chapter3_record_miniboss_defeat("Boll"), None);
    assert!(ctrl.chapter3_is_miniboss_defeated("boll"));
    assert!(ctrl.chapter3_is_miniboss_reward_claimed("boll"));

    // Reload round-trip preserves sequence stage and prevents double-granting loot/XP.
    let mut reloaded = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        roundtrip_save(ctrl.save_state()),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(reloaded.chapter3_power_core_stage(), Some("city_entered"));
    assert!(!reloaded.advance_chapter3_power_core_stage("ReissAmbush"));
    assert_eq!(reloaded.chapter3_record_miniboss_defeat("savage_lee"), None);
    assert_eq!(reloaded.chapter3_record_miniboss_defeat("boll"), None);
    let mb_summary = reloaded.chapter3_miniboss_summary();
    assert!(mb_summary.iter().all(|(_, done)| *done));
    let _ = reloaded.sanitize_for_reload(&mut doors);
    assert_eq!(reloaded.sanitize_for_reload(&mut doors), 0);

    // Wrong chapter rejects Ch3 APIs cleanly.
    let mut ch4 = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    assert!(!ch4.advance_chapter3_power_core_stage("CatchARideUnlock"));
    assert_eq!(ch4.chapter3_record_miniboss_defeat("savage_lee"), None);
    assert!(ch4.chapter3_miniboss_summary().is_empty());
}

#[test]
fn wave23_ch4_sanctuary_hub_tour_progression_and_reload_idempotency() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    assert_eq!(ctrl.sanctuary_hub_tour_completed_count(), 0);
    assert!(!ctrl.is_sanctuary_hub_tour_complete());
    assert_eq!(ctrl.sanctuary_hub_tour_next_beat(), Some("crimson_hq_briefing"));
    assert!(!ctrl.sanctuary_hub_tour_objective_summary().is_empty());
    assert!(!ctrl.complete_sanctuary_hub_tour_beat("not_a_real_beat"));

    // Complete out of order to prove order-independent tracking + next-pending selection.
    assert!(ctrl.complete_sanctuary_hub_tour_beat("ZedMedIntro"));
    assert!(!ctrl.complete_sanctuary_hub_tour_beat("zed_med_intro"));
    assert!(ctrl.is_sanctuary_hub_tour_beat_completed("ZedMedIntro"));
    assert_eq!(ctrl.sanctuary_hub_tour_completed_count(), 1);
    assert_eq!(ctrl.sanctuary_hub_tour_next_beat(), Some("crimson_hq_briefing"));

    assert!(ctrl.complete_sanctuary_hub_tour_beat("CrimsonHqBriefing"));
    assert_eq!(ctrl.sanctuary_hub_tour_next_beat(), Some("marcus_target_practice"));

    for beat in [
        "MarcusTargetPractice",
        "ScooterGarageVisit",
        "EarlEridiumShop",
        "MoxxiLoungeVisit",
    ] {
        assert!(ctrl.complete_sanctuary_hub_tour_beat(beat));
        assert!(!ctrl.complete_sanctuary_hub_tour_beat(beat));
    }

    assert_eq!(ctrl.sanctuary_hub_tour_completed_count(), 6);
    assert!(ctrl.is_sanctuary_hub_tour_complete());
    assert_eq!(ctrl.sanctuary_hub_tour_next_beat(), None);
    assert_eq!(
        ctrl.sanctuary_hub_tour_objective_summary(),
        "Sanctuary hub onboarding complete"
    );

    let checklist = ctrl.sanctuary_hub_tour_checklist();
    assert_eq!(checklist.len(), 6);
    assert!(checklist.iter().all(|(_, done)| *done));

    // Save/reload round-trip preserves full tour completion idempotently.
    let mut reloaded = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        roundtrip_save(ctrl.save_state()),
        LevelTravelPortalSet::empty(),
    );
    assert!(reloaded.is_sanctuary_hub_tour_complete());
    assert_eq!(reloaded.sanctuary_hub_tour_completed_count(), 6);
    assert!(!reloaded.complete_sanctuary_hub_tour_beat("MoxxiLoungeVisit"));
    let _ = reloaded.sanitize_for_reload(&mut doors);
    assert_eq!(reloaded.sanitize_for_reload(&mut doors), 0);

    // Wrong chapter rejects Ch4 hub tour mutations cleanly.
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        make_ch2_portals(),
    );
    assert!(!ch2.complete_sanctuary_hub_tour_beat("CrimsonHqBriefing"));
    assert_eq!(ch2.sanctuary_hub_tour_completed_count(), 0);
    assert!(ch2.sanctuary_hub_tour_checklist().is_empty());
}
