//! Wave 30B E2E Verification Suite — First-Hour Out-of-Order Anti-Softlock Hardening &
//! Story / Sanctuary / VoG / Bink Malformed & Non-Finite Input Audit (Pure CPU).
//!
//! Synthetic fixtures and invented coordinates only (`AGENTS.md` Rules 1 & 9).
//! Clean-room own-words labels; zero verbatim Gearbox dialogue or quest copy.
//! Zero headless `wgpu` / WARP device creation. Host pacing & progression rules remain `UNVERIFIED`.
//! AI-assisted (Antigravity / swarm worker w30-early-camp).

use ow_assets::scene::ExportKey;
use ow_host::angel_vog::{
    AngelPacingConfig, AngelTransmissionPacingGuard, TransmissionTriggerResult,
};
use ow_host::bink_video::{
    Bink1Header, IntroVideoSkipKey, IntroVideoTransitionState, clamp_av_drift_sec,
    compute_frame_pacing, parse_bink1_header, parse_bink2_header, parse_owb2_stream_header,
};
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_KNUCKLE_DRAGGER, Chapter1RendezvousRole,
    CookedChapter1Anchors, CookedRendezvousGate, CookedTriggerShape, DOOR_TAG_BOOM_BEWM_GATE,
    DOOR_TAG_FLYNT_ELEVATOR, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, DOOR_TAG_GLACIAL_GATE,
    DOOR_TAG_LIARS_BERG_BARRIER, DOOR_TAG_SANCTUARY_OUTER_GATE, EarlyCampaignController,
    EarlyCampaignInteractKind, FLAG_CLAPTRAP_EYE_PICKED_UP, FLAG_EYE_RIP_COMPLETED,
    FLAG_FLYNT_ELEVATOR_ACTIVATED, FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GLACIAL_GATE_UNLOCKED,
    FLAG_POWER_CORE_COLLECTED, FLAG_REISS_BANDITS_DEFEATED, FLAG_SANCTUARY_ARRIVAL_VO_PLAYED,
    FLAG_SANCTUARY_GATE_POWERED, FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED, INTERACTABLE_CLAPTRAP_EYE,
    MISSION_BEST_MINION_EVER, MISSION_BLINDSIDED, MISSION_CLEANING_UP_THE_BERG,
    MISSION_ROAD_TO_SANCTUARY,
};
use ow_host::fast_travel_station::{LevelTravelPortal, LevelTravelPortalSet};
use ow_host::sanctuary_slice::{CampaignMissionRunner, SanctuaryFireMissionState};
use ow_assets::story_cast::StoryActorArchetype;
use ow_host::story_actors::{
    ElementalDeathDissolveState, ElementalDeathKind, EnemyHitReactionFlash, StatusEffectVisual,
    blend_pose_locals, slerp_quat_shortest,
};
use ow_host::story_kismet::{
    MatineeKeyframe, StoryKismetRunner, lerp_yaw_deg, sample_matinee_keyframes,
};
use ow_save::campaign::{
    FLAG_BOOM_BEWM_DEFEATED, FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_LIARS_BERG_POWER_ON,
};
use ow_save::{CampaignChapter, CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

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

fn roundtrip_save(save: &CampaignSaveState) -> CampaignSaveState {
    let kv = encode_campaign_kv(save);
    decode_campaign_kv(&kv).expect("round-trip campaign KV save")
}

fn make_ch1_doors() -> DoorsState {
    DoorsState::from_doors(vec![
        make_locked_door(1, "SynCh1.GlacialGate", [900.0, 0.0, 0.0], DOOR_TAG_GLACIAL_GATE),
        make_locked_door(
            2,
            "SynCh1.Container",
            [1800.0, 0.0, 0.0],
            DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
        ),
        make_locked_door(3, "SynCh1.ExitGate", [2400.0, 0.0, 0.0], "windshear_exit_gate"),
    ])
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
        "SynCh3.OuterGate",
        [2400.0, 0.0, 0.0],
        DOOR_TAG_SANCTUARY_OUTER_GATE,
    )])
}

fn make_sanctuary_doors() -> DoorsState {
    DoorsState::from_doors(vec![
        make_locked_door(30, "SynSanc.MainGate", [500.0, 0.0, 0.0], "sanctuary_gate"),
        make_locked_door(31, "SynSanc.MainGateIO", [520.0, 0.0, 0.0], "SanctuaryGate"),
        make_locked_door(32, "SynSanc.GarageL", [900.0, 200.0, 0.0], "InterpActor_42"),
        make_locked_door(33, "SynSanc.GarageR", [920.0, 200.0, 0.0], "InterpActor_43"),
        make_locked_door(34, "SynSanc.GarageAlias", [940.0, 200.0, 0.0], "scooter_garage"),
    ])
}

#[test]
fn ch1_kill_knuckle_dragger_before_eye_rip_recovers_without_softlock() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut gates = [None; Chapter1RendezvousRole::COUNT];
    gates[Chapter1RendezvousRole::SnowfieldRidge1.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::SnowfieldRidge1,
        trigger: CookedTriggerShape::Aabb {
            min_uu: [800.0, -300.0, -200.0],
            max_uu: [1200.0, 300.0, 300.0],
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: [1000.0, 0.0, 0.0],
        claptrap_action_node_uu: None,
    });
    let anchors = CookedChapter1Anchors {
        rendezvous_gates: gates,
        ..CookedChapter1Anchors::default()
    };
    let mut doors = make_ch1_doors();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::for_map_builtin("Glacial_P"),
    )
    .with_cooked_chapter1_anchors(anchors);

    // Player sprints ahead onto SnowfieldRidge1 before Claptrap arrives.
    let _ = ctrl.step(0.05, [1000.0, 0.0, 0.0], 0.0, &mut doors);

    // External director kills Knuckle Dragger before eye-rip / cabinet / escort finishes.
    let kd_pos = [1600.0, 0.0, 0.0];
    let kill1 = ctrl.notify_external_boss_defeated(
        BOSS_ID_KNUCKLE_DRAGGER,
        Some("knuckle_dragger"),
        kd_pos,
        &mut doors,
    );
    assert_eq!(kill1.defeated_boss_ids, vec![BOSS_ID_KNUCKLE_DRAGGER.to_string()]);
    assert!(!kill1.loot_drop_positions.is_empty());
    assert!(ctrl.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED));
    assert!(ctrl.save_state().has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED));
    assert!(ctrl.is_pistol_cabinet_unlocked());
    assert!(ctrl.active_eye_rip_cutscene().is_none());
    assert!(!doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("glacial gate").is_locked());

    // Duplicate boss defeat notification must NOT replay loot drops or boss-defeated IDs.
    let kill2 = ctrl.notify_external_boss_defeated(
        BOSS_ID_KNUCKLE_DRAGGER,
        Some("knuckle_dragger"),
        kd_pos,
        &mut doors,
    );
    assert!(kill2.defeated_boss_ids.is_empty());
    assert!(kill2.loot_drop_positions.is_empty());

    // Player picks up dropped eye and can immediately return it to Claptrap (`return_eye`).
    let eye_pos = ctrl
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .expect("Claptrap's eye must spawn")
        .position_uu;
    let pickup = ctrl
        .interact(eye_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("pickup eye must succeed");
    assert_eq!(pickup.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
    assert!(ctrl.is_ready_to_return_claptrap_eye());

    let ct_pos = ctrl.actor_position("claptrap").expect("claptrap present");
    let near_ct = [ct_pos[0] - 60.0, ct_pos[1], ct_pos[2]];
    let frame = ctrl.step(0.05, near_ct, 0.0, &mut doors);
    assert_eq!(
        frame.interact_prompt.as_deref(),
        Some("[E] Return Claptrap's Eye"),
        "out-of-order KD kill must never leave return_eye un-interactable"
    );
    let ret = ctrl
        .interact(near_ct, [1.0, 0.0, 0.0], &mut doors)
        .expect("return eye must succeed");
    assert_eq!(ret.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_BLINDSIDED),
        MissionSaveStatus::Completed
    );
    // Advance Claptrap's post-return barge gate hack to confirm no stall/softlock on the exit gate.
    for _ in 0..240 {
        let _ = ctrl.step(0.25, near_ct, 0.0, &mut doors);
        if ctrl.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED) {
            break;
        }
    }
    assert!(ctrl.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));
}

#[test]
fn ch1_kismet_blindsided_complete_and_partial_reload_sanitize_unlock_exit() {
    let mut doors = make_ch1_doors();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::for_map_builtin("Glacial_P"),
    );

    // Opening-act guard: a spurious `complete` during `Act1SnowWake` must be ignored.
    assert!(!ctrl.apply_kismet_mission_command(
        "complete",
        Some("M_Ep2_Henchman"),
        None,
        None,
        &mut doors
    ));
    assert!(!ctrl.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));

    // Once opening completes, `M_Ep2_Henchman` completion unlocks the exit gate & container.
    ctrl.skip_opening_cinematic();
    assert!(ctrl.apply_kismet_mission_command(
        "complete",
        Some("M_Ep2_Henchman"),
        None,
        None,
        &mut doors
    ));
    assert!(ctrl.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));
    assert!(!doors.door_by_tag("windshear_exit_gate").expect("exit").is_locked());
    assert!(
        !doors
            .door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER)
            .expect("container")
            .is_locked()
    );
    assert_eq!(
        ctrl.save_state().mission_status(MISSION_BLINDSIDED),
        MissionSaveStatus::Completed
    );

    // Partial save with only `FLAG_CLAPTRAP_EYE_PICKED_UP` sanitizes monotonically & idempotently.
    let mut partial = CampaignSaveState::new_game_opening();
    partial.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
    let mut reload_doors = make_ch1_doors();
    let mut reloaded = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        partial,
        LevelTravelPortalSet::for_map_builtin("Glacial_P"),
    );
    let r1 = reloaded.sanitize_chapter1_for_reload(&mut reload_doors);
    assert!(r1 > 0);
    assert!(reloaded.is_pistol_cabinet_unlocked());
    assert!(!reloaded.is_opening_movement_locked());
    assert!(reloaded.is_ready_to_return_claptrap_eye());
    assert!(!reload_doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("gate").is_locked());
    assert_eq!(reloaded.sanitize_chapter1_for_reload(&mut reload_doors), 0);
}

#[test]
fn ch2_kill_flynt_out_of_order_and_revisit_after_sanctuary_never_softlock_or_replay() {
    let origin = [0.0_f32, 0.0, 0.0];
    let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "SouthernShelfShipToIce",
        "SouthernShelfShipToIce",
        "SouthernShelf_P",
        "Ice_P",
        "Station_ThreeHornsDivide",
        [3400.0, 0.0, 0.0],
        200.0,
        true,
        None,
    )]);
    let mut doors = make_ch2_doors();
    let mut ctrl = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        portals.clone(),
    );

    // Kill Captain Flynt ahead of fuse box, Boom Bewm, and elevator lever!
    let kill1 = ctrl.notify_external_boss_defeated(
        BOSS_ID_CAPTAIN_FLYNT,
        Some("captain_flynt"),
        [3000.0, 0.0, 0.0],
        &mut doors,
    );
    assert_eq!(kill1.defeated_boss_ids, vec![BOSS_ID_CAPTAIN_FLYNT.to_string()]);
    assert!(ctrl.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    assert!(ctrl.save_state().has_story_flag(FLAG_BOOM_BEWM_DEFEATED));
    assert!(ctrl.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
    assert!(ctrl.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));
    assert!(ctrl.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
    for tag in [
        DOOR_TAG_LIARS_BERG_BARRIER,
        DOOR_TAG_BOOM_BEWM_GATE,
        DOOR_TAG_FLYNT_ELEVATOR,
    ] {
        assert!(!doors.door_by_tag(tag).expect(tag).is_locked(), "{tag} must unlock");
    }
    assert_eq!(
        ctrl.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::ThreeHornsDivide))
    );

    // Duplicate kill must emit zero duplicate boss defeats or loot drops.
    let kill2 = ctrl.notify_external_boss_defeated(
        BOSS_ID_CAPTAIN_FLYNT,
        Some("captain_flynt"),
        [3000.0, 0.0, 0.0],
        &mut doors,
    );
    assert!(kill2.defeated_boss_ids.is_empty());
    assert!(kill2.loot_drop_positions.is_empty());

    // Simulate player completing Sanctuary and revisiting Liar's Berg (`SouthernShelf_P`).
    let mut post_sanctuary_save = roundtrip_save(ctrl.save_state());
    post_sanctuary_save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    post_sanctuary_save.complete_mission(MISSION_BEST_MINION_EVER);
    post_sanctuary_save.mark_story_flag("sanctuary_arrival_free_roam_ready");

    let mut revisit_doors = make_ch2_doors();
    let mut revisit = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        post_sanctuary_save,
        portals,
    );
    let _ = revisit.sanitize_chapter2_for_reload(&mut revisit_doors);
    let frame = revisit.step(0.05, origin, 0.0, &mut revisit_doors);
    assert!(frame.dialog_requests.is_empty(), "revisiting Liar's Berg after Sanctuary must not replay arrival VO");
    assert!(frame.boss_intro_card.is_none(), "revisiting Liar's Berg must not replay boss intro cards");
    for tag in [
        DOOR_TAG_LIARS_BERG_BARRIER,
        DOOR_TAG_BOOM_BEWM_GATE,
        DOOR_TAG_FLYNT_ELEVATOR,
    ] {
        assert!(!revisit_doors.door_by_tag(tag).expect(tag).is_locked());
    }
    assert_eq!(revisit.sanitize_chapter2_for_reload(&mut revisit_doors), 0);
}

#[test]
fn ch3_power_core_gate_without_catch_a_ride_sanitizes_and_rewards_once() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = make_ch3_doors();
    let mut partial = CampaignSaveState::default();
    partial.start_mission(MISSION_ROAD_TO_SANCTUARY, true);
    partial.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED);
    partial.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
    // Deliberately omit FLAG_CATCH_A_RIDE_ACTIVATED!
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        partial,
        LevelTravelPortalSet::for_map_builtin("Ice_P"),
    );

    assert!(ch3.open_chapter3_sanctuary_main_gate(&mut doors));
    // Repeating must return false and never replay VO/fanfare.
    assert!(!ch3.open_chapter3_sanctuary_main_gate(&mut doors));
    assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(!doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).expect("outer gate").is_locked());
    assert_eq!(
        ch3.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::Sanctuary))
    );

    // Also test partial save with only FLAG_SANCTUARY_GATE_POWERED on reload.
    let mut gate_only = CampaignSaveState::default();
    gate_only.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
    let mut reload_doors = make_ch3_doors();
    let mut ch3_reload = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        gate_only,
        LevelTravelPortalSet::for_map_builtin("Ice_P"),
    );
    assert!(ch3_reload.sanitize_chapter3_for_reload(&mut reload_doors) > 0);
    assert!(ch3_reload.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    assert_eq!(
        ch3_reload.validate_first_hour_transition_readiness(),
        Ok(Some(CampaignChapter::Sanctuary))
    );
    assert_eq!(ch3_reload.sanitize_chapter3_for_reload(&mut reload_doors), 0);

    // Optional miniboss rewards never double-grant across reloads.
    let first_lee = ch3_reload.chapter3_record_miniboss_defeat("savage_lee");
    assert!(first_lee.is_some());
    assert_eq!(ch3_reload.chapter3_record_miniboss_defeat("savage_lee"), None);
    let saved = roundtrip_save(ch3_reload.save_state());
    let mut ch3_again = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        saved,
        LevelTravelPortalSet::for_map_builtin("Ice_P"),
    );
    assert_eq!(ch3_again.chapter3_record_miniboss_defeat("savage_lee"), None);
}

#[test]
fn ch4_sanctuary_out_of_order_arrival_and_arbitrary_hub_tour_never_softlock_or_replay() {
    let origin = [0.0_f32, 0.0, 0.0];

    // Scenario A: Player triggers WillowTrigger_27 ("welcome") BEFORE WillowTrigger_7 ("opengate").
    let mut doors_a = make_sanctuary_doors();
    let mut sanc_a = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    let unlocked_welcome = sanc_a.advance_sanctuary_arrival_trigger("willowtrigger_27", &mut doors_a);
    assert!(unlocked_welcome.iter().any(|t| t == "sanctuary_gate"));
    assert!(!doors_a.door_by_tag("sanctuary_gate").expect("main gate").is_locked());
    assert!(!doors_a.door_by_tag("SanctuaryGate").expect("main gate io").is_locked());
    // Walking back over earlier triggers emits zero extra door unlocks and zero VO.
    let _ = sanc_a.step(0.05, origin, 0.0, &mut doors_a);
    for earlier in ["willowtrigger_12", "willowtrigger_25", "willowtrigger_7"] {
        assert!(sanc_a.advance_sanctuary_arrival_trigger(earlier, &mut doors_a).is_empty());
    }
    let f_after = sanc_a.step(0.05, origin, 0.0, &mut doors_a);
    assert!(f_after.dialog_requests.is_empty(), "earlier Sanctuary arrival VO must not replay");

    // Scenario B: Player jumps directly to WillowTrigger_17 ("hq") from a fresh save.
    let mut doors_b = make_sanctuary_doors();
    let mut sanc_b = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    let unlocked_hq = sanc_b.advance_sanctuary_arrival_trigger("willowtrigger_17", &mut doors_b);
    assert!(unlocked_hq.len() >= 5);
    assert!(sanc_b.save_state().has_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED));
    assert!(sanc_b.is_sanctuary_free_roam_ready());
    assert_eq!(sanc_b.validate_first_hour_transition_readiness(), Ok(None));
    // Drain the one-shot HQ arrival briefing emitted by WillowTrigger_17 before revisiting triggers.
    let _ = sanc_b.step(0.05, origin, 0.0, &mut doors_b);
    for earlier in [
        "willowtrigger_12",
        "willowtrigger_25",
        "willowtrigger_7",
        "willowtrigger_27",
        "willowtrigger_28",
        "willowtrigger_15",
        "willowtrigger_17",
    ] {
        assert!(sanc_b.advance_sanctuary_arrival_trigger(earlier, &mut doors_b).is_empty());
    }
    let f_hq_revisit = sanc_b.step(0.05, origin, 0.0, &mut doors_b);
    assert!(f_hq_revisit.dialog_requests.is_empty());

    // Arbitrary / reversed Sanctuary hub tour beat completion is strictly idempotent.
    let order = [
        "moxxi_lounge_visit",
        "earl_eridium_shop",
        "scooter_garage_visit",
        "zed_med_intro",
        "marcus_target_practice",
        "crimson_hq_briefing",
    ];
    for beat in order {
        assert!(sanc_b.complete_sanctuary_hub_tour_beat(beat), "first completion of {beat}");
        assert!(!sanc_b.complete_sanctuary_hub_tour_beat(beat), "repeat of {beat} must be ignored");
    }
    assert!(sanc_b.is_sanctuary_hub_tour_complete());
    assert_eq!(sanc_b.sanctuary_hub_tour_completed_count(), 6);
    assert_eq!(sanc_b.sanctuary_hub_tour_next_beat(), None);

    // NPC intro VO stays one-shot across save/reload.
    assert!(sanc_b.trigger_sanctuary_npc_intro_vo("marcus"));
    assert!(!sanc_b.trigger_sanctuary_npc_intro_vo("marcus"));
    let saved = roundtrip_save(sanc_b.save_state());
    let mut sanc_reload = EarlyCampaignController::for_map(
        "Sanctuary_P",
        origin,
        saved,
        LevelTravelPortalSet::empty(),
    );
    assert!(!sanc_reload.trigger_sanctuary_npc_intro_vo("marcus"));
    assert!(sanc_reload.is_sanctuary_hub_tour_complete());
    assert_eq!(sanc_reload.sanitize_sanctuary_for_reload(&mut doors_b), 0);
}

#[test]
fn non_finite_and_malformed_inputs_are_safe_across_story_sanctuary_vog_and_bink() {
    // 1. EarlyCampaignController non-finite safety.
    let mut doors = make_ch1_doors();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    assert!(!ctrl.has_live_hostile_within([0.0, 0.0, 0.0], -500.0));
    assert!(!ctrl.has_live_hostile_within([0.0, 0.0, 0.0], f64::NAN));
    assert!(!ctrl.has_live_hostile_within([0.0, 0.0, 0.0], f64::INFINITY));
    assert!(!ctrl.has_live_hostile_within([f64::NAN, 0.0, 0.0], 10_000.0));
    assert!(!ctrl.trigger_external_boss_intro_if_in_range(
        BOSS_ID_KNUCKLE_DRAGGER,
        [f32::NAN, 0.0, 0.0],
        [0.0, 0.0, 0.0],
    ));
    ctrl.sync_external_boss_health(
        BOSS_ID_KNUCKLE_DRAGGER,
        Some("knuckle_dragger"),
        f32::NAN,
        f32::INFINITY,
        [f32::NEG_INFINITY, 0.0, 0.0],
    );
    let _ = ctrl.step(f32::NAN, [f32::INFINITY, f32::NAN, 0.0], f32::NAN, &mut doors);
    let dmg_nan = ctrl.apply_weapon_damage_at([f32::NAN, 0.0, 0.0], f32::NAN, f32::NAN, &mut doors);
    assert_eq!(dmg_nan.total_damage_dealt, 0.0);

    // 2. story_actors non-finite math & timers.
    assert!(slerp_quat_shortest([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0, 1.0], f64::NAN).is_none());
    let empty_blend = blend_pose_locals(&[], &[], f64::NAN);
    assert!(empty_blend.is_empty());
    let mut coat = StatusEffectVisual::burn(f32::NAN);
    coat.advance(f32::NAN);
    coat.advance(f32::INFINITY);
    let (c0, c1) = coat.to_gpu_uniforms();
    assert!(c0.iter().chain(c1.iter()).all(|v| v.is_finite()));
    let mut death =
        ElementalDeathDissolveState::with_duration(ElementalDeathKind::CorrosiveMelt, f32::NAN);
    let _ = death.advance(f32::NEG_INFINITY);
    let (d0, df) = death.to_dissolve_uniforms();
    assert!(d0.iter().all(|v| v.is_finite()) && df.is_finite());
    let mut react = EnemyHitReactionFlash::trigger(
        [f32::NAN, 0.0, 0.0],
        true,
        Some([f32::INFINITY, 0.0, 0.0]),
    );
    react.advance(f32::NAN);
    assert!(react.flinch_offset().iter().all(|v| v.is_finite()));
    let _ = StoryActorArchetype::Claptrap;

    // 3. story_kismet non-finite dt / keyframes / yaw.
    assert_eq!(lerp_yaw_deg(f32::NAN, 90.0, 0.5), 0.0);
    assert_eq!(lerp_yaw_deg(0.0, f32::INFINITY, f32::NAN), 0.0);
    assert!(
        sample_matinee_keyframes(
            &[MatineeKeyframe::new(
                f32::NAN,
                [f32::NAN, 0.0, 0.0],
                f32::INFINITY,
            )],
            f32::NAN,
        )
        .is_none()
    );
    let mut runner = StoryKismetRunner::for_early_game_map("Glacial_P");
    let _ = runner.step(f32::NAN, [f32::INFINITY, 0.0, 0.0], &[]);
    let _ = runner.step(f32::NEG_INFINITY, [0.0, f32::NAN, 0.0], &[]);

    // 4. sanctuary_slice basic empty/out-of-order safety.
    let mut campaign_runner = CampaignMissionRunner::new();
    assert!(campaign_runner.accept_mission("does_not_exist").is_none());
    assert!(campaign_runner.turn_in_mission("does_not_exist").is_none());
    let mut fire_mission = SanctuaryFireMissionState::from_definition(None);
    assert!(!fire_mission.on_player_position([f64::NAN, 0.0, 0.0]));
    assert!(!fire_mission.on_range_target_killed(true));

    // 5. angel_vog invalid stem, dedup, and non-finite dt.
    let mut guard = AngelTransmissionPacingGuard::new(AngelPacingConfig::default());
    assert_eq!(
        guard.trigger("../escape.bik", true),
        TransmissionTriggerResult::RejectedInvalidStem
    );
    assert_eq!(guard.trigger("", false), TransmissionTriggerResult::RejectedInvalidStem);
    assert!(matches!(
        guard.trigger("Ak_Play_VOG_Synth_01.bik", false),
        TransmissionTriggerResult::Accepted { .. }
    ));
    assert!(matches!(
        guard.trigger("VOG_Synth_01", true),
        TransmissionTriggerResult::Deduplicated { .. }
    ));
    assert!((0.0..=1.0).contains(&guard.tick(f32::NAN)));
    assert!((0.0..=1.0).contains(&guard.tick(f32::INFINITY)));
    assert!((0.0..=1.0).contains(&guard.tick(-10.0)));

    // 6. bink_video malformed headers, drift clamp, pacing, and non-finite IntroVideoSequence.
    assert!(parse_bink1_header(&[]).is_err());
    assert!(parse_bink1_header(b"BIKi\x00\x00\x00\x00").is_err());
    assert!(parse_bink2_header(&[]).is_err());
    assert!(parse_bink2_header(b"KB2j\x00\x00\x00\x00").is_err());
    assert!(parse_owb2_stream_header(&[]).is_err());
    assert!(parse_owb2_stream_header(b"BAD!").is_err());
    assert_eq!(clamp_av_drift_sec(f64::NAN), 0.0);
    assert_eq!(clamp_av_drift_sec(f64::INFINITY), 0.0);
    assert_eq!(clamp_av_drift_sec(f64::NEG_INFINITY), 0.0);
    let hdr = Bink1Header {
        fourcc: *b"BIKi",
        width: 320,
        height: 180,
        frame_count: 60,
        fps_num: 30,
        fps_den: 1,
        fps: f64::NAN,
        audio_tracks: None,
    };
    let snap = compute_frame_pacing(f64::NAN, f32::NAN, Some(f64::INFINITY), &hdr, 0, false);
    assert!(snap.media_elapsed_sec.is_finite());
    assert!(snap.clamped_drift_sec.is_finite());
    let mut seq = IntroVideoTransitionState::Idle;
    seq.begin_playing("SynthIntro", "Glacial_P", 2.0);
    assert!(!seq.advance(f32::NAN));
    assert!(!seq.advance(f32::INFINITY));
    assert!(!seq.advance(-1.0));
    assert!(seq.handle_skip_key(IntroVideoSkipKey::Escape));
    assert!(!seq.handle_skip_key(IntroVideoSkipKey::Space));
}
