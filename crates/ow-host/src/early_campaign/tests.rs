//! End-to-End Automated Campaign Regression Gate Tests (Synthetic Fixtures Only).
//! Split from `early_campaign.rs` (AI-assisted (Antigravity / Gemini Helium)).

use super::*;
use ow_assets::scene::ExportKey;
use ow_save::{decode_campaign_kv, encode_campaign_kv};

use crate::doors::{Door, DoorLockState, DoorMotion, DoorPhase};
use crate::frame::Affine;

fn make_synthetic_locked_door(tag: &str, lock_state: DoorLockState) -> Door {
    let mut door = Door {
        key: ExportKey { level: 0, export: 1 },
        path: format!("Synth.{tag}"),
        mesh: format!("Synth_Mesh_{tag}"),
        display_name: format!("Synth Gate {tag}"),
        rest_affine: Affine::IDENTITY,
        local_min: [-20.0, -80.0, 0.0],
        local_max: [20.0, 80.0, 200.0],
        motion: DoorMotion::Slide {
            delta_local: [0.0, 0.0, 200.0],
        },
        travel_seconds: 0.5,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source: None,
        collision_enabled: true,
        world_min: [-20.0, -80.0, 0.0],
        world_max: [20.0, 80.0, 200.0],
        rest_world_min: [-20.0, -80.0, 0.0],
        rest_world_max: [20.0, 80.0, 200.0],
        lock_state,
        story_tag: Some(tag.to_string()),
        attachments: Vec::new(),
    };
    door.story_tag = Some(tag.to_string());
    door
}

#[test]
fn full_new_game_playthrough_glacial_to_sanctuary_handoff() {
    // =========================================================================
    // CHAPTER 1: Windshear Waste (`Glacial_P`) — Mission "my_first_gun"
    // =========================================================================
    let ch1_spawn = [100.0, 200.0, 50.0];
    let mut ch1_doors = DoorsState::from_doors(vec![make_synthetic_locked_door(DOOR_TAG_GLACIAL_GATE, DoorLockState::LockedByStory { reason: "Power Switch Required".to_string(), })]);

    let mut ch1 = EarlyCampaignController::for_map("Glacial_P", ch1_spawn, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

    // Tick 1 (Pre-ECHO at spawn): Claptrap digs in person (`is_echo: false`), HUD is not yet
    // booted, and `WorldDiscovery` / `MissionFanfare(Accepted)` are deferred until ECHO handover.
    let frame1 = ch1.step(0.016, ch1_spawn, 0.0, &mut ch1_doors);
    assert!(!ch1.is_hud_booted(), "Chapter 1 must stay pre-ECHO before Claptrap handover");
    assert!(frame1.world_discovery.is_none(), "WorldDiscovery must wait for ECHO handover");
    assert!(frame1.hud_bootup.is_none(), "HUD bootup must wait for ECHO handover");
    assert!(frame1.echo_caller.is_none(), "no ECHO portrait before player owns ECHO device");
    assert!(frame1.mission_fanfare.is_none(), "Accepted fanfare must wait for ECHO handover");
    assert!(frame1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG) && !d.is_echo), "Frame 1 Claptrap dig VO must play in-person (is_echo == false)");
    assert!(frame1.actors.iter().any(|a| a.id == "claptrap" && a.archetype == StoryActorArchetype::Claptrap));
    assert_eq!(frame1.mission_tracker.as_ref().map(|m| m.mission.as_str()), Some("MY FIRST GUN"));

    // Objective 1 ("follow_claptrap"): approach Claptrap -> ECHO handover boots HUD, releases
    // deferred WorldDiscovery("WINDSHEAR WASTE"), and Claptrap walks to the shelter stage.
    let ct_pos = frame1.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap present").feet_pos_uu;
    let frame_follow = ch1.step(0.1, [ct_pos[0] - 50.0, ct_pos[1], ct_pos[2]], 0.0, &mut ch1_doors);
    assert!(ch1.is_hud_booted(), "ECHO handover must mark HUD booted");
    let wd = frame_follow.world_discovery.as_ref().expect("deferred Chapter 1 world discovery banner on ECHO handover");
    assert_eq!(wd.area_name, "WINDSHEAR WASTE");
    assert!(wd.is_first_discovery);
    assert!(frame_follow.hud_bootup.is_some_and(|b| b.active), "ECHO handover must trigger HUD digistruct bootup");
    assert!(frame_follow.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX), "ECHO handover must emit Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo");
    assert!(ch1.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).is_some(), "pistol cabinet must spawn after following Claptrap");
    assert!(frame_follow.waypoint_world_uu.is_some());

    // Escort Claptrap to the shelter stage -> Knuckle Dragger Eye-Rip (`12.0 s`) blinds
    // Claptrap and unlocks `Ep1_WeaponLocker`.
    for _ in 0..80 {
        let ct_now = ch1.actor_position("claptrap").unwrap();
        let _ = ch1.step(0.1, ct_now, 0.0, &mut ch1_doors);
    }
    assert!(ch1.active_eye_rip_cutscene().is_some(), "Eye-Rip must run inside shelter before cabinet");
    for _ in 0..130 {
        let ct_now = ch1.actor_position("claptrap").unwrap();
        let _ = ch1.step(0.1, ct_now, 0.0, &mut ch1_doors);
    }
    assert!(ch1.is_pistol_cabinet_unlocked(), "cabinet must unlock after Eye-Rip completes");
    assert!(ch1.is_claptrap_blinded(), "Claptrap must be blinded after Eye-Rip");

    // Objective 2 ("loot_pistol"): 2-step activate pistol cabinet -> Step 1 opens doors, Step 2
    // completes MY FIRST GUN with unified XP/Cash + starter pistol and starts BLINDSIDED.
    let cab_pos = ch1.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("cabinet").position_uu;
    let _open_out = ch1.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("open pistol cabinet step 1");
    let loot_out = ch1.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("loot pistol cabinet step 2");
    assert_eq!(loot_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
    assert!(loot_out.grant_starter_pistol);
    assert_eq!(loot_out.xp_reward, MY_FIRST_GUN_REWARD_XP);
    assert_eq!(loot_out.cash_reward, MY_FIRST_GUN_REWARD_CASH);
    assert!(ch1.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
    assert!(ch1.save_state().has_story_flag(FLAG_FIRST_GUN_LOOTED));
    assert_eq!(ch1.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);
    assert_eq!(ch1.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Active);
    let frame_after_loot = ch1.step(0.016, cab_pos, 0.0, &mut ch1_doors);
    assert!(frame_after_loot.grant_starter_pistol);

    // Objective 3 ("flip_power_switch"): activate switch -> unlocks glacial_gate & spawns Knuckle Dragger.
    assert!(ch1_doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("glacial_gate").is_locked());
    let sw_pos = ch1.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).expect("power switch").position_uu;
    let sw_out = ch1.interact([sw_pos[0] - 30.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("flip power switch");
    assert_eq!(sw_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(sw_out.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_GLACIAL_GATE));
    assert!(!ch1_doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("glacial_gate").is_locked(), "glacial_gate must unlock after power switch");

    // Objective 4 ("defeat_knuckle_dragger"): enter boss sight range -> boss intro fires once.
    let frame_kd_spawn = ch1.step(0.05, sw_pos, 0.0, &mut ch1_doors);
    let kd_actor = frame_kd_spawn.actors.iter().find(|a| a.id == "knuckle_dragger").expect("Knuckle Dragger visible");
    assert!(kd_actor.is_boss);
    assert_eq!(kd_actor.archetype, StoryActorArchetype::BossKnuckleDragger);
    let monglet_count = frame_kd_spawn.actors.iter().filter(|a| a.archetype == StoryActorArchetype::BullymongMonglet).count();
    assert_eq!(monglet_count, 2);

    let kd_pos = kd_actor.feet_pos_uu;
    let kd_approach = [kd_pos[0] - 400.0, kd_pos[1], kd_pos[2]];
    let frame_kd_intro = ch1.step(0.5, kd_approach, 0.0, &mut ch1_doors);
    let card = frame_kd_intro.boss_intro_card.as_ref().expect("Knuckle Dragger boss intro card must trigger");
    assert_eq!(card.boss_id, BOSS_ID_KNUCKLE_DRAGGER);
    assert!(ch1.save_state().has_shown_boss_intro(BOSS_ID_KNUCKLE_DRAGGER));

    // Portal must still refuse travel before Knuckle Dragger & Eye recovery.
    let ch1_portal_pos = ch1.portals().find_portal("GlacialToWaterfront").expect("GlacialToWaterfront portal").position;
    let locked_try = ch1.interact(ch1_portal_pos, [1.0, 0.0, 0.0], &mut ch1_doors).expect("locked portal feedback");
    assert_eq!(locked_try.kind, EarlyCampaignInteractKind::PortalLocked);
    assert!(locked_try.level_travel.is_none());

    // Defeat Knuckle Dragger -> drops Claptrap's Eye.
    let dmg_kd = ch1.apply_weapon_damage_at(kd_pos, 90.0, 1_000.0, &mut ch1_doors);
    assert!(dmg_kd.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER));
    assert!(ch1.save_state().is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER));
    let eye_pos = ch1.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("claptrap_eye dropped").position_uu;

    // Objective 5 ("recover_claptrap_eye"): pick up eye -> advances BLINDSIDED to
    // ReadyToTurnIn ("Return Claptrap's eye"); returning eye to Claptrap completes BLINDSIDED
    // and unlocks the Southern Shelf portal!
    let eye_out = ch1.interact([eye_pos[0] - 30.0, eye_pos[1], eye_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("pick up eye");
    assert_eq!(eye_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
    assert_eq!(ch1.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::ReadyToTurnIn);
    let ct_turnin_pos = ch1.actor_position("claptrap").expect("claptrap for eye turn-in");
    let turnin_out = ch1.interact([ct_turnin_pos[0] - 40.0, ct_turnin_pos[1], ct_turnin_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors).expect("return eye to Claptrap");
    assert_eq!(turnin_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(!ch1.is_claptrap_blinded(), "Beat 11 Eye Return clears claptrap_is_blind immediately");
    assert_eq!(ch1.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Completed);
    assert_eq!(ch1.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);
    assert!(ch1.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED_ALIAS));
    assert!(ch1.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));

    // Activate unlocked GlacialToWaterfront portal -> SouthernShelf_P!
    let travel_ch2 = ch1.interact(ch1_portal_pos, [1.0, 0.0, 0.0], &mut ch1_doors).expect("activate GlacialToWaterfront").level_travel.expect("level travel target to SouthernShelf_P");
    assert_eq!(travel_ch2.destination_map, "SouthernShelf_P");
    assert_eq!(travel_ch2.campaign_save.chapter, CampaignChapter::SouthernShelf);
    assert!(!travel_ch2.serialized_campaign_kv.is_empty());

    // =========================================================================
    // CHAPTER 2: Southern Shelf (`SouthernShelf_P`)
    // =========================================================================
    let ch2_spawn = [0.0, 0.0, 100.0];
    let mut ch2_doors = DoorsState::from_doors(vec![
        make_synthetic_locked_door(
            DOOR_TAG_LIARS_BERG_BARRIER,
            DoorLockState::PoweredBarrier {
                fuse_box_id: INTERACTABLE_LIARS_BERG_FUSE_BOX.to_string(),
                active: true,
            },
        ),
        make_synthetic_locked_door(
            DOOR_TAG_BOOM_BEWM_GATE,
            DoorLockState::LockedByStory {
                reason: "Defeat Boom & Bewm".to_string(),
            },
        ),
    ]);

    let mut ch2 = EarlyCampaignController::for_map(&travel_ch2.destination_map, ch2_spawn, travel_ch2.campaign_save, LevelTravelPortalSet::empty());
    let ch2_f1 = ch2.step(0.016, ch2_spawn, 0.0, &mut ch2_doors);
    assert_eq!(ch2_f1.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("SOUTHERN SHELF"));
    assert!(ch2_f1.actors.iter().any(|a| a.archetype == StoryActorArchetype::SirHammerlock));
    assert!(ch2_f1.actors.iter().any(|a| a.archetype == StoryActorArchetype::Claptrap));

    // Clear all 3 Liar's Berg Bullymongs.
    let wave_positions: Vec<[f32; 3]> = ch2_f1.actors.iter().filter(|a| a.hostile && a.alive).map(|a| a.feet_pos_uu).collect();
    assert_eq!(wave_positions.len(), 3);
    for pos in wave_positions {
        let res = ch2.apply_weapon_damage_at(pos, 30.0, 600.0, &mut ch2_doors);
        assert!(!res.defeated_actor_ids.is_empty());
    }
    assert_eq!(ch2.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG), MissionSaveStatus::ReadyToTurnIn);

    // Hammerlock shows [?] TurnIn -> interact turns in cleaning_up_the_berg -> shows [!] Available.
    let ch2_turnin_frame = ch2.step(0.05, ch2_spawn, 0.0, &mut ch2_doors);
    let hl = ch2_turnin_frame.actors.iter().find(|a| a.id == "sir_hammerlock").expect("Hammerlock");
    assert_eq!(hl.mission_giver_marker, Some(StoryNpcMarker::TurnIn));
    let hl_pos = hl.feet_pos_uu;

    let turnin_out = ch2.interact([hl_pos[0] - 50.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors).expect("turn in to Hammerlock");
    assert_eq!(turnin_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert_eq!(ch2.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG), MissionSaveStatus::Completed);

    let ch2_offer_frame = ch2.step(0.05, hl_pos, 0.0, &mut ch2_doors);
    let hl_offer = ch2_offer_frame.actors.iter().find(|a| a.id == "sir_hammerlock").expect("Hammerlock");
    assert_eq!(hl_offer.mission_giver_marker, Some(StoryNpcMarker::Available));

    // Second interact accepts "best_minion_ever".
    let _ = ch2.interact([hl_pos[0] - 50.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors).expect("accept best_minion_ever");
    assert_eq!(ch2.save_state().mission_status(MISSION_BEST_MINION_EVER), MissionSaveStatus::Active);

    // Destroy liars_berg_fuse_box -> disables powered barrier door & activates Boom & Bewm.
    let fuse_pos = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).expect("fuse box").position_uu;
    let fuse_dmg = ch2.apply_weapon_damage_at(fuse_pos, 60.0, 150.0, &mut ch2_doors);
    assert!(fuse_dmg.destroyed_interactable_ids.iter().any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX));
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier").is_locked(), "powered barrier must drop when fuse box is destroyed");

    // Destroying hostile Big Bertha turret must NOT unlock boom_bewm_gate before Boom & Bewm die.
    let turret_pos = ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).expect("big bertha").position_uu;
    let _ = ch2.apply_weapon_damage_at(turret_pos, 30.0, 500.0, &mut ch2_doors);
    assert!(ch2_doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate").is_locked(), "hostile turret destruction must not prematurely unlock boom_bewm_gate");

    // Approach Boom & Bewm -> boom_bewm boss intro card fires once.
    let ch2_bb_frame = ch2.step(0.1, [turret_pos[0] - 300.0, 0.0, 100.0], 0.0, &mut ch2_doors);
    assert_eq!(ch2_bb_frame.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_BOOM_BEWM));
    let boom_pos = ch2_bb_frame.actors.iter().find(|a| a.id == "boom").expect("boom").feet_pos_uu;
    let bewm_pos = ch2_bb_frame.actors.iter().find(|a| a.id == "bewm").expect("bewm").feet_pos_uu;
    let _ = ch2.apply_weapon_damage_at(boom_pos, 30.0, 1200.0, &mut ch2_doors);
    assert!(!ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
    let bb_kill = ch2.apply_weapon_damage_at(bewm_pos, 30.0, 1200.0, &mut ch2_doors);
    assert!(bb_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM));
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate").is_locked(), "boom_bewm_gate must unlock once both Boom and Bewm are defeated");

    // Clear boss intro timer (4.65 s), then approach Captain Flynt -> captain_flynt intro + kill.
    let _ = ch2.step(5.0, bewm_pos, 0.0, &mut ch2_doors);
    let flynt_preview = ch2.step(0.05, bewm_pos, 0.0, &mut ch2_doors);
    let flynt_pos = flynt_preview.actors.iter().find(|a| a.id == "captain_flynt").expect("Captain Flynt visible").feet_pos_uu;
    let flynt_approach = [flynt_pos[0] - 400.0, flynt_pos[1], flynt_pos[2]];
    let flynt_intro_frame = ch2.step(0.1, flynt_approach, 0.0, &mut ch2_doors);
    assert_eq!(flynt_intro_frame.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_CAPTAIN_FLYNT));
    let flynt_kill = ch2.apply_weapon_damage_at(flynt_pos, 90.0, 2500.0, &mut ch2_doors);
    assert!(flynt_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_CAPTAIN_FLYNT));
    assert_eq!(ch2.save_state().mission_status(MISSION_BEST_MINION_EVER), MissionSaveStatus::Completed);
    assert!(ch2.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));

    // Activate ship LevelTravelPortal -> Ice_P!
    let ship_pos = ch2.portals().find_portal("SouthernShelfShipToIce").expect("SouthernShelfShipToIce").position;
    let travel_ch3 = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut ch2_doors).expect("travel to Ice_P").level_travel.expect("level travel target to Ice_P");
    assert_eq!(travel_ch3.destination_map, "Ice_P");
    assert_eq!(travel_ch3.campaign_save.chapter, CampaignChapter::ThreeHornsDivide);

    // =========================================================================
    // CHAPTER 3: Three Horns Divide (`Ice_P`) -> `Sanctuary_P`
    // =========================================================================
    let ch3_spawn = [0.0, 0.0, 0.0];
    let mut ch3_doors = DoorsState::empty();
    let mut ch3 = EarlyCampaignController::for_map(&travel_ch3.destination_map, ch3_spawn, travel_ch3.campaign_save, LevelTravelPortalSet::empty());
    let ch3_f1 = ch3.step(0.016, ch3_spawn, 0.0, &mut ch3_doors);
    assert_eq!(ch3_f1.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("THREE HORNS DIVIDE"));
    assert_eq!(ch3_f1.echo_caller.as_ref().map(|e| e.caller_name.as_str()), Some("Scooter"));

    // Objective 1: satisfy Catch-A-Ride via vehicle entry hook.
    ch3.notify_vehicle_entered();
    assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));

    // Objective 2: defeat Reiss Bandits & pick up reiss_power_core.
    let bandit_positions: Vec<[f32; 3]> = ch3_f1.actors.iter().filter(|a| a.id.starts_with("reiss_bandit_")).map(|a| a.feet_pos_uu).collect();
    assert_eq!(bandit_positions.len(), 2);
    for pos in bandit_positions {
        let _ = ch3.apply_weapon_damage_at(pos, 80.0, 400.0, &mut ch3_doors);
    }
    assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));

    let core_pos = ch3.interactables().get_by_id(INTERACTABLE_REISS_POWER_CORE).expect("reiss_power_core spawned").position_uu;
    let _ = ch3.interact([core_pos[0] - 30.0, core_pos[1], core_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors).expect("pick up power core");
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_RECOVERED));
    assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED), "Sanctuary outer gate must stay unpowered until Power Core is installed into the socket");
    assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED), "Sanctuary portal must stay locked until Power Core is installed into the socket");

    // Objective 3: install Power Core into Sanctuary Outer Gate power socket.
    let socket_pos = ch3.interactables().get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET).expect("sanctuary_power_socket present").position_uu;
    let install_out = ch3.interact([socket_pos[0] - 30.0, socket_pos[1], socket_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors).expect("install Sanctuary Power Core");
    assert_eq!(install_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    assert!(ch3.save_state().has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED));
    assert_eq!(ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY), MissionSaveStatus::Completed);

    // Carryover export sanity check before transitioning to Sanctuary.
    let carryover = ch3.export_carryover(
        "Sanctuary_P",
        Some("SanctuaryFromIce"),
        8u32,
        9_400u32,
        220.0f32,
        220.0f32,
        180.0f32,
        180.0f32,
        1_250u32,
        12u32,
    );
    assert_eq!(carryover.level, 8);
    assert_eq!(carryover.money, 1_250);
    assert!(carryover.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    assert!(carryover.completed_missions.iter().any(|m| m == MISSION_MY_FIRST_GUN));
    assert!(carryover.completed_missions.iter().any(|m| m == MISSION_BEST_MINION_EVER));
    assert!(carryover.completed_missions.iter().any(|m| m == MISSION_ROAD_TO_SANCTUARY));

    // Activate unlocked IceToSanctuary portal -> Sanctuary_P!
    let gate_pos = ch3.portals().find_portal("IceToSanctuary").expect("IceToSanctuary").position;
    let travel_sanctuary = ch3.interact(gate_pos, [1.0, 0.0, 0.0], &mut ch3_doors).expect("travel to Sanctuary_P").level_travel.expect("level travel target to Sanctuary_P");
    assert_eq!(travel_sanctuary.destination_map, "Sanctuary_P");
    assert_eq!(travel_sanctuary.campaign_save.chapter, CampaignChapter::Sanctuary);

    // =========================================================================
    // HUB HAND-OFF: Sanctuary (`Sanctuary_P`)
    // =========================================================================
    let mut sanc_doors = DoorsState::empty();
    let mut sanc = EarlyCampaignController::for_map(&travel_sanctuary.destination_map, [0.0, 0.0, 0.0], travel_sanctuary.campaign_save, LevelTravelPortalSet::empty());
    let sanc_f1 = sanc.step(0.016, [0.0, 0.0, 0.0], 0.0, &mut sanc_doors);
    assert_eq!(sanc.active_chapter(), CampaignChapter::Sanctuary);
    assert!(sanc.save_state().new_game_intro_completed);
    assert_eq!(sanc_f1.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("SANCTUARY"));
    for required_npc in [
        StoryActorArchetype::Marcus,
        StoryActorArchetype::Scooter,
        StoryActorArchetype::SirHammerlock,
        StoryActorArchetype::Claptrap,
    ] {
        assert!(sanc_f1.actors.iter().any(|a| a.archetype == required_npc && !a.hostile), "Sanctuary hub must spawn {required_npc:?}");
    }
}

#[test]
fn mid_campaign_save_and_reload_round_trip_never_replays_boss_intros_or_resets_progress() {
    let origin = [0.0, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

    // Progress through pre-ECHO Frame 1 -> Claptrap handover -> shelter Eye-Rip -> pistol ->
    // power switch -> Knuckle Dragger intro & defeat.
    let f1 = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(f1.hud_bootup.is_none());
    assert!(!ctrl.is_hud_booted());
    let ct_pos = f1.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu;
    let f_handover = ctrl.step(0.05, ct_pos, 0.0, &mut doors);
    assert!(f_handover.hud_bootup.is_some());
    assert!(ctrl.is_hud_booted());

    for _ in 0..220 {
        let p = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, p, 0.0, &mut doors);
        if ctrl.is_pistol_cabinet_unlocked() { break; }
    }
    assert!(ctrl.is_pistol_cabinet_unlocked());
    let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu;
    let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors).expect("open cabinet step 1");
    let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors).expect("loot pistol step 2");
    let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
    let _ = ctrl.interact(sw_pos, [1.0, 0.0, 0.0], &mut doors).expect("flip switch");

    let f_kd = ctrl.step(0.05, sw_pos, 0.0, &mut doors);
    let kd_pos = f_kd.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu;
    let f_intro = ctrl.step(0.1, [kd_pos[0] - 300.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(f_intro.boss_intro_card.is_some());

    // Defeat Knuckle Dragger and save BEFORE picking up Claptrap's Eye.
    let _ = ctrl.apply_weapon_damage_at(kd_pos, 100.0, 1_000.0, &mut doors);
    let encoded_kv = encode_campaign_kv(ctrl.save_state());
    let decoded_save = decode_campaign_kv(&encoded_kv).expect("decode campaign KV");
    assert_eq!(&decoded_save, ctrl.save_state());

    // Reload controller from decoded save (simulating SAVE & QUIT -> CONTINUE).
    let mut reloaded = EarlyCampaignController::for_map(&decoded_save.current_map, origin, decoded_save.clone(), LevelTravelPortalSet::empty());
    let r_f1 = reloaded.step(0.05, [kd_pos[0] - 200.0, 0.0, 0.0], 0.0, &mut doors);

    // Must NOT replay HUD bootup, must show revisit discovery, must NOT replay boss intro,
    // Knuckle Dragger stays defeated, and Claptrap's Eye is ready on the ground!
    assert!(r_f1.hud_bootup.is_none(), "HUD bootup must not replay after reload");
    assert_eq!(r_f1.world_discovery.as_ref().map(|w| w.is_first_discovery), Some(false), "reloaded zone must report revisit, not first discovery");
    assert!(r_f1.boss_intro_card.is_none(), "boss intro card must never replay after reload");
    assert!(reloaded.save_state().is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER));
    assert!(!r_f1.actors.iter().any(|a| a.id == "knuckle_dragger" && a.alive), "defeated boss must remain dead after reload");
    assert!(reloaded.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).is_some_and(|it| it.state == StoryInteractableState::Ready), "Claptrap's Eye pickup must persist on reload");
    assert_eq!(reloaded.save_state().current_map, decoded_save.current_map);
    assert_eq!(reloaded.save_state().active_mission_id, decoded_save.active_mission_id);

    // Also test reload AFTER eye pickup vs eye return: portal stays LOCKED after eye pickup
    // until Claptrap receives his eye, then unlocked portal stays unlocked bit-for-bit!
    let eye_pos = reloaded.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).unwrap().position_uu;
    let _ = reloaded.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors);
    let portal_pos_pre = reloaded.portals().find_portal("GlacialToWaterfront").unwrap().position;
    let locked_pre_return = reloaded.interact(portal_pos_pre, [1.0, 0.0, 0.0], &mut doors).expect("portal locked before returning Claptrap's eye");
    assert_eq!(locked_pre_return.kind, EarlyCampaignInteractKind::PortalLocked);

    // Return eye to Claptrap -> unlocks portal and persists across save/reload!
    let ct_pos = reloaded.actor_position("claptrap").unwrap();
    let _ = reloaded.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    let kv2 = encode_campaign_kv(reloaded.save_state());
    let decoded2 = decode_campaign_kv(&kv2).expect("decode post-eye KV");
    let map2 = decoded2.current_map.clone();
    let mut reloaded2 = EarlyCampaignController::for_map(&map2, origin, decoded2, LevelTravelPortalSet::empty());
    let portal_pos = reloaded2.portals().find_portal("GlacialToWaterfront").unwrap().position;
    let travel = reloaded2.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("unlocked portal after reload");
    assert_eq!(travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    assert!(travel.level_travel.is_some());

    // Pending travel is surfaced once on the next `step()` and cleared afterward (no loop).
    let step_once = reloaded2.step(0.016, portal_pos, 0.0, &mut doors);
    assert!(step_once.pending_level_travel.is_some());
    let step_twice = reloaded2.step(0.016, portal_pos, 0.0, &mut doors);
    assert!(step_twice.pending_level_travel.is_none());
}

#[test]
fn chapter2_mid_boss_reload_and_freeze_frame_alpha_lifecycle() {
    let mut doors = DoorsState::empty();
    let mut save = CampaignSaveState::default();
    save.set_chapter_and_map(CampaignChapter::SouthernShelf, "SouthernShelf_P", None);
    save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    save.start_mission(MISSION_BEST_MINION_EVER, true);
    save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);
    save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
    save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);

    let kv = encode_campaign_kv(&save);
    let restored = decode_campaign_kv(&kv).expect("decode chapter 2 save");

    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], restored, LevelTravelPortalSet::empty());
    let f1 = ch2.step(0.016, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(!f1.actors.iter().any(|a| a.id == "boom" || a.id == "bewm"), "defeated Boom & Bewm must not respawn on reload");
    let flynt_pos = f1.actors.iter().find(|a| a.id == "captain_flynt" && a.alive).expect("Captain Flynt active after Boom & Bewm defeat").feet_pos_uu;

    // Approach Captain Flynt -> boss intro card triggers and freeze_frame_alpha peaks mid-hold.
    let f_trigger = ch2.step(0.016, [flynt_pos[0] - 400.0, 0.0, 0.0], 0.0, &mut doors);
    assert_eq!(f_trigger.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_CAPTAIN_FLYNT));
    let f_hold = ch2.step(1.0, [flynt_pos[0] - 400.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(f_hold.freeze_frame_alpha >= 0.99, "freeze_frame_alpha should peak during mid-card hold");
    let f_done = ch2.step(4.0, [flynt_pos[0] - 400.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(f_done.boss_intro_card.is_none());
    assert_eq!(f_done.freeze_frame_alpha, 0.0);
}

#[test]
fn nan_inf_negative_dt_locked_portals_hostile_turrets_and_unknown_maps_are_safe() {
    let mut doors = DoorsState::from_doors(vec![make_synthetic_locked_door(DOOR_TAG_BOOM_BEWM_GATE, DoorLockState::LockedByStory { reason: "Defeat Boom & Bewm".to_string(), })]);

    // 1. Non-finite spawn origin and unknown map never panic.
    let mut unknown = EarlyCampaignController::for_map("Synth_Unknown_Zone_P", [f32::NAN, f32::INFINITY, f32::NEG_INFINITY], CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let u_frame = unknown.step(f32::NAN, [f32::NAN, 0.0, 0.0], f32::INFINITY, &mut doors);
    assert!(u_frame.actors.is_empty());
    assert!(u_frame.pending_level_travel.is_none());
    assert!(unknown.interact([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).is_none());
    assert!(unknown.interact([0.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0], &mut doors).is_none());

    // 2. Non-finite/non-positive dt and damage are ignored cleanly on active chapter.
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let _ = ch2.step(-1.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    let _ = ch2.step(0.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    let _ = ch2.step(f32::INFINITY, [0.0, 0.0, 0.0], 0.0, &mut doors);

    let bad_dmg1 = ch2.apply_weapon_damage_at([f32::NAN, 0.0, 0.0], 100.0, 50.0, &mut doors);
    let bad_dmg2 = ch2.apply_weapon_damage_at([0.0, 0.0, 0.0], -5.0, 50.0, &mut doors);
    let bad_dmg3 = ch2.apply_weapon_damage_at([0.0, 0.0, 0.0], 100.0, f32::NAN, &mut doors);
    let bad_dmg4 = ch2.apply_weapon_damage_at([0.0, 0.0, 0.0], 100.0, -10.0, &mut doors);
    assert_eq!(bad_dmg1.total_damage_dealt, 0.0);
    assert_eq!(bad_dmg2.total_damage_dealt, 0.0);
    assert_eq!(bad_dmg3.total_damage_dealt, 0.0);
    assert_eq!(bad_dmg4.total_damage_dealt, 0.0);

    // 3. Hostile turret firing and damage must NOT unlock player gates.
    let turret_pos = ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).expect("big_bertha_turret").position_uu;
    // Stand inside Big Bertha's firing arc (`facing_yaw_deg = 180` -> `-X` from turret).
    let _ = ch2.step(0.5, [turret_pos[0] - 400.0, turret_pos[1], turret_pos[2]], 0.0, &mut doors);
    let _ = ch2.apply_weapon_damage_at(turret_pos, 50.0, 1000.0, &mut doors);
    assert!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate").is_locked(), "hostile turret firing or destruction must never unlock player boss gate");

    // 4. Locked portal refuses travel before story flags are met.
    let ship_pos = ch2.portals().find_portal("SouthernShelfShipToIce").expect("SouthernShelfShipToIce").position;
    let locked = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked portal outcome");
    assert_eq!(locked.kind, EarlyCampaignInteractKind::PortalLocked);
    assert!(locked.level_travel.is_none());
    assert!(ch2.pending_level_travel().is_none());
}

#[test]
fn catch_a_ride_switch_interaction_and_builtin_portal_flag_compatibility() {
    let mut doors = DoorsState::empty();
    // Use `LevelTravelPortalSet::for_map_builtin("Ice_P")` to verify full compatibility with
    // STORY-B3's built-in portal locks (`STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED`).
    let mut ch3 = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::for_map_builtin("Ice_P"));
    let f1 = ch3.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);

    // Interact with the Catch-A-Ride switch directly via `[E]`.
    let car_pos = ch3.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).expect("catch_a_ride").position_uu;
    let car_out = ch3.interact([car_pos[0] - 30.0, car_pos[1], car_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("activate catch-a-ride");
    assert_eq!(car_out.kind, EarlyCampaignInteractKind::ActivatedCatchARide);
    assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));

    // Built-in `ice_to_sanctuary` portal is locked before power core recovery.
    let sanc_portal_pos = ch3.portals().find_portal("ice_to_sanctuary").expect("builtin ice_to_sanctuary").position;
    let locked = ch3.interact(sanc_portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked builtin portal");
    assert_eq!(locked.kind, EarlyCampaignInteractKind::PortalLocked);

    // Clear bandits & pick up power core -> portal MUST still stay locked until socket install!
    for actor in f1.actors.iter().filter(|a| a.id.starts_with("reiss_bandit_")) {
        let _ = ch3.apply_weapon_damage_at(actor.feet_pos_uu, 80.0, 400.0, &mut doors);
    }
    let core_pos = ch3.interactables().get_by_id(INTERACTABLE_REISS_POWER_CORE).expect("power core").position_uu;
    let _ = ch3.interact(core_pos, [1.0, 0.0, 0.0], &mut doors);
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
    let still_locked = ch3.interact(sanc_portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("portal stays locked before socket install");
    assert_eq!(still_locked.kind, EarlyCampaignInteractKind::PortalLocked);

    // Install Power Core into Sanctuary Gate socket -> unlocks built-in `ice_to_sanctuary` portal!
    let socket_pos = ch3.interactables().get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET).expect("power socket").position_uu;
    let _ = ch3.interact(socket_pos, [1.0, 0.0, 0.0], &mut doors).expect("install power core into socket");
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));

    let unlocked = ch3.interact(sanc_portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("unlocked builtin portal");
    assert_eq!(unlocked.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    assert_eq!(unlocked.level_travel.as_ref().map(|t| t.destination_map.as_str()), Some("Sanctuary_P"));
}

#[test]
fn splash_kills_partial_flag_reloads_exit_gate_and_carryover_sanitize() {
    // 1. Simultaneous splash-kill of Boom + Bewm fires defeat fanfare/unlocks exactly once.
    let mut ss_save = CampaignSaveState::default();
    ss_save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
    ss_save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    ss_save.start_mission(MISSION_BEST_MINION_EVER, true);
    ss_save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);

    let mut doors = DoorsState::empty();
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], ss_save, LevelTravelPortalSet::empty());
    // Large first-tick dt must still surface map-entry WorldDiscovery banner.
    let first_frame = ch2.step(5.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(first_frame.world_discovery.is_some());

    let dmg_bb = ch2.apply_weapon_damage_at([2150.0, 0.0, 0.0], 400.0, 1200.0, &mut doors);
    assert_eq!(dmg_bb.defeated_boss_ids, vec![BOSS_ID_BOOM_BEWM.to_string()]);
    assert_eq!(dmg_bb.unlocked_door_tags, vec![DOOR_TAG_BOOM_BEWM_GATE.to_string()]);
    let after_bb = ch2.step(0.05, [2150.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
    assert!(after_bb.mission_fanfare.is_some());

    // 2. Simultaneous splash-kill of both Reiss bandits emits Scooter ECHO dialog once.
    let mut ch3 = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::for_map_builtin("Ice_P"));
    let _ = ch3.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
    let _ = ch3.apply_weapon_damage_at([1625.0, -55.0, 0.0], 350.0, 900.0, &mut doors);
    let after_reiss = ch3.step(0.05, [1625.0, -55.0, 0.0], 0.0, &mut doors);
    let scooter_lines = after_reiss.dialog_requests.iter().filter(|d| d.speaker == "Scooter").count();
    assert_eq!(scooter_lines, 1, "simultaneous bandit splash-kill must announce once");

    // 3. Glacial_P reload re-unlocks `"windshear_exit_gate"` when exit flag is set.
    let mut gl_save = CampaignSaveState::new_game_opening();
    gl_save.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);
    let mut gl_doors = DoorsState::from_doors(vec![
        crate::doors::Door {
            key: ow_assets::scene::ExportKey {
                level: 0,
                export: 1,
            },
            path: "Glacial_P.PersistentLevel.WindshearExitGate".to_string(),
            mesh: "SynthGate".to_string(),
            display_name: "Windshear Exit Gate".to_string(),
            rest_affine: crate::frame::Affine::IDENTITY,
            local_min: [-10.0, -50.0, 0.0],
            local_max: [10.0, 50.0, 120.0],
            motion: crate::doors::DoorMotion::Slide {
                delta_local: [0.0, 0.0, 120.0],
            },
            travel_seconds: 1.0,
            phase: crate::doors::DoorPhase::Closed,
            progress: 0.0,
            collision_source: None,
            collision_enabled: true,
            world_min: [1890.0, -50.0, 0.0],
            world_max: [1910.0, 50.0, 120.0],
            rest_world_min: [1890.0, -50.0, 0.0],
            rest_world_max: [1910.0, 50.0, 120.0],
            lock_state: crate::doors::DoorLockState::LockedByStory {
                reason: "Defeat Knuckle Dragger".to_string(),
            },
            story_tag: Some("windshear_exit_gate".to_string()),
            attachments: Vec::new(),
        },
    ]);
    let mut ch1_reload = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], gl_save, LevelTravelPortalSet::for_map_builtin("Glacial_P"));
    let _ = ch1_reload.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut gl_doors);
    assert!(!gl_doors.doors()[0].is_locked(), "Glacial_P reload must re-unlock windshear_exit_gate");

    // 4. Partial-flag reloads reconcile canonical flags so portals & waypoints never soft-lock.
    let mut partial_ch1 = CampaignSaveState::new_game_opening();
    partial_ch1.advance_mission_objective(MISSION_MY_FIRST_GUN, "follow_claptrap", 1, 1);
    partial_ch1.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    partial_ch1.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    let mut ch1_partial = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], partial_ch1, LevelTravelPortalSet::for_map_builtin("Glacial_P"));
    assert!(ch1_partial.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
    assert!(ch1_partial.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED));
    let ch1_out = ch1_partial.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert_ne!(ch1_out.waypoint_world_uu, ch1_partial.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).map(|i| i.position_uu));

    let mut partial_ch2 = CampaignSaveState::default();
    partial_ch2.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    partial_ch2.advance_mission_objective(
        MISSION_CLEANING_UP_THE_BERG,
        "clear_liars_berg",
        LIARS_BERG_BANDIT_WAVE_COUNT,
        LIARS_BERG_BANDIT_WAVE_COUNT,
    );
    partial_ch2.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
    let ch2_partial = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], partial_ch2, LevelTravelPortalSet::for_map_builtin("SouthernShelf_P"));
    assert_eq!(ch2_partial.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG), MissionSaveStatus::ReadyToTurnIn);
    assert!(ch2_partial.save_state().has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED));

    let mut partial_ch3_collected = CampaignSaveState::default();
    partial_ch3_collected.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
    let ch3_collected = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], partial_ch3_collected, LevelTravelPortalSet::for_map_builtin("Ice_P"));
    assert!(ch3_collected.save_state().has_story_flag(FLAG_POWER_CORE_RECOVERED));
    assert!(!ch3_collected.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED), "collecting Power Core alone must not prematurely install it at Sanctuary gate");

    let mut partial_ch3 = CampaignSaveState::default();
    partial_ch3.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED);
    let ch3_partial = EarlyCampaignController::for_map("Ice_P", [0.0, 0.0, 0.0], partial_ch3, LevelTravelPortalSet::for_map_builtin("Ice_P"));
    assert!(ch3_partial.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    assert!(ch3_partial.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));

    // 5. export_carryover sanitizes NaN / Inf / negative vitals cleanly.
    let carryover = ch3_partial.export_carryover(
        "Sanctuary_P",
        Some("IceToSanctuary"),
        5,
        1200,
        f32::NAN,
        f32::INFINITY,
        -20.0,
        f32::NEG_INFINITY,
        500,
        10,
    );
    assert!(carryover.health.is_finite() && carryover.health >= 0.0);
    assert!(carryover.max_health.is_finite() && carryover.max_health > 0.0);
    assert!(carryover.shield.is_finite() && carryover.shield >= 0.0);
    assert!(carryover.max_shield.is_finite() && carryover.max_shield >= 0.0);
}

#[test]
fn for_map_with_yaw_places_claptrap_ahead_along_spawn_yaw_facing_back_toward_spawn() {
    let origin = [1000.0, -500.0, 200.0];
    let yaw: f32 = -2.6; // ~ -149 deg, matching Glacial_P PlayerStart orientation
    let ctrl = EarlyCampaignController::for_map_with_yaw("Glacial_P", origin, yaw, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    let ct = ctrl.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned on Glacial_P");

    // Exact rotated offset [fwd=330, right=0, dz=0] in LH Z-up frame matching rotator_axes.
    let (sy, cy) = (sin_f64(f64::from(yaw)), cos_f64(f64::from(yaw)));
    let expected_x = (f64::from(origin[0]) + 330.0 * cy) as f32;
    let expected_y = (f64::from(origin[1]) + 330.0 * sy) as f32;
    assert!((ct.feet_pos_uu[0] - expected_x).abs() < 1e-3, "x={} expected={expected_x}", ct.feet_pos_uu[0]);
    assert!((ct.feet_pos_uu[1] - expected_y).abs() < 1e-3, "y={} expected={expected_y}", ct.feet_pos_uu[1]);
    assert!((ct.feet_pos_uu[2] - origin[2]).abs() < 1e-3);

    // Verify Claptrap stands cleanly directly ahead of the player (forward projection = +330 uu,
    // right projection = 0 uu) and initially faces straight back toward spawn (yaw + PI).
    let dx = f64::from(ct.feet_pos_uu[0] - origin[0]);
    let dy = f64::from(ct.feet_pos_uu[1] - origin[1]);
    let fwd_proj = dx * cy + dy * sy;
    let right_proj = -dx * sy + dy * cy;
    assert!((fwd_proj - 330.0).abs() < 1e-2, "fwd_proj={fwd_proj}");
    assert!(right_proj.abs() < 1e-2, "right_proj={right_proj}");
    assert!((ct.yaw_rad - (yaw + std::f32::consts::PI)).abs() < 1e-5, "Claptrap yaw {} must face back toward spawn ({})", ct.yaw_rad, yaw + std::f32::consts::PI);

    // Verify Sanctuary_P hub places Claptrap cleanly in the open plaza (`[440, +15]`)
    // between Sir Hammerlock (`[480, -80]`) and Marcus (`[360, +160]`) outside frame-1
    // interaction range (`440.3 uu > STORY_INTERACT_RANGE_UU = 350 uu`) so no immediate
    // `[E]` prompt covers the crosshair on frame 1.
    let sanc_yaw = -1.2f32;
    let mut sanc = EarlyCampaignController::for_map_with_yaw("Sanctuary_P", origin, sanc_yaw, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let sanc_ct = sanc.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned on Sanctuary_P");
    let (s_sy, s_cy) = (sin_f64(f64::from(sanc_yaw)), cos_f64(f64::from(sanc_yaw)));
    let s_dx = f64::from(sanc_ct.feet_pos_uu[0] - origin[0]);
    let s_dy = f64::from(sanc_ct.feet_pos_uu[1] - origin[1]);
    assert!((s_dx * s_cy + s_dy * s_sy - 440.0).abs() < 1e-2);
    assert!((-s_dx * s_sy + s_dy * s_cy - 15.0).abs() < 1e-2);
    let mut doors = DoorsState::empty();
    let sanc_f1 = sanc.step(0.016, origin, sanc_yaw, &mut doors);
    assert!(sanc_f1.interact_prompt.is_none(), "frame-1 Sanctuary_P spawn must not show an immediate [E] prompt, got {:?}", sanc_f1.interact_prompt);

    // Verify SouthernShelf_P places Claptrap at `[280, -25]` right beside Sir Hammerlock
    // (`[340, -90]`) and clear of the right-hand weapon viewmodel.
    let shelf_yaw = -2.377f32;
    let shelf = EarlyCampaignController::for_map_with_yaw("SouthernShelf_P", origin, shelf_yaw, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let shelf_ct = shelf.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned on SouthernShelf_P");
    let (sh_sy, sh_cy) = (sin_f64(f64::from(shelf_yaw)), cos_f64(f64::from(shelf_yaw)));
    let sh_dx = f64::from(shelf_ct.feet_pos_uu[0] - origin[0]);
    let sh_dy = f64::from(shelf_ct.feet_pos_uu[1] - origin[1]);
    assert!((sh_dx * sh_cy + sh_dy * sh_sy - 280.0).abs() < 1e-2);
    assert!((-sh_dx * sh_sy + sh_dy * sh_cy - (-25.0)).abs() < 1e-2);
}

#[test]
fn chapter1_starter_pistol_balance_path_and_cabinet_grant_both_modes() {
    assert_eq!(STARTER_PISTOL_BALANCE_PATH, crate::loadout::BL2_STARTER_PISTOL_BALANCE);

    let mut doors = DoorsState::empty();
    let mut ch1 = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    assert_eq!(ch1.starter_pistol_balance_path(), Some(STARTER_PISTOL_BALANCE_PATH));
    let profile = ch1.campaign_start_profile();
    assert_eq!(profile.level, 1);
    assert_eq!(profile.max_health, 90.0);
    assert!(profile.starts_unarmed);
    assert!(!profile.equip_starter_shield);
    assert_eq!(profile.starting_grenades, 0);
    assert_eq!(profile.starting_eridium, 0);
    assert_eq!(profile.starting_money, 0);

    // Step 1 stays pre-ECHO on Frame 1 while keeping My First Gun tracker ready.
    let f1 = ch1.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(!ch1.is_hud_booted());
    assert!(f1.hud_bootup.is_none());
    assert_eq!(f1.mission_tracker.as_ref().map(|m| m.mission.as_str()), Some("MY FIRST GUN"));

    // Complete shelter escort & Eye-Rip so `Ep1_WeaponLocker` unlocks, then loot cabinet -> emits grant_starter_pistol.
    ch1.skip_opening_cinematic();
    for _ in 0..80 {
        let ct_now = ch1.actor_position("claptrap").unwrap();
        let _ = ch1.step(0.1, ct_now, 0.0, &mut doors);
    }
    for _ in 0..130 {
        let ct_now = ch1.actor_position("claptrap").unwrap();
        let _ = ch1.step(0.1, ct_now, 0.0, &mut doors);
    }
    let cab_pos = ch1.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("pistol_cabinet").position_uu;
    let _open_out = ch1.interact([cab_pos[0] - 20.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("open pistol cabinet step 1");
    let interact_out = ch1.interact([cab_pos[0] - 20.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot pistol cabinet step 2");
    assert!(interact_out.grant_starter_pistol);
    assert!(ch1.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
    assert!(ch1.save_state().has_story_flag(FLAG_FIRST_GUN_LOOTED));

    // Mode A: Unarmed start -> equips cooked Level 1 Basic Repeater into slot 0 + pistol ammo.
    let mut cooked_stats = WeaponStats::new(15.0, 0.21, Some(1.0), Some(5000.0));
    cooked_stats.clip_size = Some(10);
    cooked_stats.initial_clip = Some(10);
    let mut cooked_pistol = LoadoutSlot::new("Basic Repeater", "Dahl", WeaponFamily::Pistol, "Common", 1, cooked_stats, GestaltParts::default());
    cooked_pistol.balance_path = Some(STARTER_PISTOL_BALANCE_PATH.to_string());

    let mut unarmed_loadout: Option<PlayLoadout> = None;
    let mut reserve_a = 12;
    let grant_a = apply_starter_pistol_cabinet_grant(&mut unarmed_loadout, Some(cooked_pistol.clone()), &mut reserve_a, 200);
    assert!(grant_a.equipped_new_pistol);
    assert!(grant_a.selected_slot_zero);
    assert_eq!(grant_a.ammo_added, STARTER_PISTOL_CABINET_AMMO_BONUS);
    assert_eq!(reserve_a, 12 + STARTER_PISTOL_CABINET_AMMO_BONUS);
    let lo_a = unarmed_loadout.as_ref().expect("unarmed loadout populated");
    assert_eq!(lo_a.len(), 1);
    assert_eq!(lo_a.slots[0].balance_path.as_deref(), Some(STARTER_PISTOL_BALANCE_PATH));

    // Mode B: Already holding Level 1 Basic Repeater (+ second slot selected) -> no duplicate,
    // selects slot 0, and tops up pistol ammo clamped to cap.
    let second_slot = LoadoutSlot::new("Synth Sub", "Dahl", WeaponFamily::Smg, "Common", 1, WeaponStats::new(10.0, 0.12, Some(1.0), Some(4000.0)), GestaltParts::default());
    let mut pre_equipped = Some(PlayLoadout::new(vec![cooked_pistol, second_slot]));
    assert!(pre_equipped.as_mut().unwrap().select_slot(1));
    let mut reserve_b = 180;
    let grant_b = apply_starter_pistol_cabinet_grant(&mut pre_equipped, None, &mut reserve_b, 200);
    assert!(!grant_b.equipped_new_pistol);
    assert!(grant_b.selected_slot_zero);
    assert_eq!(grant_b.ammo_added, 20, "clamped to cap 200");
    assert_eq!(reserve_b, 200);
    assert_eq!(pre_equipped.as_ref().unwrap().len(), 2, "must not duplicate weapon");
    assert_eq!(pre_equipped.as_ref().unwrap().active_index(), 0);

    // Mode C: Unarmed start with no cooked slot falls back to synthetic Level 1 Common Basic Repeater.
    let mut fallback_lo: Option<PlayLoadout> = Some(PlayLoadout::empty());
    let mut reserve_c = 0;
    let grant_c = apply_starter_pistol_cabinet_grant(&mut fallback_lo, None, &mut reserve_c, 200);
    assert!(grant_c.equipped_new_pistol);
    assert_eq!(fallback_lo.as_ref().unwrap().slots[0].level, 1);
    assert_eq!(fallback_lo.as_ref().unwrap().slots[0].rarity_name, "Common");
    assert_eq!(fallback_lo.as_ref().unwrap().slots[0].balance_path.as_deref(), Some(STARTER_PISTOL_BALANCE_PATH));
}

#[test]
fn cooked_chapter1_anchors_override_landmarks_and_preserve_fallbacks() {
    let origin = [100.0, -50.0, 20.0];
    let baseline = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    let default_cab = baseline.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu;
    let default_sw = baseline.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
    let default_kd = baseline.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu;
    let default_ct = baseline.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu;

    // Synthetic coordinates only (never real map coordinates).
    let syn_hub = [1420.0, 310.0, 88.0];
    let syn_cab = [1560.0, 420.0, 95.0];
    let syn_sw = [2100.0, -280.0, 110.0];
    let syn_kd = [3850.0, 640.0, 145.0];
    let anchors = CookedChapter1Anchors {
        claptrap_hub: Some(syn_hub),
        pistol_cabinet: Some(syn_cab),
        power_switch: Some(syn_sw),
        knuckle_dragger: Some(syn_kd),
        ..CookedChapter1Anchors::default()
    };
    let mut anchored = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu, syn_cab);
    assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu, syn_sw);
    assert_eq!(anchored.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu, syn_kd);
    // Fresh Chapter 1 start keeps Claptrap near spawn for the opening follow-Claptrap framing.
    assert_eq!(anchored.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu, default_ct);
    // Approaching Claptrap starts his brief ~1.5 s beckon pause (`Wave`), then rolls Claptrap
    // toward `claptrap_hub`; if the player stays behind (`> 1,100 uu`), Claptrap pauses and waves,
    // then resumes and reaches `syn_hub` once the player follows along.
    let mut doors = DoorsState::empty();
    let _ = anchored.step(0.05, default_ct, 0.0, &mut doors);
    let ct_beckon = anchored.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct_beckon.anim_role, StoryAnimRole::Wave);
    for _ in 0..32 {
        let _ = anchored.step(0.05, default_ct, 0.0, &mut doors);
    }
    let ct_mid = anchored.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct_mid.anim_role, StoryAnimRole::Move);
    for _ in 0..140 {
        let _ = anchored.step(0.05, default_ct, 0.0, &mut doors);
    }
    let ct_wait = anchored.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct_wait.anim_role, StoryAnimRole::Wave, "Claptrap should pause and wave when player falls > 1,100 uu behind");
    for _ in 0..200 {
        let ct_now = anchored.actor_position("claptrap").unwrap();
        let _ = anchored.step(0.05, ct_now, 0.0, &mut doors);
    }
    assert_eq!(anchored.actors.iter().find(|a| a.id == "claptrap").unwrap().feet_pos_uu, syn_hub);

    // Partial anchors (`None` and non-finite entries) preserve spawn-relative fallbacks.
    let partial = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(CookedChapter1Anchors {
        claptrap_hub: Some([f32::NAN, 0.0, 0.0]),
        pistol_cabinet: Some(syn_cab),
        power_switch: None,
        knuckle_dragger: Some([f32::INFINITY, 1.0, 2.0]),
        ..CookedChapter1Anchors::default()
    });
    assert_eq!(partial.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu, syn_cab);
    assert_eq!(partial.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu, default_sw);
    assert_eq!(partial.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().feet_pos_uu, default_kd);
    assert_ne!(default_cab, syn_cab);
}

#[test]
fn discover_cooked_chapter1_anchors_scans_synthetic_scene_packages_deterministically() {
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_package::testkit::{Export, PackageBuilder};

    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
    let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
    let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
    let def_pkg = b.add_import("Core", "Package", 0, "SynDef");
    let def_locker = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "Ep1_WeaponLocker_Syn");
    let def_button = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "GenericButton_Syn");
    let arch_ct = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_ClapTrap_Syn");
    let def_kd = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_PrimalBeastKnuckleDragger_Syn");

    let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
        v.iter().flat_map(|c| c.to_le_bytes()).collect()
    };

    // 1. Default__ export must be skipped even though it has valid Location + Ep1_WeaponLocker.
    let mut default_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    default_payload.extend(b.struct_tag("Location", "Vector", &vec_bytes([9999.0, 9999.0, 9999.0])));
    default_payload.extend(b.object_tag("InteractiveObjectDefinition", def_locker));
    default_payload.extend(b.none());
    b.add_export_with(Export::new(cls_io, "Default__WillowInteractiveObject", default_payload));

    // 2. Two weapon lockers added out of sorted order: `Locker_A` must win deterministically over `Locker_Z`.
    let mut locker_z = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    locker_z.extend(b.struct_tag("Location", "Vector", &vec_bytes([500.0, 600.0, 70.0])));
    locker_z.extend(b.object_tag("InteractiveObjectDefinition", def_locker));
    locker_z.extend(b.none());
    b.add_export_with(Export::new(cls_io, "WillowInteractiveObject_Z", locker_z));

    let mut locker_a = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    locker_a.extend(b.struct_tag("Location", "Vector", &vec_bytes([111.0, 222.0, 33.0])));
    locker_a.extend(b.object_tag("InteractiveObjectDefinition", def_locker));
    locker_a.extend(b.none());
    b.add_export_with(Export::new(cls_io, "WillowInteractiveObject_A", locker_a));

    // 3. GenericButton power switch + a NaN-location duplicate that must be ignored.
    let mut btn_nan = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    btn_nan.extend(b.struct_tag("Location", "Vector", &vec_bytes([f32::NAN, 0.0, 0.0])));
    btn_nan.extend(b.object_tag("InteractiveObjectDefinition", def_button));
    btn_nan.extend(b.none());
    b.add_export_with(Export::new(cls_io, "Button_0_Bad", btn_nan));

    let mut btn_ok = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    btn_ok.extend(b.struct_tag("Location", "Vector", &vec_bytes([333.0, -444.0, 55.0])));
    btn_ok.extend(b.object_tag("InteractiveObjectDefinition", def_button));
    btn_ok.extend(b.none());
    b.add_export_with(Export::new(cls_io, "Button_1_Good", btn_ok));

    // 4. Placed WillowAIPawn with Pawn_ClapTrap archetype.
    let mut ct_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    ct_payload.extend(b.struct_tag("Location", "Vector", &vec_bytes([777.0, 888.0, 99.0])));
    ct_payload.extend(b.none());
    let mut ct_export = Export::new(cls_ai, "WillowAIPawn_0", ct_payload);
    ct_export.archetype = arch_ct;
    b.add_export_with(ct_export);

    // 5. Placed PopulationOpportunityDen referencing PopDef_PrimalBeastKnuckleDragger.
    let mut kd_payload = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    kd_payload.extend(b.struct_tag("Location", "Vector", &vec_bytes([1234.0, -567.0, 89.0])));
    kd_payload.extend(b.object_tag("PopulationDef", def_kd));
    kd_payload.extend(b.none());
    b.add_export_with(Export::new(cls_den, "PopulationOpportunityDen_0", kd_payload));

    let bytes = b.build();
    let tmp_dir = std::env::temp_dir().join(format!("ow_ch1_anchors_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let pkg_path = tmp_dir.join("SynGlacial_P.upk");
    std::fs::write(&pkg_path, &bytes).unwrap();

    let scene = Scene::empty("SynGlacial_P", SceneAssets::new(&tmp_dir));
    let discovered = discover_cooked_chapter1_anchors(&scene);
    let _ = std::fs::remove_dir_all(&tmp_dir);

    assert_eq!(discovered.pistol_cabinet, Some([111.0, 222.0, 33.0]));
    assert_eq!(discovered.power_switch, Some([333.0, -444.0, 55.0]));
    assert_eq!(discovered.claptrap_hub, Some([777.0, 888.0, 99.0]));
    assert_eq!(discovered.knuckle_dragger, Some([1234.0, -567.0, 89.0]));
}

#[test]
fn cooked_chapter2_anchors_override_landmarks_and_preserve_fallbacks() {
    let origin = [200.0, 100.0, 40.0];
    let baseline = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let default_hl = baseline.actors.iter().find(|a| a.id == "sir_hammerlock").unwrap().feet_pos_uu;
    let default_fuse = baseline.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu;
    let default_boom = baseline.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu;
    let default_flynt = baseline.actors.iter().find(|a| a.id == "captain_flynt").unwrap().feet_pos_uu;

    // Synthetic coordinates only (never real map coordinates).
    let syn_hl = [950.0, -180.0, 75.0];
    let syn_bb = [2600.0, 450.0, 120.0];
    let syn_flynt = [4400.0, -320.0, 210.0];
    let syn_sw = [1540.0, 220.0, 95.0];
    let anchors = CookedChapter2Anchors {
        hammerlock: Some(syn_hl),
        boom_bewm_arena: Some(syn_bb),
        captain_flynt_arena: Some(syn_flynt),
        liars_berg_switch: Some(syn_sw),
        ..Default::default()
    };
    assert!(anchors.has_any());

    let anchored = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter2_anchors(anchors);
    assert_eq!(anchored.cooked_chapter2_anchors(), anchors);
    assert_eq!(anchored.actors.iter().find(|a| a.id == "sir_hammerlock").unwrap().feet_pos_uu, syn_hl);
    assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu, syn_sw);
    assert_eq!(anchored.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu, syn_bb);
    assert_eq!(anchored.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu, [syn_bb[0] + 100.0, syn_bb[1] + 180.0, syn_bb[2]]);
    assert_eq!(anchored.actors.iter().find(|a| a.id == "captain_flynt").unwrap().feet_pos_uu, syn_flynt);

    // Partial anchors (`None` and non-finite entries) preserve spawn-relative fallbacks.
    let partial = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter2_anchors(CookedChapter2Anchors {
        hammerlock: Some([f32::NAN, 0.0, 0.0]),
        boom_bewm_arena: None,
        captain_flynt_arena: Some([f32::INFINITY, 1.0, 2.0]),
        liars_berg_switch: Some(syn_sw),
        ..Default::default()
    });
    assert_eq!(partial.actors.iter().find(|a| a.id == "sir_hammerlock").unwrap().feet_pos_uu, default_hl);
    assert_eq!(partial.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu, default_boom);
    assert_eq!(partial.actors.iter().find(|a| a.id == "captain_flynt").unwrap().feet_pos_uu, default_flynt);
    assert_eq!(partial.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu, syn_sw);
    assert_ne!(default_fuse, syn_sw);
}

#[test]
fn discover_cooked_chapter2_anchors_scans_synthetic_scene_packages_deterministically() {
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_package::testkit::{Export, PackageBuilder};

    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
    let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
    let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
    let def_pkg = b.add_import("Core", "Package", 0, "SynCh2Def");
    let arch_hl = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Hammerlock_Syn");
    let def_boom = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_BoomBoom_Syn");
    let def_flynt = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Flynt_Syn");
    let def_psycho = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Psycho_Syn");
    let def_fuse = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "MO_Ep2_FuseBox_Syn");
    let def_lever = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "GenericFloorLever_Syn");

    let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
        v.iter().flat_map(|c| c.to_le_bytes()).collect()
    };

    // 1. Default__ export must be skipped even with valid Location + MO_Ep2_FuseBox.
    let mut def_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    def_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([9999.0, 9999.0, 9999.0])));
    def_pl.extend(b.object_tag("InteractiveObjectDefinition", def_fuse));
    def_pl.extend(b.none());
    b.add_export_with(Export::new(cls_io, "Default__WillowInteractiveObject", def_pl));

    // 2. GenericFloorLever sorted alphabetically BEFORE MO_Ep2_FuseBox, yet MO_Ep2_FuseBox must win.
    let mut lever_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    lever_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([10.0, 20.0, 30.0])));
    lever_pl.extend(b.object_tag("InteractiveObjectDefinition", def_lever));
    lever_pl.extend(b.none());
    b.add_export_with(Export::new(cls_io, "AA_GenericLever_0", lever_pl));

    let mut fuse_z = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    fuse_z.extend(b.struct_tag("Location", "Vector", &vec_bytes([800.0, 900.0, 40.0])));
    fuse_z.extend(b.object_tag("InteractiveObjectDefinition", def_fuse));
    fuse_z.extend(b.none());
    b.add_export_with(Export::new(cls_io, "FuseBox_Z", fuse_z));

    let mut fuse_a = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    fuse_a.extend(b.struct_tag("Location", "Vector", &vec_bytes([410.0, -220.0, 55.0])));
    fuse_a.extend(b.object_tag("InteractiveObjectDefinition", def_fuse));
    fuse_a.extend(b.none());
    b.add_export_with(Export::new(cls_io, "FuseBox_A", fuse_a));

    // 3. Hammerlock WillowAIPawn with Pawn_Hammerlock archetype + NaN duplicate skipped.
    let mut hl_nan = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    hl_nan.extend(b.struct_tag("Location", "Vector", &vec_bytes([f32::NAN, 0.0, 0.0])));
    hl_nan.extend(b.none());
    let mut hl_nan_exp = Export::new(cls_ai, "Hammerlock_0_Bad", hl_nan);
    hl_nan_exp.archetype = arch_hl;
    b.add_export_with(hl_nan_exp);

    let mut hl_ok = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    hl_ok.extend(b.struct_tag("Location", "Vector", &vec_bytes([120.0, 340.0, 60.0])));
    hl_ok.extend(b.none());
    let mut hl_ok_exp = Export::new(cls_ai, "Hammerlock_1_Ok", hl_ok);
    hl_ok_exp.archetype = arch_hl;
    b.add_export_with(hl_ok_exp);

    // 4. Generic Psycho den tagged `boomboomboat` must NOT hijack Boom & Bewm arena.
    let mut psycho_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    psycho_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([1.0, 2.0, 3.0])));
    psycho_pl.extend(b.object_tag("PopulationDef", def_psycho));
    psycho_pl.extend(b.name_tag("Tag", "boomboomboat"));
    psycho_pl.extend(b.none());
    b.add_export_with(Export::new(cls_den, "Den_0_PsychoBoat", psycho_pl));

    // 5. Boom & Bewm den and Captain Flynt den.
    let mut bb_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    bb_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([1110.0, 2220.0, 77.0])));
    bb_pl.extend(b.object_tag("PopulationDef", def_boom));
    bb_pl.extend(b.none());
    b.add_export_with(Export::new(cls_den, "Den_BoomBoom_1", bb_pl));

    let mut flynt_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    flynt_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([3330.0, -4440.0, 188.0])));
    flynt_pl.extend(b.object_tag("PopulationDef", def_flynt));
    flynt_pl.extend(b.none());
    b.add_export_with(Export::new(cls_den, "Den_Flynt_1", flynt_pl));

    let bytes = b.build();
    let tmp_dir = std::env::temp_dir().join(format!("ow_ch2_anchors_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let pkg_path = tmp_dir.join("SynSouthernShelf_P.upk");
    std::fs::write(&pkg_path, &bytes).unwrap();

    let scene = Scene::empty("SynSouthernShelf_P", SceneAssets::new(&tmp_dir));
    let discovered = discover_cooked_chapter2_anchors(&scene);
    let _ = std::fs::remove_dir_all(&tmp_dir);

    assert_eq!(discovered.hammerlock, Some([120.0, 340.0, 60.0]));
    assert_eq!(discovered.boom_bewm_arena, Some([1110.0, 2220.0, 77.0]));
    assert_eq!(discovered.captain_flynt_arena, Some([3330.0, -4440.0, 188.0]));
    assert_eq!(discovered.liars_berg_switch, Some([410.0, -220.0, 55.0]));
}

#[test]
fn cooked_chapter3_anchors_override_landmarks_and_preserve_fallbacks() {
    let origin = [-100.0, 250.0, 30.0];
    let baseline = EarlyCampaignController::for_map("Ice_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let default_car = baseline.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).unwrap().position_uu;
    let default_reiss = baseline.actors.iter().find(|a| a.id == "reiss_bandit_marauder").unwrap().feet_pos_uu;
    let default_gate = baseline.portals().find_portal("IceToSanctuary").unwrap().position;

    // Synthetic coordinates only (never real map coordinates).
    let syn_car = [680.0, -420.0, 65.0];
    let syn_reiss = [2350.0, 910.0, 115.0];
    let syn_gate = [5200.0, -1400.0, 180.0];
    let anchors = CookedChapter3Anchors {
        catch_a_ride_terminal: Some(syn_car),
        reiss_camp: Some(syn_reiss),
        sanctuary_gate: Some(syn_gate),
    };
    assert!(anchors.has_any());

    let anchored = EarlyCampaignController::for_map("Ice_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);
    assert_eq!(anchored.cooked_chapter3_anchors(), anchors);
    assert_eq!(anchored.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).unwrap().position_uu, syn_car);
    assert_eq!(anchored.actors.iter().find(|a| a.id == "reiss_bandit_marauder").unwrap().feet_pos_uu, syn_reiss);
    assert_eq!(anchored.actors.iter().find(|a| a.id == "reiss_bandit_psycho").unwrap().feet_pos_uu, [syn_reiss[0] - 50.0, syn_reiss[1] - 110.0, syn_reiss[2]]);
    assert_eq!(anchored.portals().find_portal("IceToSanctuary").unwrap().position, syn_gate);

    // Partial / non-finite anchors preserve spawn-relative fallbacks.
    let partial = EarlyCampaignController::for_map(
        "Ice_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(CookedChapter3Anchors {
        catch_a_ride_terminal: Some(syn_car),
        reiss_camp: Some([f32::NAN, 0.0, 0.0]),
        sanctuary_gate: None,
    });
    assert_eq!(partial.interactables().get_by_id(INTERACTABLE_THREE_HORNS_CATCH_A_RIDE).unwrap().position_uu, syn_car);
    assert_eq!(partial.actors.iter().find(|a| a.id == "reiss_bandit_marauder").unwrap().feet_pos_uu, default_reiss);
    assert_eq!(partial.portals().find_portal("IceToSanctuary").unwrap().position, default_gate);
    assert_ne!(default_car, syn_car);
}

#[test]
fn discover_cooked_chapter3_anchors_scans_synthetic_scene_packages_deterministically() {
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_package::testkit::{Export, PackageBuilder};

    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_vterm = b.add_import("Core", "Class", core_pkg, "VehicleSpawnStationTerminal");
    let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
    let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
    let def_pkg = b.add_import("Core", "Package", 0, "SynCh3Def");
    let def_car = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "CatchARideTerminal_Syn");
    let def_reiss = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_ReissAttackers_Syn");
    let def_gate = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "MO_Ep3_OuterGateComm_Syn");

    let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
        v.iter().flat_map(|c| c.to_le_bytes()).collect()
    };

    // 1. Default__ VehicleSpawnStationTerminal must be skipped.
    let mut def_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    def_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([9999.0, 9999.0, 9999.0])));
    def_pl.extend(b.object_tag("InteractiveObjectDefinition", def_car));
    def_pl.extend(b.none());
    b.add_export_with(Export::new(cls_vterm, "Default__VehicleSpawnStationTerminal", def_pl));

    // 2. Two VehicleSpawnStationTerminals out of sorted order -> `Terminal_A` wins.
    let mut term_z = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    term_z.extend(b.struct_tag("Location", "Vector", &vec_bytes([900.0, 800.0, 50.0])));
    term_z.extend(b.object_tag("InteractiveObjectDefinition", def_car));
    term_z.extend(b.none());
    b.add_export_with(Export::new(cls_vterm, "VehicleSpawnStationTerminal_Z", term_z));

    let mut term_a = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    term_a.extend(b.struct_tag("Location", "Vector", &vec_bytes([250.0, -350.0, 45.0])));
    term_a.extend(b.object_tag("InteractiveObjectDefinition", def_car));
    term_a.extend(b.none());
    b.add_export_with(Export::new(cls_vterm, "VehicleSpawnStationTerminal_A", term_a));

    // 3. Reiss attackers den + NaN duplicate skipped.
    let mut reiss_nan = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    reiss_nan.extend(b.struct_tag("Location", "Vector", &vec_bytes([f32::INFINITY, 0.0, 0.0])));
    reiss_nan.extend(b.object_tag("PopulationDef", def_reiss));
    reiss_nan.extend(b.none());
    b.add_export_with(Export::new(cls_den, "ReissDen_0_Bad", reiss_nan));

    let mut reiss_ok = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    reiss_ok.extend(b.struct_tag("Location", "Vector", &vec_bytes([1820.0, 640.0, 110.0])));
    reiss_ok.extend(b.object_tag("PopulationDef", def_reiss));
    reiss_ok.extend(b.none());
    b.add_export_with(Export::new(cls_den, "ReissDen_1_Ok", reiss_ok));

    // 4. Sanctuary outer gate intercom (`MO_Ep3_OuterGateComm`).
    let mut gate_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    gate_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes([4100.0, -1250.0, 175.0])));
    gate_pl.extend(b.object_tag("InteractiveObjectDefinition", def_gate));
    gate_pl.extend(b.none());
    b.add_export_with(Export::new(cls_io, "WillowInteractiveObject_Gate", gate_pl));

    let bytes = b.build();
    let tmp_dir = std::env::temp_dir().join(format!("ow_ch3_anchors_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let pkg_path = tmp_dir.join("SynIce_P.upk");
    std::fs::write(&pkg_path, &bytes).unwrap();

    let scene = Scene::empty("SynIce_P", SceneAssets::new(&tmp_dir));
    let discovered = discover_cooked_chapter3_anchors(&scene);
    let _ = std::fs::remove_dir_all(&tmp_dir);

    assert_eq!(discovered.catch_a_ride_terminal, Some([250.0, -350.0, 45.0]));
    assert_eq!(discovered.reiss_camp, Some([1820.0, 640.0, 110.0]));
    assert_eq!(discovered.sanctuary_gate, Some([4100.0, -1250.0, 175.0]));
}

#[test]
fn hostile_story_actors_delegate_combat_to_world_director_while_big_bertha_respects_freeze() {
    let origin = [0.0, 0.0, 100.0];
    let mut save = CampaignSaveState::default();
    save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
    save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    save.start_mission(MISSION_BEST_MINION_EVER, true);
    save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);

    let mut doors = DoorsState::empty();
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, save, LevelTravelPortalSet::empty());

    // Boom & Bewm + Big Bertha are active. Approach Boom & Bewm -> freeze-frame card holds
    // Big Bertha turret firing while `freeze_frame_alpha > 0.5`.
    let boom_start = ch2.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu;
    let approach = [boom_start[0] - 800.0, boom_start[1], boom_start[2]];
    let intro_f = ch2.step(0.05, approach, 0.0, &mut doors);
    assert!(intro_f.boss_intro_card.is_some());
    assert!(intro_f.hostile_attacks.is_empty(), "Big Bertha must NOT fire on the exact boss intro trigger tick");
    let hold_f = ch2.step(0.5, approach, 0.0, &mut doors);
    assert!(hold_f.freeze_frame_alpha > 0.5);
    assert!(hold_f.hostile_attacks.is_empty(), "Big Bertha must stay frozen during boss intro card");

    // Expire the boss intro freeze card (4.65 s): Big Bertha cannon turret fires ExplosiveCannon
    // while hostile actors emit ZERO duplicate ungrounded chase/attack loops (owned by WorldEncounterDirector).
    let _ = ch2.step(5.0, approach, 0.0, &mut doors);
    let mut saw_cannon = false;
    for _ in 0..8 {
        let f = ch2.step(0.5, approach, 0.0, &mut doors);
        for atk in &f.hostile_attacks {
            assert_ne!(atk.kind, StoryAttackKind::RangedBallistic, "no duplicate hitscan RangedBallistic from early_campaign");
            if atk.kind == StoryAttackKind::ExplosiveCannon {
                saw_cannon = true;
            }
        }
    }
    assert!(saw_cannon, "Big Bertha must fire ExplosiveCannon attacks during Boom & Bewm");

    // Defeat Boom & Bewm via external unified director notification -> Big Bertha is destroyed
    // and Captain Flynt wave activates.
    let _ = ch2.notify_external_boss_defeated(BOSS_ID_BOOM_BEWM, Some("boom"), boom_start, &mut doors);
    let bewm_pos = ch2.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu;
    let bb_kill = ch2.notify_external_boss_defeated(BOSS_ID_BOOM_BEWM, Some("bewm"), bewm_pos, &mut doors);
    assert!(bb_kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM));
    assert_eq!(ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().state, StoryInteractableState::Destroyed);
    assert!(!ch2.is_story_boss_gated_off(BOSS_ID_CAPTAIN_FLYNT));
}

#[test]
fn chapter2_anchors_waypoints_beacons_untagged_doors_and_rewards_wire_end_to_end() {
    let origin = [0.0, 0.0, 100.0];
    let syn_hl = [2000.0, 500.0, 120.0];
    let syn_fuse = [2800.0, 600.0, 130.0];
    let syn_bb = [4600.0, 200.0, 160.0];
    let syn_flynt = [6800.0, -300.0, 240.0];
    let syn_ship = [7600.0, -100.0, 240.0];

    // Include a BACKWARD portal (`Glacial_P`) BEFORE the forward portal (`Ice_P`) to verify
    // `active_objective_waypoint()` and `world_objective_beacons()` always target `Ice_P`.
    let portals = LevelTravelPortalSet::new(vec![
        LevelTravelPortal::new(
            "SouthernShelfBackToGlacial",
            "Travel to Windshear Waste",
            "SouthernShelf_P",
            "Glacial_P",
            "GlacialFromSouthernShelf",
            [100.0, 0.0, 100.0],
            260.0,
            true,
            None,
        ),
        LevelTravelPortal::new(
            "SouthernShelfShipToIce",
            "Travel to Three Horns Divide",
            "SouthernShelf_P",
            "Ice_P",
            "IceFromSouthernShelf",
            syn_ship,
            320.0,
            true,
            Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
        ),
    ]);

    // Two untagged scene doors placed near the fuse box and Boom & Bewm arena.
    let mut d_barrier = make_synthetic_locked_door("tmp", DoorLockState::Unlocked);
    d_barrier.story_tag = None;
    d_barrier.rest_world_min = [syn_fuse[0] - 40.0, syn_fuse[1] - 40.0, syn_fuse[2]];
    d_barrier.rest_world_max = [syn_fuse[0] + 40.0, syn_fuse[1] + 40.0, syn_fuse[2] + 180.0];

    let mut d_bb = make_synthetic_locked_door("tmp2", DoorLockState::Unlocked);
    d_bb.story_tag = None;
    d_bb.rest_world_min = [syn_bb[0] - 40.0, syn_bb[1] - 40.0, syn_bb[2]];
    d_bb.rest_world_max = [syn_bb[0] + 40.0, syn_bb[1] + 40.0, syn_bb[2] + 180.0];
    let mut doors = DoorsState::from_doors(vec![d_barrier, d_bb]);

    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        portals,
    )
    .with_cooked_chapter2_anchors(CookedChapter2Anchors {
        hammerlock: Some(syn_hl),
        boom_bewm_arena: Some(syn_bb),
        captain_flynt_arena: Some(syn_flynt),
        liars_berg_switch: Some(syn_fuse),
        ..Default::default()
    });

    // Liar's Berg raiding Bandits must be anchored near Hammerlock (not back at spawn origin).
    let bandit = ch2.actors.iter().find(|a| a.id == "liars_berg_bandit_1").unwrap();
    let d_to_hl = sqrt_f64(dist_sq_f64(bandit.feet_pos_uu, syn_hl).unwrap());
    assert!(d_to_hl < 700.0, "Liar's Berg wave must anchor near Hammerlock, got {d_to_hl}");

    // First step binds both untagged scene doors automatically.
    let _ = ch2.step(0.016, origin, 0.0, &mut doors);
    assert!(doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier door auto-bound").is_locked());
    assert!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("boom_bewm_gate auto-bound").is_locked());

    // Clear Bullymongs -> waypoint points to Sir Hammerlock -> turn-in grants XP, cash & starter shield!
    let wave_pos: Vec<[f32; 3]> = ch2.actors.iter().filter(|a| a.encounter_tag == Some("liars_berg_wave") && a.alive).map(|a| a.feet_pos_uu).collect();
    for pos in wave_pos {
        let dmg = ch2.apply_weapon_damage_at(pos, 30.0, 500.0, &mut doors);
        assert!(dmg.xp_reward > 0);
    }
    let (wp_hl, _) = ch2.active_objective_waypoint().expect("Hammerlock turn-in waypoint");
    assert_eq!(wp_hl, syn_hl);

    let turnin = ch2.interact([syn_hl[0] - 50.0, syn_hl[1], syn_hl[2]], [1.0, 0.0, 0.0], &mut doors).expect("turn in to Hammerlock");
    assert!(turnin.grant_starter_shield);
    assert!(turnin.xp_reward >= 200);
    assert!(turnin.cash_reward >= 100);

    // Accept Best Minion Ever -> waypoint & 3D beacon point to Electric Fence Fuse Box.
    let _ = ch2.interact([syn_hl[0] - 50.0, syn_hl[1], syn_hl[2]], [1.0, 0.0, 0.0], &mut doors).expect("accept best minion ever");
    let (wp_fuse, _) = ch2.active_objective_waypoint().expect("fuse box waypoint");
    assert_eq!(wp_fuse, syn_fuse);
    assert!(ch2.world_objective_beacons().iter().any(|b| b.position == syn_fuse), "fuse box must emit a 3D objective beacon while active");

    // Destroy fuse box -> auto-bound barrier door drops!
    let _ = ch2.apply_weapon_damage_at(syn_fuse, 60.0, 200.0, &mut doors);
    assert!(!doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).unwrap().is_locked());

    // Defeat Boom & Bewm -> auto-bound boom_bewm_gate unlocks & opens!
    let boom_p = ch2.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu;
    let bewm_p = ch2.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu;
    let _ = ch2.apply_weapon_damage_at(boom_p, 80.0, 1200.0, &mut doors);
    let _ = ch2.apply_weapon_damage_at(bewm_p, 80.0, 1200.0, &mut doors);
    assert!(!doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap().is_locked());

    // Waypoint points to Captain Flynt -> defeat Flynt -> 2 boss drops, Claptrap heads to ship,
    // waypoint AND 3D portal beacon point to forward `Ice_P` ship portal (NOT `Glacial_P`).
    let (wp_flynt, _) = ch2.active_objective_waypoint().expect("Captain Flynt waypoint");
    assert_eq!(wp_flynt, syn_flynt);
    let flynt_kill = ch2.apply_weapon_damage_at(syn_flynt, 90.0, 2500.0, &mut doors);
    assert_eq!(flynt_kill.loot_drop_positions.len(), 2);
    let (wp_ship, wp_label) = ch2.active_objective_waypoint().expect("ship exit waypoint");
    assert_eq!(wp_ship, syn_ship);
    assert!(wp_label.contains("Three Horns Divide"));
    assert!(ch2.world_objective_beacons().iter().any(|b| b.position == syn_ship), "unlocked forward Ice_P portal must emit a 3D travel beacon");
    let ct = ch2.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert!(!ct.move_waypoints_uu.is_empty(), "Claptrap should move toward the ship exit portal after Captain Flynt falls");
}

#[test]
fn glacial_claptrap_digs_waves_speaks_and_shows_single_active_objective() {
    let origin = [0.0, 0.0, 100.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

    // Frame 1 at spawn (265.75 uu from Claptrap): Claptrap digs in the snow (`IntroDig`,
    // `Anim_Glacial_Claptrap.ClaptrapIntro`), emits Episode 1 Claptrap Wwise VO in person
    // (`is_echo == false`), stays pre-ECHO (`!is_hud_booted()`), and shows ONLY the single
    // active objective.
    let f1 = ctrl.step(0.016, origin, 0.0, &mut doors);
    let ct1 = f1.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap actor present");
    assert_eq!(ct1.anim_role, StoryAnimRole::IntroDig);
    assert!(!ctrl.is_hud_booted());
    assert!(f1.hud_bootup.is_none());
    assert!(f1.echo_caller.is_none());
    assert!(f1.world_discovery.is_none());
    assert!(f1.mission_fanfare.is_none());
    let tracker1 = f1.mission_tracker.as_ref().expect("Ch.1 mission tracker");
    assert_eq!(tracker1.mission, "MY FIRST GUN");
    assert_eq!(tracker1.lines.len(), 1, "HUD mission tracker must show only the single active objective, got {:?}", tracker1.lines);
    assert_eq!(tracker1.lines[0].text, "Follow Claptrap");
    assert!(!tracker1.lines[0].complete);
    assert!(
        f1.dialog_requests.iter().any(|r| {
            r.speaker == "Claptrap"
                && !r.is_echo
                && r.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)
        }),
        "opening Claptrap line must carry verified Episode 1 Wwise VO event with is_echo == false"
    );

    // Stepping through Act 1 (`IntroDig`) emits first-person snow-hand SFX and Episode 1 live
    // VO (`VO_EP1_INTRO_ALIVE` at `15.0 s`) without hardcoded Claptrap shovel/rummaging stand-ins
    // (replaced by cooked `AnimNotify_AkEvent` on `StoryActorLayer`).
    let mut saw_hand_snow = false;
    let mut saw_intro_alive_vo = false;
    for _ in 0..17 {
        let f_dig = ctrl.step(1.0, origin, 0.0, &mut doors);
        if f_dig
            .world_sfx_events
            .iter()
            .any(|e| e.event_name == AK_PLAYER_HAND_SNOW_01)
        {
            saw_hand_snow = true;
        }
        assert!(
            !f_dig.world_sfx_events.iter().any(|e| {
                e.event_name == "Ak_Play_Seq_Ep01_Claptrap_Shovel_In"
                    || e.event_name == "Ak_Play_Seq_Ep01_Claptrap_Shovel_Out"
            }),
            "hardcoded Claptrap shovel foley stand-ins must stay deleted (driven by AnimNotify_AkEvent)"
        );
        if f_dig.dialog_requests.iter().any(|r| {
            r.speaker == "Claptrap"
                && !r.is_echo
                && r.event_name.as_deref() == Some(VO_EP1_INTRO_ALIVE)
        }) {
            saw_intro_alive_vo = true;
        }
    }
    assert!(saw_hand_snow, "Act 1 IntroDig must emit player hand-in-snow cue at 11.425 s");

    // Approaching into greet band (210 uu): Claptrap switches to `IntroSpeech`
    // (`Claptrap_Introduction`), performs ECHO handover (`FLAG_HUD_BOOTED`, `Health` HUD
    // bootup, `CLAPTRAP_ECHO_PICKUP_SFX`, deferred `WorldDiscovery` & `Accepted` fanfare),
    // and plays verified Episode 1 intro VO audibly in person.
    let wave_pos = [ct1.feet_pos_uu[0] - 210.0, ct1.feet_pos_uu[1], ct1.feet_pos_uu[2]];
    let f_wave = ctrl.step(0.05, wave_pos, 0.0, &mut doors);
    let ct_wave = f_wave.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap present");
    assert_eq!(ct_wave.anim_role, StoryAnimRole::IntroSpeech);
    assert!(ctrl.is_hud_booted());
    assert_eq!(f_wave.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
    assert_eq!(f_wave.world_discovery.as_ref().map(|w| w.area_name.as_str()), Some("WINDSHEAR WASTE"));
    assert_eq!(f_wave.mission_fanfare.as_ref().map(|m| m.kind), Some(MissionFanfareKind::Accepted));
    assert!(f_wave.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX));
    if f_wave.dialog_requests.iter().any(|r| {
        r.speaker == "Claptrap"
            && !r.is_echo
            && r.event_name.as_deref() == Some(VO_EP1_INTRO_ALIVE)
    }) {
        saw_intro_alive_vo = true;
    }
    assert!(saw_intro_alive_vo, "Act 1 / approaching Claptrap should trigger Episode 1 in-person Wwise VO greeting");

    // Walking close (100 uu) in synthetic mode (no cooked rendezvous gates): starts Claptrap's
    // brief ~1.5 s beckon pause (`Wave`) and queues `VO_EP1_FOLLOW_GO` (without queueing
    // `VO_EP1_ANGEL_ECHO` on the exact same tick) WITHOUT prematurely completing `follow_claptrap`!
    // After the beckon pause expires he rolls (`Move`), and Angel's ECHO fires once walking forward
    // / `VO_EP1_FOLLOW_GO` completes. Only after Eye-Rip finishes does `follow_claptrap` complete!
    let close_pos = [ct1.feet_pos_uu[0] - 100.0, ct1.feet_pos_uu[1], ct1.feet_pos_uu[2]];
    let f_follow = ctrl.step(0.1, close_pos, 0.0, &mut doors);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "approaching Claptrap at spawn MUST NOT prematurely complete follow_claptrap");
    assert!(f_follow.mission_fanfare.as_ref().is_none_or(|m| m.kind != MissionFanfareKind::ObjectiveComplete), "approaching Claptrap at spawn MUST NOT emit ObjectiveComplete fanfare");
    assert!(!f_follow.dialog_requests.iter().any(|r| r.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)), "VO_EP1_ANGEL_ECHO must NOT queue on the exact same tick as VO_EP1_FOLLOW_GO");
    let mut saw_ct_move = false;
    let mut saw_angel_echo = false;
    for _ in 0..20 {
        let f_step = ctrl.step(0.1, close_pos, 0.0, &mut doors);
        if f_step.actors.iter().any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::Move) {
            saw_ct_move = true;
        }
        if f_step.dialog_requests.iter().any(|r| r.speaker == "Angel" && r.is_echo && r.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)) {
            saw_angel_echo = true;
        }
    }
    assert!(saw_ct_move, "Claptrap must transition to Move after the brief 1.5 s beckon pause");
    for _ in 0..140 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f_step = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        if f_step.dialog_requests.iter().any(|r| r.speaker == "Angel" && r.is_echo && r.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)) {
            saw_angel_echo = true;
        }
    }
    assert!(saw_angel_echo, "following Claptrap should queue Angel's Episode 1 ECHO transmission once moving forward / after bootup");
    for _ in 0..130 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
    }
    assert!(ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "follow_claptrap must complete once EyeRipAmbush finishes");
    let ct_post = ctrl.actor_position("claptrap").unwrap();
    let f_post_rip = ctrl.step(0.05, ct_post, 0.0, &mut doors);
    let tracker2 = f_post_rip.mission_tracker.as_ref().expect("tracker after eye-rip");
    assert_eq!(tracker2.lines.len(), 1);
    assert_eq!(tracker2.lines[0].text, "Open cabinet");
    assert!(!tracker2.lines[0].complete);

    // Looting the pistol cabinet triggers the native `Weapon` HUD bootup module (`p1.init` `"weapon"`).
    let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("pistol cabinet spawned").position_uu;
    let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors).expect("open cabinet step 1");
    let _ = ctrl.interact(cab_pos, [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet step 2");
    let f_gun = ctrl.step(0.05, cab_pos, 0.0, &mut doors);
    assert_eq!(f_gun.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Weapon)));
}

#[test]
fn text_catalog_hydrates_subtitles_missions_prompts_discovery_cabinet_and_boss_sfx() {
    use ow_assets::localization::{CookedDiscoveryArea, GameTextCatalog, MissionTextEntry};

    let mut catalog = GameTextCatalog::default();
    catalog
        .subtitles
        .insert(VO_EP1_INTRO_DIG, "Synthetic opening dig line.");
    catalog
        .subtitles
        .insert(VO_EP1_IGLOO_CABINET, "Synthetic cabinet line.");
    let mut ep1 = MissionTextEntry {
        mission_name: "Synthetic First Mission".to_string(),
        ..MissionTextEntry::default()
    };
    ep1.objectives
        .insert("openlocker".to_string(), "Synthetic Open Locker".to_string());
    catalog.missions.insert_mission("M_Ep1_Champion", ep1);
    let mut ep2 = MissionTextEntry {
        mission_name: "Synthetic Second Mission".to_string(),
        ..MissionTextEntry::default()
    };
    ep2.objectives
        .insert("defend3".to_string(), "Synthetic Beat Boss".to_string());
    ep2.objectives
        .insert("findclaptrapseye".to_string(), "Synthetic Grab Eye".to_string());
    ep2.objectives
        .insert("findbrewster".to_string(), "Synthetic Find Contact".to_string());
    catalog.missions.insert_mission("M_Ep2_Henchman", ep2);
    catalog
        .map_text
        .interaction_prompts
        .insert("icon_ep2_openlocker".to_string(), "SYNTH SEARCH".to_string());
    catalog
        .map_text
        .interaction_prompts
        .insert("icon_defaultuse".to_string(), "SYNTH USE".to_string());
    catalog
        .map_text
        .mission_items
        .insert("id_claptrapseye".to_string(), "Synthetic Eye".to_string());
    // Elevated Z (like real `WorldDiscoveryArea` volumes) must still trigger on 2D XY radius.
    catalog.map_text.discovery_areas.push(CookedDiscoveryArea {
        display_name: "Synthetic Shelter".to_string(),
        location_uu: [600.0, 120.0, 5200.0],
        radius_uu: 300.0,
    });

    let origin = [0.0, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_text_catalog(catalog);

    // 1. Opening subtitle comes verbatim from `GameTextCatalog`, and mission title is M_Ep1.
    let f0 = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(f0.pistol_cabinet_open_frac, 0.0);
    assert!(f0.dialog_requests.iter().any(|d| d.subtitle_text == "Synthetic opening dig line."), "opening VO should resolve verbatim subtitle from GameTextCatalog");
    assert_eq!(f0.mission_tracker.as_ref().map(|t| t.mission.as_str()), Some("SYNTHETIC FIRST MISSION"));

    // 2. Follow Claptrap to shelter & complete Eye-Rip -> objective switches to cooked `M_Ep1_Champion.OpenLocker`.
    let ct_pos = ctrl.actor_position("claptrap").expect("claptrap present");
    let _ = ctrl.step(0.1, ct_pos, 0.0, &mut doors);
    let mut saw_shelter_discovery = false;
    for _ in 0..80 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        if f.world_discovery
            .as_ref()
            .is_some_and(|w| w.area_name == "SYNTHETIC SHELTER")
        {
            saw_shelter_discovery = true;
        }
    }
    for _ in 0..130 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        if f.world_discovery
            .as_ref()
            .is_some_and(|w| w.area_name == "SYNTHETIC SHELTER")
        {
            saw_shelter_discovery = true;
        }
    }
    let ct_now = ctrl.actor_position("claptrap").unwrap();
    let f_follow = ctrl.step(0.1, ct_now, 0.0, &mut doors);
    assert_eq!(f_follow.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Synthetic Open Locker"));

    // 3. Entering 2D XY radius of elevated `WorldDiscoveryArea` triggers discovery banner,
    //    and aiming at the pistol cabinet shows the cooked `Icon_Ep2_OpenLocker` prompt.
    let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).expect("cabinet").position_uu;
    let f_shelter = ctrl.step(0.1, [cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], 0.0, &mut doors);
    if f_shelter
        .world_discovery
        .as_ref()
        .is_some_and(|w| w.area_name == "SYNTHETIC SHELTER")
    {
        saw_shelter_discovery = true;
    }
    assert!(saw_shelter_discovery, "entering 2D XY radius of elevated WorldDiscoveryArea must fire discovery");
    assert_eq!(f_shelter.interact_prompt.as_deref(), Some("[E] SYNTH SEARCH"));

    // 4. Looting the pistol cabinet ramps `pistol_cabinet_open_frac` smoothly 0.0 -> 1.0,
    //    emits the verbatim cabinet subtitle, and transitions title to `M_Ep2_Henchman`.
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("open cabinet step 1");
    let out = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet step 2");
    assert!(out.grant_starter_pistol);
    let f_mid = ctrl.step(0.25, cab_pos, 0.0, &mut doors);
    assert!(f_mid.pistol_cabinet_open_frac > 0.3 && f_mid.pistol_cabinet_open_frac < 1.0);
    assert!(f_mid.dialog_requests.iter().any(|d| d.subtitle_text == "Synthetic cabinet line."));
    assert_eq!(f_mid.mission_tracker.as_ref().map(|t| t.mission.as_str()), Some("SYNTHETIC SECOND MISSION"));
    let f_open = ctrl.step(0.5, cab_pos, 0.0, &mut doors);
    assert_eq!(f_open.pistol_cabinet_open_frac, 1.0);

    // Non-Glacial map with FLAG_GOT_FIRST_GUN already set must keep pistol_cabinet_open_frac == 0.0.
    let mut ss_ctrl = EarlyCampaignController::for_map("SouthernShelf_P", origin, ctrl.save_state().clone(), LevelTravelPortalSet::empty());
    let f_ss = ss_ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(f_ss.pistol_cabinet_open_frac, 0.0);

    // 5. Flip power switch (cooked prompt) -> approach Knuckle Dragger -> titlecard SFX fires
    //    and tracker displays cooked `Defend3` objective.
    let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).expect("switch").position_uu;
    let f_sw = ctrl.step(0.05, [sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], 0.0, &mut doors);
    assert_eq!(f_sw.interact_prompt.as_deref(), Some("[E] SYNTH USE"));
    let _ = ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("flip switch");
    // With `DoorsState::empty()`, mark `FLAG_GLACIAL_GATE_UNLOCKED` directly to test `Defend3`
    // objective hydration from `GameTextCatalog` cleanly.
    ctrl.save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    let kd_pos = ctrl.actor_position("knuckle_dragger").expect("knuckle dragger visible");
    let f_kd = ctrl.step(0.05, [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]], 0.0, &mut doors);
    let kd_sfx = f_sw
        .world_sfx_events
        .iter()
        .chain(f_kd.world_sfx_events.iter())
        .collect::<Vec<_>>();
    assert!(kd_sfx.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_TITLECARD_SFX), "Knuckle Dragger boss intro should emit titlecard SFX");
    assert!(kd_sfx.iter().any(|s| s.event_name == BULLYMONG_VOX_ROAR_SFX), "Knuckle Dragger boss intro should emit Bullymong roar SFX");
    // Verify ObjectiveComplete fanfare checks off the JUST-COMPLETED objective (`OpenLocker`),
    // not the next incomplete objective.
    assert_eq!(f_mid.mission_fanfare.as_ref().and_then(|f| f.detail_text.as_deref()), Some("Synthetic Open Locker"), "ObjectiveComplete fanfare should show the completed objective, not the next one");
    // Verify smash prompt maps to HUD.swf's native `"smash"` icon (frame 3).
    assert_eq!(crate::hud_movie::UsePromptState::infer_from_prompt("[E] SMASH BULLYMONG PILE").frame, "smash");
    // Verify smashable Bullymong pile sphere hit detection and per-container Wwise event lookup.
    let reg = crate::interact::LootContainerRegistry::from_placements([
        crate::interact::LootContainerPlacement {
            object_path: "Synth_BullymongPile".to_string(),
            kind: crate::interact::LootContainerKind::TrashPile,
            pos: [100.0, 200.0, 0.0],
            yaw_rad: 0.0,
        },
    ]);
    assert_eq!(reg.nearest_closed_smashable_in_sphere([120.0, 210.0, 10.0], 80.0), Some(1));
    assert_eq!(crate::interact::LootContainerMeshHint::BullymongPile.open_wwise_event(), "Ak_Play_Obj_BullyMong_Pile_Open");
    assert_eq!(f_kd.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Synthetic Beat Boss"));
}

#[test]
#[ignore = "requires local installed Borderlands 2 packages"]
fn real_install_glacial_full_playthrough_cabinet_loot_and_localization() {
    let root = std::env::var_os("OPENWILLOW_BL2").map(std::path::PathBuf::from).unwrap_or_else(|| { std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2") });
    let cooked = root.join("WillowGame").join("CookedPCConsole");
    if !cooked.is_dir() {
        return;
    }
    let (_, map_file) = crate::movement::sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P");
    let loaded = crate::movement::sanctuary::load_for_play_at(&cooked, "Glacial_P", map_file.as_deref()).expect("load Glacial_P for play");

    // 1. Synthesized interactive objects: gun cabinet + doors + power switch + bank + stash.
    let meshes: Vec<&str> = loaded.scene.placements.values().map(|p| p.mesh.as_str()).collect();
    for needle in [
        "MedicalCabinet_02",
        "MedicalCabinetDoorL_03",
        "MedicalCabinetDoorR_03",
        "ButtonRed",
        "Vault",
        "ClapStash",
    ] {
        assert!(meshes.iter().any(|m| m.contains(needle)), "expected {needle} placement in Glacial_P play scene");
    }
    let cabinet_doors = crate::play::extract_cabinet_door_slots(&loaded.scene, Some(&loaded.collision));
    assert_eq!(cabinet_doors.len(), 2, "expected both MedicalCabinetDoorL_03 and MedicalCabinetDoorR_03 dynamic door slots");

    // 2. Runtime localization catalog & skeletal loot containers across Glacial_P + sublevels.
    let mut pkg_paths: Vec<std::path::PathBuf> = Vec::new();
    if let Some(ref p) = map_file {
        pkg_paths.push(p.clone());
    }
    for lvl in &loaded.scene.levels {
        if let Ok(Some(resolved)) =
            ow_core::install::resolve(&cooked, &format!("{}.upk", lvl.name.trim()))
            && !pkg_paths.iter().any(|e| e == &resolved)
        {
            pkg_paths.push(resolved);
        }
    }
    let catalog = GameTextCatalog::load_for_map(&cooked, &pkg_paths);
    assert!(catalog.subtitles.len() >= 1000, "loaded subtitles: {}", catalog.subtitles.len());
    assert!(catalog.missions.mission_name("M_Ep1_Champion").is_some());
    assert!(catalog.missions.mission_name("M_Ep2_Henchman").is_some());
    assert!(catalog.map_text.interaction_prompt("Icon_Ep2_OpenLocker").is_some());
    assert!(catalog.map_text.discovery_areas.len() >= 2);

    let loot_reg = crate::interact::extract_map_loot_container_registry_from_packages(&cooked, &pkg_paths);
    assert!(loot_reg.len() >= 60, "expected >= 60 Glacial_P skeletal loot containers, got {}", loot_reg.len());

    // 3. End-to-end Chapter 1 mission chain + collision ground check at key landmarks.
    let anchors = discover_cooked_chapter1_anchors(&loaded.scene);
    let cab_anchor = anchors.pistol_cabinet.expect("Ep1_WeaponLocker anchor");
    let sw_anchor = anchors.power_switch.expect("GenericButton anchor");
    let kd_anchor = anchors.knuckle_dragger.expect("KnuckleDragger anchor");
    assert!(anchors.bullymong_dens_slice().len() >= 3, "expected >= 3 cooked Frostbite Crevasse Bullymong dens, got {}", anchors.bullymong_dens_slice().len());

    let mut spawn_log = String::new();
    let mover = crate::movement::sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_log).expect("spawn in Glacial_P");
    let spawn_feet = [ mover.location[0] as f32, mover.location[1] as f32, (mover.location[2] - mover.params.shape.half_height()) as f32, ];
    let spawn_yaw = (f64::from(mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
    let portals = LevelTravelPortalSet::from_scene_or_builtin(&loaded.scene, &loaded.defs, "Glacial_P");
    let mut doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let mut ctrl = EarlyCampaignController::for_map_with_yaw("Glacial_P", spawn_feet, spawn_yaw, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors).with_text_catalog(catalog);

    // Opening tick -> real subtitle from .int
    let f0 = ctrl.step(0.05, spawn_feet, spawn_yaw, &mut doors);
    assert!(f0.dialog_requests.iter().any(|d| !d.subtitle_text.is_empty() && !d.subtitle_text.contains("rummages")), "opening VO should use real installed .int subtitle");

    // Approaching Claptrap at spawn MUST NOT prematurely complete `follow_claptrap`!
    let ct_pos = ctrl.actor_position("claptrap").expect("claptrap");
    let _ = ctrl.step(0.1, ct_pos, spawn_yaw, &mut doors);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "approaching Claptrap at spawn MUST NOT complete follow_claptrap");
    assert!(!ctrl.is_pistol_cabinet_unlocked());

    // Skip opening and escort Claptrap through all dynamically discovered cooked rendezvous
    // gates (`SnowfieldRidge1` -> `SnowfieldRidge2` -> `Signpost` -> `FrontDoor` ->
    // `ShelterStage`) + `12.5 s` Eye-Rip -> ONLY THEN does `follow_claptrap` complete and
    // `Ep1_WeaponLocker` unlock!
    ctrl.skip_opening_cinematic();
    for role in Chapter1RendezvousRole::ALL {
        let gate = anchors.rendezvous_gate(role).expect("cooked rendezvous gate resolved");
        for _ in 0..800 {
            let _ = ctrl.step(0.1, gate.trigger.center_uu(), spawn_yaw, &mut doors);
            if role == Chapter1RendezvousRole::FrontDoor
                && doors
                    .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
                    .is_none_or(|d| !d.is_locked())
                && ctrl.front_door_anim_elapsed_sec.is_none()
            {
                break;
            }
            if role == Chapter1RendezvousRole::ShelterStage
                && ctrl.active_eye_rip_cutscene().is_some()
            {
                break;
            }
            if role != Chapter1RendezvousRole::FrontDoor
                && role != Chapter1RendezvousRole::ShelterStage
            {
                let target_stage = match role {
                    Chapter1RendezvousRole::SnowfieldRidge1 => {
                        GlacialEscortStage::SnowfieldRidge1
                    }
                    Chapter1RendezvousRole::SnowfieldRidge2 => {
                        GlacialEscortStage::SnowfieldRidge2
                    }
                    Chapter1RendezvousRole::Signpost => GlacialEscortStage::Signpost,
                    _ => GlacialEscortStage::Completed,
                };
                if ctrl.glacial_escort_stage > target_stage {
                    break;
                }
            }
        }
    }
    assert!(ctrl.active_eye_rip_cutscene().is_some(), "Eye-Rip must run inside shelter");
    let shelter_pos = anchors.rendezvous_gate(Chapter1RendezvousRole::ShelterStage).unwrap().trigger.center_uu();
    for _ in 0..130 {
        let _ = ctrl.step(0.1, shelter_pos, spawn_yaw, &mut doors);
    }
    assert!(ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    assert!(ctrl.is_pistol_cabinet_unlocked());

    // Walk to Gun Cabinet -> verify cooked prompt + loot + cabinet doors swing open
    let f_cab = ctrl.step(0.1, cab_anchor, spawn_yaw, &mut doors);
    assert!(
        f_cab
            .interact_prompt
            .as_deref()
            .is_some_and(|p| p.starts_with("[E] ") && !p.contains("Loot Pistol Cabinet")),
        "pistol cabinet prompt should come from cooked InteractionIconDefinition, got {:?}",
        f_cab.interact_prompt
    );
    let cab_out = ctrl.interact(cab_anchor, [1.0, 0.0, 0.0], &mut doors).expect("interact pistol cabinet");
    assert!(cab_out.grant_starter_pistol);
    let f_cab_open = ctrl.step(0.7, cab_anchor, spawn_yaw, &mut doors);
    assert_eq!(f_cab_open.pistol_cabinet_open_frac, 1.0);

    // Flip power breaker switch -> unlocks gate & activates Knuckle Dragger
    let sw_out = ctrl.interact(sw_anchor, [1.0, 0.0, 0.0], &mut doors).expect("flip power switch");
    assert_eq!(sw_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);

    // Approach Knuckle Dragger -> boss intro + titlecard SFX -> defeat -> recover eye
    let f_kd = ctrl.step(0.1, [kd_anchor[0] - 200.0, kd_anchor[1], kd_anchor[2]], spawn_yaw, &mut doors);
    assert!(f_kd.boss_intro_card.is_some());
    assert!(f_kd.world_sfx_events.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_TITLECARD_SFX));
    let dmg_out = ctrl.apply_weapon_damage_at(kd_anchor, 150.0, 1000.0, &mut doors);
    assert!(dmg_out.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER), "Knuckle Dragger should be defeated");
    let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("Claptrap's Eye dropped").position_uu;
    let eye_out = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up Claptrap's Eye");
    assert_eq!(eye_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
    assert_eq!(ctrl.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);

    // Verify Southern Shelf exit portal stays locked until Claptrap's eye is returned,
    // then return Claptrap's eye and activate Southern Shelf exit portal!
    let portal_pos = ctrl.portal_position_for_destination("SouthernShelf_P").expect("SouthernShelf_P portal");
    let _ = ctrl.step(1.0, portal_pos, spawn_yaw, &mut doors);
    let pre_return_out = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("Southern Shelf portal locked before returning eye");
    assert_eq!(pre_return_out.kind, EarlyCampaignInteractKind::PortalLocked);

    let ct_pos = ctrl.actor_position("claptrap").expect("Claptrap present");
    let ret_out = ctrl.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("return eye to Claptrap");
    assert_eq!(ret_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
    let travel_out = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("activate Southern Shelf portal");
    assert_eq!(travel_out.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    assert_eq!(travel_out.level_travel.as_ref().map(|t| t.destination_map.as_str()), Some("SouthernShelf_P"));
    eprintln!(
        "real_install_glacial_full_playthrough PASSED: {} loot containers, 2 swinging cabinet doors, full spawn->SouthernShelf_P chain verified!",
        loot_reg.len()
    );
}

#[test]
fn cooked_chapter1_crevasse_dens_do_not_duplicate_bullymongs_into_early_campaign() {
    let mut anchors = CookedChapter1Anchors {
        knuckle_dragger: Some([1000.0, 0.0, 0.0]),
        ..CookedChapter1Anchors::default()
    };
    anchors.bullymong_dens[0] = [3000.0, 100.0, 0.0];
    anchors.bullymong_dens[1] = [3800.0, -150.0, 0.0];
    anchors.bullymong_den_count = 2;

    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], save, LevelTravelPortalSet::default())
        .with_cooked_chapter1_anchors(anchors);

    assert!(
        ctrl.actors.iter().all(|a| !a.id.starts_with("glacial_crevasse_monglet_")),
        "Frostbite Crevasse Bullymong dens must live exclusively in WorldEncounterDirector"
    );
    // When delegated to WorldEncounterDirector, build_actor_poses emits ZERO hostile actors.
    ctrl.set_hostiles_delegated_to_world_director(true);
    let mut doors = DoorsState::default();
    let f = ctrl.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(f.actors.iter().all(|a| !a.hostile), "delegated mode must emit zero hostile story_actors");
}

#[test]
#[ignore = "requires local installed Borderlands 2 packages"]
fn real_install_glacial_doors_waypoints_and_arms_audit() {
    let root = std::env::var_os("OPENWILLOW_BL2").map(std::path::PathBuf::from).unwrap_or_else(|| { std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2") });
    let cooked = root.join("WillowGame").join("CookedPCConsole");
    if !cooked.is_dir() {
        return;
    }
    let (_, map_file) = crate::movement::sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P");
    let loaded = crate::movement::sanctuary::load_for_play_at(&cooked, "Glacial_P", map_file.as_deref()).expect("load Glacial_P for play");
    let anchors = discover_cooked_chapter1_anchors(&loaded.scene);
    let portals = LevelTravelPortalSet::from_scene_or_builtin(&loaded.scene, &loaded.defs, "Glacial_P");
    let mut spawn_log = String::new();
    let mover = crate::movement::sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_log).expect("spawn");
    let spawn_feet = [ mover.location[0] as f32, mover.location[1] as f32, (mover.location[2] - mover.params.shape.half_height()) as f32, ];
    let spawn_yaw = (f64::from(mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
    let mut doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let mut ctrl = EarlyCampaignController::for_map_with_yaw("Glacial_P", spawn_feet, spawn_yaw, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors);
    let _ = ctrl.step(0.05, spawn_feet, spawn_yaw, &mut doors);

    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).is_some(), "Glacial_P must bind glacial_gate near power breaker switch");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE).is_some(), "Glacial_P must bind glacial_courtyard_gate (FlyntMainGate)");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).is_some(), "Glacial_P must bind glacial_front_door (BanditDoorVar2Door)");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT).is_some(), "Glacial_P must bind glacial_back_exit (BanditDoorVar2Door)");
    assert!(!anchors.move_nodes_slice().is_empty(), "Glacial_P must dynamically discover cooked WillowAIMoveNode / WillowWaypoint entries");
    let has_barge_door = doors.doors().iter().any(|d| door_matches_mesh_hint(d, &["DropshipDoorFront"]));
    if has_barge_door {
        let exit_door = doors.door_by_tag("windshear_exit_gate").expect("Glacial_P must bind windshear_exit_gate to DropshipDoorFront");
        assert!(door_matches_mesh_hint(exit_door, &["DropshipDoorFront"]));
    }
    assert!(
        doors
            .door_by_tag("windshear_exit_gate")
            .is_none_or(|d| !door_matches_mesh_hint(d, &["HyperionContainerDoor", "InterpActor_34"])),
        "windshear_exit_gate must NEVER bind to HyperionContainerDoor / InterpActor_34 debris"
    );

    let mut defs = loaded.defs;
    let mut space = loaded.space;
    let mut mat_lib = crate::material::MaterialLibrary::read(&mut defs, &mut space, &loaded.scene);
    let (mut arms, rep) = crate::viewmodel::load_native_maya_arms(&cooked, &mut defs, &mut space, &loaded.scene, &mut mat_lib).expect("load native Maya arms from GD_Siren_Streaming_SF.upk");
    assert!(!rep.procedural_pose, "native AnimSequence clips should bind");
    arms.set_unarmed(true);
    let melee = arms.trigger_action(crate::anim::arms::ArmsAction::Melee).expect("Siren_1st.Melee must bind and trigger while unarmed");
    assert_eq!(melee.action, crate::anim::arms::ArmsAction::Melee);
    assert_eq!(melee.clip.as_deref(), Some("Melee"));
}

#[test]
fn wake_clock_releases_view_reach_and_prompt_without_restarting() {
    let origin = [0.0; 3];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    let mut moved = ctrl.clone();
    let mut talked = ctrl.clone();
    let mut approached = ctrl.clone();
    let first = ctrl.step(0.5, origin, 0.0, &mut doors);
    assert!(first.interact_prompt.is_none());
    let actor = first.actors.iter().find(|a| a.anim_role == StoryAnimRole::IntroDig).unwrap();
    assert_eq!(Some(actor.anim_time_sec), ctrl.wake_elapsed_sec());
    let low = wake_camera_offset(actor.anim_time_sec);
    let rising = wake_camera_offset(WAKE_DURATION_SEC * 0.75);
    assert!(low.0 < rising.0 && rising.0 < 0.0);
    assert!(low.1 > rising.1 && rising.1 > 0.0);
    assert_eq!(wake_camera_offset(WAKE_DURATION_SEC), (0.0, 0.0));
    assert_eq!(wake_camera_offset(f32::NAN), (0.0, 0.0));

    // Timeout of Act 1 (`OPENING_ACT1_DURATION_SEC = 30.0667 s`) releases wake clock and
    // transitions into Act 2 (`IntroSpeech`) while keeping `wake_elapsed_sec == None`.
    let mut ready = first;
    for _ in 0..30 {
        ready = ctrl.step(1.0, origin, 0.0, &mut doors);
    }
    assert_eq!(ctrl.wake_elapsed_sec(), None);
    assert!(ready.actors.iter().all(|a| a.anim_role != StoryAnimRole::IntroDig));
    assert!(matches!(ctrl.opening_phase(), OpeningCinematicPhase::Act2WelcomeEcho { .. }));

    // Skipping opening cinematic ends wake-up immediately and never restarts on returning to origin.
    moved.skip_opening_cinematic();
    let moved_frame = moved.step(0.1, origin, 0.0, &mut doors);
    assert!(moved_frame.actors.iter().all(|a| a.anim_role != StoryAnimRole::IntroDig));
    assert_eq!(moved.wake_elapsed_sec(), None);

    // Pressing `[E]` while looking at Claptrap during Act 1 wake-up MUST NOT cancel the
    // opening cinematic, boot HUD early, or complete `follow_claptrap`.
    let waking_prompt = talked.step(0.05, origin, 0.0, &mut doors).interact_prompt;
    assert!(waking_prompt.is_none());
    assert!(talked.interact(origin, [1.0, 0.0, 0.0], &mut doors).is_none());
    assert!(!talked.is_hud_booted());
    assert!(talked.wake_elapsed_sec().is_some());
    assert!(matches!(talked.opening_phase(), OpeningCinematicPhase::Act1SnowWake { .. }));
    assert!(!talked.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

    // Proximity progression to Claptrap also completes handover and ends wake-up cleanly.
    let ct_pos = approached.actor_position("claptrap").unwrap();
    let near_ct = [ct_pos[0] - 120.0, ct_pos[1], ct_pos[2]];
    let prox = approached.step(0.1, near_ct, 0.0, &mut doors);
    assert!(approached.is_hud_booted());
    assert_eq!(approached.wake_elapsed_sec(), None);
    assert!(prox.interact_prompt.is_none());
}

#[test]
fn generic_button_and_pistol_cabinet_suppress_loot_beams_while_keeping_pickups_and_prompts() {
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0; 3], save, LevelTravelPortalSet::empty());
    let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu;
    let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
    let mut doors = DoorsState::empty();

    // Neither PistolCabinet nor GenericButton emits a vertical LootBeamVisual pillar at any
    // distance (far or close), while both remain fully interactive with HUD prompts/waypoints.
    for dist in [500.0_f32, 250.0, 80.0] {
        ctrl.step(0.01, [cab_pos[0] - dist, cab_pos[1], cab_pos[2]], 0.0, &mut doors);
        let beacons = ctrl.world_objective_beacons();
        assert!(beacons.iter().all(|b| b.position != cab_pos && b.position != sw_pos), "PistolCabinet and GenericButton must not emit LootBeamVisual pillars at dist={dist}");
    }
    assert!(ctrl.resolve_interact_prompt([cab_pos[0] - 80.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], None).is_some(), "PistolCabinet [E] prompt must stay intact without a beacon beam");
    assert!(ctrl.interact([cab_pos[0] - 80.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).is_some(), "PistolCabinet Step 1 must remain interactive");
    assert!(ctrl.interact([cab_pos[0] - 80.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).is_some(), "PistolCabinet Step 2 must remain interactive");
    assert!(ctrl.resolve_interact_prompt([sw_pos[0] - 80.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], None).is_some(), "GenericButton [E] prompt must stay intact without a beacon beam");
    assert!(ctrl.world_objective_beacons().iter().all(|b| b.position != sw_pos), "GenericButton must remain free of LootBeamVisual pillars while active");

    // Ground quest pickups (e.g. Claptrap's Eye once spawned) still emit their quest beacon.
    let _ = ctrl.interact([sw_pos[0] - 80.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    let kd_pos = ctrl.actor_position(BOSS_ID_KNUCKLE_DRAGGER).unwrap();
    let _ = ctrl.apply_weapon_damage_at(kd_pos, 120.0, 9_999.0, &mut doors);
    let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).unwrap().position_uu;
    assert!(ctrl.world_objective_beacons().iter().any(|b| b.position == eye_pos), "ground quest pickup Claptrap's Eye must keep its 3D objective beacon");
}

#[test]
fn glacial_pre_echo_frame1_gating_and_claptrap_handover_sequence() {
    let origin = [0.0, 0.0, 100.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

    // Non-Glacial maps always report `is_hud_booted() == true`.
    let ss = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    assert!(ss.is_hud_booted(), "non-Glacial maps must report HUD booted");

    // Fresh Glacial_P Frame 1: pre-ECHO state (no premature HUD bootup, no ECHO portrait,
    // no WorldDiscovery / Accepted fanfare collision, VO_EP1_INTRO_DIG plays with is_echo=false).
    assert!(!ctrl.is_hud_booted());
    let f1 = ctrl.step(0.016, origin, 0.0, &mut doors);
    assert!(!ctrl.is_hud_booted());
    assert!(!ctrl.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(f1.hud_bootup.is_none());
    assert!(f1.world_discovery.is_none());
    assert!(f1.mission_fanfare.is_none());
    assert!(f1.echo_caller.is_none());
    assert!(f1.dialog_requests.iter().any(|d| { d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG) && !d.is_echo }), "Frame 1 intro dig line must play in person (is_echo == false)");

    // Greeting Claptrap in the wave-greet ring triggers ECHO handover cleanly.
    let ct_pos = ctrl.actor_position("claptrap").expect("claptrap present");
    let greet_pos = [ct_pos[0] - 210.0, ct_pos[1], ct_pos[2]];
    let f_greet = ctrl.step(0.05, greet_pos, 0.0, &mut doors);
    assert!(ctrl.is_hud_booted());
    assert!(ctrl.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(f_greet.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX), "Claptrap greet must emit Ak_Play_Seq_Ep01_Claptrap_Pickup_Echo");
    assert_eq!(f_greet.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
    assert_eq!(f_greet.world_discovery.as_ref().map(|w| (w.area_name.as_str(), w.is_first_discovery)), Some(("WINDSHEAR WASTE", true)));
    assert_eq!(f_greet.mission_fanfare.as_ref().map(|m| m.kind), Some(MissionFanfareKind::Accepted));

    // Pressing `[E]` on Claptrap during Act 1 or during `"Follow Claptrap"` escort MUST NOT
    // show `[E] TALK`, cancel the opening cinematic, or prematurely complete `follow_claptrap`!
    let mut ctrl_talk = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    let _ = ctrl_talk.step(0.016, origin, 0.0, &mut doors);
    assert!(!ctrl_talk.is_hud_booted());
    let ct_talk_pos = ctrl_talk.actor_position("claptrap").expect("claptrap");
    assert!(
        ctrl_talk
            .interact(
                [ct_talk_pos[0] - 120.0, ct_talk_pos[1], ct_talk_pos[2]],
                [1.0, 0.0, 0.0],
                &mut doors,
            )
            .is_none(),
        "pressing [E] during Act 1 must not cancel opening cinematic"
    );
    assert!(!ctrl_talk.is_hud_booted());
    ctrl_talk.skip_opening_cinematic();
    assert!(ctrl_talk.is_hud_booted());
    assert!(ctrl_talk.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(
        ctrl_talk
            .interact(
                [ct_talk_pos[0] - 120.0, ct_talk_pos[1], ct_talk_pos[2]],
                [1.0, 0.0, 0.0],
                &mut doors,
            )
            .is_none(),
        "Claptrap must not expose [E] TALK during Follow Claptrap escort"
    );
    assert!(!ctrl_talk.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    let f_after_talk = ctrl_talk.step(0.016, ct_talk_pos, 0.0, &mut doors);
    assert!(f_after_talk.interact_prompt.is_none());
    assert!(f_after_talk.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_ECHO_PICKUP_SFX));
    assert_eq!(f_after_talk.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
}

#[test]
fn dynamic_willow_ai_move_node_chain_extraction_and_multi_waypoint_traversal() {
    use ow_package::testkit::{Export, PackageBuilder, ints};

    let mut b = PackageBuilder::new_empty();
    let wg_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_move = b.add_import("Core", "Class", wg_pkg, "WillowAIMoveNode");
    let cls_wp = b.add_import("Core", "Class", wg_pkg, "WillowWaypoint");
    let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
        v.iter().flat_map(|c| c.to_le_bytes()).collect()
    };

    // Build a curved 4-node synthetic `PreviousNodes` chain: N0 -> N1 -> N2 -> N3
    // plus one `WillowWaypoint` so both actor classes are exercised.
    let mut p0 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    p0.extend(b.struct_tag("Location", "Vector", &vec_bytes([390.0, 0.0, 0.0])));
    p0.extend(b.struct_tag("Rotation", "Rotator", &ints(&[0, 16384, 0])));
    p0.extend(b.none());
    let n0_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_0", p0));

    let mut p1 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    p1.extend(b.struct_tag("Location", "Vector", &vec_bytes([600.0, 260.0, 0.0])));
    p1.extend(b.array_tag("PreviousNodes", 1, &n0_ref.to_le_bytes()));
    p1.extend(b.none());
    let n1_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_1", p1));

    let mut p2 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    p2.extend(b.struct_tag("Location", "Vector", &vec_bytes([920.0, 260.0, 0.0])));
    p2.extend(b.array_tag("PreviousNodes", 1, &n1_ref.to_le_bytes()));
    p2.extend(b.none());
    let n2_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_2", p2));

    let mut p3 = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    p3.extend(b.struct_tag("Location", "Vector", &vec_bytes([1200.0, 40.0, 0.0])));
    p3.extend(b.array_tag("PreviousNodes", 1, &n2_ref.to_le_bytes()));
    p3.extend(b.none());
    let _n3_ref = b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_3", p3));

    let mut pw = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    pw.extend(b.struct_tag("Location", "Vector", &vec_bytes([1600.0, 40.0, 0.0])));
    pw.extend(b.none());
    let _wp_ref = b.add_export_with(Export::new(cls_wp, "WillowWaypoint_0", pw));

    let bytes = b.build();
    let pkg = Package::from_bytes(std::path::PathBuf::from("SynthMoveNodes.upk"), "SynthMoveNodes".to_string(), &bytes).expect("load synthetic package");
    let mut anchors = discover_cooked_chapter1_anchors_in_packages(&[&pkg]);
    assert_eq!(anchors.move_nodes_slice().len(), 5);
    assert!(anchors.move_nodes_slice().iter().filter(|n| n.is_ai_move_node).count() == 4);
    assert!(anchors.move_nodes_slice().iter().any(|n| !n.is_ai_move_node && n.location_uu == [1600.0, 40.0, 0.0]));

    // Reconstruct ordered path from near N0 to hub near N3: must bend through N1 & N2!
    let hub_dest = [1250.0, 40.0, 0.0];
    let chain = reconstruct_move_node_path(anchors.move_nodes_slice(), [330.0, 0.0, 0.0], hub_dest);
    assert!(chain.len() >= 4, "expected multi-waypoint PreviousNodes chain, got {:?}", chain);
    assert!(chain.iter().any(|p| *p == [600.0, 260.0, 0.0]) && chain.iter().any(|p| *p == [920.0, 260.0, 0.0]), "reconstructed path must follow curved PreviousNodes intermediate waypoints: {:?}", chain);
    assert_eq!(chain.last().copied(), Some(hub_dest));

    // Drive Claptrap along the reconstructed chain and verify he passes near N1's bend
    // (Y >= 200) before arriving at `hub_dest`.
    anchors.claptrap_hub = Some(hub_dest);
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
    let ct0 = ctrl.actor_position("claptrap").expect("claptrap");
    let _ = ctrl.step(0.05, ct0, 0.0, &mut doors);
    let mut max_y = f32::NEG_INFINITY;
    for _ in 0..200 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        if ct_now[1] > max_y {
            max_y = ct_now[1];
        }
        let _ = ctrl.step(0.05, ct_now, 0.0, &mut doors);
    }
    assert!(max_y >= 220.0, "Claptrap should traverse curved waypoint bend (max_y={max_y})");
    assert_eq!(ctrl.actor_position("claptrap"), Some(hub_dest));
}

#[test]
fn claptrap_wwise_rolling_servo_eye_stolen_and_flavortext_audio_without_stacking() {
    let origin = [0.0, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let anchors = CookedChapter1Anchors {
        claptrap_hub: Some([1400.0, 0.0, 0.0]),
        knuckle_dragger: Some([2200.0, 0.0, 0.0]),
        ..CookedChapter1Anchors::default()
    };
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    let _ = ctrl.step(0.016, origin, 0.0, &mut doors);
    let ct0 = ctrl.actor_position("claptrap").expect("claptrap");

    // 1. Live BL2 (`oracle_v2/opening_vo_and_sfx_truth.json`): zero repetitive servo/beckon
    //    noise spam on greet or rapid follow-up talk!
    let f_greet = ctrl.step(0.05, [ct0[0] - 210.0, ct0[1], ct0[2]], 0.0, &mut doors);
    let servo_on_greet = f_greet.world_sfx_events.iter().filter(|s| CLAPTRAP_SERVO_POOL.contains(&s.event_name)).count();
    assert_eq!(servo_on_greet, 0, "greet must NOT emit repetitive servo noise spam");

    let _ = ctrl.interact([ct0[0] - 120.0, ct0[1], ct0[2]], [1.0, 0.0, 0.0], &mut doors);
    let f_start = ctrl.step(0.05, ct0, 0.0, &mut doors);
    let servo_stacked = f_start.world_sfx_events.iter().filter(|s| CLAPTRAP_SERVO_POOL.contains(&s.event_name)).count();
    assert_eq!(servo_stacked, 0, "talk must NOT emit servo spam");

    // 2. After the brief 1.5 s beckon pause, Claptrap starts rolling (`false -> true`) ->
    //    `Ak_Play_Claptrap_Run_Start_V2`, ZERO `Run_Short_*` loop spam while rolling, then
    //    `Run_End_V2` on arrival.
    let mut saw_run_start = f_start
        .world_sfx_events
        .iter()
        .any(|s| s.event_name == CLAPTRAP_RUN_START_SFX);
    let mut saw_shorts: Vec<&'static str> = Vec::new();
    let mut saw_end = false;
    let mut saw_eye_stolen_in_shelter = false;
    for _ in 0..220 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        for s in &f.world_sfx_events {
            if s.event_name == CLAPTRAP_RUN_START_SFX {
                saw_run_start = true;
            }
            if CLAPTRAP_RUN_SHORT_SFX.contains(&s.event_name) {
                saw_shorts.push(s.event_name);
            }
            if s.event_name == CLAPTRAP_RUN_END_SFX {
                saw_end = true;
            }
            if s.event_name == CLAPTRAP_EYE_STOLEN_SFX {
                saw_eye_stolen_in_shelter = true;
            }
        }
    }
    assert!(saw_run_start, "move start must emit Ak_Play_Claptrap_Run_Start_V2");
    assert!(saw_shorts.is_empty(), "rolling Claptrap must NOT spam Run_Short_* cues (live BL2 uses Run_Start_V2/Run_End_V2 only), got {:?}", saw_shorts);
    assert!(saw_end, "stopping Claptrap must emit Ak_Play_Claptrap_Run_End_V2");
    assert!(saw_eye_stolen_in_shelter, "Eye-Rip in shelter must emit Ak_Play_Cin_Claptrap_Eye_Stolen");

    // 3. Power switch -> Knuckle Dragger arena boss intro emits Titlecard + Roar (NOT
    //    `CLAPTRAP_EYE_STOLEN_SFX`, which belongs exclusively to the shelter Eye-Rip cutscene!),
    //    then emits `FLAVORTEXT` ONCE when boss intro progress crosses `0.301`.
    let cab_pos = ctrl.interactables().get_by_id(INTERACTABLE_PISTOL_CABINET).unwrap().position_uu;
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    let sw_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
    let _ = ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    let kd_pos = ctrl.actor_position("knuckle_dragger").expect("KD visible");
    let f_kd = ctrl.step(0.05, [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]], 0.0, &mut doors);
    assert!(!f_kd.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_EYE_STOLEN_SFX), "Arena boss titlecard must NOT replay Ak_Play_Cin_Claptrap_Eye_Stolen");
    assert!(f_kd.world_sfx_events.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_TITLECARD_SFX));
    assert!(!f_kd.world_sfx_events.iter().any(|s| s.event_name == KNUCKLE_DRAGGER_FLAVORTEXT_SFX), "FLAVORTEXT sting must wait until boss intro progress crosses 0.301");
    let mut flavor_count = 0usize;
    for _ in 0..80 {
        let f = ctrl.step(0.1, [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]], 0.0, &mut doors);
        flavor_count += f
            .world_sfx_events
            .iter()
            .filter(|s| s.event_name == KNUCKLE_DRAGGER_FLAVORTEXT_SFX)
            .count();
    }
    assert_eq!(flavor_count, 1, "FLAVORTEXT sting must fire exactly once on crossing progress 0.301");
}

#[test]
fn glacial_story_door_bindings_auto_open_front_courtyard_back_and_barge_skipping_debris() {
    let make_door = |export: i32,
                     path: &str,
                     mesh: &str,
                     center: [f32; 3],
                     has_col: bool|
     -> Door {
        let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
        d.key = ExportKey { level: 0, export };
        d.path = path.to_string();
        d.mesh = mesh.to_string();
        d.display_name = mesh.to_string();
        d.story_tag = None;
        d.collision_source = has_col.then_some(export as u32);
        d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
        d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
        d.world_min = d.rest_world_min;
        d.world_max = d.rest_world_max;
        d
    };

    let origin = [0.0, 0.0, 0.0];
    let cab_pos = [700.0, 0.0, 0.0];
    let sw_pos = [1200.0, 300.0, 0.0];
    let kd_pos = [2600.0, 0.0, 0.0];
    let exit_pos = [3200.0, 0.0, 0.0];

    let anchors = CookedChapter1Anchors {
        claptrap_hub: Some([620.0, 0.0, 0.0]),
        pistol_cabinet: Some(cab_pos),
        power_switch: Some(sw_pos),
        knuckle_dragger: Some(kd_pos),
        ..CookedChapter1Anchors::default()
    };

    let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "LevelTravelStation_1",
        "Travel to Southern Shelf",
        "Glacial_P",
        "SouthernShelf_P",
        "SouthernShelfFromGlacial",
        exit_pos,
        320.0,
        true,
        Some(FLAG_CLAPTRAP_EYE_RETURNED.to_string()),
    )]);

    let mut doors = DoorsState::from_doors(vec![
        make_door(1, "Glacial_P.BanditDoor_Front", "BanditDoorVar2Door", [450.0, 0.0, 0.0], true),
        make_door(2, "Glacial_P.BugDoor_Inner", "BugBuildingsDoor", [1240.0, 320.0, 0.0], true),
        make_door(3, "Glacial_P.BanditDoor_Back", "BanditDoorVar2Door", [1700.0, 0.0, 0.0], true),
        make_door(4, "Glacial_P.FlyntGate_Courtyard", "FlyntMainGate", [1450.0, 0.0, 0.0], true),
        // Non-colliding debris closer to exit_pos than real barge doors — MUST be skipped!
        make_door(5, "Glacial_P.InterpActor_34", "HyperionContainerDoor", [3180.0, 0.0, 0.0], false),
        make_door(6, "Glacial_P.BargeDoor_L", "DropshipDoorFront", [3290.0, -70.0, 0.0], true),
        make_door(7, "Glacial_P.BargeDoor_R", "DropshipDoorFront", [3290.0, 70.0, 0.0], true),
    ]);

    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors);

    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);

    // Verify exact bindings: front door LOCKED until Claptrap opens it, side/courtyard/back
    // gates locked, both barge DropshipDoorFront leaves bound & debris untouched!
    let front = doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).expect("front door bound");
    assert_eq!(front.path, "Glacial_P.BanditDoor_Front");
    assert!(front.is_locked(), "front entrance door must stay locked until Claptrap scans & opens it");
    assert_eq!(doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).expect("inner gate").mesh, "BugBuildingsDoor");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).unwrap().is_locked());
    assert_eq!(doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE).expect("courtyard gate").mesh, "FlyntMainGate");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_COURTYARD_GATE).unwrap().is_locked());
    assert_eq!(doors.door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT).expect("back exit").path, "Glacial_P.BanditDoor_Back");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT).unwrap().is_locked());

    let debris = doors.doors().iter().find(|d| d.path == "Glacial_P.InterpActor_34").unwrap();
    assert!(debris.story_tag.is_none(), "HyperionContainerDoor / InterpActor_34 debris must NEVER be bound");
    let barge_bound: Vec<&Door> = doors.doors().iter().filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate")).collect();
    assert_eq!(barge_bound.len(), 2, "both DropshipDoorFront barge leaves must bind");
    assert!(barge_bound.iter().all(|d| d.mesh == "DropshipDoorFront" && d.is_locked()));

    // Claptrap approaches front entrance door + player rendezvous -> plays DoorEnter scan with
    // Beam_Start/End + Typing + MetalGate SFX and unlocks/opens front door!
    let ct0 = ctrl.actor_position("claptrap").unwrap();
    let mut opened_front_sfx = (false, false);
    let f_follow = ctrl.step(0.05, ct0, 0.0, &mut doors);
    if f_follow.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_TYPING_SFX) {
        opened_front_sfx.0 = true;
    }
    if f_follow.world_sfx_events.iter().any(|s| s.event_name == METAL_GATE_OPEN_SFX) {
        opened_front_sfx.1 = true;
    }
    for _ in 0..90 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
        if f.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_TYPING_SFX) {
            opened_front_sfx.0 = true;
        }
        if f.world_sfx_events.iter().any(|s| s.event_name == METAL_GATE_OPEN_SFX) {
            opened_front_sfx.1 = true;
        }
    }
    assert!(
        !doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked()
            && doors
                .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
                .unwrap()
                .phase
                .is_open_or_opening(),
        "front BanditDoorVar2Door must unlock and open after Claptrap's DoorEnter scan"
    );
    assert_eq!(opened_front_sfx, (true, true));

    // Finish Eye-Rip inside shelter, loot pistol cabinet -> Blind Claptrap unlocks & opens
    // Courtyard Gate (`FlyntMainGate`) and Rear Exit (`BanditDoorVar2Door`)!
    for _ in 0..160 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
    }
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("open cabinet after eye-rip step 1");
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet after eye-rip step 2");
    for _ in 0..240 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
    }
    for tag in [DOOR_TAG_GLACIAL_COURTYARD_GATE, DOOR_TAG_GLACIAL_BACK_EXIT] {
        let d = doors.door_by_tag(tag).unwrap();
        assert!(!d.is_locked(), "Blind Claptrap must unlock {tag}");
        assert!(d.phase.is_open_or_opening(), "Blind Claptrap must open {tag}");
    }

    // GenericButton independently unlocks & opens optional side room `BugBuildingsDoor`.
    let sw_out = ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], sw_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("flip power switch");
    assert_eq!(sw_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    let d_side = doors.door_by_tag(DOOR_TAG_GLACIAL_GATE).unwrap();
    assert!(!d_side.is_locked(), "BugBuildingsDoor must unlock when GenericButton flips");
    assert!(d_side.phase.is_open_or_opening(), "BugBuildingsDoor must open when GenericButton flips");
    let f_sw = ctrl.step(0.05, sw_pos, 0.0, &mut doors);
    for ev in [POWER_SWITCH_CONFIRM_SFX, QUICK_DOOR_OPEN_SFX, METAL_GATE_OPEN_SFX] {
        assert!(f_sw.world_sfx_events.iter().any(|s| s.event_name == ev), "power switch must emit {ev}");
    }

    // Defeat Knuckle Dragger + pick up Claptrap's Eye + return eye to Claptrap -> Claptrap
    // stops before the closed barge gate, hacks it open (no clipping through closed door!),
    // and once hacking completes BOTH barge doors unlock & open!
    let kd_live = ctrl.actor_position("knuckle_dragger").expect("KD live");
    let _ = ctrl.apply_weapon_damage_at(kd_live, 120.0, 1000.0, &mut doors);
    let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).unwrap().position_uu;
    let _ = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up eye");
    let ct_pos = ctrl.actor_position("claptrap").unwrap();
    let _ = ctrl.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("return eye to Claptrap");
    for d in doors
        .doors()
        .iter()
        .filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate"))
    {
        assert!(d.is_locked(), "barge door {} must remain closed while Claptrap rolls up to hack it", d.path);
    }
    // Step Claptrap to the barge gate + through his 4.2 s hacking beat.
    for _ in 0..80 {
        let p = ctrl.actor_position("claptrap").unwrap_or(ct_pos);
        let _ = ctrl.step(0.25, p, 0.0, &mut doors);
        if doors
            .doors()
            .iter()
            .filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate"))
            .all(|d| !d.is_locked() && d.phase.is_open_or_opening())
        {
            break;
        }
    }
    for d in doors
        .doors()
        .iter()
        .filter(|d| d.story_tag.as_deref() == Some("windshear_exit_gate"))
    {
        assert!(!d.is_locked(), "barge door {} must unlock once Claptrap finishes hacking it", d.path);
        assert!(d.phase.is_open_or_opening(), "barge door {} must open once Claptrap finishes hacking it", d.path);
    }
}

#[test]
fn knuckle_dragger_flanking_bullymongs_spawn_cleanly_separated() {
    let origin = [0.0, 0.0, 0.0];
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

    // Check both spawn-anchored defaults AND cooked Knuckle Dragger anchor placement.
    for ctrl in [
        EarlyCampaignController::for_map(
            "Glacial_P",
            origin,
            save.clone(),
            LevelTravelPortalSet::empty(),
        ),
        EarlyCampaignController::for_map_with_yaw(
            "Glacial_P",
            origin,
            0.75,
            save,
            LevelTravelPortalSet::empty(),
        )
        .with_cooked_chapter1_anchors(CookedChapter1Anchors {
            knuckle_dragger: Some([2500.0, -400.0, 120.0]),
            ..CookedChapter1Anchors::default()
        }),
    ] {
        let kd = ctrl.actor_position("knuckle_dragger").expect("KD");
        let m1 = ctrl.actor_position("glacial_monglet_1").expect("left monglet");
        let m2 = ctrl.actor_position("glacial_monglet_2").expect("right monglet");
        let d1 = sqrt_f64(dist_sq_f64(kd, m1).unwrap());
        let d2 = sqrt_f64(dist_sq_f64(kd, m2).unwrap());
        assert!(d1 >= 220.0 && d2 >= 220.0, "flanking Bullymongs must spawn >= 220 uu clear of Knuckle Dragger (d1={d1}, d2={d2})");
        let m_sep = sqrt_f64(dist_sq_f64(m1, m2).unwrap());
        assert!(m_sep >= 480.0, "left and right flanking Bullymongs must sit >= 240 uu laterally on each side (sep={m_sep})");
    }
}

#[test]
fn unverified_standin_narration_is_suppressed_from_subtitles_while_vo_talk_and_echo_fire() {
    let origin = [0.0, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    // Empty `GameTextCatalog` simulates missing `.int` subtitle entries for VO events.
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_text_catalog(GameTextCatalog::default());

    // 1. Frame 1 opening dig line has no `.int` match -> `subtitle_text` MUST be empty while
    //    the Wwise `event_name` still fires.
    let f0 = ctrl.step(0.05, origin, 0.0, &mut doors);
    let dig_req = f0.dialog_requests.iter().find(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)).expect("opening dig Wwise VO event must still emit");
    assert!(dig_req.subtitle_text.is_empty(), "missing .int entry must suppress [UNVERIFIED] stand-in narration, got {:?}", dig_req.subtitle_text);

    // 2. Approach Claptrap in synthetic mode to begin escort: Angel ECHO banner + Claptrap VO
    //    both fire, `follow_claptrap` stays INCOMPLETE, and every `[UNVERIFIED]` stand-in
    //    caption stays empty.
    let ct_pos = ctrl.actor_position("claptrap").expect("claptrap present");
    let f_follow = ctrl.step(0.05, ct_pos, 0.0, &mut doors);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "approaching Claptrap must NOT prematurely complete follow_claptrap");
    assert!(f_follow.echo_caller.is_none(), "Angel ECHO banner must wait behind preceding Claptrap VO before appearing");
    assert!(f_follow.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_FOLLOW_GO)), "Claptrap follow Wwise VO event must still emit");
    assert!(!f_follow.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)), "Angel ECHO must NOT queue on the exact same tick as VO_EP1_FOLLOW_GO");
    // Once preceding Claptrap VO lines (`VO_EP1_INTRO_DIG` + `VO_EP1_FOLLOW_GO`) finish,
    // Angel's ECHO Wwise VO event AND portrait activate cleanly even when `.int` subtitles are absent.
    let mut saw_angel_vo = false;
    let mut saw_angel_echo = false;
    for _ in 0..400 {
        let f_wait = ctrl.step(0.1, ct_pos, 0.0, &mut doors);
        if let Some(req) = f_wait.dialog_requests.iter().find(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO) && d.is_echo) {
            saw_angel_vo = true;
            assert!(req.subtitle_text.is_empty(), "unlocalized [UNVERIFIED] stand-in must never appear as subtitle, got {:?}", req.subtitle_text);
        }
        if f_wait.echo_caller.as_ref().is_some_and(|e| e.active) {
            saw_angel_echo = true;
            break;
        }
    }
    assert!(saw_angel_vo, "Angel ECHO Wwise VO event must still emit after VO_EP1_FOLLOW_GO finishes");
    assert!(saw_angel_echo, "ECHO caller portrait must still activate after preceding Claptrap VO finishes when .int subtitle is absent");
    for d in &f_follow.dialog_requests {
        assert!(d.subtitle_text.is_empty(), "unlocalized [UNVERIFIED] stand-in must never appear as subtitle, got {:?}", d.subtitle_text);
    }

    // 3. Interacting with Claptrap in Southern Shelf (`SouthernShelf_P`, where `[E] Talk` is
    //    exposed) passes explicit `VO_SANCTUARY_CLAPTRAP_GREET` (no `.int` match) ->
    //    `subtitle_text` stays empty while explicit `event_name` and `Talk` animation trigger.
    let mut ss_ctrl = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_text_catalog(GameTextCatalog::default());
    let _ = ss_ctrl.step(0.05, origin, 0.0, &mut doors);
    let ct_now = ss_ctrl.actor_position("claptrap").expect("claptrap present");
    let interact_out = ss_ctrl.interact([ct_now[0] - 50.0, ct_now[1], ct_now[2]], [1.0, 0.0, 0.0], &mut doors).expect("interact with Claptrap on SouthernShelf_P");
    assert_eq!(interact_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
    let f_talk = ss_ctrl.step(0.05, [ct_now[0] - 50.0, ct_now[1], ct_now[2]], 0.0, &mut doors);
    let ct_talk_req = f_talk.dialog_requests.iter().find(|d| d.speaker == "Claptrap").expect("Claptrap repeat-interact request must emit");
    assert_eq!(ct_talk_req.event_name.as_deref(), Some(VO_SANCTUARY_CLAPTRAP_GREET));
    assert!(ct_talk_req.subtitle_text.is_empty(), "repeat-interact [UNVERIFIED] stand-in must be suppressed, got {:?}", ct_talk_req.subtitle_text);
    // Calling `queue_dialog_and_echo` with no explicit VO for Claptrap MUST NOT inject random banter.
    ss_ctrl.queue_dialog_and_echo("Claptrap", "Echo-Claptrap", "[UNVERIFIED] No explicit VO.", DialogDelivery { is_echo: false, priority: 80, duration_sec: 2.0 });
    assert!(ss_ctrl.pending_dialogs.last().is_some_and(|d| d.event_name.is_none()));
    let ct_actor = ss_ctrl.actors.iter().find(|a| a.id == "claptrap").expect("claptrap actor");
    assert!(ct_actor.talk_timer_sec > 0.0, "Claptrap talk animation timer must still activate when subtitle is suppressed");
}

#[test]
fn knuckle_dragger_boss_intro_pauses_hostiles_and_opening_fight_is_survivable() {
    let origin = [0.0, 0.0, 0.0];
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

    let kd_start = ctrl.actor_position("knuckle_dragger").expect("KD");
    let m1_start = ctrl.actor_position("glacial_monglet_1").expect("m1");
    let m2_start = ctrl.actor_position("glacial_monglet_2").expect("m2");

    // Stand 474 uu in front of Knuckle Dragger (matching the Loop 3 capture scenario).
    let player_pos = [kd_start[0] - 474.0, kd_start[1], kd_start[2]];

    // 1. Trigger boss intro and step across its entire active window:
    //    hostiles MUST NOT move or emit ANY attacks while `boss_intro.is_active()`.
    let f_trigger = ctrl.step(0.05, player_pos, 0.0, &mut doors);
    assert!(f_trigger.boss_intro_card.is_some(), "approaching Knuckle Dragger at 474 uu must trigger boss intro card");
    assert!(f_trigger.hostile_attacks.is_empty(), "zero hostile attacks allowed on boss intro trigger tick");
    let title = f_trigger.actors.iter().find(|a| a.id == BOSS_ID_KNUCKLE_DRAGGER).unwrap();
    assert_eq!(title.anim_role, StoryAnimRole::TitleCard);
    assert_eq!(title.anim_time_sec, crate::overlay::boss_title_pose_time(0.0));
    let mut active_ticks = 0u32;
    for _ in 0..90 {
        let f = ctrl.step(0.05, player_pos, 0.0, &mut doors);
        if f.boss_intro_card.is_some() {
            active_ticks += 1;
            assert!(f.hostile_attacks.is_empty(), "zero hostile attacks allowed while boss_intro is active (tick {active_ticks})");
            assert_eq!(ctrl.actor_position("knuckle_dragger"), Some(kd_start), "Knuckle Dragger must not move while boss_intro is active");
            assert_eq!(ctrl.actor_position("glacial_monglet_1"), Some(m1_start), "flanking Bullymong 1 must not move while boss_intro is active");
            assert_eq!(ctrl.actor_position("glacial_monglet_2"), Some(m2_start), "flanking Bullymong 2 must not move while boss_intro is active");
        }
    }
    assert!(active_ticks == 90, "expected the full title window to remain frozen, saw {active_ticks} ticks");

    // Ensure boss intro finishes cleanly.
    let mut finish_guard = 0;
    while ctrl.boss_intro.is_active() && finish_guard < 20 {
        let _ = ctrl.step(0.05, player_pos, 0.0, &mut doors);
        finish_guard += 1;
    }
    assert!(!ctrl.boss_intro.is_active(), "boss intro must expire cleanly");
    assert!(ctrl.build_actor_poses().iter().all(|a| a.anim_role != StoryAnimRole::TitleCard));
    // Duplicate hostile combat attacks no longer emit from EarlyCampaignController (owned by WorldEncounterDirector).
    let post = ctrl.step(0.5, player_pos, 0.0, &mut doors);
    assert!(post.hostile_attacks.is_empty());
}

#[test]
fn knuckle_dragger_and_monglets_face_player_on_boss_intro_from_opposite_approach() {
    let origin = [0.0, 0.0, 0.0];
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

    // Knuckle Dragger spawns facing -X (yaw = PI). Approach from the +X side (180 deg behind
    // his initial spawn heading) to mirror Glacial_P's arena turn where KD previously froze
    // facing 180 deg away from Maya.
    let kd_pos = ctrl.actor_position("knuckle_dragger").expect("KD");
    let player_pos = [kd_pos[0] + 450.0, kd_pos[1] + 60.0, kd_pos[2]];

    let f_trigger = ctrl.step(0.05, player_pos, 0.0, &mut doors);
    assert!(f_trigger.boss_intro_card.is_some(), "must trigger KD boss intro");
    assert!(f_trigger.hostile_attacks.is_empty(), "must stay frozen on trigger tick");

    let angle_err = |a: f32, b: f32| -> f32 {
        let mut d = (a - b) % std::f32::consts::TAU;
        if d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        } else if d < -std::f32::consts::PI {
            d += std::f32::consts::TAU;
        }
        d.abs()
    };

    for id in ["knuckle_dragger", "glacial_monglet_1", "glacial_monglet_2"] {
        let pose = f_trigger.actors.iter().find(|a| a.id == id).unwrap_or_else(|| panic!("missing {id}"));
        let expected_yaw = yaw_toward_f32(pose.feet_pos_uu, player_pos, 0.0);
        let err = angle_err(pose.yaw_rad, expected_yaw);
        assert!(err < 0.02, "{id} must face player_pos on boss-intro trigger (yaw={}, expected={}, err={err})", pose.yaw_rad, expected_yaw);
        if id == "knuckle_dragger" {
            assert_eq!(pose.anim_role, StoryAnimRole::TitleCard);
        }
    }

    // Also check direct `build_actor_poses` during the active freeze window.
    let poses = ctrl.build_actor_poses();
    let kd_pose = poses.iter().find(|a| a.id == "knuckle_dragger").unwrap();
    let expected_kd = yaw_toward_f32(kd_pose.feet_pos_uu, player_pos, 0.0);
    assert!(angle_err(kd_pose.yaw_rad, expected_kd) < 0.02, "build_actor_poses must keep KD facing player during active boss intro");
}

#[test]
fn bullymong_and_knuckle_dragger_headshot_crit_detection_doubles_damage_cleanly() {
    let origin = [0.0, 0.0, 0.0];
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);

    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

    let kd = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").expect("KD").clone();
    let h = kd.archetype.capsule_height_uu();
    let fwd_x = (cos_f64(f64::from(kd.yaw_rad)) * f64::from(0.18 * h)) as f32;
    let fwd_y = (sin_f64(f64::from(kd.yaw_rad)) * f64::from(0.18 * h)) as f32;
    let head_pos = [ kd.feet_pos_uu[0] + fwd_x, kd.feet_pos_uu[1] + fwd_y, kd.feet_pos_uu[2] + 0.82 * h, ];
    let torso_pos = [kd.feet_pos_uu[0], kd.feet_pos_uu[1], kd.feet_pos_uu[2] + 0.48 * h];

    assert!(is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, head_pos, 12.0));
    assert!(!is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, torso_pos, 12.0));
    // Wide splash aimed at feet must NOT falsely crit.
    assert!(!is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, kd.feet_pos_uu, 250.0));
    // Friendly NPCs never register crits.
    assert!(!is_headshot_hit(StoryActorArchetype::Claptrap, [0.0; 3], 0.0, [0.0, 0.0, 85.0], 10.0));

    // Body shot: 1.0x damage, is_critical = false.
    let body_out = ctrl.apply_weapon_damage_at(torso_pos, 16.0, 10.0, &mut doors);
    assert_eq!(body_out.hit_actor_ids, vec!["knuckle_dragger".to_string()]);
    assert!(!body_out.is_critical, "torso hit must not be critical");
    assert!((body_out.total_damage_dealt - 10.0).abs() < 1e-3);

    // Headshot: 2.0x damage, is_critical = true.
    let crit_out = ctrl.apply_weapon_damage_at(head_pos, 16.0, 10.0, &mut doors);
    assert_eq!(crit_out.hit_actor_ids, vec!["knuckle_dragger".to_string()]);
    assert!(crit_out.is_critical, "upper head/face hit must register critical");
    assert!((crit_out.total_damage_dealt - 20.0).abs() < 1e-3, "headshot must apply 2.0x crit multiplier, got {}", crit_out.total_damage_dealt);
}

#[test]
fn cooked_bullymong_and_knuckle_dragger_stats_cylinder_radii_and_quadruped_crit_spheres() {
    // 1. Exact BL2 P1 1-player Init_EnemyHealth outputs.
    let l1_monglet_hp = bl2_p1_enemy_max_health(1, BULLYMONG_MONGLET_HEALTH_MULT);
    let l2_monglet_hp = bl2_p1_enemy_max_health(2, BULLYMONG_MONGLET_HEALTH_MULT);
    let l1_brat_hp = bl2_p1_enemy_max_health(1, BULLYMONG_BRAT_HEALTH_MULT);
    let l2_brat_hp = bl2_p1_enemy_max_health(2, BULLYMONG_BRAT_HEALTH_MULT);
    let l3_adult_hp = bl2_p1_enemy_max_health(3, BULLYMONG_ADULT_HEALTH_MULT);
    let l2_kd_hp = bl2_p1_enemy_max_health(2, KNUCKLE_DRAGGER_HEALTH_MULT);
    assert!((l1_monglet_hp - 29.103).abs() < 0.02, "L1 Monglet HP={l1_monglet_hp}");
    assert!((l2_monglet_hp - 33.531).abs() < 0.02, "L2 Monglet HP={l2_monglet_hp}");
    assert!((l1_brat_hp - 116.413).abs() < 0.05, "L1 Brat HP={l1_brat_hp}");
    assert!((l2_brat_hp - 134.126).abs() < 0.05, "L2 Brat HP={l2_brat_hp}");
    assert!((l3_adult_hp - 463.430).abs() < 0.1, "L3 Adult HP={l3_adult_hp}");
    assert!((l2_kd_hp - 804.753).abs() < 0.1, "L2 KD HP={l2_kd_hp}");

    // 2. Exact BL2 P1 Init_EnemyNonWeaponDamage x GlobalAIDamageScale applied melee damage.
    let l1_monglet_dmg = bl2_p1_enemy_applied_melee_damage(1, BULLYMONG_MONGLET_MELEE_MULT);
    let l2_monglet_dmg = bl2_p1_enemy_applied_melee_damage(2, BULLYMONG_MONGLET_MELEE_MULT);
    let l2_kd_dmg = bl2_p1_enemy_applied_melee_damage(2, KNUCKLE_DRAGGER_MELEE_MULT);
    let l3_adult_dmg = bl2_p1_enemy_applied_melee_damage(3, BULLYMONG_ADULT_MELEE_MULT);
    assert!((l1_monglet_dmg - 4.495).abs() < 0.01, "L1 Monglet dmg={l1_monglet_dmg}");
    assert!((l2_monglet_dmg - 5.179).abs() < 0.01, "L2 Monglet dmg={l2_monglet_dmg}");
    assert!((l2_kd_dmg - 7.769).abs() < 0.01, "L2 KD dmg={l2_kd_dmg}");
    assert!((l3_adult_dmg - 39.766).abs() < 0.02, "L3 Adult dmg={l3_adult_dmg}");

    // 3. Exact cooked CylinderComponent radii.
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BullymongMonglet), 64.0);
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossKnuckleDragger), 100.0);
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BullymongAdult), 150.0);

    // 4. Verify live Chapter 1 controller actors carry exact cooked HP and melee damage,
    //    and hunched quadruped Head + Neck crit spheres register 2.0x crits cleanly.
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], save, LevelTravelPortalSet::empty());
    let kd = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").expect("KD").clone();
    let m1 = ctrl.actors.iter().find(|a| a.id == "glacial_monglet_1").expect("m1").clone();
    assert!((kd.max_health - l2_kd_hp).abs() < 1e-3);
    assert!((m1.max_health - l1_monglet_hp).abs() < 1e-3);

    // Forward-offset hunched Phat_PrimalBeast Head (R=22.95*scale) and Neck (R=30.73*scale)
    // spheres along yaw_rad register 2.0x crits, while back-torso hits stay non-critical.
    let h = kd.archetype.capsule_height_uu();
    let cx = cos_f64(f64::from(kd.yaw_rad));
    let sy = sin_f64(f64::from(kd.yaw_rad));
    let hunched_head = [ kd.feet_pos_uu[0] + (cx * f64::from(0.50 * h)) as f32, kd.feet_pos_uu[1] + (sy * f64::from(0.50 * h)) as f32, kd.feet_pos_uu[2] + 0.58 * h, ];
    let hunched_neck = [ kd.feet_pos_uu[0] + (cx * f64::from(0.36 * h)) as f32, kd.feet_pos_uu[1] + (sy * f64::from(0.36 * h)) as f32, kd.feet_pos_uu[2] + 0.62 * h, ];
    let rear_back = [ kd.feet_pos_uu[0] - (cx * f64::from(0.25 * h)) as f32, kd.feet_pos_uu[1] - (sy * f64::from(0.25 * h)) as f32, kd.feet_pos_uu[2] + 0.52 * h, ];
    assert!(is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, hunched_head, 6.0));
    assert!(is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, hunched_neck, 6.0));
    assert!(!is_headshot_hit(kd.archetype, kd.feet_pos_uu, kd.yaw_rad, rear_back, 6.0));

    let head_out = ctrl.apply_weapon_damage_at(hunched_head, 6.0, 15.0, &mut doors);
    assert!(head_out.is_critical);
    assert!((head_out.total_damage_dealt - 30.0).abs() < 1e-3);

    let neck_out = ctrl.apply_weapon_damage_at(hunched_neck, 6.0, 15.0, &mut doors);
    assert!(neck_out.is_critical);
    assert!((neck_out.total_damage_dealt - 30.0).abs() < 1e-3);
}

#[test]
fn southern_shelf_titlecards_flavortext_wwise_radii_and_enemy_hp_parity() {
    // 1. Cooked cylinder radii for Chapter 2 bosses, bandits, and Claptrap.
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossBoom), 32.0);
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossBewm), 48.0);
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BossCaptainFlynt), 64.0);
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BanditMarauder), 30.0);
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::BanditPsycho), 37.53);
    assert_eq!(actor_cylinder_radius_uu(StoryActorArchetype::Claptrap), 40.0);

    // 2. Chapter 2 enemy HP uses `bl2_p1_enemy_max_health(level, mult)` instead of stand-ins.
    let mut save = CampaignSaveState::default();
    save.start_mission(MISSION_CLEANING_UP_THE_BERG, true);
    let mut doors = DoorsState::empty();
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], save, LevelTravelPortalSet::empty());

    let check_hp = |id: &str, expected: f32| {
        let a = ch2.actors.iter().find(|a| a.id == id).unwrap();
        assert!((a.max_health - expected).abs() < 1e-3, "{id} max_health expected {expected}, got {}", a.max_health);
    };
    check_hp("boom", bl2_p1_enemy_max_health(4, BOSS_BOOM_HEALTH_MULT));
    check_hp("bewm", bl2_p1_enemy_max_health(4, BOSS_BEWM_HEALTH_MULT));
    check_hp("captain_flynt", bl2_p1_enemy_max_health(5, BOSS_CAPTAIN_FLYNT_HEALTH_MULT));
    check_hp("flynt_psycho_1", bl2_p1_enemy_max_health(4, BANDIT_PSYCHO_HEALTH_MULT));
    check_hp("flynt_marauder_1", bl2_p1_enemy_max_health(4, BANDIT_MARAUDER_HEALTH_MULT));

    // 3. Sir Hammerlock one-shot title card triggers on first Liar's Berg approach (<= 1200 uu)
    //    and emits `Ak_Play_Cin_Titlecard_Hammerlock` on trigger + `*_FLAVORTEXT` at 0.301.
    let hl_pos = ch2.actor_position("sir_hammerlock").unwrap();
    let far_pos = [hl_pos[0] - 2_000.0, hl_pos[1], hl_pos[2]];
    let f_far = ch2.step(0.05, far_pos, 0.0, &mut doors);
    assert!(f_far.boss_intro_card.is_none());

    let near_hl = [hl_pos[0] - 600.0, hl_pos[1], hl_pos[2]];
    let f_hl = ch2.step(0.05, near_hl, 0.0, &mut doors);
    assert_eq!(f_hl.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_SIR_HAMMERLOCK));
    assert!(f_hl.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK), "Hammerlock titlecard trigger must emit {WWISE_CIN_TITLECARD_HAMMERLOCK}");
    // Step past `BOSS_INTRO_FLAVOR_START` (0.301 * 4.65 s ~= 1.40 s) -> emits FLAVORTEXT once.
    let f_hl_pre = ch2.step(1.0, near_hl, 0.0, &mut doors);
    assert!(!f_hl_pre.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT));
    let f_hl_flavor = ch2.step(0.55, near_hl, 0.0, &mut doors);
    assert!(f_hl_flavor.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT), "Hammerlock titlecard must emit {WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT} at 0.301");
    // Expire card and verify it does NOT re-trigger.
    let _ = ch2.step(4.0, near_hl, 0.0, &mut doors);
    let f_hl_again = ch2.step(0.1, near_hl, 0.0, &mut doors);
    assert!(f_hl_again.boss_intro_card.is_none());

    // 4. Boom & Bewm + Captain Flynt title cards emit their titlecard + FLAVORTEXT + Ep02 cues.
    let fuse_pos = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu;
    let _ = ch2.apply_weapon_damage_at(fuse_pos, 40.0, 200.0, &mut doors);
    let f_gen = ch2.step(0.05, far_pos, 0.0, &mut doors);
    assert!(f_gen.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_LIARSBERG_GEN_ON));
    assert!(f_gen.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_LIARSBERG_REAR_GATE_OPEN));

    let boom_pos = ch2.actor_position("boom").unwrap();
    let near_bb = [boom_pos[0] - 500.0, boom_pos[1], boom_pos[2]];
    let f_bb = ch2.step(0.05, near_bb, 0.0, &mut doors);
    assert_eq!(f_bb.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_BOOM_BEWM));
    assert!(f_bb.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_BOOM_BOOM));
    let f_bb_flavor = ch2.step(1.5, near_bb, 0.0, &mut doors);
    assert!(f_bb_flavor.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_BOOM_BOOM_FLAVORTEXT));

    // Defeat Boom & Bewm -> Gatefall cue + Captain Flynt titlecard + FireDeck_On + FLAVORTEXT.
    let bewm_pos = ch2.actor_position("bewm").unwrap();
    let _ = ch2.apply_weapon_damage_at(boom_pos, 60.0, 1200.0, &mut doors);
    let _ = ch2.apply_weapon_damage_at(bewm_pos, 60.0, 1200.0, &mut doors);
    let f_gatefall = ch2.step(4.0, far_pos, 0.0, &mut doors);
    assert!(f_gatefall.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_GATEFALL));

    let flynt_pos = ch2.actor_position("captain_flynt").unwrap();
    let near_flynt = [flynt_pos[0] - 500.0, flynt_pos[1], flynt_pos[2]];
    let f_flynt = ch2.step(0.05, near_flynt, 0.0, &mut doors);
    assert_eq!(f_flynt.boss_intro_card.as_ref().map(|c| c.boss_id.as_str()), Some(BOSS_ID_CAPTAIN_FLYNT));
    assert!(f_flynt.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_FLYNT));
    assert!(f_flynt.world_sfx_events.iter().any(|e| e.event_name == WWISE_SEQ_EP02_FIRE_DECK_ON));
    let f_flynt_flavor = ch2.step(1.5, near_flynt, 0.0, &mut doors);
    assert!(f_flynt_flavor.world_sfx_events.iter().any(|e| e.event_name == WWISE_CIN_TITLECARD_FLYNT_FLAVORTEXT));
}

#[test]
fn cooked_chapter2_extended_anchors_and_4800_uu_gate_binding() {
    use ow_package::testkit::{Export, PackageBuilder};

    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_io = b.add_import("Core", "Class", core_pkg, "WillowInteractiveObject");
    let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
    let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
    let cls_pt = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityPoint");
    let def_pkg = b.add_import("Core", "Package", 0, "SynCh2Ext");
    let arch_hl = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Hammerlock");
    let arch_ct = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_ClapTrap_Ep2");
    let def_boom = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Boom");
    let def_bewm = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_BoomBoom");
    let def_turret = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_CannonTurret");
    let def_flynt = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "PopDef_Flynt");
    let def_fuse = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "MO_Ep2_FuseBox");
    let def_lever = b.add_import("WillowGame", "InteractiveObjectDefinition", def_pkg, "GenericFloorLever");

    let vec_bytes = |v: [f32; 3]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };

    // Synthetic placed actors covering all 8 Chapter 2 anchor slots.
    let syn_hl = [100.0, 200.0, 10.0];
    let syn_ct = [160.0, 240.0, 12.0];
    let syn_boom = [1200.0, -300.0, 40.0];
    let syn_bewm = [1450.0, -180.0, 50.0];
    let syn_turret = [1520.0, -120.0, 85.0];
    let syn_flynt = [3100.0, 400.0, 160.0];
    let syn_fuse = [620.0, 150.0, 30.0];
    let syn_lever = [2850.0, 340.0, 95.0];

    let mut add_pawn = |name: &str, arch: i32, loc: [f32; 3]| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
        pl.extend(b.none());
        let mut exp = Export::new(cls_ai, name, pl);
        exp.archetype = arch;
        b.add_export_with(exp);
    };
    add_pawn("WillowAIPawn_HL", arch_hl, syn_hl);
    add_pawn("WillowAIPawn_CT", arch_ct, syn_ct);

    let mut add_pop = |cls: i32, name: &str, def: i32, loc: [f32; 3]| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
        pl.extend(b.object_tag("PopulationDef", def));
        pl.extend(b.none());
        b.add_export_with(Export::new(cls, name, pl));
    };
    add_pop(cls_den, "Den_Boom", def_boom, syn_boom);
    add_pop(cls_den, "Den_Bewm", def_bewm, syn_bewm);
    add_pop(cls_pt, "Point_Turret", def_turret, syn_turret);
    add_pop(cls_den, "Den_Flynt", def_flynt, syn_flynt);

    let mut add_io = |name: &str, def: i32, loc: [f32; 3]| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
        pl.extend(b.object_tag("InteractiveObjectDefinition", def));
        pl.extend(b.none());
        b.add_export_with(Export::new(cls_io, name, pl));
    };
    add_io("IO_Fuse", def_fuse, syn_fuse);
    add_io("IO_Lever", def_lever, syn_lever);

    let raw_bytes = b.build();
    let pkg = Package::from_bytes(std::path::PathBuf::from("SynCh2Ext.upk"), "SynCh2Ext".to_string(), &raw_bytes).unwrap();
    let discovered = discover_cooked_chapter2_anchors_in_packages(&[&pkg]);
    assert_eq!(discovered.hammerlock, Some(syn_hl));
    assert_eq!(discovered.claptrap_ep2, Some(syn_ct));
    assert_eq!(discovered.boom_bewm_arena, Some(syn_boom));
    assert_eq!(discovered.bewm_arena, Some(syn_bewm));
    assert_eq!(discovered.big_bertha_turret, Some(syn_turret));
    assert_eq!(discovered.captain_flynt_arena, Some(syn_flynt));
    assert_eq!(discovered.liars_berg_switch, Some(syn_fuse));
    assert_eq!(discovered.flynt_elevator_lever, Some(syn_lever));

    // Verify `with_cooked_chapter2_anchors` applies all 4 new anchors cleanly.
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter2_anchors(discovered);
    assert_eq!(ch2.actor_position("claptrap"), Some(syn_ct));
    assert_eq!(ch2.actors.iter().find(|a| a.id == "boom").unwrap().feet_pos_uu, syn_boom);
    assert_eq!(ch2.actors.iter().find(|a| a.id == "bewm").unwrap().feet_pos_uu, syn_bewm);
    assert_eq!(ch2.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().position_uu, syn_turret);
    assert_eq!(ch2.interactables().get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER).unwrap().position_uu, syn_lever);

    // Verify 4,800 uu Boom-Bewm gate bind prefers `FlyntMainGateDestroyed` / `CorrugatedGateMed`
    // over a closer generic door, and Liar's Berg gate prefers `CorrugatedGateHoles`.
    let make_door = |idx: i32, mesh: &str, center: [f32; 3]| Door {
        key: ExportKey { level: 0, export: idx },
        path: format!("SynSS.PersistentLevel.{mesh}_{idx}"),
        mesh: mesh.to_string(),
        display_name: mesh.to_string(),
        rest_affine: Affine::IDENTITY,
        local_min: [-40.0, -40.0, 0.0],
        local_max: [40.0, 40.0, 160.0],
        motion: DoorMotion::Slide {
            delta_local: [0.0, 0.0, 160.0],
        },
        travel_seconds: 0.5,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source: None,
        collision_enabled: true,
        world_min: [center[0] - 40.0, center[1] - 40.0, center[2]],
        world_max: [center[0] + 40.0, center[1] + 40.0, center[2] + 160.0],
        rest_world_min: [center[0] - 40.0, center[1] - 40.0, center[2]],
        rest_world_max: [center[0] + 40.0, center[1] + 40.0, center[2] + 160.0],
        lock_state: DoorLockState::Unlocked,
        story_tag: None,
        attachments: Vec::new(),
    };
    let d_generic_near_fuse = make_door(1, "GenericWallDoor", [syn_fuse[0] + 100.0, syn_fuse[1], syn_fuse[2]]);
    let d_liars_gate = make_door(2, "CorrugatedGateHoles", [syn_fuse[0] + 600.0, syn_fuse[1], syn_fuse[2]]);
    let d_generic_near_bb = make_door(3, "GenericSideDoor", [syn_boom[0] + 300.0, syn_boom[1], syn_boom[2]]);
    // Placed 3,600 uu from Boom (> old 2,400 uu cap, <= new 4,800 uu cap!).
    let d_bb_gate = make_door(4, "FlyntMainGateDestroyed", [syn_boom[0] + 3_600.0, syn_boom[1], syn_boom[2]]);
    let mut doors = DoorsState::from_doors(vec![ d_generic_near_fuse, d_liars_gate, d_generic_near_bb, d_bb_gate, ]);

    let _ = ch2.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert_eq!(doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).map(|d| d.mesh.as_str()), Some("CorrugatedGateHoles"), "Liar's Berg gate must prefer CorrugatedGateHoles");
    assert_eq!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).map(|d| d.mesh.as_str()), Some("FlyntMainGateDestroyed"), "Boom & Bewm gate must bind FlyntMainGateDestroyed within 4,800 uu");
}

#[test]
fn cooked_sanctuary_anchors_discover_npcs_waypoint9_and_patrol_loops() {
    use ow_package::testkit::{Export, PackageBuilder};

    let mut b = PackageBuilder::new_empty();
    let core_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_ai = b.add_import("Core", "Class", core_pkg, "WillowAIPawn");
    let cls_den = b.add_import("Core", "Class", core_pkg, "PopulationOpportunityDen");
    let cls_pt = b.add_import("Core", "Class", core_pkg, "WillowPopulationOpportunityPoint");
    let cls_wp = b.add_import("Core", "Class", core_pkg, "WillowWaypoint");
    let cls_mn = b.add_import("Core", "Class", core_pkg, "WillowAIMoveNode");
    let def_pkg = b.add_import("Core", "Package", 0, "SynSanct");

    let arch_marcus = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Marcus");
    let arch_hl = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Hammerlock");
    let arch_ct = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_ClapTrap");
    let arch_roland = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_RolandNPC");
    let arch_lilith = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_LilithNPC");
    let arch_tannis = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_TannisNPC");
    let arch_zed = b.add_import("WillowGame", "WillowAIPawn", def_pkg, "Pawn_Zed");
    let pop_scooter = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "Pop_Scooter");
    let pop_moxxi = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "Pop_Moxxi");
    let pop_earl = b.add_import("WillowGame", "PopulationDefinition", def_pkg, "CrazyEarl_BlackMarket");

    let vec_bytes = |v: [f32; 3]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };
    let rot_bytes = |yaw_units: i32| -> Vec<u8> {
        [0i32, yaw_units, 0i32]
            .iter()
            .flat_map(|c| c.to_le_bytes())
            .collect()
    };

    // Synthetic positions only (never real map coordinates).
    let p_marcus = [110.0, 220.0, 10.0];
    let p_hl = [210.0, 320.0, 10.0];
    let p_ct = [310.0, 420.0, 10.0];
    let p_roland = [410.0, 520.0, 20.0];
    let p_lilith = [510.0, 620.0, 20.0];
    let p_tannis = [610.0, 720.0, 20.0];
    let p_zed = [710.0, 820.0, 15.0];
    let p_scooter = [810.0, 920.0, 15.0];
    let p_moxxi = [910.0, 1020.0, 15.0];
    let p_earl = [1010.0, 1120.0, 15.0];
    let p_range = [115.0, 195.0, 10.0];

    let mut add_pawn = |name: &str, arch: i32, loc: [f32; 3], yaw_u: i32| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
        pl.extend(b.struct_tag("Rotation", "Rotator", &rot_bytes(yaw_u)));
        pl.extend(b.none());
        let mut exp = Export::new(cls_ai, name, pl);
        exp.archetype = arch;
        b.add_export_with(exp);
    };
    add_pawn("WillowAIPawn_Marcus", arch_marcus, p_marcus, 16384);
    add_pawn("WillowAIPawn_HL", arch_hl, p_hl, 0);
    add_pawn("WillowAIPawn_CT", arch_ct, p_ct, 32768);
    add_pawn("WillowAIPawn_Roland", arch_roland, p_roland, 0);
    add_pawn("WillowAIPawn_Lilith", arch_lilith, p_lilith, 0);
    add_pawn("WillowAIPawn_Tannis", arch_tannis, p_tannis, 0);
    add_pawn("WillowAIPawn_Zed", arch_zed, p_zed, 0);

    let mut add_pop = |cls: i32, name: &str, def: i32, loc: [f32; 3]| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
        pl.extend(b.object_tag("PopulationDef", def));
        pl.extend(b.none());
        b.add_export_with(Export::new(cls, name, pl));
    };
    add_pop(cls_den, "Den_Scooter", pop_scooter, p_scooter);
    add_pop(cls_pt, "Point_Moxxi", pop_moxxi, p_moxxi);
    add_pop(cls_pt, "Point_Earl", pop_earl, p_earl);

    // WillowWaypoint_9 Firing Range anchor.
    let mut wp_pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    wp_pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(p_range)));
    wp_pl.extend(b.none());
    b.add_export_with(Export::new(cls_wp, "WillowWaypoint_9", wp_pl));

    // 3-node closed WillowAIMoveNode patrol loop (mn1 -> mn2 -> mn3 -> mn1).
    let loop_a = [310.0, 420.0, 10.0];
    let loop_b = [410.0, 420.0, 10.0];
    let loop_c = [410.0, 520.0, 10.0];
    // Exports added so far: 7 pawns + 3 pops + 1 wp = 11 exports -> move nodes are 12, 13, 14.
    let mn1_idx = 12i32;
    let mn2_idx = 13i32;
    let mn3_idx = 14i32;
    let mut add_mn = |name: &str, loc: [f32; 3], next_idx: i32| {
        let mut pl = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        pl.extend(b.struct_tag("Location", "Vector", &vec_bytes(loc)));
        pl.extend(b.array_tag("NextNodes", 1, &next_idx.to_le_bytes()));
        pl.extend(b.none());
        b.add_export_with(Export::new(cls_mn, name, pl));
    };
    add_mn("WillowAIMoveNode_1", loop_a, mn2_idx);
    add_mn("WillowAIMoveNode_2", loop_b, mn3_idx);
    add_mn("WillowAIMoveNode_3", loop_c, mn1_idx);

    let raw_bytes = b.build();
    let pkg = Package::from_bytes(std::path::PathBuf::from("SynSanctuary.upk"), "SynSanctuary".to_string(), &raw_bytes).unwrap();
    let anchors = discover_cooked_sanctuary_anchors_in_packages(&[&pkg]);
    assert!(anchors.has_any());
    assert_eq!(anchors.npc_count(), 10);
    assert_eq!(anchors.marcus.unwrap().location_uu, p_marcus);
    assert!((anchors.marcus.unwrap().yaw_rad - std::f32::consts::FRAC_PI_2).abs() < 1e-4);
    assert_eq!(anchors.hammerlock.unwrap().location_uu, p_hl);
    assert_eq!(anchors.claptrap.unwrap().location_uu, p_ct);
    assert_eq!(anchors.roland.unwrap().location_uu, p_roland);
    assert_eq!(anchors.lilith.unwrap().location_uu, p_lilith);
    assert_eq!(anchors.tannis.unwrap().location_uu, p_tannis);
    assert_eq!(anchors.zed.unwrap().location_uu, p_zed);
    assert_eq!(anchors.scooter.unwrap().location_uu, p_scooter);
    assert_eq!(anchors.moxxi.unwrap().location_uu, p_moxxi);
    assert_eq!(anchors.crazy_earl.unwrap().location_uu, p_earl);
    assert_eq!(anchors.firing_range_anchor.unwrap().location_uu, p_range);
    assert_eq!(anchors.patrol_loops.len(), 1);
    assert_eq!(anchors.patrol_loops[0], vec![loop_a, loop_b, loop_c]);

    // Without cooked anchors, Sanctuary preserves the existing plaza fallback.
    let fallback_ctrl = EarlyCampaignController::for_map("Sanctuary_P", [0.0, 0.0, 0.0], CampaignSaveState::default(), LevelTravelPortalSet::empty());
    assert_ne!(fallback_ctrl.actor_position("marcus"), Some(p_marcus));

    // With cooked anchors, Sanctuary places NPCs at cooked poses and patrols at ~94.5 uu/s.
    let mut ctrl = fallback_ctrl.with_cooked_sanctuary_anchors(anchors.clone());
    assert_eq!(ctrl.cooked_sanctuary_anchors(), &anchors);
    assert_eq!(ctrl.actor_position("marcus"), Some(p_marcus));
    assert_eq!(ctrl.actor_position("scooter"), Some(p_scooter));
    assert_eq!(ctrl.actor_position("sir_hammerlock"), Some(p_hl));
    assert_eq!(ctrl.actor_position("claptrap"), Some(p_ct));

    // Step 0.5 s far from player: Claptrap advances along patrol loop at ~94.5 uu/s (~47.25 uu).
    let mut doors = DoorsState::empty();
    let _ = ctrl.step(0.5, [5000.0, 5000.0, 0.0], 0.0, &mut doors);
    let ct_after = ctrl.actor_position("claptrap").unwrap();
    let moved = sqrt_f64(dist_sq_f64(p_ct, ct_after).unwrap());
    assert!((moved - 0.5 * SANCTUARY_AMBIENT_PATROL_SPEED_UU_PER_SEC).abs() < 2.0, "Sanctuary patrol should move at ~94.5 uu/s (~47.25 uu in 0.5 s), moved {moved}");
}

#[test]
fn move_node_typer_decodes_struct_next_nodes_and_rejects_long_shortcuts() {
    use ow_package::testkit::{Export, PackageBuilder};

    let mut b = PackageBuilder::new_empty();
    let wg_pkg = b.add_import("Core", "Package", 0, "WillowGame");
    let cls_move = b.add_import("Core", "Class", wg_pkg, "WillowAIMoveNode");
    let vec_bytes = |v: [f32; 3]| -> Vec<u8> {
        v.iter().flat_map(|c| c.to_le_bytes()).collect()
    };
    let make_link_elem = |builder: &mut PackageBuilder, next_ref: i32| -> Vec<u8> {
        let mut elem = Vec::new();
        elem.extend(builder.object_tag("NextNode", next_ref));
        elem.extend(builder.float_tag("Weight", 1.0));
        elem.extend(builder.none());
        elem
    };

    // Dense 9-node curved ground road spanning ~11,560 uu end-to-end (`<= 1,700 uu` per hop),
    // PLUS a bogus 11,560 uu `PreviousNodes` catch-up shortcut straight from N0 -> N8!
    let pts: [[f32; 3]; 9] = [
        [0.0, 0.0, 100.0],
        [1_450.0, 500.0, 80.0],
        [2_900.0, 950.0, 75.0],
        [4_350.0, 1_150.0, 70.0],
        [5_800.0, 1_150.0, 80.0],
        [7_250.0, 950.0, 95.0],
        [8_700.0, 650.0, 105.0],
        [10_150.0, 320.0, 115.0],
        [11_560.0, 0.0, 120.0],
    ];
    // Pre-allocate export indices cleanly (1-based exports in reverse order so NextNode refs exist).
    // Build N8 first (tail), then N7..N0 pointing forward via `NextNodes` struct array, and
    // add a long `PreviousNodes` shortcut from N0 on N8!
    let n0_ref_expected: i32 = 9;
    let mut refs: Vec<i32> = Vec::with_capacity(pts.len());
    // Add N8 (index 8) first -> export 1, with PreviousNodes = [N0 (export 9)]!
    {
        let mut body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        body.extend(b.struct_tag("Location", "Vector", &vec_bytes(pts[8])));
        body.extend(b.array_tag("PreviousNodes", 1, &n0_ref_expected.to_le_bytes()));
        body.extend(b.none());
        refs.push(b.add_export_with(Export::new(cls_move, "WillowAIMoveNode_8", body)));
    }
    for i in (0..8).rev() {
        let next_ref = *refs.last().unwrap();
        let link_elem = make_link_elem(&mut b, next_ref);
        let mut body = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        body.extend(b.struct_tag("Location", "Vector", &vec_bytes(pts[i])));
        body.extend(b.array_tag("NextNodes", 1, &link_elem));
        body.extend(b.none());
        refs.push(b.add_export_with(Export::new(
            cls_move,
            &format!("WillowAIMoveNode_{i}"),
            body,
        )));
    }
    assert_eq!(*refs.last().unwrap(), n0_ref_expected);
    let _ = pts.len();

    let bytes = b.build();
    let pkg = Package::from_bytes(std::path::PathBuf::from("SynthStructNextNodes.upk"), "SynthStructNextNodes".to_string(), &bytes).expect("load synthetic NextNodes package");
    let anchors = discover_cooked_chapter1_anchors_in_packages(&[&pkg]);
    let nodes = anchors.move_nodes_slice();
    assert_eq!(nodes.len(), 9);
    let forward_links: usize = nodes.iter().map(|n| n.next_indices_slice().len()).sum();
    assert_eq!(forward_links, 8, "all 8 AIMoveNodeLink NextNodes struct elements must decode cleanly");

    let path = reconstruct_move_node_path(nodes, [0.0, 0.0, 100.0], [11_560.0, 0.0, 120.0]);
    assert!(path.len() >= 8, "reconstruct_move_node_path must reject 11,560 uu shortcut and follow dense road, got {:?}", path);
    let mut prev = [0.0_f32, 0.0, 100.0];
    for &wp in &path {
        let dx = f64::from(wp[0]) - f64::from(prev[0]);
        let dy = f64::from(wp[1]) - f64::from(prev[1]);
        let hop = sqrt_f64(dx * dx + dy * dy);
        assert!(hop <= MAX_LINK_HOP_DIST_UU + 1.0, "every hop must stay <= {MAX_LINK_HOP_DIST_UU} uu (got {hop:?} uu from {prev:?} to {wp:?})");
        prev = wp;
    }
    assert!(path.iter().any(|p| p[1] >= 1_000.0), "path must follow curved grounded road (Y >= 1000) instead of straight chord");

    // Verify `sync_actor_grounded_z` updates Claptrap's live feet Z and ignores non-finite Z.
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 100.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    assert!(ctrl.sync_actor_grounded_z("claptrap", 72.5));
    assert_eq!(ctrl.actor_position("claptrap").unwrap()[2], 72.5);
    assert!(!ctrl.sync_actor_grounded_z("claptrap", f32::NAN));
    assert_eq!(ctrl.actor_position("claptrap").unwrap()[2], 72.5);
}

#[test]
fn opening_cinematic_two_act_locks_fade_and_hud_boot() {
    let origin = [0.0, 0.0, 100.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    let mut skipped = ctrl.clone();

    // Start of Act 1 (`t = 0.0`): full movement & look lock, white fade alpha == 1.0, HUD hidden.
    assert_eq!(ctrl.opening_phase(), OpeningCinematicPhase::Act1SnowWake { elapsed_sec: 0.0 });
    assert!((ctrl.fade_from_white_alpha() - 1.0).abs() < 1e-5);
    assert!(ctrl.is_opening_movement_locked());
    assert!(ctrl.is_opening_look_locked());
    assert!(!ctrl.is_hud_booted());

    // Mid white fade (`t = 2.5 s`): alpha == 0.5; Claptrap plays `IntroDig` synced to elapsed.
    let f_mid_fade = ctrl.step(2.5, origin, 0.0, &mut doors);
    assert!((ctrl.fade_from_white_alpha() - 0.5).abs() < 1e-3);
    let ct = f_mid_fade.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct.anim_role, StoryAnimRole::IntroDig);
    assert!((ct.anim_time_sec - 2.5).abs() < 1e-3);

    // Advance through Act 1 in 0.5 s increments; collect audio & dialog events.
    let mut act1_sfx: Vec<&'static str> = Vec::new();
    let mut act1_vo: Vec<String> = Vec::new();
    let mut look_unlocked_before_act2 = false;
    for _ in 0..56 {
        let f = ctrl.step(0.5, origin, 0.0, &mut doors);
        for s in &f.world_sfx_events {
            act1_sfx.push(s.event_name);
        }
        for d in &f.dialog_requests {
            if let Some(ev) = &d.event_name {
                act1_vo.push(ev.clone());
            }
        }
        if matches!(
            ctrl.opening_phase(),
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec } if elapsed_sec >= OPENING_ACT1_LOOK_UNLOCK_SEC
        ) {
            assert!(!ctrl.is_opening_look_locked(), "look must unlock at 27.40 s in Act 1");
            assert!(ctrl.is_opening_movement_locked(), "movement must remain locked at 27.40 s");
            assert!(!ctrl.is_hud_booted(), "HUD must stay hidden throughout Act 1");
            look_unlocked_before_act2 = true;
        }
    }
    assert!(look_unlocked_before_act2);
    assert_eq!(ctrl.fade_from_white_alpha(), 0.0);
    for expected_sfx in [
        AK_PLAYER_HAND_SNOW_01,
        AK_PLAYER_HAND_SNOW_02,
        AK_PLAYER_SNOW_RISE,
    ] {
        assert!(act1_sfx.contains(&expected_sfx), "Act 1 must emit {expected_sfx}, saw {act1_sfx:?}");
    }
    assert!(act1_vo.iter().any(|v| v == VO_EP1_INTRO_ALIVE));

    // Now in Act 2 (`Act2WelcomeEcho`, ~0.43 s in): look unlocked, movement STILL locked,
    // Claptrap plays `IntroSpeech`, HUD still hidden until `t = 14.8 s`.
    assert!(matches!(ctrl.opening_phase(), OpeningCinematicPhase::Act2WelcomeEcho { .. }));
    assert!(!ctrl.is_opening_look_locked());
    assert!(ctrl.is_opening_movement_locked());
    assert!(!ctrl.is_hud_booted());
    let f_act2_start = ctrl.step(0.5, origin, 0.0, &mut doors);
    let ct2 = f_act2_start.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct2.anim_role, StoryAnimRole::IntroSpeech);

    // Step through ECHO handover (`14.80 s`) until Act 2 completes (`27.1857 s`); `Pickup_Echo`
    // foley now comes from cooked `AnimNotify_AkEvent` rather than a hardcoded Act 2 stand-in.
    let mut saw_hud_boot_mid_act2 = false;
    for _ in 0..60 {
        let f = ctrl.step(0.5, origin, 0.0, &mut doors);
        if f.hud_bootup
            .is_some_and(|b| b.active && b.module == HudBootupModule::Health)
        {
            saw_hud_boot_mid_act2 = true;
        }
        if ctrl.opening_phase() == OpeningCinematicPhase::Complete {
            break;
        }
    }
    assert!(saw_hud_boot_mid_act2, "Act 2 must boot HUD (`health`) at 14.8 s");
    assert!(ctrl.is_hud_booted());
    assert_eq!(ctrl.opening_phase(), OpeningCinematicPhase::Complete);
    assert!(!ctrl.is_opening_movement_locked());
    assert!(!ctrl.is_opening_look_locked());

    // `skip_opening_cinematic` jumps straight to Complete, boots HUD, and unlocks movement.
    skipped.skip_opening_cinematic();
    assert_eq!(skipped.opening_phase(), OpeningCinematicPhase::Complete);
    assert!(skipped.is_hud_booted());
    assert!(!skipped.is_opening_movement_locked());
    assert!(!skipped.is_opening_look_locked());
    assert_eq!(skipped.fade_from_white_alpha(), 0.0);
}

#[test]
fn front_door_stays_locked_until_claptrap_arrives_and_opens_it() {
    let make_door = |export: i32, path: &str, mesh: &str, center: [f32; 3]| -> Door {
        let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
        d.key = ExportKey { level: 0, export };
        d.path = path.to_string();
        d.mesh = mesh.to_string();
        d.display_name = mesh.to_string();
        d.story_tag = None;
        d.collision_source = Some(export as u32);
        d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
        d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
        d.world_min = d.rest_world_min;
        d.world_max = d.rest_world_max;
        d
    };

    let origin = [0.0, 0.0, 0.0];
    let front_pos = [900.0, 0.0, 0.0];
    let cab_pos = [1_500.0, 0.0, 0.0];
    let anchors = CookedChapter1Anchors {
        pistol_cabinet: Some(cab_pos),
        ..CookedChapter1Anchors::default()
    };
    let mut doors = DoorsState::from_doors(vec![make_door(15, "Glacial_P.InterpActor_15", "BanditDoorVar2Door", front_pos)]);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    // On map load, Front Door (`DOOR_TAG_GLACIAL_FRONT_DOOR`) MUST be LOCKED.
    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).expect("front door bound").is_locked(), "Front Door must start locked so player cannot bypass Claptrap");

    // Even if the player walks ahead to Front Door before Claptrap arrives, it stays LOCKED.
    ctrl.skip_opening_cinematic();
    let _ = ctrl.step(0.05, [front_pos[0] - 80.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(), "Front Door must remain locked before Claptrap arrives");

    // Escort Claptrap to Front Door; when Claptrap arrives & player is within rendezvous range,
    // Claptrap plays `DoorEnter` (`3.51 s`), emits Beam_Start/End + Door_Open_Metal_Big, and
    // unlocks + opens Front Door at `t >= 3.20 s`!
    let mut saw_door_enter = false;
    let mut saw_beam_start = false;
    let mut saw_beam_end = false;
    let mut saw_door_open_sfx = false;
    for _ in 0..100 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        if f.actors
            .iter()
            .any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::DoorEnter)
        {
            saw_door_enter = true;
        }
        for s in &f.world_sfx_events {
            if s.event_name == AK_OBJ_ID_BEAM_START {
                saw_beam_start = true;
            }
            if s.event_name == AK_OBJ_ID_BEAM_END {
                saw_beam_end = true;
            }
            if s.event_name == METAL_GATE_OPEN_SFX {
                saw_door_open_sfx = true;
            }
        }
    }
    assert!(saw_door_enter, "Claptrap must play StoryAnimRole::DoorEnter at Front Door");
    assert!(saw_beam_start && saw_beam_end && saw_door_open_sfx);
    let front = doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap();
    assert!(!front.is_locked(), "Front Door must unlock after Claptrap's scan");
    assert!(front.phase.is_open_or_opening(), "Front Door must open after Claptrap's scan");
}

#[test]
fn eye_rip_happens_before_cabinet_and_cabinet_completes_my_first_gun_with_reward() {
    let make_door = |export: i32, path: &str, mesh: &str, center: [f32; 3]| -> Door {
        let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
        d.key = ExportKey { level: 0, export };
        d.path = path.to_string();
        d.mesh = mesh.to_string();
        d.display_name = mesh.to_string();
        d.story_tag = None;
        d.collision_source = Some(export as u32);
        d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
        d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
        d.world_min = d.rest_world_min;
        d.world_max = d.rest_world_max;
        d
    };

    let origin = [0.0, 0.0, 0.0];
    let front_pos = [500.0, 0.0, 0.0];
    let cab_pos = [850.0, 0.0, 0.0];
    let sw_pos = [900.0, 520.0, 0.0];
    let doggy_pos = [1_050.0, 0.0, 0.0];
    let courtyard_pos = [1_200.0, 0.0, 0.0];
    let back_exit_pos = [1_400.0, 0.0, 0.0];
    let kd_pos = [3_600.0, 0.0, 0.0];
    let barge_pos = [4_200.0, 0.0, 0.0];

    let anchors = CookedChapter1Anchors {
        pistol_cabinet: Some(cab_pos),
        power_switch: Some(sw_pos),
        knuckle_dragger: Some(kd_pos),
        ..CookedChapter1Anchors::default()
    };
    let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "LevelTravelStation_1",
        "Travel to Southern Shelf",
        "Glacial_P",
        "SouthernShelf_P",
        "SouthernShelfFromGlacial",
        barge_pos,
        320.0,
        true,
        Some(FLAG_CLAPTRAP_EYE_RETURNED.to_string()),
    )]);
    let mut doors = DoorsState::from_doors(vec![
        make_door(15, "Glacial_P.InterpActor_15", "BanditDoorVar2Door", front_pos),
        make_door(11, "Glacial_P.InterpActor_11", "DoggyDoor", doggy_pos),
        make_door(25, "Glacial_P.InterpActor_25", "FlyntMainGate", courtyard_pos),
        make_door(18, "Glacial_P.InterpActor_18", "BanditDoorVar2Door", back_exit_pos),
        make_door(131, "Glacial_P.BargeDoor", "DropshipDoorFront", barge_pos),
    ]);

    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), portals).with_cooked_chapter1_anchors(anchors);

    // 1. Cabinet & power switch MUST start disabled/unusable BEFORE Eye-Rip completes!
    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(!ctrl.is_pistol_cabinet_unlocked());
    assert!(ctrl.interact([cab_pos[0] - 40.0, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).is_none(), "Ep1_WeaponLocker must be disabled before Eye-Rip ambush completes");
    assert!(ctrl.interact([sw_pos[0] - 40.0, sw_pos[1], 0.0], [1.0, 0.0, 0.0], &mut doors).is_none(), "Power switch must be disabled before Eye-Rip ambush completes");

    // 2. Skip opening, escort Claptrap through Front Door into shelter stage -> Eye-Rip starts!
    ctrl.skip_opening_cinematic();
    let mut triggered_eye_rip = false;
    for _ in 0..140 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
        if ctrl.active_eye_rip_cutscene().is_some() {
            triggered_eye_rip = true;
            break;
        }
    }
    assert!(triggered_eye_rip, "EyeRipAmbush must trigger when Claptrap & player enter shelter");
    assert!(!ctrl.is_claptrap_blinded(), "Claptrap is not yet blinded at t = 0.0 s of Eye-Rip");
    assert!(!ctrl.is_pistol_cabinet_unlocked(), "cabinet stays locked during Eye-Rip");

    // 3. Step through 12.0 s Eye-Rip: verify synced EyeRip/EyeRipVictim roles (using dedicated
    //    non-combat prop `"eye_rip_knuckle_dragger_prop"`, NEVER live combat `"knuckle_dragger"`),
    //    Eye_Stolen SFX at 0.515 s, ToggleEyeOff blinding Claptrap at 8.20 s, and cabinet unlock at 12.0 s!
    let mut saw_eye_stolen_sfx = false;
    let mut saw_synced_roles = false;
    let mut blinded_after_8_2 = false;
    for _ in 0..130 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
        if f.world_sfx_events
            .iter()
            .any(|s| s.event_name == CLAPTRAP_EYE_STOLEN_SFX)
        {
            saw_eye_stolen_sfx = true;
        }
        if ctrl.active_eye_rip_cutscene().is_some() {
            assert!(!f.actors.iter().any(|a| a.id == "knuckle_dragger"), "live combat boss knuckle_dragger must stay hidden during EyeRipAmbush");
        }
        let has_ct_victim = f.actors.iter().any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::EyeRipVictim && a.matinee_driven);
        let has_kd_rip = f.actors.iter().any(|a| {
            a.id == "eye_rip_knuckle_dragger_prop"
                && a.anim_role == StoryAnimRole::EyeRip
                && !a.hostile
                && !a.is_boss
                && a.suppress_boss_bar
                && a.matinee_driven
        });
        if has_ct_victim && has_kd_rip {
            saw_synced_roles = true;
        }
        if let Some(cs) = ctrl.active_eye_rip_cutscene() {
            if cs.elapsed_sec < EYE_RIP_TOGGLE_EYE_OFF_SEC {
                assert!(!ctrl.is_claptrap_blinded());
            } else {
                assert!(cs.eye_toggled_off && ctrl.is_claptrap_blinded());
                blinded_after_8_2 = true;
            }
        }
    }
    assert!(saw_eye_stolen_sfx, "Eye-Rip must emit Ak_Play_Cin_Claptrap_Eye_Stolen");
    assert!(saw_synced_roles, "Eye-Rip must drive Claptrap EyeRipVictim + KD prop EyeRip in sync");
    assert!(blinded_after_8_2, "ToggleEyeOff at 8.20 s must blind Claptrap");
    assert!(ctrl.active_eye_rip_cutscene().is_none(), "Eye-Rip finishes at 12.0 s");
    assert!(ctrl.is_pistol_cabinet_unlocked(), "cabinet must unlock once Eye-Rip finishes");
    // Immediately after Eye-Rip (and on blinded save reload), Claptrap stays in BlindIdle.
    assert_eq!(ctrl.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::BlindIdle);
    let rel = EarlyCampaignController::for_map("Glacial_P", origin, ctrl.save_state().clone(), LevelTravelPortalSet::empty());
    assert_eq!(rel.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::BlindIdle);

    // 4. Open cabinet -> completes `MY FIRST GUN` with MissionFanfareKind::Completed + XP + Cash
    //    + Starter Pistol, and starts `BLINDSIDED`!
    let _ = ctrl.interact([cab_pos[0] - 40.0, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).expect("open unlocked cabinet step 1");
    let cab_out = ctrl.interact([cab_pos[0] - 40.0, 0.0, 0.0], [1.0, 0.0, 0.0], &mut doors).expect("loot unlocked cabinet step 2");
    assert!(cab_out.grant_starter_pistol);
    assert_eq!(cab_out.xp_reward, MY_FIRST_GUN_REWARD_XP);
    assert_eq!(cab_out.cash_reward, MY_FIRST_GUN_REWARD_CASH);
    assert_eq!(ctrl.save_state().mission_status(MISSION_MY_FIRST_GUN), MissionSaveStatus::Completed);
    assert_eq!(ctrl.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Active);
    let f_cab = ctrl.step(0.05, cab_pos, 0.0, &mut doors);
    assert_eq!(f_cab.mission_fanfare.as_ref().map(|m| m.kind), Some(MissionFanfareKind::Completed));
    assert_eq!(f_cab.mission_tracker.as_ref().map(|t| t.mission.as_str()), Some("BLINDSIDED"));

    // 5. Blind Claptrap uses `BlindMove` / `BlindIdle` and unlocks Doggy Door, Courtyard Gate,
    //    and Rear Exit (`DOOR_TAG_GLACIAL_EXIT_DOOR`) WITHOUT touching `GenericButton`!
    let mut saw_blind_move = false;
    for _ in 0..140 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let f = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
        if f.actors
            .iter()
            .any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::BlindMove)
        {
            saw_blind_move = true;
        }
    }
    assert!(saw_blind_move, "Blinded Claptrap must walk using StoryAnimRole::BlindMove");
    for tag in [
        DOOR_TAG_GLACIAL_DOGGY_DOOR,
        DOOR_TAG_GLACIAL_COURTYARD_GATE,
        DOOR_TAG_GLACIAL_EXIT_DOOR,
    ] {
        let d = doors.door_by_tag(tag).unwrap();
        assert!(!d.is_locked() && d.phase.is_open_or_opening(), "Blind Claptrap must open {tag}");
    }

    // 6. Approach Knuckle Dragger in Frostbite Crevasse -> Arena Boss Card triggers WITHOUT
    //    replaying `CLAPTRAP_EYE_STOLEN_SFX` and uses `StoryAnimRole::TitleCard` (`Shot_1`).
    let kd_live_pos = ctrl.actor_position("knuckle_dragger").expect("KD live in crevasse");
    let f_arena = ctrl.step(0.05, [kd_live_pos[0] - 300.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(f_arena.boss_intro_card.is_some());
    assert!(!f_arena.world_sfx_events.iter().any(|s| s.event_name == CLAPTRAP_EYE_STOLEN_SFX), "Arena boss card must NOT replay Eye_Stolen SFX");
    assert!(f_arena.actors.iter().any(|a| a.id == "knuckle_dragger" && a.anim_role == StoryAnimRole::TitleCard));

    // 7. Defeat Knuckle Dragger -> pick up `ID_ClaptrapsEye` -> tracker advances to
    //    "Return Claptrap's eye" -> returning eye to Claptrap unblinds him, completes
    //    `BLINDSIDED` with reward, and unlocks the Barge exit!
    let _ = ctrl.apply_weapon_damage_at(kd_live_pos, 120.0, 9_999.0, &mut doors);
    let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("eye dropped").position_uu;
    let _ = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up eye");
    let f_has_eye = ctrl.step(0.05, eye_pos, 0.0, &mut doors);
    assert_eq!(f_has_eye.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Return Claptrap's eye"));
    assert!(ctrl.is_claptrap_blinded(), "Claptrap stays blind until eye is returned");
    assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked(), "Barge exit stays locked until eye is returned to Claptrap");

    let ct_pos = ctrl.actor_position("claptrap").unwrap();
    let ret_out = ctrl.interact([ct_pos[0] - 40.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("return eye to Claptrap");
    assert!(ret_out.xp_reward > 0 && ret_out.cash_reward > 0);
    assert!(!ctrl.is_claptrap_blinded(), "Beat 11 Eye Return clears claptrap_is_blind immediately");
    assert_eq!(ctrl.save_state().mission_status(MISSION_BLINDSIDED), MissionSaveStatus::Completed);
    // Gate stays locked until Claptrap completes his scripted Hyperion Barge Gate hacking beat!
    assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked());
    for _ in 0..90 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
    }
    assert!(!doors.door_by_tag("windshear_exit_gate").unwrap().is_locked());
}

#[test]
fn claptrap_grounded_z_snap_pops_elevated_waypoint_without_oscillation() {
    let mut doors = DoorsState::default();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", [0.0, 0.0, 0.0], CampaignSaveState::new_game_opening(), LevelTravelPortalSet::default());
    ctrl.skip_opening_cinematic();
    // Model PlayWorld's exact `snap_story_actor_feet_z_with_recovery` probe bounds against a
    // flat floor at `z = 0.0`: primary `[feet_z - 140, feet_z + 90]`, recovery `[feet_z - 480, feet_z + 40]`.
    let snap_floor_z = |feet_z: f32| -> f32 {
        let floor = 0.0_f32;
        let in_primary = floor >= feet_z - 140.0 && floor <= feet_z + 90.0;
        let in_recovery = floor >= feet_z - 480.0 && floor <= feet_z + 40.0;
        if in_primary || in_recovery { floor } else { feet_z }
    };
    // Cover BOTH elevated (`+480 uu`) AND sunken (`-350 uu`) waypoints in sequence.
    if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.feet_pos_uu = [0.0, 0.0, 0.0];
        ct.move_waypoints_uu.clear();
        ct.move_waypoints_uu.push_back([120.0, 0.0, 480.0]);
        ct.move_waypoints_uu.push_back([240.0, 0.0, -350.0]);
        ct.move_waypoints_uu.push_back([360.0, 0.0, 0.0]);
    }
    for step_idx in 0..60 {
        let ct_x = ctrl.actor_position("claptrap").unwrap()[0];
        let _ = ctrl.step(0.1, [ct_x, 0.0, 0.0], 0.0, &mut doors);
        // Assert grounded Z BEFORE `sync_actor_grounded_z` stays strictly inside primary probe bounds!
        let z_before_snap = ctrl.actor_position("claptrap").unwrap()[2];
        assert!(z_before_snap.abs() <= 45.0, "step {step_idx}: Claptrap Z drifted outside safe ±45 uu window before ground snap: z={z_before_snap:?}");
        let snapped = snap_floor_z(z_before_snap);
        assert!(snapped.abs() <= 1e-3, "step {step_idx}: probe-bounded snap missed floor z=0.0 from z_before_snap={z_before_snap:?}");
        let _ = ctrl.sync_actor_grounded_z("claptrap", snapped);
    }
    let ct = ctrl.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert!(ct.move_waypoints_uu.is_empty(), "Claptrap must pop both +480 uu and -350 uu waypoints without Z-snap oscillation; remaining={:?}", ct.move_waypoints_uu);
    assert!(ct.feet_pos_uu[0] >= 350.0 && ct.feet_pos_uu[2].abs() <= 1e-3, "Claptrap must reach/pass grounded target; pos={:?}", ct.feet_pos_uu);
}

fn make_synthetic_front_door(center: [f32; 3]) -> Door {
    let mut d = make_synthetic_locked_door("BanditDoorVar2Door", DoorLockState::Unlocked);
    d.key = ExportKey {
        level: 0,
        export: 15,
    };
    d.path = "Synthetic_Glacial.InterpActor_15".to_string();
    d.mesh = "BanditDoorVar2Door".to_string();
    d.display_name = "BanditDoorVar2Door".to_string();
    d.story_tag = None;
    d.collision_source = Some(15);
    d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
    d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
    d.world_min = d.rest_world_min;
    d.world_max = d.rest_world_max;
    d
}

fn synthetic_rendezvous_anchors() -> (CookedChapter1Anchors, [f32; 3], [f32; 3], [f32; 3], [f32; 3]) {
    // Pure synthetic geometry (zero real map coordinates).
    let signpost_pos = [1_200.0, 0.0, 0.0];
    let front_door_pos = [2_000.0, 0.0, 0.0];
    let front_wait_pos = [1_920.0, 0.0, 0.0];
    let front_action_pos = [1_970.0, 0.0, 0.0];
    let shelter_wait_pos = [2_800.0, 0.0, 0.0];
    let shelter_action_pos = [2_840.0, 0.0, 0.0];
    let cab_pos = [3_400.0, 0.0, 0.0];

    let mut gates = [None; Chapter1RendezvousRole::COUNT];
    gates[Chapter1RendezvousRole::Signpost.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::Signpost,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: signpost_pos,
            radius_uu: 300.0,
            half_height_uu: 200.0,
        },
        secondary_trigger: Some(CookedTriggerShape::Cylinder {
            center_uu: [signpost_pos[0] + 120.0, 0.0, 0.0],
            radius_uu: 360.0,
            half_height_uu: 200.0,
        }),
        claptrap_wait_node_uu: signpost_pos,
        claptrap_action_node_uu: None,
    });
    gates[Chapter1RendezvousRole::FrontDoor.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::FrontDoor,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: front_wait_pos,
            radius_uu: 260.0,
            half_height_uu: 200.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: front_wait_pos,
        claptrap_action_node_uu: Some(front_action_pos),
    });
    gates[Chapter1RendezvousRole::ShelterStage.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::ShelterStage,
        trigger: CookedTriggerShape::Cylinder {
            center_uu: shelter_wait_pos,
            radius_uu: 280.0,
            half_height_uu: 40.0,
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: shelter_wait_pos,
        claptrap_action_node_uu: Some(shelter_action_pos),
    });
    let anchors = CookedChapter1Anchors {
        pistol_cabinet: Some(cab_pos),
        rendezvous_gates: gates,
        ..CookedChapter1Anchors::default()
    };
    (anchors, signpost_pos, front_door_pos, shelter_wait_pos, cab_pos)
}

#[test]
fn follow_claptrap_does_not_complete_on_proximity_or_talk_mid_road() {
    let origin = [0.0, 0.0, 0.0];
    let (anchors, _, front_door_pos, _, _) = synthetic_rendezvous_anchors();
    let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    // Complete Act 1 + Act 2 opening naturally (~60 s).
    for _ in 0..120 {
        let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
    }
    assert_eq!(ctrl.opening_phase(), OpeningCinematicPhase::Complete);

    // Walk player directly onto Claptrap (`0 uu` distance) mid-road and press `[E]`:
    // `[E] TALK` must be suppressed during `"Follow Claptrap"` escort AND `follow_claptrap`
    // must remain incomplete!
    let ct_mid = ctrl.actor_position("claptrap").expect("claptrap present");
    let f_prox = ctrl.step(0.05, ct_mid, 0.0, &mut doors);
    assert!(f_prox.interact_prompt.is_none(), "Claptrap must not emit [E] TALK prompt during Follow Claptrap escort");
    assert!(ctrl.interact(ct_mid, [1.0, 0.0, 0.0], &mut doors).is_none(), "pressing [E] on Claptrap mid-road during escort must return None");
    let f_after_talk = ctrl.step(0.05, ct_mid, 0.0, &mut doors);

    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "catching up to or talking to Claptrap mid-road MUST NOT complete follow_claptrap");
    for f in [&f_prox, &f_after_talk] {
        assert!(f.mission_fanfare.as_ref().is_none_or(|m| m.kind != MissionFanfareKind::ObjectiveComplete), "mid-road proximity/talk MUST NOT emit ObjectiveComplete fanfare");
        assert_eq!(f.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Follow Claptrap"), "mission tracker must remain Follow Claptrap mid-road");
    }
    assert!(!ctrl.is_pistol_cabinet_unlocked());
}

#[test]
fn claptrap_waits_at_each_cooked_rendezvous_until_player_enters_trigger_volume() {
    let origin = [0.0, 0.0, 0.0];
    let (anchors, signpost_pos, front_door_pos, shelter_wait_pos, _) = synthetic_rendezvous_anchors();
    let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    ctrl.skip_opening_cinematic();

    // 1. Walk along behind Claptrap (outside Signpost trigger) so he clears the 1,100 uu
    //    mid-snowfield leash and reaches the Signpost wait node, then verify he waits there!
    let outside_sign = [signpost_pos[0] - 420.0, 0.0, 0.0];
    let mut last_sign_frame = ctrl.step(0.1, outside_sign, 0.0, &mut doors);
    for _ in 0..80 {
        last_sign_frame = ctrl.step(0.1, outside_sign, 0.0, &mut doors);
    }
    let ct_at_sign = last_sign_frame.actors.iter().find(|a| a.id == "claptrap").expect("claptrap present");
    assert!(xy_dist_sq(ct_at_sign.feet_pos_uu, signpost_pos).is_some_and(|d2| d2 <= 25.0 * 25.0), "Claptrap must reach Signpost wait node when player stays outside Signpost trigger");
    assert_eq!(ct_at_sign.anim_role, StoryAnimRole::Wave, "Claptrap must stop and Wave while waiting at Signpost");
    assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::Signpost);

    // Stay outside Signpost radius (`R + 50 uu`, plus player capsule `34 uu` -> `R + 100 uu`):
    // Claptrap must KEEP waiting!
    for _ in 0..10 {
        let _ = ctrl.step(0.1, outside_sign, 0.0, &mut doors);
    }
    assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::Signpost, "player outside Signpost cylinder must not advance Claptrap");

    // Move player INSIDE Signpost cylinder -> fires `Ep1_YouMadeIt` and resumes toward FrontDoor!
    let f_sign_enter = ctrl.step(0.1, [signpost_pos[0] - 100.0, 0.0, 0.0], 0.0, &mut doors);
    assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::FrontDoor);
    assert!(f_sign_enter.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_YOU_MADE_IT)), "Signpost rendezvous must fire Ep1_YouMadeIt VO");
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

    // 2. Step Claptrap to FrontDoor wait node while player lingers outside FrontDoor trigger.
    let outside_front = [front_door_pos[0] - 500.0, 0.0, 0.0];
    let mut last_front_frame = ctrl.step(0.1, outside_front, 0.0, &mut doors);
    for _ in 0..60 {
        last_front_frame = ctrl.step(0.1, outside_front, 0.0, &mut doors);
    }
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(), "Front Door must stay LOCKED while player is outside FrontDoor cylinder");
    assert_eq!(
        last_front_frame
            .actors
            .iter()
            .find(|a| a.id == "claptrap")
            .unwrap()
            .anim_role,
        StoryAnimRole::Wave,
        "Claptrap must wait and Wave at FrontDoor until player enters trigger"
    );

    // Player enters FrontDoor trigger -> Claptrap steps to action node, plays `DoorEnter`
    // (`3.51 s`), unlocks/opens Front Door, and walks to ShelterStage once door opens >= 0.85!
    let inside_front = [front_door_pos[0] - 120.0, 0.0, 0.0];
    let mut saw_door_enter = false;
    for _ in 0..80 {
        let f = ctrl.step(0.1, inside_front, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, inside_front);
        if f.actors
            .iter()
            .any(|a| a.id == "claptrap" && a.anim_role == StoryAnimRole::DoorEnter)
        {
            saw_door_enter = true;
        }
    }
    assert!(saw_door_enter, "FrontDoor rendezvous must play DoorEnter scan");
    let front = doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap();
    assert!(!front.is_locked() && front.phase.is_open_or_opening());
    assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::ShelterStage);
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

    // 3. Step Claptrap to ShelterStage wait node while player stays outside ShelterStage trigger.
    let outside_shelter = [shelter_wait_pos[0] - 500.0, 0.0, 0.0];
    for _ in 0..80 {
        let _ = ctrl.step(0.1, outside_shelter, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, outside_shelter);
    }
    assert!(ctrl.active_eye_rip_cutscene().is_none(), "Eye-Rip must NOT start while player is outside ShelterStage cylinder");
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    assert!(!ctrl.is_pistol_cabinet_unlocked());

    // Player enters ShelterStage cylinder -> Claptrap steps to action node & starts Eye-Rip!
    let inside_shelter = [shelter_wait_pos[0] - 50.0, 0.0, 0.0];
    for _ in 0..20 {
        let _ = ctrl.step(0.1, inside_shelter, 0.0, &mut doors);
        if ctrl.active_eye_rip_cutscene().is_some() {
            break;
        }
    }
    assert!(ctrl.active_eye_rip_cutscene().is_some(), "Eye-Rip must trigger once player enters ShelterStage trigger");
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"), "follow_claptrap stays incomplete during Eye-Rip");

    // Step through `12.0 s` Eye-Rip (`Ep1_NewPlan`) -> ONLY NOW completes `follow_claptrap`!
    let mut f_end = ctrl.step(0.1, inside_shelter, 0.0, &mut doors);
    for _ in 0..125 {
        f_end = ctrl.step(0.1, inside_shelter, 0.0, &mut doors);
    }
    assert!(ctrl.active_eye_rip_cutscene().is_none());
    assert!(ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
    assert!(ctrl.is_pistol_cabinet_unlocked());
    assert_eq!(f_end.mission_tracker.as_ref().and_then(|t| t.lines.first()).map(|l| l.text.as_str()), Some("Open cabinet"));
}

#[test]
fn skip_opening_cinematic_respects_rendezvous_and_locked_front_door() {
    let origin = [0.0, 0.0, 0.0];
    let (anchors, signpost_pos, front_door_pos, _, _) = synthetic_rendezvous_anchors();
    let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    ctrl.skip_opening_cinematic();

    assert!(!ctrl.claptrap_shelter_route_started, "skip_opening_cinematic MUST NEVER set claptrap_shelter_route_started = true early");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR).unwrap().is_locked(), "Front Door must remain LOCKED after skip_opening_cinematic");
    assert_eq!(ctrl.glacial_escort_stage, GlacialEscortStage::Signpost, "skip_opening_cinematic must start Claptrap on the first rendezvous leg (Signpost)");
    let ct = ctrl.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct.move_waypoints_uu.back().copied(), Some(signpost_pos), "Claptrap must route to Signpost wait node, not straight through the locked Front Door");
}

#[test]
fn interact_during_opening_cinematic_does_not_cancel_acts_or_complete_follow() {
    let origin = [0.0, 0.0, 0.0];
    let (anchors, _, front_door_pos, _, _) = synthetic_rendezvous_anchors();
    let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    // Act 1 (`t = 5.0 s`): looking directly at Claptrap and pressing `[E]` returns `None`.
    for _ in 0..10 {
        let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
    }
    let act1_phase = ctrl.opening_phase();
    assert!(matches!(act1_phase, OpeningCinematicPhase::Act1SnowWake { .. }));
    let ct_pos = ctrl.actor_position("claptrap").unwrap();
    let near_ct = [ct_pos[0] - 80.0, ct_pos[1], ct_pos[2]];
    assert!(ctrl.interact(near_ct, [1.0, 0.0, 0.0], &mut doors).is_none(), "interact() during Act 1 must return None");
    assert_eq!(ctrl.opening_phase(), act1_phase, "Act 1 phase must be unchanged");
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));

    // Advance into Act 2 (`t ~ 5.0 s` into Act 2): pressing `[E]` STILL returns `None`.
    for _ in 0..60 {
        let _ = ctrl.step(0.5, origin, 0.0, &mut doors);
    }
    let act2_phase = ctrl.opening_phase();
    assert!(matches!(act2_phase, OpeningCinematicPhase::Act2WelcomeEcho { .. }));
    assert!(ctrl.interact(near_ct, [1.0, 0.0, 0.0], &mut doors).is_none(), "interact() during Act 2 must return None");
    assert_eq!(ctrl.opening_phase(), act2_phase, "Act 2 phase must be unchanged");
    assert!(!ctrl.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap"));
}

fn step_doors_dt(doors: &mut DoorsState, dt: f32, player_pos: [f32; 3]) {
    let shape = ow_assets::movement::collide::Shape::Cylinder {
        radius: 34.0,
        half_height: 88.0,
    };
    let _ = doors.step(dt, [ f64::from(player_pos[0]), f64::from(player_pos[1]), f64::from(player_pos[2]) + 88.0, ], &shape);
}

fn make_synthetic_eye_rip_matinee(stage_pos: [f32; 3]) -> CookedEyeRipMatinee {
    let vec_key = |time: f32, value: [f32; 3]| Key {
        time,
        value,
        arrive: [0.0; 3],
        leave: [0.0; 3],
        mode: Mode::Linear,
    };
    let flt_key = |time: f32, value: f32| FloatKey {
        time,
        value,
        arrive: 0.0,
        leave: 0.0,
        mode: Mode::Linear,
    };
    CookedEyeRipMatinee {
        interp_length_sec: 12.0,
        director_group_name: "DirGroup".to_string(),
        director: DirectorTrack {
            cuts: vec![
                DirectorCut {
                    time: 0.0,
                    transition_time: 0.0,
                    target_cam_group: "Camera".to_string(),
                },
                DirectorCut {
                    time: 3.5,
                    transition_time: 0.0,
                    target_cam_group: "Camera2".to_string(),
                },
                DirectorCut {
                    time: 5.5,
                    transition_time: 0.0,
                    target_cam_group: "Camera3".to_string(),
                },
            ],
            simulate_camera_cuts_on_clients: false,
        },
        events: EventTrack {
            keys: vec![EventKey {
                time: 8.2,
                event_name: "ToggleEyeOff".to_string(),
            }],
            fire_forwards: true,
            fire_backwards: true,
            fire_jumping_forwards: false,
        },
        slomo: SlomoTrack {
            curve: FloatCurve {
                keys: vec![flt_key(0.0, 1.0), flt_key(12.0, 1.0)],
                broken: false,
            },
        },
        fade: FadeTrack {
            curve: FloatCurve {
                keys: vec![flt_key(0.0, 1.0), flt_key(0.5, 0.0)],
                broken: false,
            },
            persist_fade: false,
        },
        color_scale: ColorScaleTrack {
            curve: Curve::default(),
        },
        cameras: vec![
            CookedMatineeCameraGroup {
                group_name: "Camera".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(0.0, [stage_pos[0], stage_pos[1], stage_pos[2] + 500.0])],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(0.0, [0.0, -70.0, 33.75])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                fov_curve: FloatCurve {
                    keys: vec![flt_key(0.0, 70.0)],
                    broken: false,
                },
            },
            CookedMatineeCameraGroup {
                group_name: "Camera2".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(3.5, [stage_pos[0] - 200.0, stage_pos[1] + 200.0, stage_pos[2] + 80.0])],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(3.5, [0.0, 10.0, -45.0])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                fov_curve: FloatCurve {
                    keys: vec![flt_key(3.5, 50.0)],
                    broken: false,
                },
            },
            CookedMatineeCameraGroup {
                group_name: "Camera3".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(5.5, [stage_pos[0] + 240.0, stage_pos[1] + 180.0, stage_pos[2] + 140.0])],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(5.5, [0.0, 40.0, -135.0])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                fov_curve: FloatCurve {
                    keys: vec![flt_key(5.5, 50.0)],
                    broken: false,
                },
            },
        ],
        claptrap: CookedMatineeActorGroup {
            group_name: "ClapTrap".to_string(),
            move_track: MoveTrack {
                position: Curve {
                    keys: vec![vec_key(0.0, stage_pos)],
                    broken: false,
                },
                euler: Curve {
                    keys: vec![vec_key(0.0, [0.0, 0.0, 33.75])],
                    broken: false,
                },
                frame: MoveFrame::World,
                rot_mode: RotMode::Keyframed,
                disable_movement: false,
                use_quat_interpolation: false,
            },
            anim_track: Some(AnimControlTrack {
                keys: vec![AnimControlKey {
                    start_time: 0.5,
                    seq_name: "Titlecard_Knuckledragger_Claptrap".to_string(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    play_rate: 1.0,
                    looping: false,
                    reverse: false,
                }],
                slot_name: String::new(),
                enable_root_motion: false,
            }),
            visibility_track: Some(VisibilityTrack {
                keys: vec![
                    VisibilityKey {
                        time: 0.0,
                        action: VisibilityAction::Show,
                        active_condition: VisibilityCondition::Always,
                    },
                    VisibilityKey {
                        time: 10.5,
                        action: VisibilityAction::Hide,
                        active_condition: VisibilityCondition::Always,
                    },
                ],
                fire_forwards: true,
                fire_backwards: true,
                fire_jumping_forwards: false,
            }),
            ak_events: Vec::new(),
        },
        bullymong: CookedMatineeActorGroup {
            group_name: "Bullymong".to_string(),
            move_track: MoveTrack {
                position: Curve {
                    keys: vec![
                        vec_key(0.0, stage_pos),
                        vec_key(10.5, stage_pos),
                        vec_key(11.1, [stage_pos[0] - 250.0, stage_pos[1], stage_pos[2] + 1200.0]),
                    ],
                    broken: false,
                },
                euler: Curve {
                    keys: vec![
                        vec_key(0.0, [0.0, 0.0, 33.75]),
                        vec_key(10.5, [0.0, 0.0, 33.75]),
                        vec_key(11.1, [0.0, 0.0, 33.75]),
                    ],
                    broken: false,
                },
                frame: MoveFrame::World,
                rot_mode: RotMode::Keyframed,
                disable_movement: false,
                use_quat_interpolation: true,
            },
            anim_track: Some(AnimControlTrack {
                keys: vec![AnimControlKey {
                    start_time: 0.5,
                    seq_name: "Titlecard_Knuckledragger".to_string(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    play_rate: 1.0,
                    looping: false,
                    reverse: false,
                }],
                slot_name: String::new(),
                enable_root_motion: false,
            }),
            visibility_track: Some(VisibilityTrack {
                keys: vec![
                    VisibilityKey {
                        time: 0.0,
                        action: VisibilityAction::Show,
                        active_condition: VisibilityCondition::Always,
                    },
                    VisibilityKey {
                        time: 11.5,
                        action: VisibilityAction::Hide,
                        active_condition: VisibilityCondition::Always,
                    },
                ],
                fire_forwards: true,
                fire_backwards: true,
                fire_jumping_forwards: false,
            }),
            ak_events: Vec::new(),
        },
    }
}

#[test]
fn eye_rip_cutscene_emits_non_combat_matinee_prop_director_camera_and_hides_combat_boss() {
    let origin = [0.0, 0.0, 0.0];
    let stage_pos = [650.0, 120.0, 0.0];
    let kd_den_pos = [4_000.0, 0.0, 0.0];
    let matinee = make_synthetic_eye_rip_matinee(stage_pos);
    let anchors = CookedChapter1Anchors {
        knuckle_dragger: Some(kd_den_pos),
        pistol_cabinet: Some([1_500.0, 0.0, 0.0]),
        ..CookedChapter1Anchors::default()
    };
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter1_anchors(anchors)
    .with_cooked_eye_rip_matinee(matinee);

    assert_eq!(ctrl.resolve_glacial_shelter_stage_pos(), stage_pos, "shelter stage must anchor to CookedEyeRipMatinee Claptrap start, not Ep1_WeaponLocker");

    ctrl.skip_opening_cinematic();
    // Walk Claptrap into the Matinee stage and trigger EyeRipAmbush.
    for _ in 0..80 {
        let ct = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
        if ctrl.active_eye_rip_cutscene().is_some() {
            break;
        }
    }
    assert!(ctrl.active_eye_rip_cutscene().is_some());

    let mut saw_cam1 = false;
    let mut saw_cam2 = false;
    let mut saw_cam3 = false;
    let mut saw_roof_leap = false;
    let mut saw_ct_hidden_after_10_5 = false;
    let mut saw_kd_prop_hidden_after_11_5 = false;

    for _ in 0..130 {
        let f = ctrl.step(0.1, stage_pos, 0.0, &mut doors);
        if let Some(cs) = ctrl.active_eye_rip_cutscene() {
            // Live combat boss `"knuckle_dragger"` must NEVER be visible during EyeRipAmbush.
            assert!(!f.actors.iter().any(|a| a.id == "knuckle_dragger"), "live combat boss knuckle_dragger must stay hidden during EyeRipAmbush");
            let cam = f.director_camera.as_ref().expect("director_camera must be active during EyeRipAmbush");
            match cam.camera_group.as_str() {
                "Camera" => {
                    saw_cam1 = true;
                    assert_eq!(cam.fov_angle_deg, Some(70.0));
                }
                "Camera2" => {
                    saw_cam2 = true;
                    assert_eq!(cam.fov_angle_deg, Some(50.0));
                }
                "Camera3" => {
                    saw_cam3 = true;
                    assert_eq!(cam.fov_angle_deg, Some(50.0));
                }
                other => panic!("unexpected camera group {other:?}"),
            }

            if cs.elapsed_sec < 10.5 {
                let ct_pose = f.actors.iter().find(|a| a.id == "claptrap").expect("cutscene Claptrap visible for t < 10.5 s");
                assert!(ct_pose.matinee_driven);
                assert_eq!(ct_pose.anim_role, StoryAnimRole::EyeRipVictim);
            } else {
                let ct_live = f.actors.iter().find(|a| a.id == "claptrap").expect("live Claptrap must unhide immediately at t >= 10.5 s");
                assert!(!ct_live.matinee_driven, "at t >= 10.5 s live Claptrap takes over from Matinee Claptrap");
                assert_eq!(ct_live.anim_role, StoryAnimRole::BlindIdle);
                saw_ct_hidden_after_10_5 = true;
            }

            if cs.elapsed_sec < 11.5 {
                let prop = f.actors.iter().find(|a| a.id == "eye_rip_knuckle_dragger_prop").expect("cutscene KD prop visible for t < 11.5 s");
                assert!(!prop.hostile, "cutscene KD prop must have hostile == false");
                assert!(!prop.is_boss, "cutscene KD prop must have is_boss == false");
                assert!(prop.suppress_boss_bar, "cutscene KD prop must suppress boss bar");
                assert!(prop.matinee_driven, "cutscene KD prop must be matinee_driven");
                assert_eq!(prop.max_health, 0.0);
                assert_eq!(prop.anim_role, StoryAnimRole::EyeRip);
                if prop.feet_pos_uu[2] > stage_pos[2] + 500.0 {
                    saw_roof_leap = true;
                }
            } else if !f.actors.iter().any(|a| a.id == "eye_rip_knuckle_dragger_prop") {
                saw_kd_prop_hidden_after_11_5 = true;
            }
        } else {
            assert!(f.director_camera.is_none(), "director_camera must clear once EyeRipAmbush completes");
            break;
        }
    }
    assert!(saw_cam1 && saw_cam2 && saw_cam3, "all 3 Director cuts must activate");
    assert!(saw_roof_leap, "Bullymong MoveTrack roof leap must evaluate Z displacement");
    assert!(saw_ct_hidden_after_10_5, "Claptrap VisibilityTrack Hide at 10.5 s must apply");
    assert!(saw_kd_prop_hidden_after_11_5, "Bullymong VisibilityTrack Hide at 11.5 s must apply");
    // Live combat boss remains untouched at his Frostbite Crevasse den and hidden.
    let kd_actor = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").expect("combat knuckle_dragger still in actor table");
    assert!(!kd_actor.visible);
    assert_eq!(kd_actor.feet_pos_uu, kd_den_pos);
}

#[test]
fn claptrap_does_not_stall_mid_road_when_player_is_1200_uu_behind_on_cooked_escort_leg() {
    let origin = [0.0, 0.0, 0.0];
    let ridge1_pos = [2_000.0, 0.0, 0.0];
    let mut gates = [None; Chapter1RendezvousRole::COUNT];
    gates[Chapter1RendezvousRole::SnowfieldRidge1.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::SnowfieldRidge1,
        trigger: CookedTriggerShape::Aabb {
            min_uu: [ridge1_pos[0] - 200.0, -200.0, -100.0],
            max_uu: [ridge1_pos[0] + 200.0, 200.0, 200.0],
        },
        secondary_trigger: None,
        claptrap_wait_node_uu: ridge1_pos,
        claptrap_action_node_uu: None,
    });
    let anchors = CookedChapter1Anchors {
        rendezvous_gates: gates,
        ..CookedChapter1Anchors::default()
    };
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    ctrl.skip_opening_cinematic();

    // Keep the player stationary at spawn (`origin`) while Claptrap rolls ahead on the cooked
    // escort leg: the gentle mid-snowfield leash (`1,100 uu` wait-and-beckon) MUST pause Claptrap
    // around ~1,100 uu so he doesn't abandon the player into the snowstorm, then resume cleanly
    // all the way to `ridge1_pos` (`2,000 uu`) as soon as the player catches up!
    let mut paused_on_leash = false;
    for _ in 0..80 {
        let f = ctrl.step(0.1, origin, 0.0, &mut doors);
        let ct = ctrl.actor_position("claptrap").unwrap();
        let ct_pose = f.actors.iter().find(|a| a.id == "claptrap").unwrap();
        if ct[0] > 950.0 && ct[0] < 1_300.0 && ct_pose.anim_role == StoryAnimRole::Wave {
            paused_on_leash = true;
            break;
        }
    }
    assert!(paused_on_leash, "gentle mid-snowfield leash must pause and beckon Claptrap around ~1,100 uu when player stays at spawn");
    // Player walks up to x = 1,400 uu (outside ridge1 trigger): Claptrap resumes and reaches ridge1_pos!
    let follow_pos = [1_400.0, 0.0, 0.0];
    let mut last_frame = ctrl.step(0.1, follow_pos, 0.0, &mut doors);
    for _ in 0..80 {
        last_frame = ctrl.step(0.1, follow_pos, 0.0, &mut doors);
    }
    let ct_final = ctrl.actor_position("claptrap").unwrap();
    assert!(xy_dist_sq(ct_final, ridge1_pos).is_some_and(|d2| d2 <= 25.0 * 25.0), "Claptrap must resume and run all the way to SnowfieldRidge1 wait node (got {:?})", ct_final);
    let ct_pose = last_frame.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct_pose.anim_role, StoryAnimRole::Wave, "Claptrap should wait and Wave once he reaches the rendezvous wait node");
}

#[test]
fn claptrap_hides_talk_prompt_during_opening_escort_and_eye_rip_and_shows_on_return_eye() {
    let origin = [0.0, 0.0, 0.0];
    let (anchors, _, front_door_pos, shelter_wait_pos, _) = synthetic_rendezvous_anchors();
    let mut doors = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    // 1. Opening phase: NO `[E] TALK` prompt or interaction on Claptrap.
    let ct0 = ctrl.actor_position("claptrap").unwrap();
    let near_ct0 = [ct0[0] - 80.0, ct0[1], ct0[2]];
    let f_open = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert!(f_open.interact_prompt.is_none());
    assert!(ctrl.resolve_interact_prompt(near_ct0, [1.0, 0.0, 0.0], None).is_none());
    assert!(ctrl.interact(near_ct0, [1.0, 0.0, 0.0], &mut doors).is_none());

    // 2. `"Follow Claptrap"` escort (`Signpost`..=`ShelterStage`): NO `[E] TALK`.
    ctrl.skip_opening_cinematic();
    let ct_esc = ctrl.actor_position("claptrap").unwrap();
    let near_esc = [ct_esc[0] - 80.0, ct_esc[1], ct_esc[2]];
    let f_esc = ctrl.step(0.05, near_esc, 0.0, &mut doors);
    assert!(f_esc.interact_prompt.is_none());
    assert!(ctrl.interact(near_esc, [1.0, 0.0, 0.0], &mut doors).is_none());

    // 3. `EyeRipAmbush`: NO `[E] TALK`.
    ctrl.eye_rip_cutscene = Some(EyeRipCutsceneState::new(
        1.0,
        12.0,
        0,
        false,
        shelter_wait_pos,
        0.0,
        false,
    ));
    assert!(ctrl.resolve_interact_prompt(near_esc, [1.0, 0.0, 0.0], None).is_none());
    assert!(ctrl.interact(near_esc, [1.0, 0.0, 0.0], &mut doors).is_none());

    // 4. `return_eye` active after defeating Knuckle Dragger & looting eye: prompt & interact WORK!
    let mut ret_save = CampaignSaveState::new_game_opening();
    ret_save.mark_story_flag(FLAG_HUD_BOOTED);
    ret_save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    ret_save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    ret_save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    ret_save.record_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER);
    ret_save.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
    ret_save.mark_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP);
    let mut ret_ctrl = EarlyCampaignController::for_map("Glacial_P", origin, ret_save, LevelTravelPortalSet::empty());
    let _ = ret_ctrl.step(0.05, origin, 0.0, &mut doors);
    let ct_ret = ret_ctrl.actor_position("claptrap").unwrap();
    let near_ret = [ct_ret[0] - 80.0, ct_ret[1], ct_ret[2]];
    let f_ret = ret_ctrl.step(0.05, near_ret, 0.0, &mut doors);
    assert_eq!(f_ret.interact_prompt.as_deref(), Some("[E] Return Claptrap's Eye"), "Claptrap must expose [E] Return Claptrap's Eye when return_eye is active");
    let out = ret_ctrl.interact(near_ret, [1.0, 0.0, 0.0], &mut doors).expect("return_eye interaction must succeed");
    assert_eq!(out.kind, EarlyCampaignInteractKind::TalkedToNpc);
}

#[test]
fn claptrap_opening_vo_does_not_duplicate_on_first_approach() {
    let origin = [0.0, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    // Scenario A: Synthetic opening where player waits past t = 16 s (VO_EP1_INTRO_ALIVE fires
    // in Act 1) and then walks up to Claptrap in the wave-greet ring (`<= 235 uu`): ZERO
    // duplicate opening VO events may emit!
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    let mut seen_events: Vec<String> = Vec::new();
    for _ in 0..36 {
        let f = ctrl.step(0.5, origin, 0.0, &mut doors);
        for d in f.dialog_requests {
            if let Some(ev) = d.event_name {
                seen_events.push(ev);
            }
        }
    }
    let ct_pos = ctrl.actor_position("claptrap").unwrap();
    // Walk into wave-greet band, then right next to Claptrap.
    for dx in [210.0_f32, 120.0, 40.0] {
        let f = ctrl.step(0.1, [ct_pos[0] - dx, ct_pos[1], ct_pos[2]], 0.0, &mut doors);
        for d in f.dialog_requests {
            if let Some(ev) = d.event_name {
                seen_events.push(ev);
            }
        }
    }
    for ev in [
        VO_EP1_INTRO_DIG,
        VO_EP1_INTRO_ALIVE,
        VO_EP1_INTRO_ECHO,
        VO_EP1_FOLLOW_GO,
        VO_EP1_ANGEL_ECHO,
    ] {
        let count = seen_events.iter().filter(|e| e.as_str() == ev).count();
        assert!(count <= 1, "opening VO cue {ev} fired {count} times (must fire at most once!): {seen_events:?}");
    }

    // Scenario B: Full cooked Act 1 + Act 2 natural completion followed by walking up to Claptrap.
    let (anchors, _, front_door_pos, _, _) = synthetic_rendezvous_anchors();
    let mut doors_b = DoorsState::from_doors(vec![make_synthetic_front_door(front_door_pos)]);
    let mut ctrl_b = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
    let mut seen_b: Vec<String> = Vec::new();
    for _ in 0..120 {
        let f = ctrl_b.step(0.5, origin, 0.0, &mut doors_b);
        for d in f.dialog_requests {
            if let Some(ev) = d.event_name {
                seen_b.push(ev);
            }
        }
    }
    let ct_b = ctrl_b.actor_position("claptrap").unwrap();
    for dx in [210.0_f32, 100.0, 20.0] {
        let f = ctrl_b.step(0.1, [ct_b[0] - dx, ct_b[1], ct_b[2]], 0.0, &mut doors_b);
        for d in f.dialog_requests {
            if let Some(ev) = d.event_name {
                seen_b.push(ev);
            }
        }
    }
    for ev in [
        VO_EP1_INTRO_DIG,
        VO_EP1_INTRO_ALIVE,
        VO_EP1_INTRO_ECHO,
        VO_EP1_FOLLOW_GO,
        VO_EP1_ANGEL_ECHO,
    ] {
        let count = seen_b.iter().filter(|e| e.as_str() == ev).count();
        assert_eq!(count, 1, "cooked opening VO cue {ev} must fire exactly once across Act 1+2 + approach (got {count}): {seen_b:?}");
    }
}

#[test]
fn claptrap_holds_before_closed_door_until_open_fraction_reaches_0_85() {
    let origin = [0.0, 0.0, 0.0];
    let door_pos = [600.0, 0.0, 0.0];
    let mut door = make_synthetic_front_door(door_pos);
    door.story_tag = Some("test_gate".to_string());
    door.lock_state = DoorLockState::Unlocked;
    door.phase = DoorPhase::Opening(0.5);
    door.progress = 0.5;
    let mut doors = DoorsState::from_doors(vec![door]);

    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    ctrl.skip_opening_cinematic();
    if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.feet_pos_uu = [300.0, 0.0, 0.0];
        ct.set_move_target([900.0, 0.0, 0.0]);
    }

    // While door `open_fraction == 0.50 < 0.85`, Claptrap must hold at the threshold (`>= 130 uu`
    // before `door_pos`) and NEVER phase through!
    for _ in 0..30 {
        let ct = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
    }
    let ct_held = ctrl.actor_position("claptrap").unwrap();
    assert!(f64::from(door_pos[0] - ct_held[0]) >= CLAPTRAP_DOOR_CLEARANCE_RADIUS_UU - 25.0, "Claptrap must hold before partially-open door (open_fraction=0.5 < 0.85); x={:?}", ct_held[0]);

    // Once door opens past `0.85` (`0.90`), Claptrap crosses cleanly to `x = 900.0`!
    doors.doors_mut()[0].phase = DoorPhase::Opening(0.90);
    doors.doors_mut()[0].progress = 0.90;
    for _ in 0..40 {
        let ct = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
    }
    let ct_crossed = ctrl.actor_position("claptrap").unwrap();
    assert!(ct_crossed[0] >= 880.0, "Claptrap must cross cleanly once door open_fraction >= 0.85; x={:?}", ct_crossed[0]);
}

#[test]
fn angel_echo_banner_waits_for_claptrap_follow_vo_via_delay_sec_and_bootup_defers_banners() {
    let origin = [0.0f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());

    // Step cleanly through Act 1 (`30.0667 s`) into Act 2 (`Act2WelcomeEcho`) up to the
    // ECHO handover beat (`Act2 t = 14.80 s`).
    let mut handover_out = None;
    for _ in 0..500 {
        let out = ctrl.step(0.1, origin, 0.0, &mut doors);
        if out.hud_bootup.is_some_and(|b| b.active) {
            handover_out = Some(out);
            break;
        }
    }
    let f_handover = handover_out.expect("Act2WelcomeEcho must trigger Health HUD bootup at t=14.80s");
    assert_eq!(f_handover.hud_bootup.map(|b| (b.active, b.module)), Some((true, HudBootupModule::Health)));
    assert!((ctrl.hud_bootup_remaining_sec - constants::HEALTH_HUD_BOOTUP_DURATION_SEC).abs() < 1e-4, "Health bootup timer must match 12.0 s duration, got {:?}", ctrl.hud_bootup_remaining_sec);
    assert!(f_handover.world_discovery.is_none() && f_handover.mission_fanfare.is_none(), "WorldDiscovery & MissionFanfare(Accepted) must stay deferred while Health bootup plays");

    // Advance through the rest of Act 2 (`14.80 s -> 27.1857 s`): `Health` bootup (`12.0 s`)
    // completes at `26.80 s <= 27.1857 s`, releasing `"WINDSHEAR WASTE"` & `"MY FIRST GUN"`
    // BEFORE `begin_glacial_escort` queues `VO_EP1_FOLLOW_GO` (`14.7 s`) — and Angel's ECHO
    // MUST NOT queue on that exact same tick!
    let mut escort_out = None;
    let mut saw_discovery = false;
    let mut saw_accepted = false;
    for _ in 0..160 {
        let out = ctrl.step(0.1, origin, 0.0, &mut doors);
        if out.world_discovery.as_ref().map(|w| w.area_name.as_str()) == Some("WINDSHEAR WASTE") {
            saw_discovery = true;
        }
        if out.mission_fanfare.as_ref().map(|m| m.kind) == Some(MissionFanfareKind::Accepted) {
            saw_accepted = true;
        }
        if out
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_FOLLOW_GO))
        {
            escort_out = Some(out);
            break;
        }
        // While Health bootup (`12.0 s`) is still running, banners stay deferred.
        if out.hud_bootup.is_some_and(|b| b.active) {
            assert!(out.world_discovery.is_none());
            assert!(out.mission_fanfare.is_none());
        }
    }
    let f_trigger = escort_out.expect("Act2 completion must queue VO_EP1_FOLLOW_GO");
    assert!(f_trigger.hud_bootup.is_none(), "12.0 s Health bootup must complete BEFORE Act 2 ends");
    assert!(saw_discovery, "deferred WorldDiscovery must fire BEFORE Act 2 escort begins");
    assert!(saw_accepted, "deferred MissionFanfare(Accepted) must fire BEFORE Act 2 escort begins");
    assert!(!f_trigger.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)), "VO_EP1_ANGEL_ECHO must NOT queue on the exact same tick as VO_EP1_FOLLOW_GO");
    assert!(f_trigger.echo_caller.is_none(), "Angel ECHO must not appear on the same tick Claptrap starts VO_EP1_FOLLOW_GO");

    // While Claptrap is speaking `VO_EP1_FOLLOW_GO` (`14.7 s`), Angel's ECHO banner stays hidden;
    // once `VO_EP1_FOLLOW_GO` finishes, Angel's ECHO (`7.1 s`) queues and appears cleanly!
    for _ in 0..100 {
        let f_mid_ct = ctrl.step(0.1, origin, 0.0, &mut doors);
        assert!(f_mid_ct.echo_caller.is_none(), "Angel ECHO must wait while Claptrap still speaks VO_EP1_FOLLOW_GO");
    }
    let mut angel_req_dur = None;
    let mut angel_started = false;
    for _ in 0..80 {
        let out = ctrl.step(0.1, origin, 0.0, &mut doors);
        if let Some(req) = out.dialog_requests.iter().find(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)) {
            angel_req_dur = Some(req.fallback_duration_sec);
        }
        if out.echo_caller.as_ref().map(|e| e.caller_name.as_str()) == Some("Angel") {
            angel_started = true;
            break;
        }
    }
    assert_eq!(angel_req_dur, Some(7.1), "Angel ECHO fallback duration must match 7.1 s WEM");
    assert!(angel_started, "Angel ECHO must appear once Claptrap finishes VO_EP1_FOLLOW_GO");

    // Angel's ECHO banner must remain visible across its ~7.1 s duration and then expire cleanly!
    for _ in 0..60 {
        let f_angel_mid = ctrl.step(0.1, origin, 0.0, &mut doors);
        assert_eq!(f_angel_mid.echo_caller.as_ref().map(|e| e.caller_name.as_str()), Some("Angel"), "Angel ECHO must remain visible throughout its ~7.1 s duration");
    }
    let mut f_angel_end = ctrl.step(0.1, origin, 0.0, &mut doors);
    for _ in 0..15 {
        f_angel_end = ctrl.step(0.1, origin, 0.0, &mut doors);
    }
    assert!(f_angel_end.echo_caller.is_none(), "Angel ECHO must expire cleanly after its 7.1 s duration finishes");
}

#[test]
fn story_world_sfx_event_is_cinematic_2d_matches_cin_prefixes_only() {
    let make = |event_name: &'static str| StoryWorldSfxEvent {
        event_name,
        position_uu: [0.0, 0.0, 1_762.0],
        gain: 0.9,
        max_distance_uu: 1_500.0,
    };
    for cin in [
        CLAPTRAP_EYE_STOLEN_SFX,
        KNUCKLE_DRAGGER_TITLECARD_SFX,
        KNUCKLE_DRAGGER_FLAVORTEXT_SFX,
        WWISE_CIN_TITLECARD_HAMMERLOCK,
        WWISE_CIN_TITLECARD_FLYNT,
        "Play_Cin_Synthetic_Sting",
        "ak_play_cin_lowercase_check",
    ] {
        assert!(make(cin).is_cinematic_2d(), "cinematic event {cin:?} must be classified as 2D non-spatial");
    }
    for spatial in [
        CLAPTRAP_TYPING_SFX,
        METAL_GATE_OPEN_SFX,
        AK_OBJ_ID_BEAM_START,
        POWER_SWITCH_CONFIRM_SFX,
        BULLYMONG_VOX_ROAR_SFX,
    ] {
        assert!(!make(spatial).is_cinematic_2d(), "spatial event {spatial:?} must remain 3D-spatialized");
    }
}

#[test]
fn blinded_claptrap_does_not_swivel_toward_player_until_eye_returned() {
    let origin = [0.0f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    ctrl.skip_opening_cinematic();
    ctrl.glacial_escort_stage = GlacialEscortStage::Completed;
    ctrl.glacial_escort_leg_routed = true;
    ctrl.save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    let ct_pos = [400.0f32, 0.0, 0.0];
    if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.feet_pos_uu = ct_pos;
        ct.move_waypoints_uu.clear();
        ct.yaw_rad = 0.0;
    }
    ctrl.claptrap_blinded = true;

    // Place the player right next to blinded Claptrap at +90 deg (+Y): he must NOT swivel.
    let player_side = [ct_pos[0], ct_pos[1] + 180.0, ct_pos[2]];
    let f_blind = ctrl.step(0.1, player_side, 0.0, &mut doors);
    let ct_blind = f_blind.actors.iter().find(|a| a.id == "claptrap").expect("claptrap pose present");
    assert_eq!(ct_blind.anim_role, StoryAnimRole::BlindIdle);
    assert!(ct_blind.yaw_rad.abs() < 1e-4, "blinded Claptrap must not swivel to stare at player; got yaw={:?}", ct_blind.yaw_rad);

    // Even after picking up and returning his eye in Glacial_P, Claptrap remains blind
    // (`BlindIdle`, no swivel) until Sir Hammerlock repairs his eye in SouthernShelf_P!
    ctrl.save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    let f_still_blind = ctrl.step(0.1, player_side, 0.0, &mut doors);
    let ct_still_blind = f_still_blind.actors.iter().find(|a| a.id == "claptrap").expect("claptrap pose present");
    assert_eq!(ct_still_blind.anim_role, StoryAnimRole::BlindIdle);
    assert!(ct_still_blind.yaw_rad.abs() < 1e-4, "Claptrap must remain blind in Glacial_P even after eye recovery; got yaw={:?}", ct_still_blind.yaw_rad);

    // Once Sir Hammerlock repairs Claptrap's eye in SouthernShelf_P, Claptrap smoothly tracks the player.
    let mut ss_save = ctrl.save_state().clone();
    ss_save.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    let mut ss = EarlyCampaignController::for_map("SouthernShelf_P", origin, ss_save, LevelTravelPortalSet::empty());
    assert!(ss.is_claptrap_blinded());
    let hl_pos = ss.actor_position("sir_hammerlock").unwrap();
    let _ = ss.interact([hl_pos[0] - 40.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("Hammerlock repairs Claptrap eye");
    assert!(!ss.is_claptrap_blinded());
    let ss_ct_pos = ss.actor_position("claptrap").unwrap();
    if let Some(ct) = ss.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.move_waypoints_uu.clear();
        ct.yaw_rad = 0.0;
    }
    let ss_player_side = [ss_ct_pos[0], ss_ct_pos[1] + 180.0, ss_ct_pos[2]];
    let mut ct_restored_yaw = 0.0f32;
    for _ in 0..20 {
        let f = ss.step(0.1, ss_player_side, 0.0, &mut doors);
        ct_restored_yaw = f.actors.iter().find(|a| a.id == "claptrap").unwrap().yaw_rad;
    }
    let expected_yaw = yaw_toward_f32(ss_ct_pos, ss_player_side, 0.0);
    assert!(shortest_yaw_delta_rad(ct_restored_yaw, expected_yaw).abs() < 0.05, "Hammerlock-repaired Claptrap should smoothly face player; got {:?}, expected {:?}", ct_restored_yaw, expected_yaw);
}

#[test]
fn angel_echo_has_priority_95_and_waits_for_hud_bootup_remaining_sec() {
    let origin = [0.0f32, 0.0, 0.0];
    let ridge_pos = [400.0f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    // Drain opening intro dialog tail, then trigger ECHO handover (`12.0 s` Health bootup)
    // immediately before `begin_glacial_escort`.
    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    ctrl.dialog_queue_tail_sec = 0.0;
    ctrl.opening_phase = OpeningCinematicPhase::Complete;
    ctrl.wake_elapsed_sec = None;
    ctrl.trigger_glacial_echo_handover(origin, true);
    ctrl.begin_glacial_escort(Some(&doors), true);

    let f_queued = ctrl.step(0.05, ridge_pos, 0.0, &mut doors);
    assert!(
        !f_queued
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)),
        "VO_EP1_ANGEL_ECHO dialog request must stay deferred while 12s Health bootup runs so audio and portrait stay in sync"
    );
    assert!(f_queued.echo_caller.is_none(), "Angel ECHO must wait behind Health HUD bootup");

    // Near end of Health bootup (`+11.05 s` of `12.0 s`), Angel's ECHO must STILL wait so it
    // never collides with `p1.init` `"health"`.
    let f_mid = ctrl.step(5.0, ridge_pos, 0.0, &mut doors);
    assert!(f_mid.hud_bootup.is_some_and(|b| b.active), "Health HUD bootup should still be running at +5.05 s");
    assert!(f_mid.echo_caller.is_none(), "Angel ECHO must stay hidden while Health bootup is still running");
    let f_near_boot_end = ctrl.step(6.0, ridge_pos, 0.0, &mut doors);
    assert!(f_near_boot_end.hud_bootup.is_some_and(|b| b.active), "Health HUD bootup should still be running at +11.05 s");
    assert!(f_near_boot_end.echo_caller.is_none(), "Angel ECHO must not collide with the final second of Health bootup");

    // Once the `12.0 s` Health bootup completes (`+12.55 s`, and after VO_EP1_FOLLOW_GO finishes),
    // Angel's ECHO dialog request (priority 95) AND ECHO banner emit cleanly.
    let mut angel_req = None;
    let mut angel_banner_seen = false;
    for _ in 0..40 {
        let out = ctrl.step(0.2, ridge_pos, 0.0, &mut doors);
        if let Some(req) = out.dialog_requests.iter().find(|d| d.event_name.as_deref() == Some(VO_EP1_ANGEL_ECHO)) {
            angel_req = Some(req.clone());
        }
        if out.echo_caller.as_ref().map(|e| e.caller_name.as_str()) == Some("Angel") {
            assert!(out.hud_bootup.is_none(), "Health HUD bootup must be complete before Angel ECHO appears");
            angel_banner_seen = true;
            break;
        }
    }
    let angel_req = angel_req.expect("VO_EP1_ANGEL_ECHO request must emit once Health bootup completes");
    assert_eq!(angel_req.priority, 95, "VO_EP1_ANGEL_ECHO must have priority 95 so Claptrap barks never preempt Angel");
    assert!(angel_banner_seen, "Angel ECHO must activate cleanly right after Health bootup and FOLLOW_GO finish");
}

#[test]
fn glacial_side_door_and_crevasse_container_bind_and_open_skipping_interp_actor_34() {
    let make_door = |export: i32,
                     path: &str,
                     mesh: &str,
                     center: [f32; 3],
                     has_col: bool|
     -> Door {
        let mut d = make_synthetic_locked_door(mesh, DoorLockState::Unlocked);
        d.key = ExportKey { level: 0, export };
        d.path = path.to_string();
        d.mesh = mesh.to_string();
        d.display_name = mesh.to_string();
        d.story_tag = None;
        d.collision_source = has_col.then_some(export as u32);
        d.rest_world_min = [center[0] - 20.0, center[1] - 60.0, center[2]];
        d.rest_world_max = [center[0] + 20.0, center[1] + 60.0, center[2] + 180.0];
        d.world_min = d.rest_world_min;
        d.world_max = d.rest_world_max;
        d
    };

    let origin = [0.0f32, 0.0, 0.0];
    let cab_pos = [700.0f32, 0.0, 0.0];
    let sw_pos = [1_200.0f32, 300.0, 0.0];
    let kd_pos = [2_600.0f32, 0.0, 0.0];

    let anchors = CookedChapter1Anchors {
        claptrap_hub: Some([620.0, 0.0, 0.0]),
        pistol_cabinet: Some(cab_pos),
        power_switch: Some(sw_pos),
        knuckle_dragger: Some(kd_pos),
        ..CookedChapter1Anchors::default()
    };

    let mut doors = DoorsState::from_doors(vec![
        make_door(1, "Glacial_P.BanditDoor_Front", "BanditDoorVar2Door", [450.0, 0.0, 0.0], true),
        make_door(2, "Glacial_P.InterpActor_27", "NewHavenDoor", [680.0, 120.0, 0.0], true),
        make_door(3, "Glacial_P.BugDoor_Inner", "BugBuildingsDoor", [1_240.0, 320.0, 0.0], true),
        make_door(4, "Glacial_P.FlyntGate_Courtyard", "FlyntMainGate", [1_450.0, 0.0, 0.0], true),
        make_door(5, "Glacial_P.BanditDoor_Back", "BanditDoorVar2Door", [1_700.0, 0.0, 0.0], true),
        make_door(6, "Glacial_P.SlateBoulder_02", "SlateBoulder", [2_100.0, 0.0, 0.0], true),
        make_door(7, "Glacial_P.InterpActor_2", "HyperionContainerDoor", [2_350.0, 0.0, 0.0], true),
        make_door(8, "Glacial_P.InterpActor_34", "HyperionContainerDoor", [2_500.0, 80.0, 0.0], false),
    ]);

    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);

    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);

    // Initial binding check: InterpActor_27 -> glacial_side_door (locked),
    // InterpActor_2 -> glacial_crevasse_container (locked), InterpActor_34 -> unbound!
    let side = doors.door_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR).expect("InterpActor_27 NewHavenDoor must bind as glacial_side_door");
    assert_eq!(side.path, "Glacial_P.InterpActor_27");
    assert!(side.is_locked(), "glacial_side_door must start locked");

    let container = doors.door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER).expect("InterpActor_2 HyperionContainerDoor must bind as glacial_crevasse_container");
    assert_eq!(container.path, "Glacial_P.InterpActor_2");
    assert!(container.is_locked(), "glacial_crevasse_container must stay locked before Frostbite Crevasse");

    let debris = doors.doors().iter().find(|d| d.path == "Glacial_P.InterpActor_34").unwrap();
    assert!(debris.story_tag.is_none(), "InterpActor_34 debris must remain unbound (story_tag.is_none())");

    // Claptrap scans & opens Front Door -> glacial_side_door unlocks & opens alongside it,
    // while glacial_crevasse_container stays locked.
    let ct0 = ctrl.actor_position("claptrap").unwrap();
    let _ = ctrl.step(0.05, ct0, 0.0, &mut doors);
    for _ in 0..90 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
    }
    let side_after_front = doors.door_by_tag(DOOR_TAG_GLACIAL_SIDE_DOOR).unwrap();
    assert!(!side_after_front.is_locked() && side_after_front.phase.is_open_or_opening(), "glacial_side_door must unlock & open with glacial_front_door");
    assert!(doors.door_by_tag(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER).unwrap().is_locked(), "glacial_crevasse_container must remain locked before FLAG_GLACIAL_GATE_UNLOCKED");

    // Finish Eye-Rip + loot pistol cabinet + Blind Claptrap opens Back Exit -> both
    // glacial_crevasse_boulder and glacial_crevasse_container unlock & open automatically!
    for _ in 0..160 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
    }
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("open cabinet after eye-rip step 1");
    let _ = ctrl.interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("loot cabinet after eye-rip step 2");
    for _ in 0..240 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
    }
    for tag in [
        DOOR_TAG_GLACIAL_CREVASSE_BOULDER,
        DOOR_TAG_GLACIAL_CREVASSE_CONTAINER,
    ] {
        let d = doors.door_by_tag(tag).unwrap();
        assert!(!d.is_locked(), "{tag} must unlock when FLAG_GLACIAL_GATE_UNLOCKED activates");
        assert!(d.phase.is_open_or_opening(), "{tag} must open automatically when FLAG_GLACIAL_GATE_UNLOCKED activates");
    }
    let debris_after = doors.doors().iter().find(|d| d.path == "Glacial_P.InterpActor_34").unwrap();
    assert!(debris_after.story_tag.is_none(), "InterpActor_34 debris must stay unbound throughout Frostbite Crevasse progression");
}

#[test]
fn ch2_fuse_box_destroys_and_reloads_barrier_open_while_non_interactive() {
    use ow_assets::scene::ExportKey;
    use crate::doors::DoorMotion;
    use crate::frame::Affine;

    let origin = [0.0f32, 0.0, 100.0];
    let syn_fuse = [1280.0f32, 140.0, 160.0];
    let make_barrier = || Door {
        key: ExportKey { level: 0, export: 401 },
        path: "SynSS.PersistentLevel.CorrugatedGateHoles_0".to_string(),
        mesh: "prop_gates.Meshes.CorrugatedGateHoles".to_string(),
        display_name: "Gate".to_string(),
        rest_affine: Affine::IDENTITY,
        local_min: [-40.0, -180.0, 0.0],
        local_max: [40.0, 180.0, 220.0],
        motion: DoorMotion::Slide {
            delta_local: [0.0, 0.0, 200.0],
        },
        travel_seconds: 0.6,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source: None,
        collision_enabled: true,
        world_min: [syn_fuse[0] + 60.0, syn_fuse[1] - 180.0, syn_fuse[2]],
        world_max: [syn_fuse[0] + 140.0, syn_fuse[1] + 180.0, syn_fuse[2] + 220.0],
        rest_world_min: [syn_fuse[0] + 60.0, syn_fuse[1] - 180.0, syn_fuse[2]],
        rest_world_max: [syn_fuse[0] + 140.0, syn_fuse[1] + 180.0, syn_fuse[2] + 220.0],
        lock_state: DoorLockState::Unlocked,
        story_tag: None,
        attachments: Vec::new(),
    };

    let mut doors = DoorsState::from_doors(vec![make_barrier()]);
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let fuse_item = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).expect("fuse box seeded");
    assert!(fuse_item.auto_open_door, "INTERACTABLE_LIARS_BERG_FUSE_BOX must set auto_open_door = true");
    let fuse_pos = fuse_item.position_uu;

    // First step binds the barrier door and makes story doors non-interactive to `[E]`.
    let _ = ch2.step(0.05, origin, 0.0, &mut doors);
    let bound_barrier = doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier door auto-bound");
    assert!(bound_barrier.is_locked());
    assert_eq!(bound_barrier.phase, DoorPhase::Closed);
    assert_eq!(doors.try_toggle_index(0), None);

    // Shoot fuse box -> sets FLAG_LIARS_BERG_POWER_ON, unlocks AND opens the barrier!
    let dmg = ch2.apply_weapon_damage_at(fuse_pos, 60.0, 200.0, &mut doors);
    assert!(dmg.destroyed_interactable_ids.iter().any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX));
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    let opened_barrier = doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier present");
    assert!(!opened_barrier.is_locked());
    assert!(opened_barrier.phase.is_open_or_opening(), "destroying fuse box must auto-open non-interactive liars_berg_barrier");

    // Save & reload onto a fresh closed DoorsState -> emit_map_entry_events unlocks AND opens it!
    let kv = encode_campaign_kv(ch2.save_state());
    let restored = decode_campaign_kv(&kv).expect("decode save");
    let mut reload_doors = DoorsState::from_doors(vec![make_barrier()]);
    let mut ch2_reload = EarlyCampaignController::for_map("SouthernShelf_P", origin, restored, LevelTravelPortalSet::empty());
    let _ = ch2_reload.step(0.05, origin, 0.0, &mut reload_doors);
    let reloaded_barrier = reload_doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier bound on reload");
    assert!(!reloaded_barrier.is_locked());
    assert!(reloaded_barrier.phase.is_open_or_opening(), "reloading SouthernShelf_P with FLAG_LIARS_BERG_POWER_ON must re-open liars_berg_barrier");
}

#[test]
fn ch2_liars_berg_spawns_bandits_and_blind_claptrap_repaired_by_hammerlock() {
    let origin = [0.0f32, 0.0, 100.0];
    let mut doors = DoorsState::empty();

    // Carry over `FLAG_CLAPTRAP_EYE_RETURNED` from Chapter 1 to prove fresh Chapter 2 arrival
    // STILL starts Claptrap in `BlindIdle` next to Hammerlock until Hammerlock repairs him!
    let mut ch1_carry = CampaignSaveState::new_game_opening();
    ch1_carry.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    ch1_carry.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);

    // Path A: Talk to Sir Hammerlock before clearing Liar's Berg.
    let mut ch2_a = EarlyCampaignController::for_map("SouthernShelf_P", origin, ch1_carry.clone(), LevelTravelPortalSet::empty());
    assert!(ch2_a.is_claptrap_blinded(), "Claptrap must start blinded on fresh SouthernShelf_P arrival");
    let f1 = ch2_a.step(0.05, origin, 0.0, &mut doors);
    let ct_pose = f1.actors.iter().find(|a| a.id == "claptrap").expect("Claptrap spawned");
    assert_eq!(ct_pose.anim_role, StoryAnimRole::BlindIdle, "fresh SouthernShelf_P Claptrap must play BlindIdle beside Hammerlock");

    let berg_raiders: Vec<_> = f1.actors.iter().filter(|a| a.hostile && a.alive && a.id.starts_with("liars_berg_bandit_")).collect();
    assert_eq!(berg_raiders.len(), 3, "Liar's Berg opening raid must spawn 3 bandits");
    assert!(berg_raiders.iter().all(|a| matches!(a.archetype, StoryActorArchetype::BanditPsycho | StoryActorArchetype::BanditMarauder)), "Liar's Berg raiders must be BanditPsycho / BanditMarauder (not Bullymongs)");
    assert!(!f1.actors.iter().any(|a| matches!(a.archetype, StoryActorArchetype::BullymongMonglet | StoryActorArchetype::BullymongAdult)), "Liar's Berg opening fight must not spawn Bullymongs");

    let hl_pos = ch2_a.actor_position("sir_hammerlock").expect("Hammerlock");
    let talk_out = ch2_a.interact([hl_pos[0] - 50.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("talk to Hammerlock");
    assert_eq!(talk_out.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(ch2_a.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(!ch2_a.is_claptrap_blinded(), "talking to Hammerlock must unblind Claptrap");
    let f_repaired = ch2_a.step(0.05, origin, 0.0, &mut doors);
    assert!(f_repaired.world_sfx_events.iter().any(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX), "Hammerlock eye-repair beat must emit WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX");
    assert_ne!(f_repaired.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::BlindIdle);

    // Path B: Clear all 3 Bandits without talking to Hammerlock first -> clears Liar's Berg,
    // keeps Claptrap BLIND until the player actually talks to Hammerlock for the eye repair!
    let mut ch2_b = EarlyCampaignController::for_map("SouthernShelf_P", origin, ch1_carry, LevelTravelPortalSet::empty());
    let f_b1 = ch2_b.step(0.05, origin, 0.0, &mut doors);
    assert!(ch2_b.is_claptrap_blinded());
    for pos in f_b1
        .actors
        .iter()
        .filter(|a| a.id.starts_with("liars_berg_bandit_"))
        .map(|a| a.feet_pos_uu)
    {
        let _ = ch2_b.apply_weapon_damage_at(pos, 50.0, 500.0, &mut doors);
    }
    assert!(ch2_b.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
    assert!(!ch2_b.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(ch2_b.is_claptrap_blinded(), "Claptrap must stay blinded on SouthernShelf_P after clearing bandits until Hammerlock repairs his eye");
    let hl_pos_b = ch2_b.actor_position("sir_hammerlock").expect("Hammerlock");
    let _ = ch2_b.interact([hl_pos_b[0] - 50.0, hl_pos_b[1], hl_pos_b[2]], [1.0, 0.0, 0.0], &mut doors).expect("turn in to Hammerlock for eye repair");
    assert!(ch2_b.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(!ch2_b.is_claptrap_blinded());
    let f_b2 = ch2_b.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(f_b2.world_sfx_events.iter().filter(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX).count(), 1);

    let kv = encode_campaign_kv(ch2_b.save_state());
    let restored = decode_campaign_kv(&kv).expect("decode post-repair save");
    let ch2_reloaded = EarlyCampaignController::for_map("SouthernShelf_P", origin, restored, LevelTravelPortalSet::empty());
    assert!(!ch2_reloaded.is_claptrap_blinded(), "reloading after FLAG_LIARS_BERG_CLEARED / FLAG_HAMMERLOCK_MET must keep Claptrap unblinded");
}

#[test]
fn ch2_flynt_elevator_lever_binds_and_actuates_elevator_door_with_fallback() {
    use ow_assets::scene::ExportKey;
    use crate::doors::DoorMotion;
    use crate::frame::Affine;

    let origin = [0.0f32, 0.0, 100.0];
    let syn_lever = [2850.0f32, 340.0, 120.0];
    let make_elevator = || Door {
        key: ExportKey { level: 0, export: 409 },
        path: "SynSS.PersistentLevel.FlyntShipElevator_0".to_string(),
        mesh: "Prop_Ship.Meshes.FlyntShipElevator".to_string(),
        display_name: "Elevator".to_string(),
        rest_affine: Affine::IDENTITY,
        local_min: [-120.0, -120.0, 0.0],
        local_max: [120.0, 120.0, 200.0],
        motion: DoorMotion::Slide {
            delta_local: [0.0, 0.0, 220.0],
        },
        travel_seconds: 0.8,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source: None,
        collision_enabled: true,
        world_min: [syn_lever[0] + 100.0, syn_lever[1] - 120.0, syn_lever[2]],
        world_max: [syn_lever[0] + 340.0, syn_lever[1] + 120.0, syn_lever[2] + 200.0],
        rest_world_min: [syn_lever[0] + 100.0, syn_lever[1] - 120.0, syn_lever[2]],
        rest_world_max: [syn_lever[0] + 340.0, syn_lever[1] + 120.0, syn_lever[2] + 200.0],
        lock_state: DoorLockState::Unlocked,
        story_tag: None,
        attachments: Vec::new(),
    };

    let mut doors = DoorsState::from_doors(vec![make_elevator()]);
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter2_anchors(CookedChapter2Anchors {
        flynt_elevator_lever: Some(syn_lever),
        ..Default::default()
    });

    let lever = ch2.interactables().get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER).expect("Flynt elevator lever present");
    assert_eq!(lever.target_door_tag.as_deref(), Some(DOOR_TAG_FLYNT_ELEVATOR));
    assert!(lever.auto_open_door);

    // First step binds the elevator door as locked & closed.
    let _ = ch2.step(0.05, origin, 0.0, &mut doors);
    let bound_elev = doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("Flynt ship elevator auto-bound");
    assert!(bound_elev.is_locked());
    assert_eq!(bound_elev.phase, DoorPhase::Closed);

    // Pull lever -> sets flag, unlocks & opens elevator door, emits lever SFX & status feedback!
    let pull_out = ch2.interact([syn_lever[0] - 40.0, syn_lever[1], syn_lever[2]], [1.0, 0.0, 0.0], &mut doors).expect("operate Flynt elevator lever");
    assert_eq!(pull_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(pull_out.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_FLYNT_ELEVATOR));
    assert!(ch2.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
    let actuated_elev = doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("elevator present");
    assert!(!actuated_elev.is_locked());
    assert!(actuated_elev.phase.is_open_or_opening());

    let f_pull = ch2.step(0.05, syn_lever, 0.0, &mut doors);
    assert!(f_pull.world_sfx_events.iter().any(|s| s.event_name == POWER_SWITCH_CONFIRM_SFX));
    assert!(f_pull.world_sfx_events.iter().any(|s| s.event_name == METAL_GATE_OPEN_SFX));
    assert!(!f_pull.dialog_requests.is_empty(), "elevator lever must emit status feedback");

    // Reload with FLAG_FLYNT_ELEVATOR_ACTIVATED -> re-unlocks & opens elevator door.
    let kv = encode_campaign_kv(ch2.save_state());
    let restored = decode_campaign_kv(&kv).expect("decode elevator save");
    let mut reload_doors = DoorsState::from_doors(vec![make_elevator()]);
    let mut ch2_reload = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        restored,
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter2_anchors(CookedChapter2Anchors {
        flynt_elevator_lever: Some(syn_lever),
        ..Default::default()
    });
    let _ = ch2_reload.step(0.05, origin, 0.0, &mut reload_doors);
    let rel_elev = reload_doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("elevator bound on reload");
    assert!(!rel_elev.is_locked() && rel_elev.phase.is_open_or_opening());

    // Synthetic fallback: no elevator door in DoorsState still succeeds cleanly without panic.
    let mut empty_doors = DoorsState::empty();
    let mut ch2_no_door = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter2_anchors(CookedChapter2Anchors {
        flynt_elevator_lever: Some(syn_lever),
        ..Default::default()
    });
    let _ = ch2_no_door.step(0.05, origin, 0.0, &mut empty_doors);
    let fb_out = ch2_no_door.interact([syn_lever[0] - 40.0, syn_lever[1], syn_lever[2]], [1.0, 0.0, 0.0], &mut empty_doors).expect("lever activates cleanly even without elevator door");
    assert_eq!(fb_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
}

#[test]
fn ch1_barge_gate_and_portal_stay_locked_until_eye_returned_and_claptrap_routes_without_teleport() {
    use ow_assets::scene::ExportKey;
    use crate::doors::DoorMotion;
    use crate::frame::Affine;

    let origin = [0.0f32, 0.0, 0.0];
    let ct_start = [1000.0f32, 0.0, 0.0];
    let kd_pos = [1600.0f32, 0.0, 0.0];
    let barge_wait = [2100.0f32, 0.0, 0.0];
    let gate_pos = [2450.0f32, 0.0, 0.0];
    let portal_pos = [2600.0f32, 0.0, 0.0];

    // Synthetic cooked WillowAIMoveNode chain from BackExit -> Crevasse -> BargeWait.
    let mut move_nodes = [CookedAiMoveNode::default(); MAX_CHAPTER1_MOVE_NODES];
    let mut set_node = |idx: usize, loc: [f32; 3], prev: Option<u16>, next: Option<u16>| {
        let mut n = CookedAiMoveNode {
            location_uu: loc,
            yaw_rad: 0.0,
            is_ai_move_node: true,
            next_indices: [0; MAX_MOVE_NODE_NEXT_LINKS],
            next_count: 0,
            prev_indices: [0; MAX_MOVE_NODE_PREV_LINKS],
            prev_count: 0,
        };
        if let Some(p) = prev {
            n.prev_indices[0] = p;
            n.prev_count = 1;
        }
        if let Some(nx) = next {
            n.next_indices[0] = nx;
            n.next_count = 1;
        }
        move_nodes[idx] = n;
    };
    set_node(0, ct_start, None, Some(1));
    set_node(1, [1300.0, 0.0, 0.0], Some(0), Some(2));
    set_node(2, kd_pos, Some(1), Some(3));
    set_node(3, [1850.0, 0.0, 0.0], Some(2), Some(4));
    set_node(4, barge_wait, Some(3), None);

    let anchors = CookedChapter1Anchors {
        knuckle_dragger: Some(kd_pos),
        move_nodes,
        move_node_count: 5,
        ..Default::default()
    };

    // Pass a portal initially gated on the legacy `FLAG_KNUCKLE_DRAGGER_DEFEATED` to verify
    // `for_map_with_yaw` normalizes it strictly to `FLAG_CLAPTRAP_EYE_RETURNED`!
    let portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "GlacialToWaterfront",
        "Travel to Southern Shelf",
        "Glacial_P",
        "SouthernShelf_P",
        "SouthernShelfFromGlacial",
        portal_pos,
        260.0,
        true,
        Some(FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string()),
    )]);

    let make_barge_door = || Door {
        key: ExportKey { level: 0, export: 501 },
        path: "Glacial_P.PersistentLevel.BargeDoor_0".to_string(),
        mesh: "Prop_Ship.Meshes.DropshipDoorFront".to_string(),
        display_name: "Door".to_string(),
        rest_affine: Affine::IDENTITY,
        local_min: [-20.0, -100.0, 0.0],
        local_max: [20.0, 100.0, 200.0],
        motion: DoorMotion::Slide {
            delta_local: [0.0, 180.0, 0.0],
        },
        travel_seconds: 0.6,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source: None,
        collision_enabled: true,
        world_min: [gate_pos[0] - 20.0, gate_pos[1] - 100.0, gate_pos[2]],
        world_max: [gate_pos[0] + 20.0, gate_pos[1] + 100.0, gate_pos[2] + 200.0],
        rest_world_min: [gate_pos[0] - 20.0, gate_pos[1] - 100.0, gate_pos[2]],
        rest_world_max: [gate_pos[0] + 20.0, gate_pos[1] + 100.0, gate_pos[2] + 200.0],
        lock_state: DoorLockState::Unlocked,
        story_tag: None,
        attachments: Vec::new(),
    };
    let mut doors = DoorsState::from_doors(vec![make_barge_door()]);

    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, portals).with_cooked_chapter1_anchors(anchors);
    if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.feet_pos_uu = ct_start;
        ct.move_waypoints_uu.clear();
    }
    let _ = ctrl.step(0.05, kd_pos, 0.0, &mut doors);
    assert!(doors.door_by_tag("windshear_exit_gate").expect("barge door bound").is_locked());

    // Defeat Knuckle Dragger and pick up Claptrap's Eye (sets FLAG_KNUCKLE_DRAGGER_DEFEATED
    // + FLAG_CLAPTRAP_EYE_PICKED_UP, NOT FLAG_CLAPTRAP_EYE_RETURNED).
    let _ = ctrl.apply_weapon_damage_at(kd_pos, 120.0, 9_999.0, &mut doors);
    let eye_pos = ctrl.interactables().get_by_id(INTERACTABLE_CLAPTRAP_EYE).expect("eye dropped").position_uu;
    let _ = ctrl.interact(eye_pos, [1.0, 0.0, 0.0], &mut doors).expect("pick up eye");
    assert!(ctrl.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED));
    assert!(ctrl.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP));
    assert!(!ctrl.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));

    // 1. Both barge exit gate and SouthernShelf_P portal MUST stay LOCKED before eye return!
    assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked(), "windshear_exit_gate must stay locked before FLAG_CLAPTRAP_EYE_RETURNED");
    let locked_portal = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked portal outcome");
    assert_eq!(locked_portal.kind, EarlyCampaignInteractKind::PortalLocked, "GlacialToWaterfront must stay locked until FLAG_CLAPTRAP_EYE_RETURNED");

    // Also verify reload with ONLY FLAG_KNUCKLE_DRAGGER_DEFEATED keeps windshear_exit_gate locked!
    let mut reload_doors = DoorsState::from_doors(vec![make_barge_door()]);
    let mut reloaded = EarlyCampaignController::for_map("Glacial_P", origin, ctrl.save_state().clone(), LevelTravelPortalSet::empty()).with_cooked_chapter1_anchors(anchors);
    let _ = reloaded.step(0.05, kd_pos, 0.0, &mut reload_doors);
    assert!(reload_doors.door_by_tag("windshear_exit_gate").expect("barge door bound on reload").is_locked(), "reloading with FLAG_KNUCKLE_DRAGGER_DEFEATED alone must NOT unlock windshear_exit_gate");

    // 2. Claptrap must NOT teleport to `barge_wait` on eye pickup — he routes along cooked nodes!
    let ct_after_pickup = ctrl.actor_position("claptrap").unwrap();
    assert_eq!(ct_after_pickup, ct_start, "eye pickup must NOT teleport Claptrap when cooked WillowAIMoveNodes exist");
    assert!(
        !ctrl
            .actors
            .iter()
            .find(|a| a.id == "claptrap")
            .unwrap()
            .move_waypoints_uu
            .is_empty(),
        "Claptrap must have move waypoints routed via route_claptrap_to(...)"
    );

    // Step until Claptrap walks organically to `barge_wait`.
    for _ in 0..80 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, [ct_now[0] - 400.0, ct_now[1], ct_now[2]], 0.0, &mut doors);
    }
    let ct_arrived = ctrl.actor_position("claptrap").unwrap();
    let d_barge = sqrt_f64(dist_sq_f64(ct_arrived, barge_wait).unwrap());
    assert!(d_barge <= 100.0, "Claptrap must walk cleanly along move nodes to barge wait node (dist={d_barge})");

    // 3. Returning Claptrap's eye sets FLAG_CLAPTRAP_EYE_RETURNED; gate stays closed while
    //    Claptrap stops in front of it and plays his scripted hacking beat, then opens!
    let ret = ctrl.interact([ct_arrived[0] - 40.0, ct_arrived[1], ct_arrived[2]], [1.0, 0.0, 0.0], &mut doors).expect("return Claptrap's eye");
    assert_eq!(ret.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(ctrl.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));
    assert!(doors.door_by_tag("windshear_exit_gate").unwrap().is_locked(), "Hyperion barge gate must stay closed until Claptrap finishes his scripted hacking dialogue");
    for _ in 0..80 {
        let ct_now = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct_now, 0.0, &mut doors);
        step_doors_dt(&mut doors, 0.1, ct_now);
    }
    let open_gate = doors.door_by_tag("windshear_exit_gate").unwrap();
    assert!(!open_gate.is_locked() && open_gate.phase.is_open_or_opening());
    let unlocked_portal = ctrl.interact(portal_pos, [1.0, 0.0, 0.0], &mut doors).expect("travel to SouthernShelf_P after eye return");
    assert_eq!(unlocked_portal.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
    assert_eq!(unlocked_portal.level_travel.as_ref().map(|t| t.destination_map.as_str()), Some("SouthernShelf_P"));
}

#[test]
fn wb9_knuckle_dragger_enraged_below_50_pct_and_killable() {
    let origin = [0.0f32, 0.0, 0.0];
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);
    save.record_boss_intro_shown(BOSS_ID_KNUCKLE_DRAGGER);

    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, save, LevelTravelPortalSet::empty());

    assert!(ctrl.actor_position("knuckle_dragger").is_some(), "KD spawned");
    assert_eq!(ctrl.boss_signature_phase("knuckle_dragger"), Some(BossSignaturePhase::Standard));
    assert!(!ctrl.is_boss_enraged("knuckle_dragger"));

    // Drop Knuckle Dragger below 50% HP -> enters enraged frenzy and emits cue + roar SFX.
    let kd_cur = ctrl.actor_position("knuckle_dragger").unwrap();
    let kd_max_hp = ctrl.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap().max_health;
    let dmg_out = ctrl.apply_weapon_damage_to_actor("knuckle_dragger", kd_cur, 120.0, kd_max_hp * 0.58, &mut doors);
    assert!(dmg_out.total_damage_dealt > 0.0);
    assert!(ctrl.is_boss_enraged("knuckle_dragger"), "Knuckle Dragger must enter enraged frenzy below 50% HP");
    let f = ctrl.step(0.1, [kd_cur[0] - 420.0, kd_cur[1], kd_cur[2]], 0.0, &mut doors);
    assert!(f.boss_signature_cues.iter().any(|c| c.actor_id == "knuckle_dragger" && c.cue_tag == "kd_enraged_frenzy"));

    // Remains cleanly killable after entering enraged frenzy!
    let kill = ctrl.apply_weapon_damage_to_actor("knuckle_dragger", kd_cur, 120.0, kd_max_hp, &mut doors);
    assert!(kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER), "enraged Knuckle Dragger must remain cleanly killable");
}

#[test]
fn wb9_boom_bewm_cannon_dismount_and_dual_boss_gate_unlock() {
    let origin = [0.0f32, 0.0, 100.0];
    let mut save = CampaignSaveState::default();
    save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
    save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    save.start_mission(MISSION_BEST_MINION_EVER, true);
    save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
    save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);

    let mut doors = DoorsState::from_doors(vec![make_synthetic_locked_door(DOOR_TAG_BOOM_BEWM_GATE, DoorLockState::LockedByStory { reason: "Defeat Boom & Bewm".to_string(), })]);
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, save.clone(), LevelTravelPortalSet::empty());

    // 1. Initial phases: Boom mounted on Big Bertha, Bewm flanker.
    assert_eq!(ch2.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomCannonMounted));
    assert_eq!(ch2.boss_signature_phase("bewm"), Some(BossSignaturePhase::BewmClusterFlanker));

    let boom_pos = ch2.actor_position("boom").unwrap();
    let player_pos = [boom_pos[0] - 650.0, boom_pos[1], boom_pos[2]];

    // 2. Drop Boom below 60% HP -> dismounts Big Bertha (`BoomDismounted`) and emits cue!
    let (boom_shield, boom_max_hp) = {
        let b = ch2.actors.iter().find(|a| a.id == "boom").unwrap();
        (b.shield, b.max_health)
    };
    let _ = ch2.apply_weapon_damage_to_actor("boom", boom_pos, 90.0, boom_shield + boom_max_hp * 0.45, &mut doors);
    assert_eq!(ch2.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomDismounted), "Boom must dismount Big Bertha once HP drops below 60%");
    let f_dismount = ch2.step(0.05, player_pos, 0.0, &mut doors);
    assert!(f_dismount.boss_signature_cues.iter().any(|c| c.actor_id == "boom" && c.cue_tag == "boom_cannon_dismount"), "Boom dismount must emit boom_cannon_dismount cue");

    // 3. Path B check: damaging Big Bertha below 60% HP also dismounts a full-HP Boom!
    let mut ch2_turret = EarlyCampaignController::for_map("SouthernShelf_P", origin, save, LevelTravelPortalSet::empty());
    let mut turret_doors = DoorsState::empty();
    assert_eq!(ch2_turret.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomCannonMounted));
    let bertha_pos = ch2_turret.interactables().get_by_id(INTERACTABLE_BIG_BERTHA_TURRET).unwrap().position_uu;
    let _ = ch2_turret.apply_weapon_damage_at(bertha_pos, 40.0, BIG_BERTHA_TURRET_HP * 0.50, &mut turret_doors);
    assert_eq!(ch2_turret.boss_signature_phase("boom"), Some(BossSignaturePhase::BoomDismounted), "Boom must dismount when Big Bertha HP drops below 60%");

    // 4. Dual-boss completion gate: killing ONLY Boom leaves gate strictly LOCKED!
    let kill_boom = ch2.apply_weapon_damage_to_actor("boom", boom_pos, 90.0, 2_500.0, &mut doors);
    assert!(kill_boom.defeated_boss_ids.is_empty());
    assert!(!ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
    assert!(doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap().is_locked(), "boom_bewm_gate MUST remain locked when only Boom has been defeated");

    // 5. Killing Bewm too completes dual boss and unlocks + opens boom_bewm_gate cleanly!
    let bewm_kill_pos = ch2.actor_position("bewm").unwrap();
    let kill_bewm = ch2.apply_weapon_damage_to_actor("bewm", bewm_kill_pos, 90.0, 3_500.0, &mut doors);
    assert!(kill_bewm.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM), "defeating BOTH Boom and Bewm must complete BOSS_ID_BOOM_BEWM");
    assert!(ch2.save_state().is_boss_defeated(BOSS_ID_BOOM_BEWM));
    let gate = doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).unwrap();
    assert!(!gate.is_locked() && gate.phase.is_open_or_opening());
}

#[test]
fn wb9_captain_flynt_flame_deck_fire_immune_phases_and_ice_portal_unlock() {
    let origin = [0.0f32, 0.0, 100.0];
    let mut save = CampaignSaveState::default();
    save.start_mission(MISSION_CLEANING_UP_THE_BERG, false);
    save.complete_mission(MISSION_CLEANING_UP_THE_BERG);
    save.start_mission(MISSION_BEST_MINION_EVER, true);
    save.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
    save.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
    save.record_boss_intro_shown(BOSS_ID_SIR_HAMMERLOCK);
    save.record_boss_intro_shown(BOSS_ID_BOOM_BEWM);
    save.record_boss_defeated(BOSS_ID_BOOM_BEWM);
    save.record_boss_intro_shown(BOSS_ID_CAPTAIN_FLYNT);

    let mut doors = DoorsState::empty();
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, save, LevelTravelPortalSet::empty());
    let _ = ch2.step(0.05, origin, 0.0, &mut doors);

    assert_eq!(ch2.boss_signature_phase("captain_flynt"), Some(BossSignaturePhase::FlyntDeckSkirmish));
    assert!(!ch2.is_boss_fire_immune("captain_flynt"));

    // Ship exit portal to `Ice_P` starts strictly locked before Flynt dies.
    let ship_pos = ch2.portals().find_portal("SouthernShelfShipToIce").expect("ship portal").position;
    let locked_ship = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut doors).expect("locked ship portal");
    assert_eq!(locked_ship.kind, EarlyCampaignInteractKind::PortalLocked);

    // Drop Captain Flynt below 60% HP -> enters fiery deck-valve telegraph + emits flame taunt VO!
    let flynt_pos = ch2.actor_position("captain_flynt").unwrap();
    let (flynt_shield, flynt_max_hp) = {
        let fl = ch2.actors.iter().find(|a| a.id == "captain_flynt").unwrap();
        (fl.shield, fl.max_health)
    };
    let _ = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_pos, 100.0, flynt_shield + flynt_max_hp * 0.45, &mut doors);
    assert_eq!(ch2.boss_signature_phase("captain_flynt"), Some(BossSignaturePhase::FlyntDeckBurstTelegraph));
    assert!(ch2.is_boss_enraged("captain_flynt"));

    let deck_player = [flynt_pos[0] - 500.0, flynt_pos[1], flynt_pos[2]];
    let f_tele = ch2.step(0.1, deck_player, 0.0, &mut doors);
    assert!(f_tele.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_FLAME_TAUNT)), "Flynt flame phase must emit cooked VO_EP2_FLYNT_FLAME_TAUNT");
    assert!(f_tele.boss_signature_cues.iter().any(|c| c.actor_id == "captain_flynt" && c.cue_tag == "flynt_deck_valve_telegraph"));

    // Advance past telegraph (1.2 s) -> enters FireImmune flame-cloak enraged window!
    let mut saw_ignite = false;
    for _ in 0..16 {
        let f = ch2.step(0.1, deck_player, 0.0, &mut doors);
        if f.boss_signature_cues
            .iter()
            .any(|c| c.actor_id == "captain_flynt" && c.cue_tag == "flynt_flame_cloak_ignite")
        {
            saw_ignite = true;
        }
        if ch2.boss_signature_phase("captain_flynt")
            == Some(BossSignaturePhase::FlyntFlameCloakEnraged)
        {
            break;
        }
    }
    assert!(saw_ignite);
    assert!(ch2.is_boss_fire_immune("captain_flynt"), "Captain Flynt must be FireImmune during FlyntFlameCloakEnraged");

    // Fire damage is resisted to 0.0 during flame cloak, whereas non-fire & headshots deal boosted damage!
    let flynt_now = ch2.actor_position("captain_flynt").unwrap();
    let hp_before_fire = ch2.actors.iter().find(|a| a.id == "captain_flynt").unwrap().health;
    let fire_res = ch2.apply_elemental_weapon_damage_to_actor("captain_flynt", flynt_now, 100.0, 250.0, StoryDamageElement::Fire, &mut doors);
    assert_eq!(fire_res.total_damage_dealt, 0.0, "Fire damage must be resisted while Captain Flynt is FireImmune");
    let hp_after_fire = ch2.actors.iter().find(|a| a.id == "captain_flynt").unwrap().health;
    assert_eq!(hp_before_fire, hp_after_fire);

    // Non-fire precision headshot receives bonus crit multiplier during flame phase!
    let head_hit = [ flynt_now[0], flynt_now[1], flynt_now[2] + 0.86 * StoryActorArchetype::BossCaptainFlynt.capsule_height_uu(), ];
    let shock_crit = ch2.apply_elemental_weapon_damage_to_actor("captain_flynt", head_hit, 10.0, 100.0, StoryDamageElement::Shock, &mut doors);
    assert!(shock_crit.is_critical);
    let expected_crit = 100.0 * EARLY_CAMPAIGN_CRIT_MULTIPLIER * FLYNT_NON_FIRE_CRIT_BONUS_MULT;
    assert!((shock_crit.total_damage_dealt - expected_crit).abs() < 0.5, "expected boosted non-fire crit {expected_crit:?}, got {:?}", shock_crit.total_damage_dealt);

    // Advance past flame-cloak duration (5.0 s) -> enters cooldown vent window (no longer FireImmune).
    for _ in 0..55 {
        let _ = ch2.step(0.1, deck_player, 0.0, &mut doors);
        if ch2.boss_signature_phase("captain_flynt")
            == Some(BossSignaturePhase::FlyntFlameCloakCooldown)
        {
            break;
        }
    }
    assert_eq!(ch2.boss_signature_phase("captain_flynt"), Some(BossSignaturePhase::FlyntFlameCloakCooldown));
    assert!(!ch2.is_boss_fire_immune("captain_flynt"));

    // Defeat Captain Flynt -> emits cooked VO_EP2_FLYNT_DEFEAT and unlocks Ice_P ship portal!
    let flynt_kill_pos = ch2.actor_position("captain_flynt").unwrap();
    let kill = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_kill_pos, 100.0, 5_000.0, &mut doors);
    assert!(kill.defeated_boss_ids.iter().any(|b| b == BOSS_ID_CAPTAIN_FLYNT));
    let f_after_kill = ch2.step(0.05, deck_player, 0.0, &mut doors);
    assert!(f_after_kill.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_DEFEAT)), "Flynt defeat must emit cooked VO_EP2_FLYNT_DEFEAT");
    let travel = ch2.interact(ship_pos, [1.0, 0.0, 0.0], &mut doors).expect("unlocked ship portal").level_travel.expect("Ice_P level travel");
    assert_eq!(travel.destination_map, "Ice_P");
}

#[test]
fn wb9_chapter3_full_reiss_power_core_socket_gate_and_reload_persistence() {
    use ow_assets::scene::ExportKey;
    use crate::doors::DoorMotion;
    use crate::frame::Affine;
    use ow_save::decode_campaign_kv;

    let origin = [0.0f32, 0.0, 0.0];
    let syn_car = [620.0f32, -260.0, 30.0];
    let syn_reiss = [1900.0f32, 420.0, 50.0];
    let syn_gate = [4400.0f32, -600.0, 90.0];
    let anchors = CookedChapter3Anchors {
        catch_a_ride_terminal: Some(syn_car),
        reiss_camp: Some(syn_reiss),
        sanctuary_gate: Some(syn_gate),
    };

    let make_outer_gate_door = || Door {
        key: ExportKey { level: 0, export: 701 },
        path: "SynIce.PersistentLevel.SanctuaryOuterGate_0".to_string(),
        mesh: "Prop_Sanctuary.Meshes.SanctuaryGate_01".to_string(),
        display_name: "Gate".to_string(),
        rest_affine: Affine::IDENTITY,
        local_min: [-30.0, -140.0, 0.0],
        local_max: [30.0, 140.0, 260.0],
        motion: DoorMotion::Slide {
            delta_local: [0.0, 0.0, 260.0],
        },
        travel_seconds: 0.9,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source: None,
        collision_enabled: true,
        world_min: [syn_gate[0] - 30.0, syn_gate[1] - 140.0, syn_gate[2]],
        world_max: [syn_gate[0] + 30.0, syn_gate[1] + 140.0, syn_gate[2] + 260.0],
        rest_world_min: [syn_gate[0] - 30.0, syn_gate[1] - 140.0, syn_gate[2]],
        rest_world_max: [syn_gate[0] + 30.0, syn_gate[1] + 140.0, syn_gate[2] + 260.0],
        lock_state: DoorLockState::Unlocked,
        story_tag: None,
        attachments: Vec::new(),
    };

    let mut doors = DoorsState::from_doors(vec![make_outer_gate_door()]);
    let mut ch3 = EarlyCampaignController::for_map("Ice_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);

    // 1. Arrival: binds Sanctuary Outer Gate strictly LOCKED, portal LOCKED, emits Scooter arrival VO.
    let f1 = ch3.step(0.05, origin, 0.0, &mut doors);
    assert!(f1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_ARRIVAL_SCOOTER)), "Ch3 arrival must emit cooked VO_EP3_ARRIVAL_SCOOTER");
    let bound_gate = doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).expect("Sanctuary Outer Gate auto-bound");
    assert!(bound_gate.is_locked() && bound_gate.phase == DoorPhase::Closed);

    // Trying to interact with Power Socket before collecting Power Core must NOT unlock the gate!
    let socket_pos = ch3.interactables().get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET).expect("power socket present").position_uu;
    let premature = ch3.interact(socket_pos, [1.0, 0.0, 0.0], &mut doors);
    assert!(premature.is_none() || premature.as_ref().map(|o| o.kind) == Some(EarlyCampaignInteractKind::PortalLocked), "Power socket must refuse activation before Power Core is collected");
    assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap().is_locked());

    let locked_portal = ch3.interact(syn_gate, [1.0, 0.0, 0.0], &mut doors).expect("locked Sanctuary_P portal");
    assert_eq!(locked_portal.kind, EarlyCampaignInteractKind::PortalLocked);

    // 2. Activate Catch-A-Ride -> emits Scooter Catch-A-Ride online VO.
    let car_out = ch3.interact([syn_car[0] - 40.0, syn_car[1], syn_car[2]], [1.0, 0.0, 0.0], &mut doors).expect("activate Catch-A-Ride");
    assert_eq!(car_out.kind, EarlyCampaignInteractKind::ActivatedCatchARide);
    let f_car = ch3.step(0.05, syn_car, 0.0, &mut doors);
    assert!(f_car.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_CATCH_A_RIDE_ONLINE)));

    // 3. Approach Corporal Reiss -> emits one-shot distress VO; clear ambush bandits -> drops Power Core!
    let f_distress = ch3.step(0.05, [syn_reiss[0] - 800.0, syn_reiss[1], syn_reiss[2]], 0.0, &mut doors);
    assert!(f_distress.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_DISTRESS)), "approaching Reiss camp must emit cooked VO_EP3_REISS_DISTRESS");
    // Distress VO must be strictly one-shot on subsequent ticks.
    let f_distress2 = ch3.step(0.05, [syn_reiss[0] - 750.0, syn_reiss[1], syn_reiss[2]], 0.0, &mut doors);
    assert!(!f_distress2.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_DISTRESS)));
    assert!(ch3.actor_position("corporal_reiss").is_some(), "Corporal Reiss friendly NPC must be present at Reiss camp");

    let bandit_positions: Vec<[f32; 3]> = ch3.actors.iter().filter(|a| a.encounter_tag == Some("reiss_bandit_wave") && a.alive).map(|a| a.feet_pos_uu).collect();
    assert_eq!(bandit_positions.len(), 2);
    for bp in bandit_positions {
        let _ = ch3.apply_weapon_damage_at(bp, 80.0, 500.0, &mut doors);
    }
    assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));
    let f_cleared = ch3.step(0.05, syn_reiss, 0.0, &mut doors);
    assert!(f_cleared.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_REISS_BANDITS_CLEARED)));

    // 4. Pick up Sanctuary Power Core -> sets FLAG_POWER_CORE_COLLECTED; gate & portal STAY LOCKED!
    let core_pos = ch3.interactables().get_by_id(INTERACTABLE_REISS_POWER_CORE).expect("Power Core dropped").position_uu;
    let pick_out = ch3.interact([core_pos[0] - 30.0, core_pos[1], core_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("pick up Power Core");
    assert_eq!(pick_out.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert!(!ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap().is_locked());
    let f_picked = ch3.step(0.05, core_pos, 0.0, &mut doors);
    assert!(f_picked.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_POWER_CORE_PICKUP)));
    // Active objective waypoint & beacon now guide the player to the Sanctuary Gate power socket!
    let (wp_socket, _) = ch3.active_objective_waypoint().expect("socket waypoint");
    assert_eq!(wp_socket, socket_pos);
    assert!(ch3.world_objective_beacons().iter().any(|b| b.position == socket_pos), "Power socket must emit a 3D objective beacon once Power Core is collected");

    // Mid-pickup reload check: reloading with FLAG_POWER_CORE_COLLECTED keeps gate & portal LOCKED!
    let mid_kv = encode_campaign_kv(ch3.save_state());
    let mid_save = decode_campaign_kv(&mid_kv).expect("decode mid-pickup save");
    let mut mid_doors = DoorsState::from_doors(vec![make_outer_gate_door()]);
    let mut mid_reload = EarlyCampaignController::for_map("Ice_P", origin, mid_save, LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);
    let _ = mid_reload.step(0.05, origin, 0.0, &mut mid_doors);
    assert!(mid_doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap().is_locked(), "reloading after pickup but before socket install must keep Sanctuary gate locked");
    assert_eq!(mid_reload.interact(syn_gate, [1.0, 0.0, 0.0], &mut mid_doors).unwrap().kind, EarlyCampaignInteractKind::PortalLocked);

    // 5. Install Power Core at Sanctuary Outer Gate socket -> unlocks & opens door + portal + Roland VO!
    let sock_out = ch3.interact([socket_pos[0] - 30.0, socket_pos[1], socket_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("install Power Core");
    assert_eq!(sock_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(sock_out.unlocked_door_tags.iter().any(|t| t == DOOR_TAG_SANCTUARY_OUTER_GATE));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    assert_eq!(ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY), MissionSaveStatus::Completed);
    let open_gate = doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).unwrap();
    assert!(!open_gate.is_locked() && open_gate.phase.is_open_or_opening());
    let f_powered = ch3.step(0.05, socket_pos, 0.0, &mut doors);
    assert!(f_powered.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP3_SANCTUARY_GATE_POWERED)), "powering Sanctuary outer gate must emit cooked VO_EP3_SANCTUARY_GATE_POWERED");

    let travel = ch3.interact(syn_gate, [1.0, 0.0, 0.0], &mut doors).expect("unlocked Sanctuary_P portal").level_travel.expect("Sanctuary_P travel target");
    assert_eq!(travel.destination_map, "Sanctuary_P");

    // 6. Post-install save/reload restores Sanctuary Outer Gate UNLOCKED & OPEN and portal UNLOCKED!
    let done_kv = encode_campaign_kv(ch3.save_state());
    let done_save = decode_campaign_kv(&done_kv).expect("decode post-install save");
    let mut reload_doors = DoorsState::from_doors(vec![make_outer_gate_door()]);
    let mut reloaded = EarlyCampaignController::for_map("Ice_P", origin, done_save, LevelTravelPortalSet::empty()).with_cooked_chapter3_anchors(anchors);
    let _ = reloaded.step(0.05, origin, 0.0, &mut reload_doors);
    let rel_gate = reload_doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).expect("outer gate bound on reload");
    assert!(!rel_gate.is_locked() && rel_gate.phase.is_open_or_opening(), "Sanctuary Outer Gate must restore unlocked & open on save/map reload");
    let rel_travel = reloaded.interact(syn_gate, [1.0, 0.0, 0.0], &mut reload_doors).expect("reloaded Sanctuary_P portal");
    assert_eq!(rel_travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);
}

#[test]
fn wb9_ch2_ch3_and_sanctuary_cooked_wwise_vo_hooks_fire_idempotently_one_shot() {
    use ow_save::decode_campaign_kv;

    let origin = [0.0f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    // 1. Chapter 2: Liar's Berg arrival VO + Hammerlock greeting VO + Boom & Bewm + Flynt taunt/defeat VO.
    let mut ch2 = EarlyCampaignController::for_map("SouthernShelf_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let hl_pos = ch2.actor_position("sir_hammerlock").unwrap();
    let far_ch2 = [hl_pos[0] - 2_000.0, hl_pos[1], hl_pos[2]];
    let f_ch2_1 = ch2.step(0.05, far_ch2, 0.0, &mut doors);
    assert!(f_ch2_1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_LIARS_BERG_ARRIVAL)), "Ch2 arrival must emit cooked VO_EP2_LIARS_BERG_ARRIVAL");

    let f_hl_intro = ch2.step(0.05, [hl_pos[0] - 400.0, hl_pos[1], hl_pos[2]], 0.0, &mut doors);
    assert!(f_hl_intro.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_HAMMERLOCK_GREETING)), "Hammerlock intro must emit cooked VO_EP2_HAMMERLOCK_GREETING");
    // Talking to Hammerlock immediately after must NOT duplicate the one-shot greeting VO!
    let _ = ch2.interact([hl_pos[0] - 40.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors);
    let f_hl_talk = ch2.step(5.0, hl_pos, 0.0, &mut doors);
    assert!(!f_hl_talk.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_HAMMERLOCK_GREETING)), "VO_EP2_HAMMERLOCK_GREETING must be strictly one-shot idempotent");

    // Destroy fuse box -> approach Boom & Bewm -> emits cooked encounter + taunt VO once!
    let fuse_pos = ch2.interactables().get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX).unwrap().position_uu;
    let _ = ch2.apply_weapon_damage_at(fuse_pos, 60.0, 200.0, &mut doors);
    let boom_pos = ch2.actor_position("boom").unwrap();
    let f_bb_vo = ch2.step(0.05, [boom_pos[0] - 400.0, boom_pos[1], boom_pos[2]], 0.0, &mut doors);
    assert!(f_bb_vo.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_BOOM_BEWM_ENCOUNTER)));
    assert!(f_bb_vo.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_BOOM_BEWM_TAUNT)));

    // Defeat Boom & Bewm -> approach Flynt -> emits cooked taunt VO, then defeat VO on kill!
    let bewm_pos = ch2.actor_position("bewm").unwrap();
    let _ = ch2.apply_weapon_damage_to_actor("boom", boom_pos, 90.0, 2_500.0, &mut doors);
    let _ = ch2.apply_weapon_damage_to_actor("bewm", bewm_pos, 90.0, 3_500.0, &mut doors);
    let _ = ch2.step(5.0, origin, 0.0, &mut doors);
    let flynt_pos = ch2.actor_position("captain_flynt").unwrap();
    let f_flynt_vo = ch2.step(0.05, [flynt_pos[0] - 400.0, flynt_pos[1], flynt_pos[2]], 0.0, &mut doors);
    assert!(f_flynt_vo.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_TAUNT)));
    let _ = ch2.apply_weapon_damage_to_actor("captain_flynt", flynt_pos, 100.0, 5_000.0, &mut doors);
    let f_flynt_dead = ch2.step(0.05, flynt_pos, 0.0, &mut doors);
    assert!(f_flynt_dead.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP2_FLYNT_DEFEAT)));

    // 2. Sanctuary Plaza first arrival welcome bark fires once and does NOT replay on save reload!
    let mut sanc = EarlyCampaignController::for_map("Sanctuary_P", origin, CampaignSaveState::default(), LevelTravelPortalSet::empty());
    let f_sanc_1 = sanc.step(0.05, origin, 0.0, &mut doors);
    assert!(f_sanc_1.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_SANCTUARY_FIRST_ARRIVAL)), "Sanctuary Plaza first arrival must emit cooked VO_SANCTUARY_FIRST_ARRIVAL");
    assert!(sanc.save_state().has_story_flag(FLAG_SANCTUARY_ARRIVAL_VO_PLAYED));

    let sanc_kv = encode_campaign_kv(sanc.save_state());
    let sanc_restored = decode_campaign_kv(&sanc_kv).expect("decode Sanctuary save");
    let mut sanc_reload = EarlyCampaignController::for_map("Sanctuary_P", origin, sanc_restored, LevelTravelPortalSet::empty());
    let f_sanc_reload = sanc_reload.step(0.05, origin, 0.0, &mut doors);
    assert!(!f_sanc_reload.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_SANCTUARY_FIRST_ARRIVAL)), "Sanctuary first-arrival bark must NOT replay after save/reload");
}

#[test]
fn p5_12_pacing_hysteresis_cooked_checkin_and_switch_gating() {
    let (o, mut d) = ([0.0; 3], DoorsState::empty());
    let ct_of = |f: &EarlyCampaignFrameOutput| f.actors.iter().find(|a| a.id == "claptrap").unwrap().clone();
    // 1. Live BL2 (`oracle_v2/run_v2.log`): on cooked escort legs Claptrap rolls uninterrupted
    //    all the way (~3,200 uu) straight to the cooked Kismet wait gate even when the player
    //    stands completely still at spawn, with ZERO mid-snowfield stops and ZERO servo spam!
    let r1 = [3_200.0, 0.0, 0.0];
    let mut g = [None; Chapter1RendezvousRole::COUNT];
    g[Chapter1RendezvousRole::SnowfieldRidge1.index()] = Some(CookedRendezvousGate {
        role: Chapter1RendezvousRole::SnowfieldRidge1,
        trigger: CookedTriggerShape::Aabb { min_uu: [r1[0] - 200.0, -200.0, -100.0], max_uu: [r1[0] + 200.0, 200.0, 200.0] },
        secondary_trigger: None, claptrap_wait_node_uu: r1, claptrap_action_node_uu: None,
    });
    let mut cc = EarlyCampaignController::for_map("Glacial_P", o, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty())
        .with_cooked_chapter1_anchors(CookedChapter1Anchors { rendezvous_gates: g, ..Default::default() });
    let _ = cc.step(0.05, o, 0.0, &mut d);
    let sw = cc.interactables().get_by_id(INTERACTABLE_CLAPTRAP_POWER_SWITCH).unwrap().position_uu;
    assert!(cc.interact(sw, [1.0, 0.0, 0.0], &mut d).is_none());
    cc.skip_opening_cinematic();

    let mut servo_spam_count = 0usize;
    let mut paused_on_midfield_leash = false;
    for _ in 0..80 {
        let f = cc.step(0.1, o, 0.0, &mut d);
        let c = ct_of(&f);
        if c.feet_pos_uu[0] > 950.0 && c.feet_pos_uu[0] < 1_300.0 && c.anim_role == StoryAnimRole::Wave {
            paused_on_midfield_leash = true;
        }
        servo_spam_count += f
            .world_sfx_events
            .iter()
            .filter(|s| CLAPTRAP_SERVO_POOL.contains(&s.event_name) || CLAPTRAP_RUN_SHORT_SFX.contains(&s.event_name))
            .count();
    }
    assert!(paused_on_midfield_leash, "gentle mid-snowfield leash must pause Claptrap around ~1,100 uu when player stays at spawn");
    // As player walks along behind Claptrap (stopping 500 uu short of r1), Claptrap resumes cleanly
    // and reaches r1 wait gate with zero servo / Run_Short spam!
    for _ in 0..160 {
        let c_now = cc.actor_position("claptrap").unwrap();
        let follow_x = (c_now[0] - 400.0).clamp(0.0, r1[0] - 500.0);
        let f = cc.step(0.1, [follow_x, 0.0, 0.0], 0.0, &mut d);
        servo_spam_count += f
            .world_sfx_events
            .iter()
            .filter(|s| CLAPTRAP_SERVO_POOL.contains(&s.event_name) || CLAPTRAP_RUN_SHORT_SFX.contains(&s.event_name))
            .count();
    }
    assert_eq!(servo_spam_count, 0, "Claptrap escort must emit zero servo / Run_Short spam");
    let ce = ct_of(&cc.step(0.1, [r1[0] - 500.0, 0.0, 0.0], 0.0, &mut d));
    assert!(
        xy_dist_sq(ce.feet_pos_uu, r1).is_some_and(|x| x <= 625.0) && ce.anim_role == StoryAnimRole::Wave,
        "Claptrap must reach cooked rendezvous gate r1 and wait there (pos={:?}, role={:?})",
        ce.feet_pos_uu,
        ce.anim_role
    );
    cc.pistol_cabinet_unlocked = true;
    assert!(cc.interact(sw, [1.0, 0.0, 0.0], &mut d).is_none(), "cooked switch requires pistol");
}

#[test]
fn w6_10_smooth_curved_yaw_slew_prevents_snaps_across_multi_corner_path() {
    let mut doors = DoorsState::empty();
    let origin = [0.0f32, 0.0, 0.0];
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    ctrl.skip_opening_cinematic();
    // Multi-corner L + U path with two 90-degree turns and a 180-degree reversal.
    let corners = vec![ [200.0, 0.0, 0.0], [200.0, 200.0, 0.0], [0.0, 200.0, 0.0], [0.0, 400.0, 0.0], ];
    if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.feet_pos_uu = [0.0, 0.0, 0.0];
        ct.yaw_rad = 0.0;
        ct.set_move_path(corners.clone());
    }
    let dt = 0.05f32;
    let max_allowed_step = CLAPTRAP_TURN_RATE_RAD_PER_SEC * dt + 1e-3;
    let mut prev_yaw = 0.0f32;
    let mut saw_positive_turn = false;
    for _ in 0..220 {
        let ct_pos = ctrl.actor_position("claptrap").unwrap();
        let out = ctrl.step(dt, ct_pos, 0.0, &mut doors);
        let ct = out.actors.iter().find(|a| a.id == "claptrap").unwrap();
        let delta = shortest_yaw_delta_rad(prev_yaw, ct.yaw_rad).abs();
        assert!(delta <= max_allowed_step, "single-tick yaw change {delta:?} exceeded smooth rate bound {max_allowed_step:?}");
        if delta > 0.01 {
            saw_positive_turn = true;
        }
        prev_yaw = ct.yaw_rad;
    }
    assert!(saw_positive_turn, "Claptrap must visibly turn across multi-corner path");
    let end_pos = ctrl.actor_position("claptrap").unwrap();
    let end_dist = sqrt_f64(dist_sq_f64(end_pos, *corners.last().unwrap()).unwrap());
    assert!(end_dist <= 25.0, "Claptrap must smoothly reach final multi-corner waypoint (dist={end_dist:?})");
}

#[test]
fn w6_10_held_prop_lifecycle_for_shovel_echo_and_kd_claptrap_eye_plus_southern_shelf_blind() {
    let mut doors = DoorsState::empty();
    let origin = [0.0f32, 0.0, 0.0];
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    // Helper to advance in safe 1.0 s increments (under `sanitize_dt`'s per-step clamp).
    let step_secs = |c: &mut EarlyCampaignController, d: &mut DoorsState, total: f32| {
        let mut rem = total;
        let mut last = None;
        while rem > 1e-4 {
            let dt = rem.min(1.0);
            rem -= dt;
            last = Some(c.step(dt, origin, 0.0, d));
        }
        last.expect("at least one step")
    };

    // 1. Act 1 snow digging: Claptrap holds Shovel before 22.75 s and drops it at 22.75 s.
    let f_dig = step_secs(&mut ctrl, &mut doors, 5.0);
    let ct_dig = f_dig.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct_dig.held_prop(), StoryHeldPropKind::Shovel);

    let f_post_shovel = step_secs(&mut ctrl, &mut doors, 18.5); // 23.5 s >= 22.75 s
    let ct_post = f_post_shovel.actors.iter().find(|a| a.id == "claptrap").unwrap();
    assert_eq!(ct_post.held_prop(), StoryHeldPropKind::None);

    // 2. Act 2 ECHO handover: Claptrap holds EchoDevice during pickup..handover and releases it on handover.
    let _ = step_secs(&mut ctrl, &mut doors, 7.0); // enters Act 2 (~0.43 s)
    let f_act2_early = step_secs(&mut ctrl, &mut doors, 5.0); // ~5.43 s
    assert_eq!(f_act2_early.actors.iter().find(|a| a.id == "claptrap").unwrap().held_prop(), StoryHeldPropKind::None);
    let f_echo_hold = step_secs(&mut ctrl, &mut doors, 8.0); // ~13.43 s
    assert_eq!(f_echo_hold.actors.iter().find(|a| a.id == "claptrap").unwrap().held_prop(), StoryHeldPropKind::EchoDevice);
    let mut saw_handover_vo = false;
    let mut f_echo_handed = f_echo_hold;
    for _ in 0..8 {
        f_echo_handed = ctrl.step(0.25, origin, 0.0, &mut doors);
        if f_echo_handed
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_ECHO_HANDOVER))
        {
            saw_handover_vo = true;
        }
    }
    assert_eq!(f_echo_handed.actors.iter().find(|a| a.id == "claptrap").unwrap().held_prop(), StoryHeldPropKind::None);
    assert!(f_echo_handed.hud_bootup.is_some_and(|b| b.active));
    assert!(saw_handover_vo, "ECHO handover must emit authentic VO_EP1_ECHO_HANDOVER");

    // 3. Eye-Rip ToggleEyeOff (8.20 s) -> Knuckle Dragger cutscene prop holds ClaptrapEye;
    //    live combat Knuckle Dragger holds ClaptrapEye until defeated!
    ctrl.eye_rip_cutscene = Some(EyeRipCutsceneState::new(
        0.0,
        EYE_RIP_CUTSCENE_DURATION_SEC,
        0,
        false,
        origin,
        0.0,
        false,
    ));
    let f_pre_rip = step_secs(&mut ctrl, &mut doors, 5.0);
    let kd_prop_pre = f_pre_rip.actors.iter().find(|a| a.id == "eye_rip_knuckle_dragger_prop").unwrap();
    assert_eq!(kd_prop_pre.held_prop(), StoryHeldPropKind::None);

    let f_post_rip = step_secs(&mut ctrl, &mut doors, 3.5); // 8.5 s >= 8.20 s
    let kd_prop_post = f_post_rip.actors.iter().find(|a| a.id == "eye_rip_knuckle_dragger_prop").unwrap();
    assert_eq!(kd_prop_post.held_prop(), StoryHeldPropKind::ClaptrapEye);

    // Finish Eye-Rip and activate Knuckle Dragger combat encounter.
    let _ = step_secs(&mut ctrl, &mut doors, 4.0);
    ctrl.activate_encounter_actors("knuckle_dragger_wave");
    let f_kd_live = ctrl.step(0.05, origin, 0.0, &mut doors);
    let kd_live = f_kd_live.actors.iter().find(|a| a.id == "knuckle_dragger").unwrap();
    assert_eq!(kd_live.held_prop(), StoryHeldPropKind::ClaptrapEye);

    // Defeat Knuckle Dragger -> releases ClaptrapEye immediately!
    let _ = ctrl.apply_weapon_damage_at(kd_live.feet_pos_uu, 120.0, 9_999.0, &mut doors);
    let f_kd_dead = ctrl.step(0.05, origin, 0.0, &mut doors);
    if let Some(kd_after) = f_kd_dead.actors.iter().find(|a| a.id == "knuckle_dragger") {
        assert_eq!(kd_after.held_prop(), StoryHeldPropKind::None);
    }

    // 4. SouthernShelf_P Chapter 2 persists Claptrap's blinded state even after clearing
    //    Liar's Berg bandits and ONLY restores his eye when Hammerlock repairs it!
    let mut carry = ctrl.save_state().clone();
    carry.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    carry.mark_story_flag(FLAG_LIARS_BERG_CLEARED);
    let mut ss = EarlyCampaignController::for_map("SouthernShelf_P", origin, carry, LevelTravelPortalSet::empty());
    assert!(ss.is_claptrap_blinded(), "SouthernShelf_P must keep Claptrap blinded even with FLAG_LIARS_BERG_CLEARED until FLAG_HAMMERLOCK_MET");
    let hl_pos = ss.actor_position("sir_hammerlock").unwrap();
    let _ = ss.interact([hl_pos[0] - 40.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut doors).expect("Hammerlock eye repair");
    assert!(!ss.is_claptrap_blinded(), "Sir Hammerlock repair beat must restore Claptrap's sight");
}

#[test]
fn claptrap_wait_leash_wide_container_door_clearance_and_servo_cooldown() {
    let origin = [0.0f32; 3];
    // 1. Wide HyperionContainerDoor (`InterpActor_2`) blocks Claptrap across its full leaf width.
    let mut wide_gate = make_synthetic_locked_door("HyperionContainerDoor", DoorLockState::LockedByStory { reason: "Follow Claptrap".into() });
    wide_gate.path = "Glacial_Dynamic.InterpActor_2".into();
    wide_gate.story_tag = Some(DOOR_TAG_GLACIAL_CREVASSE_CONTAINER.into());
    wide_gate.collision_source = Some(1732);
    wide_gate.rest_world_min = [580.0, -240.0, 0.0];
    wide_gate.rest_world_max = [620.0, 240.0, 350.0];
    wide_gate.world_min = wide_gate.rest_world_min;
    wide_gate.world_max = wide_gate.rest_world_max;
    let mut doors = DoorsState::from_doors(vec![wide_gate]);
    let mut ctrl = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    ctrl.skip_opening_cinematic();
    if let Some(ct) = ctrl.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.feet_pos_uu = [300.0, 180.0, 0.0]; // offset 180 uu laterally from gate center!
        ct.set_move_target([900.0, 180.0, 0.0]);
    }
    for _ in 0..30 {
        let ct = ctrl.actor_position("claptrap").unwrap();
        let _ = ctrl.step(0.1, ct, 0.0, &mut doors);
    }
    assert!(ctrl.actor_position("claptrap").unwrap()[0] < 540.0, "Claptrap must not clip wing of closed HyperionContainerDoor");

    // 2. Fallback escort pauses when player falls > 1200 uu behind, resumes within 850 uu,
    //    and throttles Run_Start/Run_End cues cleanly under rapid stop/start + dt=0 refreshes.
    let mut empty_doors = DoorsState::empty();
    let mut pace = EarlyCampaignController::for_map("Glacial_P", origin, CampaignSaveState::new_game_opening(), LevelTravelPortalSet::empty());
    pace.skip_opening_cinematic();
    if let Some(ct) = pace.actors.iter_mut().find(|a| a.id == "claptrap") {
        ct.feet_pos_uu = [1_300.0, 0.0, 0.0];
        ct.set_move_target([2_500.0, 0.0, 0.0]);
    }
    let f_wait = pace.step(0.1, origin, 0.0, &mut empty_doors);
    assert_eq!(f_wait.actors.iter().find(|a| a.id == "claptrap").unwrap().anim_role, StoryAnimRole::Wave);
    let mut start_count = 0usize;
    let mut end_count = 0usize;
    for i in 0..8 {
        let p = if i % 2 == 0 { [1_200.0, 0.0, 0.0] } else { origin };
        let f0 = pace.step(0.0, p, 0.0, &mut empty_doors);
        assert!(f0.world_sfx_events.is_empty(), "dt=0 refresh must never emit servo/run cues");
        let f = pace.step(0.1, p, 0.0, &mut empty_doors);
        start_count += f.world_sfx_events.iter().filter(|s| s.event_name == CLAPTRAP_RUN_START_SFX).count();
        end_count += f.world_sfx_events.iter().filter(|s| s.event_name == CLAPTRAP_RUN_END_SFX).count();
    }
    assert!(start_count <= 1 && end_count <= 1, "cooldown must throttle rapid start/stop spam (start={start_count}, end={end_count})");
}

#[test]
fn phase4a_suppressed_opening_vo_and_kismet_signals_survive_authority_release() {
    let mut doors = DoorsState::empty();
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    ctrl.set_kismet_live_authority(true);
    ctrl.pending_kismet_signals
        .push(StoryKismetSignal::RemoteEvent("SynthFallbackEv".to_string()));
    let out_sup = ctrl.step(1.0 / 60.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(out_sup.dialog_requests.is_empty());
    assert!(!ctrl.emitted_one_shot_vo_events.contains(VO_EP1_INTRO_DIG));
    assert_eq!(ctrl.pending_kismet_signals.len(), 1);
    assert!(ctrl.take_suppressed_opening_vo_count() >= 1);

    // Once live Kismet releases authority, neither the one-shot VO latch nor pending signals were lost.
    ctrl.set_kismet_live_authority(false);
    ctrl.queue_dialog_with_event(
        "Claptrap",
        "claptrap",
        "Fallback dig line.",
        DialogDelivery { is_echo: false, priority: 90, duration_sec: 2.0 },
        Some(VO_EP1_INTRO_DIG),
    );
    assert!(ctrl.emitted_one_shot_vo_events.contains(VO_EP1_INTRO_DIG));
    let out_rel = ctrl.step(1.0 / 60.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(out_rel.dialog_requests.iter().any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)));
    assert!(ctrl.pending_kismet_signals.is_empty());
}

#[test]
fn wave32_blind_exit_to_doggy_door_mid_beat_reload_and_nan_timer_recovery() {
    let origin = [0.0_f32, 0.0, 0.0];
    let make_door = |idx: i32, tag: &str, x: f32| {
        Door::synthetic_sliding(
            ow_assets::scene::ExportKey { level: 0, export: idx },
            tag,
            [x, 0.0, 0.0],
            [0.0, 0.0, 220.0],
            0.2,
            DoorLockState::LockedByStory {
                reason: "Story locked".into(),
            },
            Some(tag.to_string()),
            None,
        )
    };
    let mut doors = DoorsState::from_doors(vec![
        make_door(10, DOOR_TAG_GLACIAL_DOGGY_DOOR, 1200.0),
        make_door(11, DOOR_TAG_GLACIAL_COURTYARD_GATE, 1800.0),
        make_door(12, DOOR_TAG_GLACIAL_BACK_EXIT, 2400.0),
        make_door(13, DOOR_TAG_GLACIAL_CREVASSE_CONTAINER, 3000.0),
        make_door(14, "windshear_exit_gate", 3800.0),
    ]);

    // 1. Fresh post-cabinet save starts Blind Claptrap at `ToDoggyDoor`.
    let mut save = CampaignSaveState::new_game_opening();
    save.mark_story_flag(FLAG_HUD_BOOTED);
    save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
    save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    let mut ctrl = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        save.clone(),
        LevelTravelPortalSet::empty(),
    );
    let _ = ctrl.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(ctrl.blind_exit_stage, BlindExitStage::ToDoggyDoor);

    // 2. Reload where DoggyDoor, CourtyardGate, and BackExit are already open, while
    //    `HyperionContainerDoor` is STILL locked -> must resume at `ToCrevasseContainer`,
    //    NOT skip straight to `Done`, and activate Knuckle Dragger's wave.
    for tag in [
        DOOR_TAG_GLACIAL_DOGGY_DOOR,
        DOOR_TAG_GLACIAL_COURTYARD_GATE,
        DOOR_TAG_GLACIAL_BACK_EXIT,
    ] {
        doors.unlock_by_tag(tag);
        let _ = doors.set_open_by_tag(tag, true);
    }
    step_doors_dt(&mut doors, 1.0, origin);
    let mut reloaded = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        save.clone(),
        LevelTravelPortalSet::empty(),
    );
    let _ = reloaded.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(reloaded.blind_exit_stage, BlindExitStage::ToCrevasseContainer);
    assert!(reloaded.save_state().has_story_flag(FLAG_GLACIAL_GATE_UNLOCKED));

    // 3. Inject NaN timers + stale `ToDoggyDoor` stage after `FLAG_CLAPTRAP_EYE_RETURNED`:
    //    `sanitize_chapter1_for_reload` must heal them cleanly and be strictly idempotent.
    reloaded.crevasse_container_hack_elapsed_sec = Some(f32::NAN);
    reloaded.barge_gate_hack_state = BargeGateHackState::Hacking {
        elapsed_sec: f32::NAN,
        cue_flags: 1,
    };
    reloaded.deferred_intro_dig_pending = true;
    let r1 = reloaded.sanitize_chapter1_for_reload(&mut doors);
    assert!(r1 >= 3);
    assert!(reloaded.crevasse_container_hack_elapsed_sec.is_none());
    assert!(!reloaded.deferred_intro_dig_pending);
    assert!(matches!(
        reloaded.barge_gate_hack_state,
        BargeGateHackState::Hacking { elapsed_sec, .. } if elapsed_sec == 0.0
    ));
    assert_eq!(reloaded.sanitize_chapter1_for_reload(&mut doors), 0);

    reloaded.blind_exit_stage = BlindExitStage::ToDoggyDoor;
    reloaded.save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    assert!(reloaded.sanitize_chapter1_for_reload(&mut doors) >= 1);
    assert_eq!(reloaded.blind_exit_stage, BlindExitStage::Done);
    assert!(matches!(reloaded.barge_gate_hack_state, BargeGateHackState::Opened));
    assert_eq!(reloaded.sanitize_chapter1_for_reload(&mut doors), 0);
}

#[test]
fn wave32_live_kismet_intro_dig_handoff_cancels_cleanly_on_fire_skip_and_non_finite_dt() {
    let mut doors = DoorsState::empty();

    // Case A: live Kismet fires VO_EP1_INTRO_DIG inside the 0.5 s grace window -> never replays
    // even after grace elapses or authority releases.
    let mut a = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    a.set_kismet_live_authority(true);
    let _ = a.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(a.deferred_intro_dig_pending);
    // Non-finite / zero dt ticks must not corrupt or advance the grace timer.
    let _ = a.step(f32::NAN, [0.0, 0.0, 0.0], 0.0, &mut doors);
    let _ = a.step(-2.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(a.opening_intro_dig_grace_sec.is_finite() && a.opening_intro_dig_grace_sec < 0.1);
    assert!(a.mark_live_kismet_vo_fired(VO_EP1_INTRO_DIG));
    assert!(!a.deferred_intro_dig_pending);
    a.set_kismet_live_authority(false);
    let out_a = a.step(1.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(
        !out_a
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)),
        "live-fired VO_EP1_INTRO_DIG must never double-trigger after authority release"
    );

    // Case B: skipping opening during grace cancels deferred dig permanently.
    let mut b = EarlyCampaignController::for_map(
        "Glacial_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    b.set_kismet_live_authority(true);
    let _ = b.step(0.05, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(b.deferred_intro_dig_pending);
    b.skip_opening_cinematic();
    assert!(!b.deferred_intro_dig_pending);
    b.set_kismet_live_authority(false);
    let out_b = b.step(1.0, [0.0, 0.0, 0.0], 0.0, &mut doors);
    assert!(
        !out_b
            .dialog_requests
            .iter()
            .any(|d| d.event_name.as_deref() == Some(VO_EP1_INTRO_DIG)),
        "skip_opening_cinematic must cancel deferred VO_EP1_INTRO_DIG"
    );

    // Case C: placeholder subtitle prefixes are scrubbed case-insensitively.
    for fake in [
        "[unverified] test",
        "UNVERIFIED: test",
        "[placeholder] test",
        "PLACEHOLDER: test",
        "TODO: test",
        "[todo] test",
    ] {
        b.queue_dialog_and_echo(
            "Claptrap",
            "Echo-Claptrap",
            fake,
            DialogDelivery {
                is_echo: false,
                priority: 80,
                duration_sec: 2.0,
            },
        );
        assert!(
            b.pending_dialogs
                .last()
                .is_some_and(|d| d.subtitle_text.is_empty()),
            "placeholder fallback must be scrubbed: {fake}"
        );
    }
}

#[test]
fn wave36_fur_sample_story_interact_dispatch_and_isolation() {
    let origin = [0.0_f32, 0.0, 0.0];
    let mut doors = DoorsState::empty();

    // Chapter 2: collecting fur_sample_1..4 via handle_story_interact_event advances
    // SouthernShelfOptionalQuestState live and fires ReadyToTurnIn fanfare strictly once on 4/4.
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    // Drain map-entry Accepted fanfare (dt is clamped to MAX_STEP_DT_SEC).
    for _ in 0..60 {
        let f0 = ch2.step(0.1, origin, 0.0, &mut doors);
        if f0.mission_fanfare.is_none() {
            break;
        }
    }
    for (idx, id) in [
        "fur_sample_1",
        "CH2_FUR_SAMPLE_2",
        "southern_shelf_fur_sample_3",
        "ep2_opt_fur_sample_4",
    ]
    .into_iter()
    .enumerate()
    {
        let _ = ch2.handle_story_interact_event(
            StoryInteractEvent::Collected {
                id: id.to_string(),
                item_tag: Some(id.to_string()),
                target_door_tag: None,
            },
            &mut doors,
        );
        let expected = (idx + 1) as u8;
        assert_eq!(ch2.chapter2_fur_samples_collected(), expected);
        assert!(ch2.chapter2_fur_quest_accepted());
        if expected < 4 {
            assert!(!ch2.chapter2_fur_collection_ready());
        } else {
            assert!(ch2.chapter2_fur_collection_ready());
        }
    }
    let f = ch2.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(
        f.mission_fanfare.as_ref().map(|m| m.kind),
        Some(MissionFanfareKind::ReadyToTurnIn)
    );
    assert_eq!(
        ch2.chapter2_optional_quest_snapshot(),
        Some((true, 4, 4, None, false))
    );

    // Extra pickup stays capped at 4 and does not disturb main story progression.
    let _ = ch2.handle_story_interact_event(
        StoryInteractEvent::Collected {
            id: "fur_sample_5".to_string(),
            item_tag: Some("fur_sample_5".to_string()),
            target_door_tag: None,
        },
        &mut doors,
    );
    assert_eq!(ch2.chapter2_fur_samples_collected(), 4);
    assert_eq!(ch2.chapter2_beat_index(), 1);

    // Glacial_P strictly ignores fur_sample_* pickups.
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        CampaignSaveState::new_game_opening(),
        LevelTravelPortalSet::empty(),
    );
    let _ = ch1.handle_story_interact_event(
        StoryInteractEvent::Collected {
            id: "fur_sample_1".to_string(),
            item_tag: Some("fur_sample_1".to_string()),
            target_door_tag: None,
        },
        &mut doors,
    );
    assert_eq!(ch1.chapter2_optional_quest_snapshot(), None);
    assert!(!ch1.save_state().has_story_flag("ep2_opt_fur_accepted"));
}
