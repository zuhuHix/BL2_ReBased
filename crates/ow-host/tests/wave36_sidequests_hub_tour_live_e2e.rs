//! Wave 36 E2E tests: Live wiring of `SouthernShelfOptionalQuestState` (Chapter 2) and
//! `SanctuaryHubTourState` (Chapter 4) into `EarlyCampaignController`.
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Pure CPU synthetic fixtures only (`AGENTS.md` Rule 9). Zero `wgpu`, zero raw `.sin()`/`.cos()`
//! (uses `ow_core::num`). Host quest tuning, rewards, and progression rules remain `UNVERIFIED`
//! against `Borderlands2.exe` (`AGENTS.md` Rule 7).

use ow_core::num::{cos_f64, sin_f64};
use ow_host::doors::DoorsState;
use ow_host::early_campaign::{
    CookedAnchorPose, CookedSanctuaryAnchors, EarlyCampaignController,
    EarlyCampaignInteractKind, MISSION_BEST_MINION_EVER, MISSION_CLEANING_UP_THE_BERG,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::hud_movie::MissionFanfareKind;
use ow_save::{CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

fn roundtrip_save(save: &CampaignSaveState) -> CampaignSaveState {
    let kv = encode_campaign_kv(save);
    decode_campaign_kv(&kv).expect("round-trip campaign KV save")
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

fn approach_and_interact(
    ctrl: &mut EarlyCampaignController,
    actor_id: &str,
    angle_rad: f64,
    doors: &mut DoorsState,
) -> (Option<String>, ow_host::early_campaign::EarlyCampaignInteractOutcome) {
    let target = ctrl
        .actor_position(actor_id)
        .unwrap_or_else(|| panic!("expected visible actor '{actor_id}'"));
    let dx = cos_f64(angle_rad) * 55.0;
    let dy = sin_f64(angle_rad) * 55.0;
    let player_pos = [
        (f64::from(target[0]) - dx) as f32,
        (f64::from(target[1]) - dy) as f32,
        target[2],
    ];
    let fwd = [dx as f32, dy as f32, 0.0];
    let frame = ctrl.step(0.05, player_pos, angle_rad as f32, doors);
    assert_clean_subtitles(actor_id, &frame.dialog_requests);
    let prompt = frame.interact_prompt;
    let out = ctrl
        .interact(player_pos, fwd, doors)
        .unwrap_or_else(|| panic!("expected interact outcome with '{actor_id}'"));
    (prompt, out)
}

#[test]
fn wave36_ch2_optional_quest_live_accept_turnin_hammerlock_and_reload_idempotency() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    assert_eq!(
        ctrl.chapter2_optional_quest_snapshot(),
        Some((false, 0, 4, None, false))
    );
    assert_eq!(ctrl.sanctuary_hub_tour_snapshot(), None);
    assert_eq!(ctrl.chapter2_fur_sample_target(), 4);

    // Clear Liar's Berg main wave so Hammerlock main-story turn-in & accept run first.
    let f0 = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_clean_subtitles("ch2 entry", &f0.dialog_requests);
    let bandits: Vec<[f32; 3]> = f0
        .actors
        .iter()
        .filter(|a| a.hostile && a.alive)
        .map(|a| a.feet_pos_uu)
        .collect();
    for pos in bandits {
        let _ = ctrl.apply_weapon_damage_at(pos, 35.0, 600.0, &mut doors);
    }
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::ReadyToTurnIn
    );

    // 1st Hammerlock talk: turn in Cleaning Up the Berg (main story unaffected).
    let (p1, out1) = approach_and_interact(&mut ctrl, "sir_hammerlock", 0.0, &mut doors);
    assert_eq!(p1.as_deref(), Some("[E] Turn In: Cleaning Up the Berg"));
    assert_eq!(out1.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(out1.grant_starter_shield);
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::Completed
    );
    assert!(!ctrl.chapter2_fur_quest_accepted());

    // 2nd Hammerlock talk: accept Best Minion Ever (main story unaffected).
    let (p2, _) = approach_and_interact(&mut ctrl, "sir_hammerlock", 0.0, &mut doors);
    assert_eq!(p2.as_deref(), Some("[E] Accept: Best Minion Ever"));
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Active
    );
    assert!(!ctrl.chapter2_fur_quest_accepted());

    // 3rd Hammerlock talk: live accept of optional Fur Collection branch.
    let (p3, out3) = approach_and_interact(&mut ctrl, "sir_hammerlock", 0.0, &mut doors);
    assert_eq!(p3.as_deref(), Some("[E] Accept: Fur Collection"));
    assert_eq!(out3.xp_reward, 0);
    assert!(ctrl.chapter2_fur_quest_accepted());
    assert_eq!(
        ctrl.chapter2_optional_quest_snapshot(),
        Some((true, 0, 4, None, false))
    );
    let f_acc = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_clean_subtitles("ch2 fur accept", &f_acc.dialog_requests);
    assert_eq!(
        f_acc.mission_fanfare.as_ref().map(|m| m.kind),
        Some(MissionFanfareKind::Accepted)
    );

    // Gather 4 samples (capped at 4).
    for expected in 1..=4u8 {
        assert_eq!(ctrl.chapter2_collect_fur_sample(), expected);
    }
    assert_eq!(ctrl.chapter2_collect_fur_sample(), 4);
    assert!(ctrl.chapter2_fur_collection_ready());

    // Both Hammerlock and Claptrap advertise Turn In while choice is open.
    let ct_pos = ctrl.actor_position("claptrap").expect("claptrap");
    let f_ct = ctrl.step(0.05, [ct_pos[0] - 50.0, ct_pos[1], ct_pos[2]], 0.0, &mut doors);
    assert_eq!(
        f_ct.interact_prompt.as_deref(),
        Some("[E] Turn In: Fur Collection (Claptrap)")
    );

    // Live turn-in to Sir Hammerlock locks choice and grants clean-room reward once.
    let (p4, out4) = approach_and_interact(&mut ctrl, "sir_hammerlock", 0.0, &mut doors);
    assert_eq!(
        p4.as_deref(),
        Some("[E] Turn In: Fur Collection (Sir Hammerlock)")
    );
    assert_eq!(out4.xp_reward, 150);
    assert_eq!(out4.cash_reward, 60);
    assert_eq!(
        ctrl.chapter2_optional_quest_snapshot(),
        Some((true, 4, 4, Some("hammerlock"), false))
    );
    let f_done = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_clean_subtitles("ch2 fur turnin", &f_done.dialog_requests);
    assert_eq!(
        f_done.mission_fanfare.as_ref().map(|m| m.kind),
        Some(MissionFanfareKind::Completed)
    );

    // Repeat interacts on Hammerlock & Claptrap are strictly idempotent.
    let (p5, out5) = approach_and_interact(&mut ctrl, "sir_hammerlock", 0.0, &mut doors);
    assert_eq!(p5.as_deref(), Some("[E] Talk to Sir Hammerlock"));
    assert_eq!(out5.xp_reward, 0);
    assert_eq!(out5.cash_reward, 0);
    let (p6, out6) = approach_and_interact(&mut ctrl, "claptrap", 0.0, &mut doors);
    assert_eq!(p6.as_deref(), Some("[E] Talk to Claptrap"));
    assert_eq!(out6.xp_reward, 0);
    assert_eq!(ctrl.chapter2_fur_turn_in_choice(), Some("hammerlock"));

    // Main-story mission remains active and untouched.
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Active
    );
    assert_eq!(ctrl.chapter2_beat_index(), 2);

    // Save/reload round-trip preserves snapshot and keeps sanitize_for_reload idempotent.
    let mut reloaded = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        roundtrip_save(ctrl.save_state()),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(
        reloaded.chapter2_optional_quest_snapshot(),
        Some((true, 4, 4, Some("hammerlock"), false))
    );
    let _ = reloaded.step(0.05, origin, 0.0, &mut doors);
    let _ = reloaded.sanitize_for_reload(&mut doors);
    assert_eq!(reloaded.sanitize_for_reload(&mut doors), 0);
}

#[test]
fn wave36_ch2_optional_quest_live_turnin_claptrap_and_midgemong_boss_dispatch() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    for _ in 0..4 {
        let _ = ctrl.chapter2_collect_fur_sample();
    }
    assert!(ctrl.chapter2_fur_collection_ready());

    // Live turn-in to Claptrap locks choice away from Hammerlock.
    let (p_ct, out_ct) = approach_and_interact(&mut ctrl, "claptrap", 0.3, &mut doors);
    assert_eq!(
        p_ct.as_deref(),
        Some("[E] Turn In: Fur Collection (Claptrap)")
    );
    assert_eq!(out_ct.xp_reward, 150);
    assert_eq!(out_ct.cash_reward, 60);
    assert_eq!(ctrl.chapter2_fur_turn_in_choice(), Some("claptrap"));
    assert_eq!(
        ctrl.chapter2_turn_in_fur_collection("hammerlock"),
        Err("fur_quest_already_turned_in")
    );

    // Live Midgemong defeat via notify_external_boss_defeated records both flag & boss entry.
    let out_m1 = ctrl.notify_external_boss_defeated("midgemong", None, [900.0, -400.0, 0.0], &mut doors);
    assert_eq!(out_m1.defeated_boss_ids, vec!["midgemong".to_string()]);
    assert!(ctrl.chapter2_midgemong_defeated());
    assert!(ctrl.save_state().has_story_flag("ep2_opt_midgemong_defeated"));
    assert!(ctrl.save_state().is_boss_defeated("midgemong"));
    assert_eq!(
        ctrl.chapter2_optional_quest_snapshot(),
        Some((true, 4, 4, Some("claptrap"), true))
    );

    // Repeat Midgemong notification is idempotent.
    let out_m2 = ctrl.notify_external_boss_defeated("midgemong", None, [900.0, -400.0, 0.0], &mut doors);
    assert!(out_m2.defeated_boss_ids.is_empty());

    // Main story beat remains at 1 (untouched by optional quests).
    assert_eq!(ctrl.chapter2_beat_index(), 1);

    let mut reloaded = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        roundtrip_save(ctrl.save_state()),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(
        reloaded.chapter2_optional_quest_snapshot(),
        Some((true, 4, 4, Some("claptrap"), true))
    );
    assert_eq!(reloaded.sanitize_for_reload(&mut doors), 0);
}

#[test]
fn wave36_ch4_sanctuary_hub_tour_live_npc_interact_all_six_beats_and_reload() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let anchors = CookedSanctuaryAnchors {
        roland: Some(CookedAnchorPose::new([1200.0, 0.0, 0.0], 0.0)),
        crazy_earl: Some(CookedAnchorPose::new([1600.0, 300.0, 0.0], 0.0)),
        ..CookedSanctuaryAnchors::default()
    };
    let mut ctrl = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_sanctuary_anchors(anchors.clone());

    assert_eq!(ctrl.chapter2_optional_quest_snapshot(), None);
    assert_eq!(
        ctrl.sanctuary_hub_tour_snapshot(),
        Some((
            0,
            6,
            false,
            Some("crimson_hq_briefing"),
            "Meet the command team inside headquarters",
        ))
    );

    // Visit all 6 tour NPCs out of canonical order via live interact().
    let visits = [
        ("dr_zed", "zed_med_intro", "Clinic Introduction", "crimson_hq_briefing"),
        ("marcus", "marcus_target_practice", "Firing Range Check-In", "crimson_hq_briefing"),
        ("moxxi", "moxxi_lounge_visit", "Lounge Visit", "crimson_hq_briefing"),
        ("scooter", "scooter_garage_visit", "Garage Visit", "crimson_hq_briefing"),
        ("crazy_earl", "earl_eridium_shop", "Black Market Door", "crimson_hq_briefing"),
        ("roland", "crimson_hq_briefing", "Headquarters Briefing", ""),
    ];
    for (idx, (npc, beat_slug, label, expected_next)) in visits.into_iter().enumerate() {
        let (prompt, out) = approach_and_interact(&mut ctrl, npc, 0.0, &mut doors);
        assert_eq!(out.kind, EarlyCampaignInteractKind::TalkedToNpc);
        let prompt_text = prompt.expect("prompt must exist");
        assert!(
            prompt_text.contains(label),
            "expected prompt for {npc} to contain '{label}', got '{prompt_text}'"
        );
        assert!(ctrl.is_sanctuary_hub_tour_beat_completed(beat_slug));
        let expected_count = idx + 1;
        assert_eq!(ctrl.sanctuary_hub_tour_completed_count(), expected_count);
        let frame = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert_clean_subtitles(npc, &frame.dialog_requests);
        if expected_count < 6 {
            assert_eq!(
                frame.mission_fanfare.as_ref().map(|m| m.kind),
                Some(MissionFanfareKind::ObjectiveComplete)
            );
            assert_eq!(ctrl.sanctuary_hub_tour_next_beat(), Some(expected_next));
        } else {
            assert_eq!(
                frame.mission_fanfare.as_ref().map(|m| m.kind),
                Some(MissionFanfareKind::Completed)
            );
            assert_eq!(ctrl.sanctuary_hub_tour_next_beat(), None);
        }
    }

    assert_eq!(
        ctrl.sanctuary_hub_tour_snapshot(),
        Some((6, 6, true, None, "Sanctuary hub onboarding complete"))
    );

    // Repeating all 6 NPC interacts never re-advances or drops the suffix label back in.
    for (npc, _, label, _) in visits {
        let (prompt, _) = approach_and_interact(&mut ctrl, npc, 0.0, &mut doors);
        let prompt_text = prompt.expect("repeat prompt");
        assert!(
            !prompt_text.contains(label),
            "completed beat label '{label}' must clear from prompt: '{prompt_text}'"
        );
    }
    assert_eq!(ctrl.sanctuary_hub_tour_completed_count(), 6);

    // Save/reload round-trip preserves 6/6 completion with 0 sanitize repairs.
    let mut reloaded = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        roundtrip_save(ctrl.save_state()),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_sanctuary_anchors(anchors);
    assert_eq!(
        reloaded.sanctuary_hub_tour_snapshot(),
        Some((6, 6, true, None, "Sanctuary hub onboarding complete"))
    );
    let _ = reloaded.step(0.05, origin, 0.0, &mut doors);
    let _ = reloaded.sanitize_for_reload(&mut doors);
    assert_eq!(reloaded.sanitize_for_reload(&mut doors), 0);
}

#[test]
fn wave36_strict_map_isolation_glacial_and_three_horns_unaffected() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    for map in ["Glacial_P", "Ice_P"] {
        let mut ctrl = EarlyCampaignController::for_map(
            map,
            origin,
            CampaignSaveState::new_game_opening(),
            LevelTravelPortalSet::empty(),
        );
        assert_eq!(ctrl.chapter2_optional_quest_snapshot(), None, "{map}");
        assert_eq!(ctrl.sanctuary_hub_tour_snapshot(), None, "{map}");
        assert!(!ctrl.chapter2_fur_quest_accepted(), "{map}");
        assert_eq!(ctrl.chapter2_fur_samples_collected(), 0, "{map}");
        assert_eq!(ctrl.chapter2_fur_sample_target(), 0, "{map}");
        assert!(!ctrl.chapter2_accept_fur_collection(), "{map}");
        assert!(!ctrl.complete_sanctuary_hub_tour_beat("CrimsonHqBriefing"), "{map}");

        let boss_out = ctrl.notify_external_boss_defeated("midgemong", None, origin, &mut doors);
        assert!(boss_out.defeated_boss_ids.is_empty(), "{map} must ignore Midgemong");
        assert!(!ctrl.save_state().has_story_flag("ep2_opt_midgemong_defeated"), "{map}");
        assert!(!ctrl.save_state().is_boss_defeated("midgemong"), "{map}");

        let frame = ctrl.step(0.05, origin, 0.0, &mut doors);
        assert_clean_subtitles(map, &frame.dialog_requests);
    }

    // Sanctuary ignores Midgemong & Ch2 optional quest APIs.
    let mut sanc = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(sanc.chapter2_optional_quest_snapshot(), None);
    assert!(!sanc.chapter2_accept_fur_collection());
    let sanc_m = sanc.notify_external_boss_defeated("midgemong", None, origin, &mut doors);
    assert!(sanc_m.defeated_boss_ids.is_empty());
    assert!(!sanc.save_state().is_boss_defeated("midgemong"));

    // Southern Shelf ignores Sanctuary hub tour APIs.
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(ch2.sanctuary_hub_tour_snapshot(), None);
    assert!(!ch2.complete_sanctuary_hub_tour_beat("MarcusTargetPractice"));
}

#[test]
fn wave36_partial_save_reload_normalization_and_nan_safety() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    // Partial Ch2 save with only sample 3 + boss defeat flag missing paired keys.
    let mut partial_ch2 = CampaignSaveState::default();
    partial_ch2.mark_story_flag("ep2_opt_fur_sample_3");
    partial_ch2.record_boss_defeated("midgemong");
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        partial_ch2,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(
        ch2.chapter2_optional_quest_snapshot(),
        Some((true, 3, 4, None, true))
    );
    assert!(ch2.save_state().has_story_flag("ep2_opt_fur_accepted"));
    assert!(ch2.save_state().has_story_flag("ep2_opt_fur_sample_1"));
    assert!(ch2.save_state().has_story_flag("ep2_opt_fur_sample_2"));
    assert!(ch2.save_state().has_story_flag("ep2_opt_midgemong_defeated"));

    // NaN/Inf inputs never panic or corrupt optional quest / tour state.
    let _ = ch2.step(f32::NAN, [f32::NAN, f32::INFINITY, 0.0], f32::NEG_INFINITY, &mut doors);
    assert!(ch2.interact([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).is_none());
    assert_eq!(
        ch2.chapter2_optional_quest_snapshot(),
        Some((true, 3, 4, None, true))
    );
    let _ = ch2.sanitize_for_reload(&mut doors);
    assert_eq!(ch2.sanitize_for_reload(&mut doors), 0);

    let mut sanc = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    let _ = sanc.step(f32::INFINITY, [0.0, f32::NAN, 0.0], f32::NAN, &mut doors);
    assert!(sanc.interact([0.0, f32::NAN, 0.0], [1.0, 0.0, 0.0], &mut doors).is_none());
    assert_eq!(sanc.sanctuary_hub_tour_completed_count(), 0);
}
