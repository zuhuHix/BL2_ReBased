//! Wave 42 (`w42-ch23-kismet-fix`) — Synthetic CI regression tests covering First-Hour Ch.2/Ch.3
//! progression & Kismet fixes discovered by `@audit-firsthour`.
//!
//! All values, coordinates, and stand-in dialogue assertions are synthetic; host progression and
//! Kismet wiring remain **`UNVERIFIED`** against the running game (`AGENTS.md` Rules 1, 7, 9).

use ow_assets::scene::ExportKey;
use ow_host::doors::{Door, DoorLockState, DoorsState};
use ow_host::early_campaign::{
    EarlyCampaignController, FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_HAMMERLOCK_MET,
    FLAG_LIARS_BERG_CLEARED, FLAG_POWER_CORE_COLLECTED, FLAG_REISS_BANDITS_DEFEATED,
    MISSION_CLEANING_UP_THE_BERG, VO_EP3_ARRIVAL_SCOOTER, VO_EP3_REISS_DISTRESS,
};
use ow_host::fast_travel_station::LevelTravelPortalSet;
use ow_host::story_kismet::{StoryKismetCommand, StoryKismetRunner, StoryKismetSignal};
use ow_host::vehicles::VehicleWorldManager;
use ow_save::campaign::{FLAG_BOOM_BEWM_DEFEATED, FLAG_LIARS_BERG_POWER_ON};
use ow_save::{CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

fn make_door(export: i32, path: &str, tag: &str) -> Door {
    Door::synthetic_sliding(
        ExportKey { level: 0, export },
        path,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 200.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: "synthetic test lock".to_string(),
        },
        Some(tag.to_string()),
        None,
    )
}

#[test]
fn wave42_ch2_kismet_live_combat_and_interact_tags_drive_mission_chains() {
    let mut runner = StoryKismetRunner::for_early_game_map("SouthernShelf_P");
    let _ = runner.step(0.0, [0.0, 0.0, 0.0], &[]);

    // 1. Live Liar's Berg combat tag (`liars_berg_wave`) feeds the 3-kill counter & mission step.
    assert!(
        runner
            .step(
                0.1,
                [0.0, 0.0, 0.0],
                &[
                    StoryKismetSignal::EnemyDefeated {
                        wave_tag: "liars_berg_wave".to_string(),
                    },
                    StoryKismetSignal::EnemyDefeated {
                        wave_tag: "liars_berg_wave".to_string(),
                    },
                ],
            )
            .is_empty()
    );
    let berg_done = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::EnemyDefeated {
            wave_tag: "liars_berg_wave".to_string(),
        }],
    );
    assert!(berg_done.iter().any(|c| matches!(
        c,
        StoryKismetCommand::AdvanceMission { mission_id, objective_id }
        if mission_id == "best_minion_ever" && objective_id == "disable_electric_fence"
    )));

    // 2. Live fuse box interact tag (`liars_berg_fuse_box`) opens both `liars_berg_barrier` and
    //    `electric_fence_gate` and advances the Boom & Bewm mission step once.
    let fuse = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::InteractableActivated {
            tag: "liars_berg_fuse_box".to_string(),
        }],
    );
    assert!(fuse.iter().any(|c| matches!(
        c,
        StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "liars_berg_barrier"
    )));
    assert!(fuse.iter().any(|c| matches!(
        c,
        StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "electric_fence_gate"
    )));
    assert!(fuse.iter().any(|c| matches!(
        c,
        StoryKismetCommand::AdvanceMission { mission_id, objective_id }
        if mission_id == "best_minion_ever" && objective_id == "defeat_boom_bewm"
    )));

    // Re-firing the live fuse box does not spam `defeat_boom_bewm`.
    let fuse_repeat = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::InteractableActivated {
            tag: "liars_berg_fuse_box".to_string(),
        }],
    );
    assert!(
        !fuse_repeat
            .iter()
            .any(|c| matches!(c, StoryKismetCommand::AdvanceMission { .. }))
    );

    // 3. Live `boom_bewm_wave` opens both `boom_bewm_gate` and `flynt_ship_gate` + mission step.
    let bb = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::EnemyDefeated {
            wave_tag: "boom_bewm_wave".to_string(),
        }],
    );
    assert!(bb.iter().any(|c| matches!(
        c,
        StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "boom_bewm_gate"
    )));
    assert!(bb.iter().any(|c| matches!(
        c,
        StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "flynt_ship_gate"
    )));
    assert!(bb.iter().any(|c| matches!(
        c,
        StoryKismetCommand::AdvanceMission { mission_id, objective_id }
        if mission_id == "best_minion_ever" && objective_id == "ride_flynt_ship_lift"
    )));

    // 4. Live `captain_flynt_wave` goes through the counter -> opens deck exit + dialog + mission.
    let flynt = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::EnemyDefeated {
            wave_tag: "captain_flynt_wave".to_string(),
        }],
    );
    assert!(flynt.iter().any(|c| matches!(
        c,
        StoryKismetCommand::SetDoorOpen { tag, open: true } if tag == "flynt_deck_exit_gate"
    )));
    assert!(flynt.iter().any(|c| matches!(
        c,
        StoryKismetCommand::PlayDialog { line_key, .. } if line_key == "story_shelf_flynt_defeated"
    )));
    assert!(flynt.iter().any(|c| matches!(
        c,
        StoryKismetCommand::AdvanceMission { mission_id, objective_id }
        if mission_id == "best_minion_ever" && objective_id == "board_claptrap_ferry"
    )));
}

#[test]
fn wave42_ch3_kismet_tags_and_gated_catch_a_ride_unlock() {
    // 1. Live `reiss_bandit_wave` + `sanctuary_power_socket` + gated `catch_a_ride_console`.
    let mut runner = StoryKismetRunner::for_early_game_map("Ice_P");
    let _ = runner.step(0.0, [0.0, 0.0, 0.0], &[]);

    // Touch Catch-A-Ride station on proximity -> dialog + locate power core, NO console unlock.
    let car_touch = runner.step(0.1, [1000.0, 150.0, 0.0], &[]);
    assert!(car_touch.iter().any(|c| matches!(
        c,
        StoryKismetCommand::PlayDialog { line_key, .. } if line_key == "story_ice_catch_a_ride"
    )));
    assert!(car_touch.iter().any(|c| matches!(
        c,
        StoryKismetCommand::AdvanceMission { objective_id, .. }
        if objective_id == "locate_reiss_power_core"
    )));
    assert!(
        !car_touch.iter().any(|c| matches!(
            c,
            StoryKismetCommand::UnlockDoor { tag } if tag == "catch_a_ride_console"
        )),
        "catch_a_ride_console must NOT unlock on proximity before Power Core socketing"
    );

    // 2 kills with live `reiss_bandit_wave` complete counter -> `collect_reiss_power_core`.
    assert!(
        runner
            .step(
                0.1,
                [0.0, 0.0, 0.0],
                &[StoryKismetSignal::EnemyDefeated {
                    wave_tag: "reiss_bandit_wave".to_string(),
                }],
            )
            .is_empty()
    );
    let reiss_done = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::EnemyDefeated {
            wave_tag: "reiss_bandit_wave".to_string(),
        }],
    );
    assert!(reiss_done.iter().any(|c| matches!(
        c,
        StoryKismetCommand::AdvanceMission { objective_id, .. }
        if objective_id == "collect_reiss_power_core"
    )));

    // Socketing the Power Core unlocks `catch_a_ride_console` exactly once.
    let unlock = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::RemoteEvent(
            "ep3_catch_a_ride_power_core_socketed".to_string(),
        )],
    );
    assert_eq!(
        unlock,
        vec![StoryKismetCommand::UnlockDoor {
            tag: "catch_a_ride_console".to_string(),
        }]
    );
    assert!(
        runner
            .step(
                0.1,
                [0.0, 0.0, 0.0],
                &[StoryKismetSignal::RemoteEvent(
                    "ep3_catch_a_ride_power_core_socketed".to_string(),
                )],
            )
            .is_empty()
    );

    // Live `sanctuary_power_socket` interact tag unlocks Sanctuary gate.
    let socket = runner.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[StoryKismetSignal::InteractableActivated {
            tag: "sanctuary_power_socket".to_string(),
        }],
    );
    assert!(socket.iter().any(|c| matches!(
        c,
        StoryKismetCommand::UnlockDoor { tag } if tag == "sanctuary_main_gate"
    )));

    // 2. Legacy `reiss_bandits` alias still fires the same counter cleanly.
    let mut legacy = StoryKismetRunner::for_early_game_map("Ice_P");
    let _ = legacy.step(0.0, [0.0, 0.0, 0.0], &[]);
    let legacy_done = legacy.step(
        0.1,
        [0.0, 0.0, 0.0],
        &[
            StoryKismetSignal::EnemyDefeated {
                wave_tag: "reiss_bandits".to_string(),
            },
            StoryKismetSignal::EnemyDefeated {
                wave_tag: "reiss_bandits".to_string(),
            },
        ],
    );
    assert!(legacy_done.iter().any(|c| matches!(
        c,
        StoryKismetCommand::AdvanceMission { objective_id, .. }
        if objective_id == "collect_reiss_power_core"
    )));
}

#[test]
fn wave42_ch3_catch_a_ride_vo_one_shot_and_story_beat_guard() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::from_doors(vec![make_door(
        1,
        "SynIce.OuterGate",
        "sanctuary_outer_gate",
    )]);
    let mut vehicles = VehicleWorldManager::for_map("Ice_P", true);

    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );

    // Repeated `[E]` presses before Power Core recovery emit `VO_EP3_ARRIVAL_SCOOTER` only ONCE.
    assert_eq!(ctrl.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles), 0);
    assert_eq!(ctrl.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles), 0);
    assert_eq!(ctrl.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles), 0);
    let f1 = ctrl.step(0.05, origin, 0.0, &mut doors);
    let scooter_count = f1
        .dialog_requests
        .iter()
        .filter(|d| d.event_name.as_deref() == Some(VO_EP3_ARRIVAL_SCOOTER))
        .count();
    assert_eq!(scooter_count, 1, "expected exactly 1 Scooter offline VO, got {scooter_count}");

    // Even after save/reload, repeated `[E]` does not replay Scooter's offline VO.
    let kv = encode_campaign_kv(ctrl.save_state());
    let reloaded_save = decode_campaign_kv(&kv).expect("decode Ch3 save");
    let mut reloaded = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        reloaded_save,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(
        reloaded.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles),
        0
    );
    let f2 = reloaded.step(0.05, origin, 0.0, &mut doors);
    assert!(
        !f2.dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP3_ARRIVAL_SCOOTER)),
        "reloaded Ch3 must not replay offline Catch-A-Ride Scooter VO"
    );

    // `chapter3_story_beat()` must stay at beat 1 if only `FLAG_CATCH_A_RIDE_ACTIVATED` is set
    // without Power Core or Reiss distress/bandit defeat.
    let mut car_only_save = CampaignSaveState::default();
    car_only_save.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED);
    let car_only = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        car_only_save,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(car_only.chapter3_story_beat(), 1);

    // Once Reiss bandits are defeated (or distress VO fires), beat advances to 2; Power Core -> 3.
    let mut reiss_save = CampaignSaveState::default();
    reiss_save.mark_story_flag(FLAG_REISS_BANDITS_DEFEATED);
    let reiss_ctrl = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        reiss_save,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(reiss_ctrl.chapter3_story_beat(), 2);

    let mut core_save = CampaignSaveState::default();
    core_save.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
    let core_ctrl = EarlyCampaignController::for_map_with_yaw(
        "Ice_P",
        origin,
        0.0,
        core_save,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(core_ctrl.chapter3_story_beat(), 3);
    let _ = VO_EP3_REISS_DISTRESS;
}

#[test]
fn wave42_ch2_reload_unlocks_liars_berg_fast_travel_and_beat_is_monotonic() {
    let origin = [0.0_f32, 0.0, 0.0];

    // 1. Liar's Berg cleared (or Hammerlock met) BEFORE fuse box destroyed unlocks
    //    `Station_LiarsBerg` on `sanitize_chapter2_for_reload()` and stays idempotent.
    let mut berg_save = CampaignSaveState::default();
    berg_save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    berg_save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    berg_save.mark_story_flag(FLAG_HAMMERLOCK_MET);
    let mut doors = DoorsState::from_doors(vec![make_door(
        1,
        "SynShelf.Barrier",
        "liars_berg_barrier",
    )]);
    let mut ctrl = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        berg_save,
        LevelTravelPortalSet::empty(),
    );
    assert!(!ctrl.save_state().is_fast_travel_unlocked("Station_LiarsBerg"));
    let _ = ctrl.sanitize_for_reload(&mut doors);
    assert!(
        ctrl.save_state().is_fast_travel_unlocked("Station_LiarsBerg"),
        "Station_LiarsBerg must unlock on reload once Liar's Berg is cleared / Hammerlock met"
    );
    assert_eq!(
        ctrl.sanitize_for_reload(&mut doors),
        0,
        "sanitize_chapter2_for_reload must stay idempotent"
    );

    // 2. Loading with `FLAG_BOOM_BEWM_DEFEATED` causes `init_chapter2_southern_shelf` to backfill
    //    `FLAG_LIARS_BERG_POWER_ON` monotonically (live in-memory out-of-order clamping is tested
    //    in `southern_shelf::tests::wave42_chapter2_beat_index_stays_monotonic_on_live_out_of_order_flags`).
    let mut dirty = CampaignSaveState::default();
    dirty.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    dirty.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    dirty.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    let dirty_ctrl = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        dirty,
        LevelTravelPortalSet::empty(),
    );
    assert!(dirty_ctrl.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    assert_eq!(dirty_ctrl.chapter2_beat_index(), 4);

    // Reloading a `berg_cleared` save with `power_on == false` stays at beat 2.
    let mut p2_save = CampaignSaveState::default();
    p2_save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    p2_save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    assert!(!p2_save.has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    let p2_ctrl = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        p2_save,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(p2_ctrl.chapter2_beat_index(), 2);

    // Once `Cleaning Up the Berg` is completed before fuse box, fast travel also unlocks on reload.
    let mut comp_save = CampaignSaveState::default();
    comp_save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    comp_save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    assert_eq!(
        comp_save.mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::Completed
    );
    let mut comp_ctrl = EarlyCampaignController::for_map_with_yaw(
        "SouthernShelf_P",
        origin,
        0.0,
        comp_save,
        LevelTravelPortalSet::empty(),
    );
    let _ = comp_ctrl.sanitize_for_reload(&mut doors);
    assert!(comp_ctrl.save_state().is_fast_travel_unlocked("Station_LiarsBerg"));
}
