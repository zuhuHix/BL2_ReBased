//! WAVE 30: Full 4-Chapter First-Hour Continuous Save/Reload, `.owsv.bak` Recovery,
//! `OWPF` Profile Sync & Zero-Duplicate-VO E2E Proof Suite.
//!
//! Pure-CPU synthetic test binary (zero `wgpu::Instance` / `request_device`).
//! All filesystem operations use isolated `std::env::temp_dir()` subdirectories cleaned up via RAII.
//! All host session (`OWSV` v1), profile (`OWPF` v1), and campaign timings are `UNVERIFIED` host
//! stand-in rules (`AGENTS.md` Rules 1, 7 & 9).
//!
//! AI-assisted (Antigravity / swarm worker w30-save-loop).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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
    EarlyCampaignController, EarlyCampaignFrameOutput,
    FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_EYE_RIP_COMPLETED,
    FLAG_FLYNT_ELEVATOR_ACTIVATED, FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_GOT_FIRST_GUN,
    FLAG_HAMMERLOCK_MET, FLAG_ICE_SANCTUARY_GATE_UNLOCKED, FLAG_LIARS_BERG_CLEARED,
    FLAG_POWER_CORE_COLLECTED, FLAG_POWER_CORE_RECOVERED, FLAG_REISS_BANDITS_DEFEATED,
    FLAG_SANCTUARY_ARRIVAL_VO_PLAYED, FLAG_SANCTUARY_GATE_POWERED,
    FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED, INTERACTABLE_BIG_BERTHA_TURRET, INTERACTABLE_CLAPTRAP_EYE,
    INTERACTABLE_LIARS_BERG_FUSE_BOX, INTERACTABLE_PISTOL_CABINET,
    INTERACTABLE_REISS_POWER_CORE, INTERACTABLE_SANCTUARY_POWER_SOCKET, MISSION_BEST_MINION_EVER,
    MISSION_BLINDSIDED, MISSION_CLEANING_UP_THE_BERG, MISSION_MY_FIRST_GUN,
    MISSION_ROAD_TO_SANCTUARY, OpeningCinematicPhase, VO_EP1_EYE_RECOVERED, VO_EP1_INTRO_DIG,
    VO_EP2_BOOM_BEWM_ENCOUNTER, VO_EP2_FLYNT_DEFEAT, VO_EP2_LIARS_BERG_ARRIVAL,
    VO_EP3_ARRIVAL_SCOOTER, VO_EP3_CATCH_A_RIDE_ONLINE, VO_EP3_POWER_CORE_PICKUP,
    VO_EP3_REISS_BANDITS_CLEARED, VO_EP3_REISS_DISTRESS, VO_EP3_SANCTUARY_GATE_POWERED,
    VO_SANCTUARY_FIRST_ARRIVAL, WWISE_CIN_TITLECARD_HAMMERLOCK,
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
use ow_save::model::{
    BADASS_STAT_COUNT, HostStoredItem, SaveGearRecord, SaveGearSlotKind, SaveItemMark,
    SaveWeaponRecord, SavedChallengeProgress,
};
use ow_save::{
    CampaignChapter, CampaignSaveState, LoadRecovery, MissionSaveStatus, PlayerProfile,
    PlayerSaveGame, ProfileSyncReport, SaveError, backup_path, decode_campaign_kv, decode_profile,
    encode_profile, read_host_session_file_with_backup_fallback,
    read_profile_file_with_backup_fallback, reconcile_profile_and_save, validate_profile_sync,
    write_host_session_file, write_profile_file,
};

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII guard for an isolated temporary directory under `std::env::temp_dir()`.
struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let pid = std::process::id();
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("ow_w30_{label}_{pid}_{seq}"));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create isolated temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn synthetic_weapon(title: &str, level: u32, equipped_slot: Option<u8>) -> SaveWeaponRecord {
    let mut rec = SaveWeaponRecord::default();
    rec.balance_path = format!("Syn_Weap.Balance_{title}");
    rec.definition_path = format!("Syn_Weap.Def_{title}");
    rec.manufacturer = "Syn_Mfg".to_owned();
    rec.title = title.to_owned();
    rec.weapon_family = 1;
    rec.level = level;
    rec.rarity_name = "Common".to_owned();
    rec.monetary_value = (level as i32) * 42;
    rec.equipped_slot = equipped_slot;
    rec.mark = SaveItemMark::Favorite;
    rec
}

fn synthetic_gear(title: &str, level: u32, slot_kind: SaveGearSlotKind) -> SaveGearRecord {
    let mut rec = SaveGearRecord::default();
    rec.slot_kind = slot_kind;
    rec.balance_path = format!("Syn_Gear.Balance_{title}");
    rec.definition_path = format!("Syn_Gear.Def_{title}");
    rec.manufacturer = "Syn_Shields".to_owned();
    rec.title = title.to_owned();
    rec.level = level;
    rec.rarity_name = "Uncommon".to_owned();
    rec.monetary_value = (level as i32) * 55;
    rec.equipped = false;
    rec.mark = SaveItemMark::None;
    rec
}

fn synthetic_badass_pcts(seed: f32) -> [f32; BADASS_STAT_COUNT] {
    let mut arr = [0.0f32; BADASS_STAT_COUNT];
    for (i, slot) in arr.iter_mut().enumerate() {
        *slot = ((seed + i as f32 * 0.5) * 10.0).round() / 10.0;
    }
    arr
}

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

fn make_glacial_doors(origin: [f32; 3], barge_portal_pos: [f32; 3]) -> DoorsState {
    DoorsState::from_doors(vec![
        make_locked_door(
            101,
            "SynGlacial.PersistentLevel.BanditDoorFront",
            [origin[0] + 620.0, origin[1], origin[2]],
            DOOR_TAG_GLACIAL_FRONT_DOOR,
            "Wait for front door",
        ),
        make_locked_door(
            102,
            "SynGlacial.PersistentLevel.NewHavenSideDoor",
            [origin[0] + 740.0, origin[1] + 90.0, origin[2]],
            DOOR_TAG_GLACIAL_SIDE_DOOR,
            "Locked side door",
        ),
        make_locked_door(
            103,
            "SynGlacial.PersistentLevel.BanditDoorBackExit",
            [origin[0] + 1020.0, origin[1], origin[2]],
            DOOR_TAG_GLACIAL_BACK_EXIT,
            "Wait for rear exit",
        ),
        make_locked_door(
            104,
            "SynGlacial.PersistentLevel.DropshipDoorFront",
            [barge_portal_pos[0] - 80.0, barge_portal_pos[1], barge_portal_pos[2]],
            "windshear_exit_gate",
            "Wait for barge gate",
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
            "Disable electric fence",
        ),
        make_locked_door(
            202,
            "SynSS.PersistentLevel.FlyntMainGateDestroyed",
            [boom[0] + 320.0, boom[1], boom[2]],
            DOOR_TAG_BOOM_BEWM_GATE,
            "Defeat Boom and Bewm",
        ),
        make_locked_door(
            203,
            "SynSS.PersistentLevel.FlyntShipElevator",
            [lever[0] + 160.0, lever[1], lever[2]],
            DOOR_TAG_FLYNT_ELEVATOR,
            "Operate elevator lever",
        ),
    ])
}

fn make_three_horns_doors(gate_pos: [f32; 3]) -> DoorsState {
    DoorsState::from_doors(vec![make_locked_door(
        301,
        "SynIce.PersistentLevel.SanctuaryOuterGate",
        gate_pos,
        DOOR_TAG_SANCTUARY_OUTER_GATE,
        "Install power core",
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
            "Wait for outer gate",
        ),
        make_locked_door(
            402,
            "SynSanctuary.PersistentLevel.SanctuaryGateIO",
            [gate_pos[0] + 30.0, gate_pos[1], gate_pos[2]],
            "SanctuaryGate",
            "Wait for outer gate",
        ),
        make_locked_door(
            403,
            "SynSanctuary.PersistentLevel.InterpActor_42",
            [1200.0, -3200.0, 2800.0],
            "InterpActor_42",
            "Meet mechanic at garage",
        ),
        make_locked_door(
            404,
            "SynSanctuary.PersistentLevel.InterpActor_43",
            [1280.0, -3200.0, 2800.0],
            "InterpActor_43",
            "Meet mechanic at garage",
        ),
        make_locked_door(
            405,
            "SynSanctuary.PersistentLevel.ScooterGarageAlias",
            [1240.0, -3200.0, 2800.0],
            "scooter_garage",
            "Meet mechanic at garage",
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

fn sync_story_spawns_to_director(
    ctrl: &EarlyCampaignController,
    director: &mut WorldEncounterDirector,
) {
    for spec in ctrl.desired_story_encounter_spawns() {
        let _ = director.spawn_scripted_enemy(spec, None);
    }
}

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

const ONE_SHOT_VO_WATCH: [&str; 12] = [
    VO_EP1_INTRO_DIG,
    VO_EP1_EYE_RECOVERED,
    VO_EP2_LIARS_BERG_ARRIVAL,
    VO_EP2_BOOM_BEWM_ENCOUNTER,
    VO_EP2_FLYNT_DEFEAT,
    VO_EP3_ARRIVAL_SCOOTER,
    VO_EP3_CATCH_A_RIDE_ONLINE,
    VO_EP3_REISS_DISTRESS,
    VO_EP3_REISS_BANDITS_CLEARED,
    VO_EP3_POWER_CORE_PICKUP,
    VO_EP3_SANCTUARY_GATE_POWERED,
    VO_SANCTUARY_FIRST_ARRIVAL,
];

fn record_vos(seen: &mut DetSet<String>, frame: &EarlyCampaignFrameOutput, phase: &str) {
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

/// Sync `profile` + `save`, atomically persist both to disk (with `.bak` rotation on repeat
/// writes), reload via backup-fallback readers, and assert exact lossless round-trip equality.
fn checkpoint_save_and_profile(
    save_path: &Path,
    profile_path: &Path,
    profile: &mut PlayerProfile,
    save: &mut PlayerSaveGame,
    expect_bak_after_write: bool,
    label: &str,
) -> (PlayerSaveGame, PlayerProfile, ProfileSyncReport) {
    let report = reconcile_profile_and_save(profile, save)
        .unwrap_or_else(|e| panic!("reconcile_profile_and_save failed at {label}: {e}"));

    write_host_session_file(save_path, save)
        .unwrap_or_else(|e| panic!("write_host_session_file failed at {label}: {e}"));
    write_profile_file(profile_path, profile)
        .unwrap_or_else(|e| panic!("write_profile_file failed at {label}: {e}"));

    let save_bak = backup_path(save_path);
    if expect_bak_after_write {
        assert!(
            save_bak.is_file(),
            "expected rotating backup {:?} after checkpoint {label}",
            save_bak
        );
    }

    let (reloaded_save, save_rec) = read_host_session_file_with_backup_fallback(save_path)
        .unwrap_or_else(|e| panic!("read_host_session_file_with_backup_fallback failed at {label}: {e}"));
    assert_eq!(
        save_rec,
        LoadRecovery::Primary,
        "checkpoint {label} must load from primary .owsv"
    );
    assert_eq!(
        reloaded_save, *save,
        "checkpoint {label} .owsv round-trip must be lossless"
    );

    let (reloaded_profile, prof_rec) = read_profile_file_with_backup_fallback(profile_path)
        .unwrap_or_else(|e| panic!("read_profile_file_with_backup_fallback failed at {label}: {e}"));
    assert_eq!(
        prof_rec,
        LoadRecovery::Primary,
        "checkpoint {label} must load from primary .owpf"
    );
    assert_eq!(
        reloaded_profile, *profile,
        "checkpoint {label} .owpf round-trip must be lossless"
    );

    (reloaded_save, reloaded_profile, report)
}

#[test]
fn first_hour_four_chapter_atomic_save_backup_rotation_and_zero_duplicate_vo() {
    let tmp = TempDirGuard::new("campaign_loop");
    let save_path = tmp.path().join("slot_01.owsv");
    let profile_path = tmp.path().join("profile.owpf");
    let save_bak_path = backup_path(&save_path);

    let mut seen_one_shot_vos: DetSet<String> = DetSet::new();

    // Initialize synthetic cross-character profile & player save.
    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(5);
    profile.add_badass_rank(10, 2);
    profile.badass_stat_bonus_tenths = [10, 8, 6, 12, 5, 14, 4, 7, 9, 11, 6, 8, 5, 7];
    profile
        .unlock_cosmetic("Syn_Head_Maya_Default")
        .expect("unlock head");

    let mut save = PlayerSaveGame::new(1);
    save.character.character_class = "Syn_Siren".to_owned();
    save.character.character_name = "Syn_Maya".to_owned();
    save.character.level = 1;
    save.character.experience = 0;
    save.character.head_customization = "Syn_Head_Maya_Default".to_owned();
    save.character.skin_customization = "Syn_Skin_Maya_Cobalt".to_owned();
    save.wallet.money = 100;
    save.wallet.eridium = 0;
    save.world.last_map_name = "Glacial_P".to_owned();
    save.world.badass_stat_bonuses_pct = synthetic_badass_pcts(0.5);
    save.bank_items
        .push(HostStoredItem::Weapon(synthetic_weapon("Vault_Bank_Starter", 1, None)));
    save.stash_items
        .push(HostStoredItem::Gear(synthetic_gear("Vault_Stash_Relic", 1, SaveGearSlotKind::Relic)));
    save.challenge_progress
        .push(SavedChallengeProgress::new("syn_challenge_kills", 1, 0));

    // =========================================================================
    // CHAPTER 1 (`Glacial_P` / Windshear Waste)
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

    let f_ch1_0 = ch1.step(0.05, ch1_origin, 0.0, &mut ch1_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch1_0, "Ch1 Frame 1 snow-wake");
    assert!(seen_one_shot_vos.contains(&VO_EP1_INTRO_DIG.to_ascii_lowercase()));

    ch1.skip_opening_cinematic();
    assert!(ch1.is_hud_booted());

    let pshape = player_shape();
    let cab_pos = ch1
        .interactables()
        .get_by_id(INTERACTABLE_PISTOL_CABINET)
        .expect("pistol cabinet")
        .position_uu;
    for _ in 0..400 {
        let ct_pos = ch1.actor_position("claptrap").unwrap_or(cab_pos);
        let _ = ch1_doors.step(
            0.1,
            [f64::from(ct_pos[0]), f64::from(ct_pos[1]), f64::from(ct_pos[2])],
            &pshape,
        );
        let f = ch1.step(0.1, ct_pos, 0.0, &mut ch1_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch1 escort & eye-rip");
        if ch1.save_state().has_story_flag(FLAG_EYE_RIP_COMPLETED)
            && ch1.is_pistol_cabinet_unlocked()
        {
            break;
        }
    }
    assert!(ch1.is_pistol_cabinet_unlocked());

    let _ = ch1
        .interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("open cabinet");
    let cab_step2 = ch1
        .interact([cab_pos[0] - 40.0, cab_pos[1], cab_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("loot pistol");
    assert!(cab_step2.grant_starter_pistol);
    let mut loadout: Option<PlayLoadout> = None;
    let mut pistol_ammo = 0i32;
    let _ = apply_starter_pistol_cabinet_grant(&mut loadout, None, &mut pistol_ammo, 200);
    assert!(ch1.save_state().has_story_flag(FLAG_GOT_FIRST_GUN));

    // --- Mid-Chapter 1 atomic checkpoint (creates initial slot_01.owsv + profile.owpf) ---
    save.character.level = 2;
    save.character.experience = 450;
    save.wallet.money = 240;
    save.world.last_map_name = "Glacial_P".to_owned();
    save.campaign = ch1.save_state().clone();
    let (ch1_mid_save, ch1_mid_prof, sync1) = checkpoint_save_and_profile(
        &save_path,
        &profile_path,
        &mut profile,
        &mut save,
        false,
        "Ch1 mid-chapter",
    );
    assert_eq!(sync1.golden_keys, 5);
    assert_eq!(sync1.cosmetics_unlocked_from_save, 1);
    assert_eq!(sync1.stash_items_promoted, 1);
    save = ch1_mid_save;
    profile = ch1_mid_prof;

    let mut ch1_doors = make_glacial_doors(ch1_origin, ch1_barge_portal_pos);
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        ch1_origin,
        save.campaign.clone(),
        LevelTravelPortalSet::empty(),
    );
    ch1.set_hostiles_delegated_to_world_director(true);
    let f_ch1_reload = ch1.step(0.05, cab_pos, 0.0, &mut ch1_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch1_reload, "Ch1 mid-chapter reload");

    // Defeat Knuckle Dragger & recover eye.
    let mut ch1_director = WorldEncounterDirector::new(Vec::new(), 1001).with_enemy_level(2);
    sync_story_spawns_to_director(&ch1, &mut ch1_director);
    let kd_eid = find_director_enemy_id(&ch1_director, "knuckle_dragger").expect("KD spawned");
    let kd_loc_f64 = ch1_director.enemy(kd_eid).expect("KD").location;
    let kd_pos = [kd_loc_f64[0] as f32, kd_loc_f64[1] as f32, kd_loc_f64[2] as f32];
    let _ = ch1.trigger_external_boss_intro_if_in_range(
        BOSS_ID_KNUCKLE_DRAGGER,
        kd_pos,
        [kd_pos[0] - 300.0, kd_pos[1], kd_pos[2]],
    );
    let kd_max_hp = ch1_director.enemy(kd_eid).expect("KD hp").max_hp;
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
    let kd_kill = ch1_director.apply_damage(kd_eid, 50_000.0, None).expect("kill KD");
    assert!(kd_kill.killed);
    let _ = ch1.notify_external_boss_defeated(
        BOSS_ID_KNUCKLE_DRAGGER,
        Some("knuckle_dragger"),
        kd_pos,
        &mut ch1_doors,
    );

    let eye_pos = ch1
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .expect("eye dropped")
        .position_uu;
    let _ = ch1
        .interact([eye_pos[0] - 30.0, eye_pos[1], eye_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("pick eye");
    let ct_pos = ch1.actor_position("claptrap").expect("claptrap pos");
    let _ = ch1
        .interact([ct_pos[0] - 35.0, ct_pos[1], ct_pos[2]], [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("return eye");
    assert!(ch1.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));
    assert!(ch1.save_state().has_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED));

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

    // --- Ch1 -> Ch2 Transition Checkpoint (first .owsv.bak rotation!) ---
    let prev_ch1_bytes = fs::read(&save_path).expect("read Ch1 mid bytes");
    save.character.level = 3;
    save.character.experience = 1_250;
    save.wallet.money = 510;
    save.world.badass_stat_bonuses_pct = synthetic_badass_pcts(1.2);
    save.world.play_time_seconds = 900.0;
    save.campaign = ch1.save_state().clone();
    save.challenge_progress[0].current_value = 12;
    let (ch1_exit_save, ch1_exit_prof, _) = checkpoint_save_and_profile(
        &save_path,
        &profile_path,
        &mut profile,
        &mut save,
        true,
        "Ch1->Ch2 exit",
    );
    assert_eq!(
        fs::read(&save_bak_path).expect("read .owsv.bak"),
        prev_ch1_bytes,
        "Ch1->Ch2 write must rotate exact prior Ch1 mid-chapter bytes into .owsv.bak"
    );
    save = ch1_exit_save;
    profile = ch1_exit_prof;

    let mut ch1_doors = make_glacial_doors(ch1_origin, ch1_barge_portal_pos);
    let mut ch1 = EarlyCampaignController::for_map(
        "Glacial_P",
        ch1_origin,
        save.campaign.clone(),
        LevelTravelPortalSet::empty(),
    );
    let f_ch1_exit_reload = ch1.step(0.05, ch1_barge_portal_pos, 0.0, &mut ch1_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch1_exit_reload, "Ch1->Ch2 reload");
    let _ = ch1_doors.step(2.0, [f64::from(ch1_barge_portal_pos[0]), 0.0, 140.0], &pshape);
    let ch1_travel = ch1
        .interact(ch1_barge_portal_pos, [1.0, 0.0, 0.0], &mut ch1_doors)
        .expect("travel Glacial_P -> SouthernShelf_P")
        .level_travel
        .expect("SouthernShelf_P target");
    assert_eq!(ch1_travel.destination_map, "SouthernShelf_P");

    // =========================================================================
    // CHAPTER 2 (`SouthernShelf_P` / Liar's Berg, Boom Bewm, Captain Flynt)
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
    let f_ch2_0 = ch2.step(0.05, ch2_origin, 0.0, &mut ch2_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch2_0, "Ch2 arrival");
    assert!(seen_one_shot_vos.contains(&VO_EP2_LIARS_BERG_ARRIVAL.to_ascii_lowercase()));

    // --- Mid-Chapter 2 Arrival Checkpoint ---
    save.world.last_map_name = "SouthernShelf_P".to_owned();
    save.campaign = ch2.save_state().clone();
    let (ch2_mid_save, ch2_mid_prof, _) = checkpoint_save_and_profile(
        &save_path,
        &profile_path,
        &mut profile,
        &mut save,
        true,
        "Ch2 post-arrival",
    );
    save = ch2_mid_save;
    profile = ch2_mid_prof;

    let mut ch2_doors = make_southern_shelf_doors(&ch2_anchors);
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        ch2_origin,
        save.campaign.clone(),
        ch2_portals.clone(),
    )
    .with_cooked_chapter2_anchors(ch2_anchors);
    ch2.set_hostiles_delegated_to_world_director(true);
    let f_ch2_reload = ch2.step(0.05, ch2_origin, 0.0, &mut ch2_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch2_reload, "Ch2 post-arrival reload");

    // Liar's Berg wave, Hammerlock, Fuse box, Boom & Bewm, Captain Flynt.
    let mut ch2_director = WorldEncounterDirector::new(Vec::new(), 2002).with_enemy_level(3);
    sync_story_spawns_to_director(&ch2, &mut ch2_director);
    for bid in ["liars_berg_bandit_1", "liars_berg_bandit_2", "liars_berg_bandit_3"] {
        let eid = find_director_enemy_id(&ch2_director, bid).expect("bandit spawned");
        let loc = ch2_director.enemy(eid).expect("bandit").location;
        assert!(ch2_director.apply_damage(eid, 10_000.0, None).expect("kill bandit").killed);
        ch2.notify_external_encounter_member_defeated(
            "liars_berg_wave",
            Some(bid),
            [loc[0] as f32, loc[1] as f32, loc[2] as f32],
        );
    }
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));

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
    assert!(ch2.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    let _ = ch2
        .interact([hl_pos[0] - 70.0, hl_pos[1], hl_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors)
        .expect("accept Best Minion Ever");

    let fuse_pos = ch2_anchors.liars_berg_switch.expect("fuse anchor");
    let fuse_dmg = ch2.apply_weapon_damage_at(fuse_pos, 120.0, 250.0, &mut ch2_doors);
    assert!(fuse_dmg
        .destroyed_interactable_ids
        .iter()
        .any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX));
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    assert!(!ch2_doors.door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier").is_locked());

    for _ in 0..80 {
        let f = ch2.step(0.1, fuse_pos, 0.0, &mut ch2_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch2 approach Boom & Bewm");
    }

    sync_story_spawns_to_director(&ch2, &mut ch2_director);
    let boom_pos = ch2_anchors.boom_bewm_arena.expect("Boom anchor");
    let bertha_pos = ch2_anchors.big_bertha_turret.expect("Bertha anchor");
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
    for member in ["boom", "bewm"] {
        let eid = find_director_enemy_id(&ch2_director, member).expect("Boom/Bewm");
        let loc = ch2_director.enemy(eid).expect("boss").location;
        assert!(ch2_director.apply_damage(eid, 50_000.0, None).expect("kill").killed);
        let _ = ch2.notify_external_boss_defeated(
            BOSS_ID_BOOM_BEWM,
            Some(member),
            [loc[0] as f32, loc[1] as f32, loc[2] as f32],
            &mut ch2_doors,
        );
    }
    assert!(ch2.save_state().has_story_flag(FLAG_BOOM_BEWM_DEFEATED));

    let lever_pos = ch2_anchors.flynt_elevator_lever.expect("lever anchor");
    let _ = ch2
        .interact([lever_pos[0] - 35.0, lever_pos[1], lever_pos[2]], [1.0, 0.0, 0.0], &mut ch2_doors)
        .expect("pull lever");
    assert!(ch2.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));

    for _ in 0..80 {
        let f = ch2.step(0.1, lever_pos, 0.0, &mut ch2_doors);
        record_vos(&mut seen_one_shot_vos, &f, "Ch2 approach Flynt");
    }

    sync_story_spawns_to_director(&ch2, &mut ch2_director);
    let flynt_eid = find_director_enemy_id(&ch2_director, "captain_flynt").expect("Flynt");
    let flynt_loc = ch2_director.enemy(flynt_eid).expect("Flynt").location;
    let flynt_pos = [flynt_loc[0] as f32, flynt_loc[1] as f32, flynt_loc[2] as f32];
    assert!(ch2.trigger_external_boss_intro_if_in_range(
        BOSS_ID_CAPTAIN_FLYNT,
        flynt_pos,
        [flynt_pos[0] - 250.0, flynt_pos[1], flynt_pos[2]]
    ));
    assert!(ch2_director.apply_damage(flynt_eid, 80_000.0, None).expect("kill Flynt").killed);
    let _ = ch2.notify_external_boss_defeated(
        BOSS_ID_CAPTAIN_FLYNT,
        Some("captain_flynt"),
        flynt_pos,
        &mut ch2_doors,
    );
    assert!(ch2.save_state().has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED));
    assert!(ch2.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));

    // --- Ch2 -> Ch3 Transition Checkpoint ---
    save.character.level = 5;
    save.character.experience = 4_800;
    save.wallet.money = 1_120;
    save.wallet.eridium = 4;
    save.world.play_time_seconds = 2_280.0;
    save.world.badass_stat_bonuses_pct = synthetic_badass_pcts(2.1);
    save.bank_items
        .push(HostStoredItem::Weapon(synthetic_weapon("Syn_Flynt_Tinderbox", 5, None)));
    save.challenge_progress[0].current_value = 35;
    save.challenge_progress[0].completed_tier = 1;
    save.campaign = ch2.save_state().clone();
    profile.add_badass_rank(25, 4);
    let (ch2_exit_save, ch2_exit_prof, _) = checkpoint_save_and_profile(
        &save_path,
        &profile_path,
        &mut profile,
        &mut save,
        true,
        "Ch2->Ch3 exit",
    );
    save = ch2_exit_save;
    profile = ch2_exit_prof;

    let mut ch2_doors = make_southern_shelf_doors(&ch2_anchors);
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        ch2_origin,
        save.campaign.clone(),
        ch2_portals,
    )
    .with_cooked_chapter2_anchors(ch2_anchors);
    let f_ch2_exit = ch2.step(0.05, ch2_ship_exit, 0.0, &mut ch2_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch2_exit, "Ch2->Ch3 reload");
    let ch2_travel = ch2
        .interact(
            [ch2_ship_exit[0] + 140.0, ch2_ship_exit[1] + 100.0, ch2_ship_exit[2]],
            [1.0, 0.0, 0.0],
            &mut ch2_doors,
        )
        .expect("board ship to Ice_P")
        .level_travel
        .expect("Ice_P target");
    assert_eq!(ch2_travel.destination_map, "Ice_P");

    // =========================================================================
    // CHAPTER 3 (`Ice_P` / Three Horns Divide: Outrunner + Power Core)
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

    let f_ch3_0 = ch3.step(0.05, ch3_origin, 0.0, &mut ch3_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch3_0, "Ch3 arrival");
    assert!(seen_one_shot_vos.contains(&VO_EP3_ARRIVAL_SCOOTER.to_ascii_lowercase()));

    assert_eq!(ch3.sync_chapter3_catch_a_ride_lock(&mut vehicles), 0);
    assert!(vehicles.is_station_locked(0));

    let f_reiss = ch3.step(
        0.05,
        [syn_reiss[0] - 650.0, syn_reiss[1], syn_reiss[2]],
        0.0,
        &mut ch3_doors,
    );
    record_vos(&mut seen_one_shot_vos, &f_reiss, "Ch3 Reiss distress");
    assert!(seen_one_shot_vos.contains(&VO_EP3_REISS_DISTRESS.to_ascii_lowercase()));

    // --- Mid-Chapter 3 Checkpoint ---
    save.world.last_map_name = "Ice_P".to_owned();
    save.campaign = ch3.save_state().clone();
    let (ch3_mid_save, ch3_mid_prof, _) = checkpoint_save_and_profile(
        &save_path,
        &profile_path,
        &mut profile,
        &mut save,
        true,
        "Ch3 mid-chapter",
    );
    save = ch3_mid_save;
    profile = ch3_mid_prof;

    let mut ch3_doors = make_three_horns_doors(syn_gate);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        ch3_origin,
        save.campaign.clone(),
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

    // Reiss bandits -> Power Core -> Outrunner -> Sanctuary Outer Gate.
    let mut ch3_director = WorldEncounterDirector::new(Vec::new(), 3003).with_enemy_level(7);
    sync_story_spawns_to_director(&ch3, &mut ch3_director);
    for bid in ["reiss_bandit_psycho", "reiss_bandit_marauder"] {
        let eid = find_director_enemy_id(&ch3_director, bid).expect("Reiss bandit");
        let loc = ch3_director.enemy(eid).expect("bandit").location;
        assert!(ch3_director.apply_damage(eid, 10_000.0, None).expect("kill").killed);
        ch3.notify_external_encounter_member_defeated(
            "reiss_bandit_wave",
            Some(bid),
            [loc[0] as f32, loc[1] as f32, loc[2] as f32],
        );
    }
    assert!(ch3.save_state().has_story_flag(FLAG_REISS_BANDITS_DEFEATED));

    let core_pos = ch3
        .interactables()
        .get_by_id(INTERACTABLE_REISS_POWER_CORE)
        .expect("power core")
        .position_uu;
    let _ = ch3
        .interact([core_pos[0] - 30.0, core_pos[1], core_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors)
        .expect("pick core");
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert!(ch3.save_state().has_story_flag(FLAG_POWER_CORE_RECOVERED));

    assert_eq!(ch3.socket_chapter3_power_core_into_catch_a_ride(&mut vehicles), 1);
    assert!(!vehicles.is_station_locked(0));
    let seat = vehicles
        .spawn_and_enter_at_station(
            0,
            VehicleChassisKind::LightRunner,
            VehicleTurretKind::MachineGun,
            0,
            8,
        )
        .expect("deploy Outrunner");
    assert_eq!(seat, VehicleSeatTransition::Entered(0));
    ch3.notify_vehicle_entered();
    let drive_in = VehicleControlInput {
        throttle: 1.0,
        steer: 0.0,
        boost: true,
        handbrake: false,
        fire_turret: false,
        turret_yaw_rad: 0.0,
        turret_pitch_rad: 0.0,
    };
    let start_x = vehicles.active_vehicle().expect("Outrunner").position[0];
    for _ in 0..20 {
        let _ = vehicles.step_active(drive_in, None, None, 0.05);
    }
    assert!(vehicles.active_vehicle().expect("Outrunner").position[0] > start_x + 100.0);
    assert!(ch3.trigger_chapter3_bridge_collapse_beat());

    let socket_pos = ch3
        .interactables()
        .get_by_id(INTERACTABLE_SANCTUARY_POWER_SOCKET)
        .expect("socket")
        .position_uu;
    let _ = ch3
        .interact([socket_pos[0] - 35.0, socket_pos[1], socket_pos[2]], [1.0, 0.0, 0.0], &mut ch3_doors)
        .expect("install core");
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(ch3.save_state().has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    assert!(ch3.save_state().has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED));

    // --- Ch3 -> Ch4 Transition Checkpoint ---
    save.character.level = 7;
    save.character.experience = 9_600;
    save.wallet.money = 2_450;
    save.wallet.eridium = 10;
    save.world.play_time_seconds = 3_120.0;
    save.world.badass_stat_bonuses_pct = synthetic_badass_pcts(3.0);
    save.campaign = ch3.save_state().clone();
    profile.add_golden_keys(1);
    let (ch3_exit_save, ch3_exit_prof, _) = checkpoint_save_and_profile(
        &save_path,
        &profile_path,
        &mut profile,
        &mut save,
        true,
        "Ch3->Ch4 exit",
    );
    save = ch3_exit_save;
    profile = ch3_exit_prof;

    let mut ch3_doors = make_three_horns_doors(syn_gate);
    let mut ch3 = EarlyCampaignController::for_map(
        "Ice_P",
        ch3_origin,
        save.campaign.clone(),
        LevelTravelPortalSet::empty(),
    )
    .with_cooked_chapter3_anchors(ch3_anchors);
    let f_ch3_exit = ch3.step(0.05, syn_gate, 0.0, &mut ch3_doors);
    record_vos(&mut seen_one_shot_vos, &f_ch3_exit, "Ch3->Ch4 reload");
    let ch3_travel = ch3
        .interact(syn_gate, [1.0, 0.0, 0.0], &mut ch3_doors)
        .expect("travel Ice_P -> Sanctuary_P")
        .level_travel
        .expect("Sanctuary_P target");
    assert_eq!(ch3_travel.destination_map, "Sanctuary_P");

    // =========================================================================
    // CHAPTER 4 (`Sanctuary_P` Arrival -> Free-Roam Hub Tour)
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

    let f_sanc_0 = sanc.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors);
    record_vos(&mut seen_one_shot_vos, &f_sanc_0, "Ch4 Sanctuary arrival");
    assert!(seen_one_shot_vos.contains(&VO_SANCTUARY_FIRST_ARRIVAL.to_ascii_lowercase()));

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

    // --- Final Sanctuary Free-Roam Checkpoint ---
    save.character.level = 8;
    save.character.experience = 12_400;
    save.wallet.money = 3_100;
    save.wallet.eridium = 12;
    save.world.last_map_name = "Sanctuary_P".to_owned();
    save.world.play_time_seconds = 3_600.0;
    save.campaign = sanc.save_state().clone();
    let (final_save, final_prof, _) = checkpoint_save_and_profile(
        &save_path,
        &profile_path,
        &mut profile,
        &mut save,
        true,
        "Ch4 Sanctuary free-roam final",
    );

    assert_eq!(final_prof.golden_keys, 6);
    assert_eq!(final_save.character.level, 8);
    assert_eq!(final_save.character.experience, 12_400);
    assert_eq!(final_save.wallet.money, 3_100);
    assert_eq!(final_save.wallet.eridium, 12);
    assert_eq!(final_save.bank_items.len(), 2);
    assert_eq!(final_save.stash_items.len(), 1);
    assert_eq!(final_save.challenge_progress[0].completed_tier, 1);

    let mut sanc_doors_reloaded = make_sanctuary_doors();
    let mut sanc_reloaded = EarlyCampaignController::for_map_with_yaw(
        "Sanctuary_P",
        sanc_spawn,
        sanc_yaw,
        final_save.campaign.clone(),
        LevelTravelPortalSet::empty(),
    );
    let f_sanc_reload = sanc_reloaded.step(0.05, sanc_spawn, sanc_yaw, &mut sanc_doors_reloaded);
    record_vos(&mut seen_one_shot_vos, &f_sanc_reload, "Ch4 post-free-roam reload");
    assert!(
        f_sanc_reload.dialog_requests.is_empty(),
        "post-free-roam reload must emit 0 dialog lines, got {:?}",
        f_sanc_reload.dialog_requests
    );
    for tag in [
        "sanctuary_gate",
        "SanctuaryGate",
        "InterpActor_42",
        "InterpActor_43",
        "scooter_garage",
    ] {
        let d = sanc_doors_reloaded.door_by_tag(tag).expect("Sanctuary door");
        assert!(!d.is_locked() && d.phase != DoorPhase::Closed);
    }

    // Re-firing arrival triggers after reload must be a pure no-op.
    for trigger in [
        "WillowTrigger_12",
        "DavisMoonshots",
        "Opengate",
        "Welcome",
        "Jack",
        "Overhere",
        "CrimsonRaidersHQ",
    ] {
        assert!(
            sanc_reloaded
                .advance_sanctuary_arrival_trigger(trigger, &mut sanc_doors_reloaded)
                .is_empty()
        );
    }

    // Confirm all 4 chapters' key bosses, missions, and flags survived every reload.
    let s = sanc_reloaded.save_state();
    assert_eq!(s.chapter, CampaignChapter::Sanctuary);
    assert!(s.new_game_intro_completed);
    for boss in [BOSS_ID_KNUCKLE_DRAGGER, BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT] {
        assert!(s.is_boss_defeated(boss));
    }
    for mission in [
        MISSION_MY_FIRST_GUN,
        MISSION_BLINDSIDED,
        MISSION_CLEANING_UP_THE_BERG,
        MISSION_BEST_MINION_EVER,
        MISSION_ROAD_TO_SANCTUARY,
        "welcome_to_sanctuary",
    ] {
        assert_eq!(s.mission_status(mission), MissionSaveStatus::Completed);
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
        assert!(s.has_story_flag(flag), "flag {flag} missing after final reload");
    }
}

#[test]
fn simulated_mid_write_owsv_truncation_and_corruption_recovers_backup_checkpoint() {
    let tmp = TempDirGuard::new("bak_recovery");
    let save_path = tmp.path().join("slot_01.owsv");
    let profile_path = tmp.path().join("profile.owpf");

    // Checkpoint A: rich Southern Shelf snapshot (must survive primary corruption).
    let mut profile_a = PlayerProfile::new();
    profile_a.add_golden_keys(7);
    profile_a.add_badass_rank(42, 6);
    profile_a.badass_stat_bonus_tenths = [15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2];
    profile_a
        .deposit_stash_item(HostStoredItem::Weapon(synthetic_weapon(
            "Syn_Stash_Anchor",
            5,
            None,
        )))
        .expect("deposit stash item");
    profile_a
        .unlock_cosmetic("Syn_Head_Recovery_A")
        .expect("unlock cosmetic");

    let mut save_a = PlayerSaveGame::new(1);
    save_a.character.character_class = "Syn_Siren".to_owned();
    save_a.character.character_name = "Syn_Maya".to_owned();
    save_a.character.level = 5;
    save_a.character.experience = 4_950;
    save_a.wallet.money = 1_337;
    save_a.wallet.eridium = 8;
    save_a.world.last_map_name = "SouthernShelf_P".to_owned();
    save_a.world.badass_stat_bonuses_pct = synthetic_badass_pcts(1.5);
    save_a.bank_items.push(HostStoredItem::Weapon(synthetic_weapon(
        "Syn_Bank_Item_A",
        5,
        None,
    )));
    save_a.stash_items.push(HostStoredItem::Gear(synthetic_gear(
        "Syn_Stash_Shield_A",
        5,
        SaveGearSlotKind::Shield,
    )));
    save_a.challenge_progress.push(SavedChallengeProgress::new(
        "syn_challenge_recovery",
        25,
        2,
    ));
    let mut camp_a = CampaignSaveState::new_game_opening();
    camp_a.set_chapter_and_map(CampaignChapter::SouthernShelf, "SouthernShelf_P", None);
    camp_a.mark_story_flag(FLAG_HUD_BOOTED);
    camp_a.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
    camp_a.record_boss_defeated(BOSS_ID_CAPTAIN_FLYNT);
    save_a.campaign = camp_a;

    reconcile_profile_and_save(&mut profile_a, &mut save_a).expect("reconcile A");
    write_host_session_file(&save_path, &save_a).expect("write checkpoint A");
    write_profile_file(&profile_path, &profile_a).expect("write profile A");

    // Checkpoint B: Three Horns Divide snapshot (rotates A into .owsv.bak / .owpf.bak).
    let mut save_b = save_a.clone();
    save_b.character.level = 6;
    save_b.character.experience = 7_100;
    save_b.wallet.money = 1_900;
    save_b.world.last_map_name = "Ice_P".to_owned();
    save_b.campaign.set_chapter_and_map(CampaignChapter::ThreeHornsDivide, "Ice_P", None);
    save_b.campaign.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
    write_host_session_file(&save_path, &save_b).expect("write checkpoint B");

    let mut profile_b = profile_a.clone();
    profile_b.add_golden_keys(2);
    write_profile_file(&profile_path, &profile_b).expect("write profile B");

    let valid_b_bytes = fs::read(&save_path).expect("read B bytes");
    let bak_a_bytes = fs::read(backup_path(&save_path)).expect("read A .bak bytes");

    // 1. Invalid save write is rejected before touching primary or backup.
    let mut invalid = save_b.clone();
    invalid.character.level = 0;
    assert!(write_host_session_file(&save_path, &invalid).is_err());
    assert_eq!(fs::read(&save_path).expect("primary unchanged"), valid_b_bytes);
    assert_eq!(
        fs::read(backup_path(&save_path)).expect("bak unchanged"),
        bak_a_bytes
    );

    // 2. Mid-write truncation of primary .owsv recovers clean Checkpoint A from .owsv.bak.
    let trunc_len = valid_b_bytes.len() / 2;
    fs::write(&save_path, &valid_b_bytes[..trunc_len]).expect("simulate mid-write truncation");
    let (recovered_trunc, mode_trunc) =
        read_host_session_file_with_backup_fallback(&save_path).expect("recover from .bak");
    assert_eq!(mode_trunc, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered_trunc, save_a);
    assert_eq!(recovered_trunc.character.level, 5);
    assert_eq!(recovered_trunc.character.experience, 4_950);
    assert_eq!(recovered_trunc.wallet.money, 1_337);
    assert_eq!(recovered_trunc.wallet.eridium, 8);
    assert_eq!(recovered_trunc.bank_items.len(), 1);
    assert_eq!(recovered_trunc.stash_items.len(), 2);
    assert!(recovered_trunc.campaign.is_boss_defeated(BOSS_ID_CAPTAIN_FLYNT));

    // 3. Bit-flip CRC corruption of primary .owsv recovers clean Checkpoint A from .owsv.bak.
    let mut corrupted = valid_b_bytes.clone();
    let mid = corrupted.len() / 2;
    corrupted[mid] ^= 0x5A;
    fs::write(&save_path, &corrupted).expect("simulate CRC corruption");
    let (recovered_crc, mode_crc) =
        read_host_session_file_with_backup_fallback(&save_path).expect("recover from CRC flip");
    assert_eq!(mode_crc, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered_crc, save_a);

    // 4. Garbage magic in primary .owsv recovers clean Checkpoint A from .owsv.bak.
    fs::write(&save_path, b"BAD!truncated_junk").expect("simulate bad magic");
    let (recovered_magic, mode_magic) =
        read_host_session_file_with_backup_fallback(&save_path).expect("recover from bad magic");
    assert_eq!(mode_magic, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered_magic, save_a);

    // 5. Writing Checkpoint C over a corrupted primary MUST NOT overwrite clean .owsv.bak (A)!
    let mut save_c = save_a.clone();
    save_c.character.level = 7;
    write_host_session_file(&save_path, &save_c).expect("write C over corrupt primary");
    assert_eq!(
        fs::read(backup_path(&save_path)).expect("bak preserved as A"),
        bak_a_bytes
    );
    let (loaded_c, mode_c) =
        read_host_session_file_with_backup_fallback(&save_path).expect("read C");
    assert_eq!(mode_c, LoadRecovery::Primary);
    assert_eq!(loaded_c, save_c);

    // 6. Truncated primary .owpf recovers clean Profile A from .owpf.bak (including Golden Keys!).
    let prof_b_bytes = fs::read(&profile_path).expect("read profile B bytes");
    fs::write(&profile_path, &prof_b_bytes[..prof_b_bytes.len() / 3])
        .expect("simulate profile truncation");
    let (rec_prof, prof_mode) =
        read_profile_file_with_backup_fallback(&profile_path).expect("recover profile from .bak");
    assert_eq!(prof_mode, LoadRecovery::RecoveredFromBackup);
    assert_eq!(rec_prof, profile_a);
    assert_eq!(rec_prof.golden_keys, 7);
}

#[test]
fn owpf_profile_roundtrip_and_transactional_sync_report() {
    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(12);
    profile.add_badass_rank(100, 10);
    profile.set_badass_bonuses_enabled(false);
    profile.badass_stat_bonus_tenths = [20, 0, 5, 10, 0, 30, 0, 0, 12, 0, 4, 8, 16, 2];
    profile
        .deposit_stash_item(HostStoredItem::Weapon(synthetic_weapon(
            "Syn_Shared_One",
            10,
            None,
        )))
        .expect("deposit 1");
    profile
        .deposit_stash_item(HostStoredItem::Weapon(synthetic_weapon(
            "Syn_Shared_Two",
            10,
            None,
        )))
        .expect("deposit 2");
    profile
        .unlock_cosmetic("Syn_Skin_Shared")
        .expect("unlock skin");

    // Raw OWPF v1 memory roundtrip.
    let encoded = encode_profile(&profile).expect("encode OWPF");
    let decoded = decode_profile(&encoded).expect("decode OWPF");
    assert_eq!(decoded, profile);

    let mut save = PlayerSaveGame::new(2);
    save.character.level = 10;
    save.character.head_customization = "Syn_Head_New".to_owned();
    save.character.skin_customization = "syn_skin_shared".to_owned(); // case-insensitive dup
    save.wallet.money = 9_999;
    save.wallet.eridium = 55;
    save.world.badass_rank = 150;
    save.world.badass_tokens = 4;
    save.world.badass_bonuses_enabled = true; // profile-authoritative false must win
    save.world.badass_stat_bonuses_pct = [1.0, 1.5, 0.5, 1.0, 0.2, 2.0, 0.0, 0.3, 1.2, 0.4, 0.4, 0.8, 1.6, 0.5];
    // Duplicate of profile item + 2 promoted + 1 overflow beyond 4-slot cap.
    save.stash_items = vec![
        HostStoredItem::Weapon(synthetic_weapon("Syn_Shared_One", 10, Some(1))),
        HostStoredItem::Weapon(synthetic_weapon("Syn_Promoted_Three", 10, None)),
        HostStoredItem::Weapon(synthetic_weapon("Syn_Promoted_Four", 10, None)),
        HostStoredItem::Gear(synthetic_gear("Syn_Overflow_Five", 10, SaveGearSlotKind::Relic)),
    ];

    // Transactional validation rejects NaN before mutating either struct.
    let mut bad_save = save.clone();
    bad_save.world.badass_stat_bonuses_pct[3] = f32::NAN;
    let prof_before = profile.clone();
    let mut bad_before = bad_save.clone();
    assert!(matches!(
        validate_profile_sync(&profile, &bad_save),
        Err(SaveError::InvalidFloat { .. })
    ));
    assert!(reconcile_profile_and_save(&mut profile, &mut bad_save).is_err());
    assert_eq!(profile, prof_before);
    assert!(bad_save.world.badass_stat_bonuses_pct[3].is_nan());
    let save_bits: Vec<u32> = bad_save
        .world
        .badass_stat_bonuses_pct
        .iter()
        .map(|v| v.to_bits())
        .collect();
    let before_bits: Vec<u32> = bad_before
        .world
        .badass_stat_bonuses_pct
        .iter()
        .map(|v| v.to_bits())
        .collect();
    assert_eq!(save_bits, before_bits);
    bad_save.world.badass_stat_bonuses_pct[3] = 0.0;
    bad_before.world.badass_stat_bonuses_pct[3] = 0.0;
    assert_eq!(bad_save, bad_before);

    // Valid reconciliation produces exact ProfileSyncReport and never touches wallet.
    let report = reconcile_profile_and_save(&mut profile, &mut save).expect("reconcile");
    assert_eq!(report.golden_keys, 12);
    assert_eq!(report.secret_stash_count, 4);
    assert_eq!(report.stash_items_promoted, 2);
    assert_eq!(report.stash_duplicates_skipped, 1);
    assert_eq!(report.stash_overflow_retained, 1);
    assert!(report.badass_rank_updated);
    assert!(report.badass_tokens_updated);
    assert!(report.badass_toggle_synced);
    assert!(report.badass_stats_synced > 0);
    assert_eq!(report.cosmetics_unlocked_from_save, 1);
    assert_eq!(profile.badass_rank, 150);
    assert_eq!(save.world.badass_rank, 150);
    assert_eq!(profile.badass_tokens_unspent, 10);
    assert_eq!(save.world.badass_tokens, 10);
    assert!(!save.world.badass_bonuses_enabled);
    assert_eq!(save.wallet.money, 9_999);
    assert_eq!(save.wallet.eridium, 55);
    assert_eq!(profile.secret_stash.len(), 4);
    assert_eq!(save.stash_items.len(), 5);

    // Second reconciliation is strictly idempotent.
    let idem = reconcile_profile_and_save(&mut profile, &mut save).expect("idempotent");
    assert_eq!(idem.stash_items_promoted, 0);
    assert_eq!(idem.stash_overflow_retained, 1);
    assert!(!idem.badass_rank_updated);
    assert!(!idem.badass_tokens_updated);
    assert!(!idem.badass_toggle_synced);
    assert_eq!(idem.badass_stats_synced, 0);
    assert_eq!(idem.cosmetics_unlocked_from_save, 0);
}

#[test]
fn corrupted_primary_without_backup_returns_primary_error() {
    let tmp = TempDirGuard::new("no_bak");
    let save_path = tmp.path().join("slot_09.owsv");
    let profile_path = tmp.path().join("profile.owpf");

    fs::write(&save_path, b"corrupt_save_no_bak").expect("write corrupt save");
    fs::write(&profile_path, b"corrupt_prof_no_bak").expect("write corrupt profile");

    assert!(matches!(
        read_host_session_file_with_backup_fallback(&save_path),
        Err(SaveError::InvalidMagic { .. })
    ));
    assert!(matches!(
        read_profile_file_with_backup_fallback(&profile_path),
        Err(SaveError::InvalidMagic { .. })
    ));
}
