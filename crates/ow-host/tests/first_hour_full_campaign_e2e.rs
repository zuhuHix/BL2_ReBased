//! Flagship Continuous First-Hour Playthrough E2E Suite (`Glacial_P` -> `SouthernShelf_P` ->
//! `Ice_P` -> `Sanctuary_P`), driving `EarlyCampaignController` + `DoorsState` +
//! `VehicleWorldManager` + `WorldEncounterDirector` continuously from Minute 0 to Minute 60 with
//! mid-chapter and map-transition save/reload checkpoints.
//!
//! Synthetic fixtures and invented coordinates only (`AGENTS.md` Rules 1 & 9).
//! Unverified host campaign timings and choreography remain explicitly labelled `UNVERIFIED`.
//! AI-assisted (Antigravity / Gemini 4 Neon Medium).

use ow_assets::movement::collide::Shape;
use ow_assets::scene::ExportKey;
use ow_core::DetSet;
use ow_host::ai::WorldEncounterDirector;
use ow_host::doors::{Door, DoorLockState, DoorPhase, DoorsState, StoryInteractableState};
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, BOSS_ID_KNUCKLE_DRAGGER, BOSS_ID_SIR_HAMMERLOCK,
    BossSignaturePhase, CookedChapter2Anchors, CookedChapter3Anchors, DOOR_TAG_BOOM_BEWM_GATE,
    DOOR_TAG_FLYNT_ELEVATOR, DOOR_TAG_GLACIAL_BACK_EXIT, DOOR_TAG_GLACIAL_FRONT_DOOR,
    DOOR_TAG_GLACIAL_SIDE_DOOR, DOOR_TAG_LIARS_BERG_BARRIER, DOOR_TAG_SANCTUARY_OUTER_GATE,
    EarlyCampaignController, EarlyCampaignInteractKind, FLAG_CATCH_A_RIDE_ACTIVATED,
    FLAG_CLAPTRAP_EYE_PICKED_UP, FLAG_EYE_RIP_COMPLETED, FLAG_FLYNT_ELEVATOR_ACTIVATED,
    FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GOT_FIRST_GUN, FLAG_HAMMERLOCK_MET,
    FLAG_ICE_SANCTUARY_GATE_UNLOCKED, FLAG_LIARS_BERG_CLEARED, FLAG_POWER_CORE_COLLECTED,
    FLAG_POWER_CORE_RECOVERED, FLAG_REISS_BANDITS_DEFEATED, FLAG_SANCTUARY_ARRIVAL_VO_PLAYED,
    FLAG_SANCTUARY_GATE_POWERED, FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED,
    INTERACTABLE_BIG_BERTHA_TURRET, INTERACTABLE_CLAPTRAP_EYE, INTERACTABLE_LIARS_BERG_FUSE_BOX,
    INTERACTABLE_PISTOL_CABINET, INTERACTABLE_REISS_POWER_CORE,
    INTERACTABLE_SANCTUARY_POWER_SOCKET, MISSION_BEST_MINION_EVER, MISSION_BLINDSIDED,
    MISSION_CLEANING_UP_THE_BERG, MISSION_MY_FIRST_GUN, MISSION_ROAD_TO_SANCTUARY,
    OpeningCinematicPhase, VO_EP1_INTRO_DIG, VO_EP2_LIARS_BERG_ARRIVAL, VO_EP3_ARRIVAL_SCOOTER,
    VO_EP3_REISS_DISTRESS, VO_SANCTUARY_FIRST_ARRIVAL, WWISE_CIN_TITLECARD_HAMMERLOCK,
    WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT, apply_starter_pistol_cabinet_grant,
};
use ow_host::fast_travel_station::{LevelTravelPortal, LevelTravelPortalSet};
use ow_host::loadout::PlayLoadout;
use ow_host::vehicles::{
    CatchARideStation, DEFAULT_STATION_INTERACT_RADIUS_UU, VehicleChassisKind,
    VehicleControlInput, VehicleSeatTransition, VehicleTurretKind, VehicleWorldManager,
};
use ow_save::campaign::{
    FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED, FLAG_CLAPTRAP_EYE_RETURNED,
    FLAG_HUD_BOOTED, FLAG_KNUCKLE_DRAGGER_DEFEATED, FLAG_LIARS_BERG_POWER_ON,
    FLAG_SANCTUARY_POWER_CORE_INSTALLED,
};
use ow_save::{CampaignChapter, CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

fn make_locked_door(export: i32, path: &str, pos: [f32; 3], tag: &str, reason: &str) -> Door {
    Door::synthetic_sliding(
        ExportKey { level: 0, export },
        path,
        pos,
        [0.0, 0.0, 260.0],
        1.0,
        DoorLockState::LockedByStory {
            reason: reason.to_string(),
        },
        Some(tag.to_string()),
        None,
    )
}

fn player_shape() -> Shape {
    Shape::Cylinder {
        radius: 34.0,
        half_height: 88.0,
    }
}

fn roundtrip_save(save: &CampaignSaveState) -> CampaignSaveState {
    let kv = encode_campaign_kv(save);
    decode_campaign_kv(&kv).expect("round-trip [campaign] KV save")
}

fn make_glacial_doors(origin: [f32; 3], barge_portal_pos: [f32; 3]) -> DoorsState {
    DoorsState::from_doors(vec![
        make_locked_door(
            101,
            "SynGlacial.PersistentLevel.BanditDoorFront",
            [origin[0] + 620.0, origin[1], origin[2]],
            DOOR_TAG_GLACIAL_FRONT_DOOR,
            "Wait for Claptrap to open the front door",
        ),
        make_locked_door(
            102,
            "SynGlacial.PersistentLevel.NewHavenSideDoor",
            [origin[0] + 740.0, origin[1] + 90.0, origin[2]],
            DOOR_TAG_GLACIAL_SIDE_DOOR,
            "Locked inside Claptrap's Place",
        ),
        make_locked_door(
            103,
            "SynGlacial.PersistentLevel.BanditDoorBackExit",
            [origin[0] + 1020.0, origin[1], origin[2]],
            DOOR_TAG_GLACIAL_BACK_EXIT,
            "Wait for Claptrap to open the rear exit",
        ),
        make_locked_door(
            104,
            "SynGlacial.PersistentLevel.DropshipDoorFront",
            [barge_portal_pos[0] - 80.0, barge_portal_pos[1], barge_portal_pos[2]],
            "windshear_exit_gate",
            "Wait for Claptrap to open the barge gate",
        ),
    ])
}

fn make_southern_shelf_doors(anchors: &CookedChapter2Anchors) -> DoorsState {
    let fuse = anchors.liars_berg_switch.unwrap_or([1280.0, 140.0, 60.0]);
    let boom = anchors.boom_bewm_arena.unwrap_or([2100.0, -90.0, 0.0]);
    let lever = anchors.flynt_elevator_lever.unwrap_or([2680.0, 120.0, 60.0]);
    DoorsState::from_doors(vec![
        make_locked_door(
            201,
            "SynSS.PersistentLevel.CorrugatedGateHoles",
            [fuse[0] + 120.0, fuse[1], fuse[2]],
            DOOR_TAG_LIARS_BERG_BARRIER,
            "Destroy the electric fence fuse box",
        ),
        make_locked_door(
            202,
            "SynSS.PersistentLevel.FlyntMainGateDestroyed",
            [boom[0] + 320.0, boom[1], boom[2]],
            DOOR_TAG_BOOM_BEWM_GATE,
            "Defeat Boom & Bewm",
        ),
        make_locked_door(
            203,
            "SynSS.PersistentLevel.FlyntShipElevator",
            [lever[0] + 160.0, lever[1], lever[2]],
            DOOR_TAG_FLYNT_ELEVATOR,
            "Operate Captain Flynt's elevator lever",
        ),
    ])
}

fn make_three_horns_doors(gate_pos: [f32; 3]) -> DoorsState {
    DoorsState::from_doors(vec![make_locked_door(
        301,
        "SynIce.PersistentLevel.SanctuaryOuterGate",
        gate_pos,
        DOOR_TAG_SANCTUARY_OUTER_GATE,
        "Install Sanctuary Power Core",
    )])
}

fn make_sanctuary_doors() -> DoorsState {
    let gate_pos = EarlyCampaignController::sanctuary_gate_io_location();
    DoorsState::from_doors(vec![
        make_locked_door(
            401,
            "SynSanctuary.PersistentLevel.SanctuaryMainGate",
            gate_pos,
            "sanctuary_gate",
            "Wait for Lt. Davis to open the Sanctuary gate",
        ),
        make_locked_door(
            402,
            "SynSanctuary.PersistentLevel.SanctuaryGateIO",
            [gate_pos[0] + 30.0, gate_pos[1], gate_pos[2]],
            "SanctuaryGate",
            "Wait for Lt. Davis to open the Sanctuary gate",
        ),
        make_locked_door(
            403,
            "SynSanctuary.PersistentLevel.InterpActor_42",
            [1200.0, -3200.0, 2800.0],
            "InterpActor_42",
            "Meet Scooter at his garage",
        ),
        make_locked_door(
            404,
            "SynSanctuary.PersistentLevel.InterpActor_43",
            [1280.0, -3200.0, 2800.0],
            "InterpActor_43",
            "Meet Scooter at his garage",
        ),
        make_locked_door(
            405,
            "SynSanctuary.PersistentLevel.ScooterGarageAlias",
            [1240.0, -3200.0, 2800.0],
            "scooter_garage",
            "Meet Scooter at his garage",
        ),
    ])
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

/// Synchronizes all desired scripted story enemies from `ctrl` into `director`.
fn sync_story_spawns_to_director(
    ctrl: &EarlyCampaignController,
    director: &mut WorldEncounterDirector,
) {
    for spec in ctrl.desired_story_encounter_spawns() {
        let _ = director.spawn_scripted_enemy(spec, None);
    }
}

/// Finds a live scripted enemy in `director` by `scripted_id`.
fn find_director_enemy_id(director: &WorldEncounterDirector, scripted_id: &str) -> Option<u64> {
    director
        .enemies()
        .values()
        .find(|e| {
            e.hp > 0.0
                && e.scripted_id
                    .as_deref()
                    .is_some_and(|sid| sid.eq_ignore_ascii_case(scripted_id))
        })
        .map(|e| e.entity_id)
}

const ONE_SHOT_VO_WATCH: [&str; 5] = [
    VO_EP1_INTRO_DIG,
    VO_EP2_LIARS_BERG_ARRIVAL,
    VO_EP3_ARRIVAL_SCOOTER,
    VO_EP3_REISS_DISTRESS,
    VO_SANCTUARY_FIRST_ARRIVAL,
];

fn record_vos(
    seen: &mut DetSet<String>,
    frame: &ow_host::early_campaign::EarlyCampaignFrameOutput,
    phase: &str,
) {
    for req in &frame.dialog_requests {
        if let Some(ev) = req.event_name.as_deref()
            && ONE_SHOT_VO_WATCH
                .iter()
                .any(|w| w.eq_ignore_ascii_case(ev))
        {
            let key = ev.to_ascii_lowercase();
            assert!(
                seen.insert(key),
                "one-shot VO {ev} replayed unexpectedly during {phase}"
            );
        }
    }
}

#[test]
fn first_hour_continuous_full_campaign_playthrough_e2e() {
    // Track every one-shot story VO observed across the entire Minute 0 -> Minute 60 run so we
    // can assert 0 duplicate replays even across mid-chapter and map-transition save/reloads!
    let mut seen_one_shot_vos: DetSet<String> = DetSet::new();

    // =========================================================================
    // CHAPTER 1 (`Glacial_P` / Windshear Waste): Minute 0 -> Minute 15
    // =========================================================================
    let ch1_origin = [0.0f32, 0.0, 100.0];
    let ch1_barge_portal_pos = [2200.0f32, 0.0, 140.0];
    let mut ch1_doors = make_glacial_doors(ch1_origin, ch1_barge_portal_pos);
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        ch1_origin,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(ch1.active_chapter(), CampaignChapter::WindshearWaste);
    assert!(matches!(
        ch1.opening_phase(),
        OpeningCinematicPhase::Act1SnowWake { .. }
    ));
    assert!(ch1.is_opening_movement_locked());
    assert!(ch1.is_opening_look_locked());
    assert!(!ch1.is_hud_booted());
    assert!(!ch1.is_pistol_cabinet_unlocked());

    // Frame 1 snow-wake: emits `VO_EP1_INTRO_DIG` once.
    let f_ch1_0 = ch1.step(0.05, ch1_origin, 0.0, &mut ch1_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch1_0, "Ch1 Frame 1 snow-wake");
    assert!(
        seen_one_shot_vos.contains(&VO_EP1_INTRO_DIG.to_ascii_lowercase()),
        "Ch1 opening must emit VO_EP1_INTRO_DIG"
    );

    // Advance through Act 1 snow wake + Act 2 ECHO handover to boot ECHO HUD & begin escort.
    ch1.skip_opening_cinematic();
    assert_eq!(ch1.opening_phase(), OpeningCinematicPhase::Complete);
    assert!(ch1.is_hud_booted());
    assert!(ch1.save_state().has_story_flag(FLAG_HUD_BOOTED));
    assert!(!ch1.is_opening_movement_locked());

    // Escort Claptrap to his shelter & trigger Eye-Rip ambush (`InterpData_11`, 12.0 s).
    let pshape = player_shape();
    let cab_pos = ch1
        .interactables()
        .get_by_id(INTERACTABLE_PISTOL_CABINET)
        .expect("Chapter 1 pistol cabinet")
        .position_uu;
    let mut saw_eye_rip = false;
    for _ in 0..400 {
        let ct_pos = ch1.actor_position("claptrap").unwrap_or(cab_pos);
        let _ = ch1_doors.step(
            0.1,
            [f64::from(ct_pos[0]), f64::from(ct_pos[1]), f64::from(ct_pos[2])],
            &pshape,
        );
        let f = ch1.step(0.1, ct_pos, 0.0, &mut ch1_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch1 escort & Eye-Rip");
        if ch1.active_eye_rip_cutscene().is_some() {
            saw_eye_rip = true;
        }
        if ch1.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED)
            && ch1.is_pistol_cabinet_unlocked()
        {
            break;
        }
    }
    assert!(saw_eye_rip, "Eye-Rip cutscene must play inside Claptrap's Place");
    assert!(ch1.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED));
    assert!(ch1.is_claptrap_blinded());
    assert!(ch1.is_pistol_cabinet_unlocked());

    // Gun Cabinet Step 1 (open doors) + Step 2 (loot Basic Repeater).
    let cab_step1 = ch1
        .interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("Step 1 open pistol cabinet doors");
    assert_eq!(cab_step1.target_id, INTERACTABLE_PISTOL_CABINET);
    assert!(ch1.is_pistol_cabinet_doors_opened());
    let cab_step2 = ch1
        .interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("Step 2 loot Basic Repeater");
    assert!(cab_step2.grant_starter_pistol);
    let mut loadout: Option<PlayLoadout> = None;
    let mut pistol_ammo = 0i32;
    let grant = apply_starter_pistol_cabinet_grant(&mut loadout, None, &mut pistol_ammo, 200);
    assert!(grant.equipped_new_pistol);
    assert!(pistol_ammo > 0);
    assert!(ch1.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));
    assert_eq!(
        ch1.save_state().mission_status(MISSION_MY_FIRST_GUN),
        MissionSaveStatus::Completed
    );
    assert_eq!(
        ch1.save_state().mission_status(MISSION_BLINDSIDED),
        MissionSaveStatus::Active
    );

    // --- Mid-Chapter 1 Save/Reload Checkpoint ---
    let ch1_mid_save = roundtrip_save(ch1.save_state());
    let mut ch1_doors = make_glacial_doors(ch1_origin, ch1_barge_portal_pos);
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        ch1_origin,
        ch1_mid_save,
        LevelTravelPortalSet::empty(),
    );
    ch1.set_hostiles_delegated_to_world_director(true);
    let f_ch1_reload = ch1.step(0.05, cab_pos, 0.0, &mut ch1_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch1_reload, "Ch1 mid-chapter reload");
    assert!(ch1.is_hud_booted());
    assert!(ch1.is_claptrap_blinded());
    assert_eq!(
        ch1.save_state().mission_status(MISSION_MY_FIRST_GUN),
        MissionSaveStatus::Completed
    );
    assert_eq!(
        ch1.save_state().mission_status(MISSION_BLINDSIDED),
        MissionSaveStatus::Active
    );

    // Unified `WorldEncounterDirector` combat for Knuckle Dragger!
    let mut ch1_director = WorldEncounterDirector::new(Vec::new(), 1001).with_enemy_level(2);
    sync_story_spawns_to_director(&ch1, &mut ch1_director);
    let kd_eid = find_director_enemy_id(&ch1_director, "knuckle_dragger")
        .expect("Knuckle Dragger spawned in WorldEncounterDirector");
    let kd_loc_f64 = ch1_director.enemy(kd_eid).expect("KD instance").location;
    let kd_pos = [kd_loc_f64[0] as f32, kd_loc_f64[1] as f32, kd_loc_f64[2] as f32];
    assert!(ch1.trigger_external_boss_intro_if_in_range(
        BOSS_ID_KNUCKLE_DRAGGER,
        kd_pos,
        [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]]
    ));
    let kd_max_hp = ch1_director.enemy(kd_eid).expect("KD max hp").max_hp;
    let _ = ch1_director.apply_damage(kd_eid, kd_max_hp * 0.65, None);
    let kd_mid_hp = ch1_director.enemy(kd_eid).expect("KD chipped").hp;
    ch1.sync_external_boss_health(
        BOSS_ID_KNUCKLE_DRAGGER,
        Some("knuckle_dragger"),
        kd_mid_hp,
        kd_max_hp,
        kd_pos,
    );
    assert_eq!(
        ch1.boss_signature_phase("knuckle_dragger"),
        Some(BossSignaturePhase::KnuckleDraggerEnragedFrenzy)
    );
    let _ = ch1_director.step_with_collision(
        [f64::from(kd_pos[0] - 250.0), f64::from(kd_pos[1]), f64::from(kd_pos[2])],
        0.05,
        None,
    );
    let kd_kill = ch1_director
        .apply_damage(kd_eid, 50_000.0, None)
        .expect("defeat Knuckle Dragger in WorldEncounterDirector");
    assert!(kd_kill.killed);
    let kd_out = ch1.notify_external_boss_defeated(
        BOSS_ID_KNUCKLE_DRAGGER,
        Some("knuckle_dragger"),
        kd_pos,
        &mut ch1_doors,
    );
    assert!(kd_out.defeated_boss_ids.iter().any(|b| b == BOSS_ID_KNUCKLE_DRAGGER));
    assert!(ch1.save_state().is_boss_defeated(BOSS_ID_KNUCKLE_DRAGGER));

    // Recover Claptrap's Eye and return it to Claptrap.
    let eye_pos = ch1
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .expect("Claptrap's Eye dropped")
        .position_uu;
    let eye_pick = ch1
        .interact([eye_pos[0] - 30.0, eye_pos[1], eye_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("pick up Claptrap's Eye");
    assert_eq!(eye_pick.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
    assert!(ch1.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED));
    assert!(ch1.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_PICKED_UP));

    let ct_pos = ch1.actor_position("claptrap").expect("Claptrap visible for eye return");
    let eye_ret = ch1
        .interact([ct_pos[0] - 35.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("return Claptrap's Eye");
    assert_eq!(eye_ret.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(ch1.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));
    assert!(!ch1.is_claptrap_blinded());
    assert_eq!(
        ch1.save_state().mission_status(MISSION_BLINDSIDED),
        MissionSaveStatus::Completed
    );

    // Step Claptrap through the Hyperion Barge Gate hack until `FLAG_GLACIAL_EXIT_UNLOCKED`.
    let pshape = player_shape();
    for _ in 0..300 {
        let p = ch1.actor_position("claptrap").unwrap_or(ch1_barge_portal_pos);
        let f = ch1.step(0.1, p, 0.0, &mut ch1_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch1 barge gate hack");
        let _ = ch1_doors.step(0.1, [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])], &pshape);
        if ch1.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED)
            && ch1_doors
                .door_by_tag("windshear_exit_gate")
                .is_some_and(|d| !d.is_locked() && d.progress >= 0.9)
        {
            break;
        }
    }
    assert!(ch1.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));

    // --- Ch1 -> Ch2 Transition Save/Reload Checkpoint ---
    let ch1_exit_save = roundtrip_save(ch1.save_state());
    let mut ch1_doors = make_glacial_doors(ch1_origin, ch1_barge_portal_pos);
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        ch1_origin,
        ch1_exit_save,
        LevelTravelPortalSet::empty(),
    );
    let f_ch1_exit_reload = ch1.step(0.05, ch1_barge_portal_pos, 0.0, &mut ch1_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch1_exit_reload, "Ch1->Ch2 reload");
    let _ = ch1_doors.step(2.0, [f64::from(ch1_barge_portal_pos[0]), 0.0, 140.0], &pshape);
    let ch1_travel = ch1
        .interact(ch1_barge_portal_pos, [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("travel Glacial_P -> SouthernShelf_P")
        .level_travel
        .expect("SouthernShelf_P travel target");
    assert_eq!(ch1_travel.destination_map, "SouthernShelf_P");

    // =========================================================================
    // CHAPTER 2 (`SouthernShelf_P` / Southern Shelf): Minute 15 -> Minute 38
    // =========================================================================
    let ch2_origin = [0.0f32, 0.0, 100.0];
    let ch2_ship_exit = [8400.0f32, -3400.0, 120.0];
    let ch2_anchors = CookedChapter2Anchors {
        hammerlock: Some([1200.0, -400.0, 120.0]),
        claptrap_ep2: Some([260.0, -80.0, 100.0]),
        boom_bewm_arena: Some([4200.0, -1800.0, 220.0]),
        bewm_arena: Some([4340.0, -1690.0, 240.0]),
        big_bertha_turret: Some([4520.0, -2100.0, 180.0]),
        captain_flynt_arena: Some([7800.0, -3200.0, 620.0]),
        liars_berg_switch: Some([1850.0, -760.0, 140.0]),
        flynt_elevator_lever: Some([7100.0, -2900.0, 340.0]),
    };
    let ch2_portals = LevelTravelPortalSet::new(vec![
        LevelTravelPortal::new(
            "WaterfrontToGlacial",
            "Travel to Windshear Waste",
            "SouthernShelf_P",
            "Glacial_P",
            "GlacialToWaterfront",
            ch2_origin,
            300.0,
            true,
            None,
        ),
        LevelTravelPortal::new(
            "WaterfrontToIce",
            "Travel to Three Horns Divide",
            "SouthernShelf_P",
            "Ice_P",
            "IceToWaterfront",
            ch2_ship_exit,
            320.0,
            true,
            Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
        ),
    ]);

    let ch2_arrival_save =
        decode_campaign_kv(&ch1_travel.serialized_campaign_kv).expect("decode Ch1->Ch2 carryover");
    let mut ch2_doors = make_southern_shelf_doors(&ch2_anchors);
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        ch2_origin,
        ch2_arrival_save,
        ch2_portals.clone(),
    )
    .with_cooked_chapter2_anchors(ch2_anchors);
    assert_eq!(ch2.active_chapter(), CampaignChapter::SouthernShelf);
    assert!(ch2.is_claptrap_blinded(), "Claptrap stays blinded until Hammerlock repairs eye");
    assert_eq!(ch2.chapter2_beat_index(), 1);
    let f_ch2_0 = ch2.step(0.05, ch2_origin, 0.0, &mut ch2_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch2_0, "Ch2 arrival");
    assert!(seen_one_shot_vos.contains(&VO_EP2_LIARS_BERG_ARRIVAL.to_ascii_lowercase()));

    // --- Mid-Chapter 2 Arrival Save/Reload Checkpoint (must NOT replay arrival VO) ---
    let ch2_reload_save = roundtrip_save(ch2.save_state());
    let mut ch2_doors = make_southern_shelf_doors(&ch2_anchors);
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        ch2_origin,
        ch2_reload_save,
        ch2_portals.clone(),
    )
    .with_cooked_chapter2_anchors(ch2_anchors);
    ch2.set_hostiles_delegated_to_world_director(true);
    let f_ch2_reload = ch2.step(0.05, ch2_origin, 0.0, &mut ch2_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch2_reload, "Ch2 post-arrival reload");

    // Clear Liar's Berg raiding bandits via `WorldEncounterDirector`.
    let mut ch2_director = WorldEncounterDirector::new(Vec::new(), 2002).with_enemy_level(3);
    sync_story_spawns_to_director(&ch2, &mut ch2_director);
    for bid in ["liars_berg_bandit_1", "liars_berg_bandit_2", "liars_berg_bandit_3"] {
        let eid = find_director_enemy_id(&ch2_director, bid).expect("Liar's Berg bandit spawned");
        let loc = ch2_director.enemy(eid).expect("bandit").location;
        let kill = ch2_director.apply_damage(eid, 10_000.0, None).expect("kill bandit");
        assert!(kill.killed);
        ch2.notify_external_encounter_member_defeated(
            "liars_berg_wave",
            Some(bid),
            [loc[0] as f32, loc[1] as f32, loc[2] as f32],
        );
    }
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
    assert_eq!(
        ch2.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::ReadyToTurnIn
    );

    // Sir Hammerlock title card -> eye repair -> starter shield -> vendors unlocked -> accept Best Minion Ever.
    let hl_pos = ch2_anchors.hammerlock.expect("Hammerlock anchor");
    let mut saw_hl_title = false;
    let mut saw_hl_flavor = false;
    for _ in 0..80 {
        let f = ch2.step(0.05, [hl_pos[0] - 120.0, hl_pos[1], hl_pos[2]], 0.0, &mut ch2_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch2 Hammerlock approach");
        for sfx in &f.world_sfx_events {
            if sfx.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK {
                saw_hl_title = true;
            }
            if sfx.event_name == WWISE_CIN_TITLECARD_HAMMERLOCK_FLAVORTEXT {
                saw_hl_flavor = true;
            }
        }
    }
    assert!(saw_hl_title && saw_hl_flavor);
    assert!(ch2.save_state().has_shown_boss_intro(BOSS_ID_SIR_HAMMERLOCK));

    let hl_turnin = ch2
        .interact([hl_pos[0] - 70.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors)
        .expect("turn in Cleaning Up the Berg");
    assert!(hl_turnin.grant_starter_shield);
    assert!(!ch2.is_claptrap_blinded());
    assert!(ch2.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(ch2.chapter2_liars_berg_vendors_unlocked());

    let hl_accept = ch2
        .interact([hl_pos[0] - 70.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors)
        .expect("accept Best Minion Ever");
    assert_eq!(hl_accept.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert_eq!(
        ch2.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Active
    );

    // Destroy Liar's Berg fuse box -> unlocks barrier + activates Boom & Bewm.
    let fuse_pos = ch2_anchors.liars_berg_switch.expect("fuse box anchor");
    let fuse_dmg = ch2.apply_weapon_damage_at(fuse_pos, 120.0, 250.0, &mut ch2_doors);
    assert!(fuse_dmg
        .destroyed_interactable_ids
        .iter()
        .any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX));
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier").is_locked());

    // Let Hammerlock's title card complete before approaching Boom & Bewm.
    for _ in 0..80 {
        let f = ch2.step(0.1, fuse_pos, 0.0, &mut ch2_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch2 approach Boom & Bewm");
    }

    // Boom & Bewm + Big Bertha via `WorldEncounterDirector`.
    sync_story_spawns_to_director(&ch2, &mut ch2_director);
    let boom_pos = ch2_anchors.boom_bewm_arena.expect("Boom anchor");
    let bertha_pos = ch2_anchors.big_bertha_turret.expect("Big Bertha anchor");
    assert!(ch2.trigger_external_boss_intro_if_in_range(
        BOSS_ID_BOOM_BEWM,
        boom_pos,
        [boom_pos[0] - 300.0, boom_pos[1], boom_pos[2]]
    ));
    let _ = ch2.apply_weapon_damage_at(bertha_pos, 150.0, 1_000.0, &mut ch2_doors);
    assert_eq!(
        ch2.interactables()
            .get_by_id(INTERACTABLE_BIG_BERTHA_TURRET)
            .expect("Big Bertha")
            .state,
        StoryInteractableState::Destroyed
    );
    for boss_member in ["boom", "bewm"] {
        let eid = find_director_enemy_id(&ch2_director, boss_member).expect("Boom/Bewm spawned");
        let loc = ch2_director.enemy(eid).expect("boss").location;
        let kill = ch2_director.apply_damage(eid, 50_000.0, None).expect("kill Boom/Bewm");
        assert!(kill.killed);
        let _ = ch2.notify_external_boss_defeated(
            BOSS_ID_BOOM_BEWM,
            Some(boss_member),
            [loc[0] as f32, loc[1] as f32, loc[2] as f32],
            &mut ch2_doors,
        );
    }
    assert!(ch2.save_state().has_story_flag(FLAG_BOOM_BEWM_DEFEATED));
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("Boom gate").is_locked());

    // Flynt hoist/elevator lever -> Captain Flynt via `WorldEncounterDirector`.
    let lever_pos = ch2_anchors.flynt_elevator_lever.expect("Flynt lever anchor");
    let pull = ch2
        .interact([lever_pos[0] - 35.0, lever_pos[1], lever_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors)
        .expect("activate Flynt elevator lever");
    assert_eq!(pull.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(ch2.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("Flynt elevator").is_locked());

    // Let Boom & Bewm's title card complete before approaching Captain Flynt.
    for _ in 0..80 {
        let f = ch2.step(0.1, lever_pos, 0.0, &mut ch2_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch2 approach Captain Flynt");
    }

    sync_story_spawns_to_director(&ch2, &mut ch2_director);
    let flynt_eid = find_director_enemy_id(&ch2_director, "captain_flynt")
        .expect("Captain Flynt spawned in WorldEncounterDirector");
    let flynt_loc = ch2_director.enemy(flynt_eid).expect("Flynt").location;
    let flynt_pos = [flynt_loc[0] as f32, flynt_loc[1] as f32, flynt_loc[2] as f32];
    assert!(ch2.trigger_external_boss_intro_if_in_range(
        BOSS_ID_CAPTAIN_FLYNT,
        flynt_pos,
        [flynt_pos[0] - 250.0, flynt_pos[1], flynt_pos[2]]
    ));
    let flynt_max_hp = ch2_director.enemy(flynt_eid).expect("Flynt max hp").max_hp;
    let _ = ch2_director.apply_damage(flynt_eid, flynt_max_hp * 0.55, None);
    let flynt_mid_hp = ch2_director.enemy(flynt_eid).expect("Flynt mid hp").hp;
    ch2.sync_external_boss_health(
        BOSS_ID_CAPTAIN_FLYNT,
        Some("captain_flynt"),
        flynt_mid_hp,
        flynt_max_hp,
        flynt_pos,
    );
    assert_eq!(
        ch2.boss_signature_phase("captain_flynt"),
        Some(BossSignaturePhase::FlyntDeckBurstTelegraph)
    );
    let flynt_kill = ch2_director
        .apply_damage(flynt_eid, 80_000.0, None)
        .expect("defeat Captain Flynt");
    assert!(flynt_kill.killed);
    let flynt_out = ch2.notify_external_boss_defeated(
        BOSS_ID_CAPTAIN_FLYNT,
        Some("captain_flynt"),
        flynt_pos,
        &mut ch2_doors,
    );
    assert!(flynt_out.defeated_boss_ids.iter().any(|b| b == BOSS_ID_CAPTAIN_FLYNT));
    assert!(ch2.save_state().has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED));
    assert!(ch2.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));
    assert_eq!(
        ch2.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Completed
    );

    // --- Ch2 -> Ch3 Transition Save/Reload Checkpoint ---
    let ch2_exit_save = roundtrip_save(ch2.save_state());
    let mut ch2_doors = make_southern_shelf_doors(&ch2_anchors);
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        ch2_origin,
        ch2_exit_save,
        ch2_portals,
    )
    .with_cooked_chapter2_anchors(ch2_anchors);
    let f_ch2_exit = ch2.step(0.05, ch2_ship_exit, 0.0, &mut ch2_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch2_exit, "Ch2->Ch3 reload");
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier").is_locked());
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_BOOM_BEWM_GATE).expect("Boom gate").is_locked());
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_FLYNT_ELEVATOR).expect("Flynt elevator").is_locked());
    let ch2_travel = ch2
        .interact([ch2_ship_exit[0] + 140.0, ch2_ship_exit[1] + 100.0, ch2_ship_exit[2]], [1.0, 0.0, 0.0], &mut ch2_doors)
        .expect("board Claptrap's ship to Ice_P")
        .level_travel
        .expect("Ice_P travel target");
    assert_eq!(ch2_travel.destination_map, "Ice_P");

    // =========================================================================
    // CHAPTER 3 (`Ice_P` / Three Horns Divide): Minute 38 -> Minute 52
    // =========================================================================
    let ch3_origin = [0.0f32, 0.0, 0.0];
    let syn_car = [580.0f32, -240.0, 20.0];
    let syn_pad = [690.0f32, -160.0, 20.0];
    let syn_reiss = [1850.0f32, 460.0, 45.0];
    let syn_gate = [4600.0f32, -520.0, 85.0];
    let ch3_anchors = CookedChapter3Anchors {
        catch_a_ride_terminal: Some(syn_car),
        reiss_camp: Some(syn_reiss),
        sanctuary_gate: Some(syn_gate),
    };
    let ch3_arrival_save =
        decode_campaign_kv(&ch2_travel.serialized_campaign_kv).expect("decode Ch2->Ch3 carryover");
    let mut ch3_doors = make_three_horns_doors(syn_gate);
    let mut vehicles = make_vehicle_manager_at(syn_car, syn_pad);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        ch3_origin,
        ch3_arrival_save,
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(ch3_anchors);
    assert_eq!(ch3.active_chapter(), CampaignChapter::ThreeHornsDivide);
    assert_eq!(ch3.chapter3_story_beat(), 1);

    let f_ch3_0 = ch3.step(0.05, ch3_origin, 0.0, &mut ch3_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch3_0, "Ch3 arrival");
    assert!(seen_one_shot_vos.contains(&VO_EP3_ARRIVAL_SCOOTER.to_ascii_lowercase()));

    // Locked Catch-A-Ride refuses Outrunner deployment before Power Core.
    assert_eq!(ch3.sync_chapter3_catch_a_ride_lock(&mut vehicles), 0);
    assert!(vehicles.is_station_locked(0));
    assert!(vehicles
        .deploy_vehicle(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8
        )
        .is_none());

    // Approach Corporal Reiss -> emits one-shot `VO_EP3_REISS_DISTRESS`.
    let f_reiss = ch3.step(
        0.05,
        [syn_reiss[0] - 650.0, syn_reiss[1], syn_reiss[2]],
        0.0,
        &mut ch3_doors,
    );
    record_vos(&mut seen_one_shot_vos, &f_reiss, "Ch3 Reiss distress");
    assert!(seen_one_shot_vos.contains(&VO_EP3_REISS_DISTRESS.to_ascii_lowercase()));
    assert_eq!(ch3.chapter3_story_beat(), 2);

    // --- Mid-Chapter 3 Save/Reload Checkpoint (must NOT replay Scooter arrival or Reiss distress) ---
    let ch3_mid_save = roundtrip_save(ch3.save_state());
    let mut ch3_doors = make_three_horns_doors(syn_gate);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        ch3_origin,
        ch3_mid_save,
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(ch3_anchors);
    ch3.set_hostiles_delegated_to_world_director(true);
    let f_ch3_reload = ch3.step(
        0.05,
        [syn_reiss[0] - 650.0, syn_reiss[1], syn_reiss[2]],
        0.0,
        &mut ch3_doors,
    );
    record_vos(&mut seen_one_shot_vos, &f_ch3_reload, "Ch3 mid-chapter reload");
    assert_eq!(ch3.chapter3_story_beat(), 2);

    // Clear Reiss ambush via `WorldEncounterDirector` -> Power Core spawns.
    let mut ch3_director = WorldEncounterDirector::new(Vec::new(), 3003).with_enemy_level(7);
    sync_story_spawns_to_director(&ch3, &mut ch3_director);
    for bid in ["reiss_bandit_psycho", "reiss_bandit_marauder"] {
        let eid = find_director_enemy_id(&ch3_director, bid).expect("Reiss bandit spawned");
        let loc = ch3_director.enemy(eid).expect("bandit").location;
        let kill = ch3_director.apply_damage(eid, 10_000.0, None).expect("kill Reiss bandit");
        assert!(kill.killed);
        ch3.notify_external_encounter_member_defeated(
            "reiss_bandit_wave",
            Some(bid),
            [loc[0] as f32, loc[1] as f32, loc[2] as f32],
        );
    }
    assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));

    // Pick up Power Core -> socket into Catch-A-Ride -> deploy & drive Outrunner -> bridge collapse.
    let core_pos = ch3
        .interactables()
        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
        .expect("Power Core spawned")
        .position_uu;
    let pick_core = ch3
        .interact([core_pos[0] - 30.0, core_pos[1], core_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors)
        .expect("pick up Power Core");
    assert_eq!(pick_core.kind, EarlyCampaignInteractKind::CollectedStoryPickup);
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_RECOVERED));

    assert_eq!(ch3.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles), 1);
    assert!(!vehicles.is_station_locked(0));
    assert!(ch3.save_state().has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    let seat = vehicles
        .spawn_and_enter_at_station(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8,
        )
        .expect("spawn & enter Outrunner");
    assert_eq!(seat, VehicleSeatTransition::Entered(0));
    ch3.notify_vehicle_entered();
    let start_x = vehicles.active_vehicle().expect("Outrunner").position[0];
    let drive_in = VehicleControlInput {
        throttle: 1.0,
        steer: 0.0,
        boost: true,
        handbrake: false,
        fire_turret: false,
        turret_yaw_rad: 0.0,
        turret_pitch_rad: 0.0,
    };
    for _ in 0..20 {
        let _ = vehicles.step_active(drive_in, None, None, 0.05);
    }
    assert!(vehicles.active_vehicle().expect("Outrunner").position[0] > start_x + 100.0);
    assert!(ch3.trigger_chapter3_bridge_collapse_beat());
    assert!(!ch3.trigger_chapter3_bridge_collapse_beat());

    // Install Power Core at Sanctuary Outer Gate -> unlocks gate & portal.
    let socket_pos = ch3
        .interactables()
        .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
        .expect("Sanctuary Power Socket")
        .position_uu;
    let install = ch3
        .interact([socket_pos[0] - 35.0, socket_pos[1], socket_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors)
        .expect("install Power Core at Sanctuary Gate");
    assert_eq!(install.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    assert!(ch3.save_state().has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED));
    assert_eq!(
        ch3.save_state().mission_status(MISSION_ROAD_TO_SANCTUARY),
        MissionSaveStatus::Completed
    );

    // --- Ch3 -> Ch4 Transition Save/Reload Checkpoint ---
    let ch3_exit_save = roundtrip_save(ch3.save_state());
    let mut ch3_doors = make_three_horns_doors(syn_gate);
    let mut ch3_vehicles_reloaded = make_vehicle_manager_at(syn_car, syn_pad);
    ch3_vehicles_reloaded.lock_stations_for_power_core("reloaded locked");
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        ch3_origin,
        ch3_exit_save,
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(ch3_anchors);
    let f_ch3_exit = ch3.step(0.05, syn_gate, 0.0, &mut ch3_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch3_exit, "Ch3->Ch4 reload");
    assert_eq!(ch3.sync_chapter3_catch_a_ride_lock(&mut ch3_vehicles_reloaded), 1);
    assert!(!ch3_vehicles_reloaded.is_station_locked(0));
    assert!(!ch3_doors.door_by_tag(DOOR_TAG_SANCTUARY_OUTER_GATE).expect("outer gate").is_locked());

    let ch3_travel = ch3
        .interact(syn_gate, [1.0, 0.0, 0.0], &mut ch3_doors)
        .expect("travel Ice_P -> Sanctuary_P")
        .level_travel
        .expect("Sanctuary_P travel target");
    assert_eq!(ch3_travel.destination_map, "Sanctuary_P");

    // =========================================================================
    // CHAPTER 4 (`Sanctuary_P` Arrival -> Free-Roam Hub): Minute 52 -> Minute 60
    // =========================================================================
    let (sanc_spawn, sanc_yaw) = EarlyCampaignController::sanctuary_arrival_spawn();
    let ch4_arrival_save =
        decode_campaign_kv(&ch3_travel.serialized_campaign_kv).expect("decode Ch3->Ch4 carryover");
    let mut sanc_doors = make_sanctuary_doors();
    let mut sanc = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        sanc_spawn,
        sanc_yaw,
        ch4_arrival_save,
        LevelTravelPortalSet::empty(),
    );
    assert_eq!(sanc.active_chapter(), CampaignChapter::Sanctuary);
    assert!(!sanc.is_sanctuary_free_roam_ready());

    let f_sanc_0 = sanc.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors);
    record_vos(&mut seen_one_shot_vos, &f_sanc_0, "Ch4 Sanctuary arrival");
    assert!(seen_one_shot_vos.contains(&VO_SANCTUARY_FIRST_ARRIVAL.to_ascii_lowercase()));

    // Walk full arrival trigger chain:
    // `WillowTrigger_12 -> DavisMoonshots -> Opengate -> Welcome -> Jack -> Overhere -> CrimsonRaidersHQ`.
    for trigger in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        let _ = sanc.advance_sanctuary_arrival_trigger(trigger, &mut sanc_doors);
        let f = sanc.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors);
        record_vos(&mut seen_one_shot_vos, &f, trigger);
    }
    assert!(sanc.is_sanctuary_free_roam_ready());
    for (stage, done) in sanc.sanctuary_arrival_stage_summary() {
        assert!(done, "Sanctuary arrival stage {stage} must be complete");
    }

    // --- Post-Free-Roam Save/Reload Checkpoint ---
    let final_save = roundtrip_save(sanc.save_state());
    let mut sanc_doors_reloaded = make_sanctuary_doors();
    let mut sanc_reloaded = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        sanc_spawn,
        sanc_yaw,
        final_save,
        LevelTravelPortalSet::empty(),
    );
    let f_sanc_reload = sanc_reloaded.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors_reloaded);
    record_vos(&mut seen_one_shot_vos, &f_sanc_reload, "Ch4 post-free-roam reload");
    assert!(
        f_sanc_reload.dialog_requests.is_empty(),
        "post-free-roam reload must emit 0 dialog lines, got {:?}",
        f_sanc_reload.dialog_requests
    );
    assert!(sanc_reloaded.is_sanctuary_free_roam_ready());

    // Every Sanctuary gate & Scooter garage door must automatically be unlocked & opening on reload!
    for tag in [
        "sanctuary_gate",
        "SanctuaryGate",
        "InterpActor_42",
        "InterpActor_43",
        "scooter_garage",
    ] {
        let d = sanc_doors_reloaded
            .door_by_tag(tag)
            .unwrap_or_else(|| panic!("Sanctuary door {tag} present"));
        assert!(
            !d.is_locked() && d.phase != DoorPhase::Closed,
            "Sanctuary door {tag} must be restored unlocked & open on free-roam reload"
        );
    }

    // Re-firing every arrival trigger after reload must emit 0 door changes & 0 duplicate VOs.
    for trigger in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        let again = sanc_reloaded.advance_sanctuary_arrival_trigger(trigger, &mut sanc_doors_reloaded);
        assert!(again.is_empty(), "re-firing {trigger} after free-roam reload must be no-op");
    }
    let f_after = sanc_reloaded.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors_reloaded);
    assert!(f_after.dialog_requests.is_empty());

    // Final cross-campaign integrity check: 0 lost flags, bosses, or missions across all 4 chapters!
    let s = sanc_reloaded.save_state();
    assert_eq!(s.chapter, CampaignChapter::Sanctuary);
    assert!(s.new_game_intro_completed);
    for boss in [BOSS_ID_KNUCKLE_DRAGGER, BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT] {
        assert!(s.is_boss_defeated(boss), "boss {boss} defeat must persist to Sanctuary");
    }
    for mission in [
        MISSION_MY_FIRST_GUN,
        MISSION_BLINDSIDED,
        MISSION_CLEANING_UP_THE_BERG,
        MISSION_BEST_MINION_EVER,
        MISSION_ROAD_TO_SANCTUARY,
        "welcome_to_sanctuary",
    ] {
        assert_eq!(
            s.mission_status(mission),
            MissionSaveStatus::Completed,
            "mission {mission} must remain Completed at Sanctuary free-roam"
        );
    }
    for flag in [
        FLAG_HUD_BOOTED,
        FLAG_EYE_RIP_COMPLETED,
        FLAG_GOT_FIRST_GUN,
        FLAG_CLAPTRAP_EYE_RETURNED,
        FLAG_GLACIAL_EXIT_UNLOCKED,
        FLAG_LIARS_BERG_CLEARED,
        FLAG_HAMMERLOCK_MET,
        FLAG_LIARS_BERG_POWER_ON,
        FLAG_BOOM_BEWM_DEFEATED,
        FLAG_FLYNT_ELEVATOR_ACTIVATED,
        FLAG_CAPTAIN_FLYNT_DEFEATED,
        FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED,
        FLAG_CATCH_A_RIDE_ACTIVATED,
        FLAG_REISS_BANDITS_DEFEATED,
        FLAG_POWER_CORE_COLLECTED,
        FLAG_SANCTUARY_GATE_POWERED,
        FLAG_SANCTUARY_POWER_CORE_INSTALLED,
        FLAG_SANCTUARY_ARRIVAL_VO_PLAYED,
    ] {
        assert!(s.has_story_flag(flag), "story flag {flag} must persist across all 4 chapters");
    }
}

#[test]
fn cross_chapter_handoff_and_reload_regression_guards() {
    // 1. Chapter 1 mid-barge-gate-hack reload (`FLAG_CLAPTRAP_EYE_RETURNED` without
    //    `FLAG_GLACIAL_EXIT_UNLOCKED`) must normalize cleanly and NEVER deadlock SouthernShelf_P!
    let mut mid_barge_save = CampaignSaveState::default();
    mid_barge_save.mark_story_flag(FLAG_HUD_BOOTED);
    mid_barge_save.mark_story_flag(FLAG_GOT_FIRST_GUN);
    mid_barge_save.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    let origin = [0.0f32, 0.0, 100.0];
    let portal_pos = [2200.0f32, 0.0, 140.0];
    let mut doors = make_glacial_doors(origin, portal_pos);
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        origin,
        roundtrip_save(&mid_barge_save),
        LevelTravelPortalSet::empty(),
    );
    assert!(ch1.save_state().has_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED));
    let _ = ch1.step(0.05, portal_pos, 0.0, &mut doors);
    let pshape = player_shape();
    let _ = doors.step(2.0, [f64::from(portal_pos[0]), 0.0, 140.0], &pshape);
    let travel = ch1
        .interact(portal_pos, [1.0, 0.0, 0.0], &mut doors)
        .expect("SouthernShelf_P travel must not deadlock after mid-hack reload");
    assert_eq!(travel.kind, EarlyCampaignInteractKind::ActivatedLevelTravel);

    // 2. Chapter 2 caller-supplied unlocked `Ice_P` portal must be normalized to require
    //    `FLAG_CAPTAIN_FLYNT_DEFEATED` before Flynt is defeated.
    let ship_pos = [3400.0f32, 120.0, 40.0];
    let raw_ch2_portals = LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
        "WaterfrontToIce",
        "Travel to Three Horns Divide",
        "SouthernShelf_P",
        "Ice_P",
        "IceToWaterfront",
        ship_pos,
        320.0,
        true,
        None, // caller omitted story lock!
    )]);
    let mut ch2_doors = DoorsState::empty();
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        [0.0, 0.0, 0.0],
        CampaignSaveState::default(),
        raw_ch2_portals,
    );
    let early = ch2
        .interact(ship_pos, [1.0, 0.0, 0.0], &mut ch2_doors)
        .expect("locked Ice_P portal response");
    assert_eq!(early.kind, EarlyCampaignInteractKind::PortalLocked);

    // 3. Sanctuary free-roam unlock directly via `CrimsonRaidersHQ` (skipping earlier triggers)
    //    normalizes all earlier arrival flags on reload so no skipped trigger can re-fire!
    let (sanc_spawn, sanc_yaw) = EarlyCampaignController::sanctuary_arrival_spawn();
    let mut sanc_doors = make_sanctuary_doors();
    let mut sanc = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        sanc_spawn,
        sanc_yaw,
        CampaignSaveState::default(),
        LevelTravelPortalSet::empty(),
    );
    let _ = sanc.advance_sanctuary_arrival_trigger("CrimsonRaidersHQ", &mut sanc_doors);
    assert!(sanc.is_sanctuary_free_roam_ready());

    let mut sanc_doors2 = make_sanctuary_doors();
    let mut sanc_reloaded = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        sanc_spawn,
        sanc_yaw,
        roundtrip_save(sanc.save_state()),
        LevelTravelPortalSet::empty(),
    );
    let f0 = sanc_reloaded.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors2);
    assert!(f0.dialog_requests.is_empty());
    for trigger in ["WillowTrigger_12", "DavisMoonshots", "Opengate", "Welcome", "Jack", "Overhere"]
    {
        let out = sanc_reloaded.advance_sanctuary_arrival_trigger(trigger, &mut sanc_doors2);
        assert!(
            out.is_empty(),
            "skipped Sanctuary trigger {trigger} must never re-fire after free-roam reload"
        );
    }
    let f1 = sanc_reloaded.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors2);
    assert!(f1.dialog_requests.is_empty());
}
