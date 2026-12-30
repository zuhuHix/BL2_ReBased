//! Wave 4 First-Hour Save/Reload Integrity & Cross-Map `.owsv` + BL2 `.sav` Import Parity Suite
//! (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! ## Clean-Room & Verification Boundaries (`AGENTS.md` rules 1, 7, 9)
//!
//! - **Synthetic fixtures only**: 100% programmatically built in-memory and isolated temporary
//!   directory fixtures with invented titles, paths, and stats. Zero game-derived payloads or
//!   real player save files are read, copied, or embedded.
//! - **Always-run**: Zero `#[ignore]` tests and zero dependency on an installed Borderlands 2 copy.
//! - **Honest parity label (`UNVERIFIED`)**: `OWSV` v1 (`ow_save::model`), `OWCM` (`ow_save::campaign`),
//!   `OWHD` host-detail extensions, and `WillowTwoPlayerSaveGame` protobuf field mappings in
//!   `ow_save::bl2_sav` remain **`UNVERIFIED`** against a running `Borderlands2.exe`. Passing this
//!   suite proves OpenWillow codec, normalization, corruption-hardening, and `PlayWorld` save/reload
//!   invariants, not real-game parity.

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_core::units::Rotator;
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{Mover, MovementParams};
use ow_host::pause_movie::VaultHunterClass;
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sanctuary_slice::{
    SANCTUARY_FIRE_MISSION_PATH, SanctuaryFireMissionStage, SanctuaryFireMissionState,
};
use ow_save::bl2_sav::{
    CharacterClass, MAX_SAV_DECOMPRESSED_BYTES, SavImportError, WSG_MAGIC, WSG_VERSION,
    import_bl2_sav_file, parse_bl2_sav_bytes, sha1,
};
use ow_save::campaign::{
    CampaignChapter, CampaignSaveState, FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED,
    FLAG_CATCH_A_RIDE_ACTIVATED, FLAG_CLAPTRAP_EYE_RETURNED, FLAG_FIRST_GUN_LOOTED,
    FLAG_HUD_BOOTED, FLAG_ICE_SANCTUARY_GATE_UNLOCKED, FLAG_KNUCKLE_DRAGGER_DEFEATED,
    FLAG_LIARS_BERG_POWER_ON, FLAG_POWER_CORE_COLLECTED, FLAG_SANCTUARY_GATE_POWERED,
    FLAG_SANCTUARY_POWER_CORE_INSTALLED, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv,
    normalize_first_hour_map_stem, resolve_first_hour_map_from_station_or_map,
};
use ow_save::model::{
    CAMPAIGN_SECTION_MAGIC, HOST_DETAIL_SECTION_MAGIC, HOST_DETAIL_SECTION_VERSION,
    HOST_SESSION_MAGIC, HOST_SESSION_VERSION, MAX_LEVEL, MAX_WEAPON_SLOTS, MIN_LEVEL,
    PlayerSaveGame, SaveAmmoPool, SaveError, SaveGearDetail, SaveGearRecord, SaveGearSlotKind,
    SaveGearStatRow, SaveItemMark, SaveMissionRecord, SaveMissionStatus, SaveSkillAllocation,
    SaveWeaponDetail, SaveWeaponRecord, crc32_ieee, decode_host_session, read_host_session_file,
    write_host_session_file,
};

const OWSV_HEADER_LEN: usize = 8;
const OWSV_TRAILER_LEN: usize = 4;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ow_w4_first_hour_save_{}_{}_{}",
            label,
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create isolated test temp dir");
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

// =================================================================================================
// Synthetic World & Save Fixture Builders (Rule 9: invented values only)
// =================================================================================================

fn synth_collision_world() -> CollisionWorld {
    let lo = [-4_096.0, -4_096.0, -128.0];
    let hi = [4_096.0, 4_096.0, 0.0];
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    let floor = Brush::from_hull(&points, &[], 1).expect("synthetic floor box");
    CollisionWorld::new(vec![floor])
}

fn synth_play_world(map_name: &str) -> PlayWorld {
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    PlayWorld::new(
        synth_collision_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name(map_name)
}

fn synth_weapon(
    title: &str,
    family: u8,
    level: u32,
    rarity: &str,
    equipped_slot: Option<u8>,
    mark: SaveItemMark,
    damage: f64,
    clip_size: i32,
    in_clip: i32,
    element: Option<&str>,
) -> SaveWeaponRecord {
    let mut detail = SaveWeaponDetail::default();
    detail.damage = damage;
    detail.fire_interval = 0.16;
    detail.projectiles = Some(if family == 3 { 8.0 } else { 1.0 });
    detail.range = Some(10_000.0);
    detail.spread_degrees = if family == 3 { 6.5 } else { 1.4 };
    detail.clip_size = Some(clip_size);
    detail.shot_cost = 1;
    detail.reload_time = Some(1.75);
    detail.reload_complete_percent = 0.72;
    detail.in_clip = Some(in_clip);
    detail.card_element = element.map(str::to_owned);
    if element.is_some() {
        detail.card_status_dps = Some((damage * 0.45) as f32);
        detail.card_status_chance = Some(14.5);
    }
    detail.card_accuracy = Some(89.5);
    detail.card_text_lines = vec![format!("Synth Bonus +{level}% Damage")];
    detail.grade_index = level as i32;
    detail.gestalt_def_path = Some(format!("Synth_Weap.Gestalt.Fam{family}_Lv{level}"));
    detail.skin_material_path = Some(format!("Synth_Weap.Mat.{rarity}_Lv{level}"));
    detail.part_vector_overrides = vec![("p_SynthTint".to_owned(), [0.9, 0.4, 0.1, 1.0])];
    detail.fire_kind = if family == 5 { 1 } else { 0 };
    detail.speed_uu_s = if family == 5 { 4_200.0 } else { 0.0 };
    detail.zoom_fire_interval_scale = 0.95;
    detail.zoom_spread_scale = 0.45;
    detail.zoomed_recoil_anim_scale = 0.2;

    let mut rec = SaveWeaponRecord::default();
    rec.balance_path = format!("Synth_Weap.Balance.Fam{family}_Lv{level}");
    rec.definition_path = format!("Synth_Weap.Def.Fam{family}");
    rec.manufacturer = "SynthArms".to_owned();
    rec.title = title.to_owned();
    rec.weapon_family = family;
    rec.level = level;
    rec.rarity_name = rarity.to_owned();
    rec.monetary_value = (level as i32) * 140;
    rec.part_paths = vec![
        format!("Synth_Part.Body_{family}"),
        format!("Synth_Part.Barrel_{level}"),
    ];
    rec.equipped_slot = equipped_slot;
    rec.mark = mark;
    rec.detail = Some(detail);
    rec
}

fn synth_gear(
    slot_kind: SaveGearSlotKind,
    title: &str,
    level: u32,
    rarity: &str,
    equipped: bool,
    mark: SaveItemMark,
    primary_stat_key: &str,
    primary_stat_val: f32,
) -> SaveGearRecord {
    let mut detail = SaveGearDetail::default();
    let mut row = SaveGearStatRow::default();
    row.key = primary_stat_key.to_owned();
    row.label = primary_stat_key.to_owned();
    row.value = primary_stat_val;
    row.display = format!("{}", primary_stat_val as i32);
    row.decimals = 0;
    row.higher_is_better = Some(true);
    detail.stats = vec![row];
    detail.flavor = Some(format!("Synth Flavor {title}"));
    detail.grade_index = level as i32;
    detail.gestalt_def_path = Some(format!("Synth_Gear.Gestalt.{slot_kind:?}"));
    detail.material_path = Some(format!("Synth_Gear.Mat.{rarity}"));

    let mut rec = SaveGearRecord::default();
    rec.slot_kind = slot_kind;
    rec.balance_path = format!("Synth_Gear.Balance.{slot_kind:?}_Lv{level}");
    rec.definition_path = format!("Synth_Gear.Def.{slot_kind:?}");
    rec.manufacturer = "SynthShieldCo".to_owned();
    rec.title = title.to_owned();
    rec.level = level;
    rec.rarity_name = rarity.to_owned();
    rec.monetary_value = (level as i32) * 110;
    rec.part_paths = vec![format!("Synth_Gear.Part_{level}")];
    rec.equipped = equipped;
    rec.mark = mark;
    rec.detail = Some(detail);
    rec
}

fn build_checkpoint_1_fresh_glacial(slot_id: u32) -> PlayerSaveGame {
    let mut save = PlayerSaveGame::new(slot_id);
    save.character.character_class = VaultHunterClass::Siren.character_class_path().to_owned();
    save.character.character_name = "Maya".to_owned();
    save.character.level = 1;
    save.character.experience = 0;
    save.character.skill_points_unspent = 0;
    save.wallet.money = 0;
    save.wallet.eridium = 0;
    save.world.last_map_name = "Glacial_P".to_owned();
    save.world.last_travel_station = String::new();
    save.world.visited_teleporters.clear();
    save.world.backpack_capacity = 12;
    save.world.active_weapon_slot = 0;
    save.world.play_time_seconds = 0.0;

    let mut camp = CampaignSaveState::new_game_opening();
    camp.set_chapter_and_map(CampaignChapter::WindshearWaste, "Glacial_P", None);
    save.campaign = camp;
    save.normalize_for_load();
    save
}

fn build_checkpoint_2_post_knuckle_dragger(slot_id: u32) -> PlayerSaveGame {
    let mut save = PlayerSaveGame::new(slot_id);
    save.character.character_class = VaultHunterClass::Siren.character_class_path().to_owned();
    save.character.character_name = "Maya".to_owned();
    save.character.level = 3;
    save.character.experience = 1_850;
    save.character.skill_points_unspent = 0;
    save.wallet.money = 340;
    save.wallet.eridium = 0;

    save.ammo_pools = vec![
        SaveAmmoPool::new("Pistol", 148, 200, 0),
        SaveAmmoPool::new("Smg", 0, 360, 0),
        SaveAmmoPool::new("Shotgun", 42, 80, 0),
        SaveAmmoPool::new("AssaultRifle", 0, 280, 0),
        SaveAmmoPool::new("Sniper", 0, 48, 0),
        SaveAmmoPool::new("Launcher", 0, 12, 0),
        SaveAmmoPool::new("Grenade", 3, 3, 0),
    ];

    save.weapons = vec![
        synth_weapon(
            "Synth Repeater Lv1",
            0,
            1,
            "Common",
            Some(0),
            SaveItemMark::Favorite,
            18.5,
            15,
            11,
            None,
        ),
        synth_weapon(
            "Synth Tundra Scatter Lv3",
            3,
            3,
            "Uncommon",
            Some(1),
            SaveItemMark::None,
            11.0,
            6,
            4,
            None,
        ),
        synth_weapon(
            "Synth Salvage Pistol Lv2",
            0,
            2,
            "Common",
            None,
            SaveItemMark::Junk,
            16.0,
            12,
            12,
            None,
        ),
    ];

    save.gear = vec![synth_gear(
        SaveGearSlotKind::Shield,
        "Synth Berg Ward Lv3",
        3,
        "Common",
        true,
        SaveItemMark::Favorite,
        "Capacity",
        86.0,
    )];

    save.world.last_map_name = "southernshelf_p.upk".to_owned();
    save.world.last_travel_station = "LiarsBerg".to_owned();
    save.world.visited_teleporters = vec!["Glacial_P".to_owned(), "LiarsBerg".to_owned()];
    save.world.backpack_capacity = 12;
    save.world.active_weapon_slot = 1;
    save.world.play_time_seconds = 742.5;
    save.world.badass_rank = 35;
    save.world.badass_tokens = 1;

    let mut camp = CampaignSaveState::new_game_opening();
    camp.new_game_intro_completed = true;
    camp.mark_story_flag(FLAG_HUD_BOOTED);
    camp.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    camp.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
    camp.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    camp.record_zone_visit("Synth_Windshear_Waste");
    camp.record_zone_visit("Synth_Southern_Shelf");
    camp.record_boss_intro_shown("knuckle_dragger");
    camp.record_boss_defeated("knuckle_dragger");
    camp.advance_mission_objective("my_first_gun", "open_cabinet", 1, 1);
    camp.complete_mission("my_first_gun");
    camp.start_mission("blindsided", true);
    camp.advance_mission_objective("blindsided", "return_eye", 1, 1);
    camp.complete_mission("blindsided");
    camp.start_mission("cleaning_up_the_berg", true);
    camp.advance_mission_objective("cleaning_up_the_berg", "clear_raiders", 2, 5);
    camp.unlock_fast_travel("Station_LiarsBerg");
    camp.set_chapter_and_map(
        CampaignChapter::SouthernShelf,
        "southernshelf_p",
        Some("Spawn_LiarsBerg_Gate"),
    );
    save.campaign = camp;

    save.normalize_for_load();
    save
}

fn build_checkpoint_3_post_flynt_ice(slot_id: u32) -> PlayerSaveGame {
    let mut save = PlayerSaveGame::new(slot_id);
    save.character.character_class = VaultHunterClass::Siren.character_class_path().to_owned();
    save.character.character_name = "Maya".to_owned();
    save.character.level = 6;
    save.character.experience = 8_600;
    save.character.skill_points_unspent = 0;
    save.wallet.money = 2_480;
    save.wallet.eridium = 4;

    save.skills = vec![
        SaveSkillAllocation::new("Synth_Siren.Skills.ActionSkill_Phaselock", 1),
        SaveSkillAllocation::new("Synth_Siren.Skills.Motion.Ward", 1),
    ];

    save.ammo_pools = vec![
        SaveAmmoPool::new("Pistol", 176, 200, 0),
        SaveAmmoPool::new("Smg", 295, 360, 0),
        SaveAmmoPool::new("Shotgun", 64, 80, 0),
        SaveAmmoPool::new("AssaultRifle", 180, 280, 0),
        SaveAmmoPool::new("Sniper", 36, 48, 0),
        SaveAmmoPool::new("Launcher", 4, 12, 0),
        SaveAmmoPool::new("Grenade", 3, 3, 0),
    ];

    save.weapons = vec![
        synth_weapon(
            "Synth Firestarter SMG Lv6",
            1,
            6,
            "Rare",
            Some(0),
            SaveItemMark::Favorite,
            42.0,
            28,
            21,
            Some("fire"),
        ),
        synth_weapon(
            "Synth Deck Repeater Lv5",
            0,
            5,
            "Uncommon",
            Some(1),
            SaveItemMark::None,
            51.0,
            16,
            9,
            Some("fire"),
        ),
        synth_weapon(
            "Synth Divide Rifle Lv6",
            4,
            6,
            "Uncommon",
            Some(2),
            SaveItemMark::None,
            128.0,
            8,
            6,
            None,
        ),
        synth_weapon(
            "Synth Spare Scatter Lv5",
            3,
            5,
            "Common",
            None,
            SaveItemMark::Junk,
            18.0,
            6,
            6,
            None,
        ),
    ];

    save.gear = vec![
        synth_gear(
            SaveGearSlotKind::Shield,
            "Synth Glacier Barrier Lv6",
            6,
            "Uncommon",
            true,
            SaveItemMark::Favorite,
            "Capacity",
            195.0,
        ),
        synth_gear(
            SaveGearSlotKind::GrenadeMod,
            "Synth Cannon Lobber Lv5",
            5,
            "Rare",
            true,
            SaveItemMark::Favorite,
            "Damage",
            210.0,
        ),
        synth_gear(
            SaveGearSlotKind::Shield,
            "Synth Old Shield Lv3",
            3,
            "Common",
            false,
            SaveItemMark::Junk,
            "Capacity",
            86.0,
        ),
    ];

    save.world.last_map_name = "ICE_P.UPK".to_owned();
    save.world.last_travel_station = "IceEast".to_owned();
    save.world.visited_teleporters = vec![
        "Glacial_P".to_owned(),
        "LiarsBerg".to_owned(),
        "IceEast".to_owned(),
    ];
    save.world.backpack_capacity = 12;
    save.world.active_weapon_slot = 0;
    save.world.play_time_seconds = 1_985.25;
    save.world.badass_rank = 145;
    save.world.badass_tokens = 2;
    save.world.badass_stat_bonuses_pct = [
        1.4, 0.9, 0.0, 1.2, 0.0, 0.8, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
    ];

    let mut camp = CampaignSaveState::new_game_opening();
    camp.new_game_intro_completed = true;
    for flag in [
        FLAG_HUD_BOOTED,
        FLAG_FIRST_GUN_LOOTED,
        FLAG_KNUCKLE_DRAGGER_DEFEATED,
        FLAG_CLAPTRAP_EYE_RETURNED,
        FLAG_LIARS_BERG_POWER_ON,
        FLAG_BOOM_BEWM_DEFEATED,
        FLAG_CAPTAIN_FLYNT_DEFEATED,
        FLAG_CATCH_A_RIDE_ACTIVATED,
        FLAG_POWER_CORE_COLLECTED,
    ] {
        camp.mark_story_flag(flag);
    }
    camp.record_zone_visit("Synth_Windshear_Waste");
    camp.record_zone_visit("Synth_Southern_Shelf");
    camp.record_zone_visit("Synth_Three_Horns_Divide");
    for boss in ["knuckle_dragger", "boom_bewm", "captain_flynt"] {
        camp.record_boss_intro_shown(boss);
        camp.record_boss_defeated(boss);
    }
    camp.complete_mission("my_first_gun");
    camp.complete_mission("blindsided");
    camp.complete_mission("cleaning_up_the_berg");
    camp.complete_mission("best_minion_ever");
    camp.start_mission("road_to_sanctuary", true);
    camp.advance_mission_objective("road_to_sanctuary", "activate_catch_a_ride", 1, 1);
    camp.advance_mission_objective("road_to_sanctuary", "recover_power_core", 1, 1);
    camp.advance_mission_objective("road_to_sanctuary", "install_power_core", 0, 1);
    camp.unlock_fast_travel("Station_LiarsBerg");
    camp.unlock_fast_travel("Station_ThreeHornsDivide");
    camp.set_chapter_and_map(
        CampaignChapter::ThreeHornsDivide,
        "ice_p",
        Some("Spawn_ThreeHorns_CatchARide"),
    );
    save.campaign = camp;

    save.normalize_for_load();
    save
}

fn build_checkpoint_4_sanctuary_arrival(slot_id: u32) -> PlayerSaveGame {
    let mut save = PlayerSaveGame::new(slot_id);
    save.character.character_class = VaultHunterClass::Siren.character_class_path().to_owned();
    save.character.character_name = "Maya".to_owned();
    save.character.level = 9;
    save.character.experience = 24_750;
    save.character.skill_points_unspent = 0;
    save.character.head_customization = "Synth_Maya_Head_02".to_owned();
    save.character.skin_customization = "Synth_Maya_Skin_03".to_owned();
    save.wallet.money = 7_920;
    save.wallet.eridium = 18;

    // Maya Lv 9 -> 5 total points spent across Action Skill + Motion + Harmony + Cataclysm.
    save.skills = vec![
        SaveSkillAllocation::new("Synth_Siren.Skills.ActionSkill_Phaselock", 1),
        SaveSkillAllocation::new("Synth_Siren.Skills.Motion.Ward", 2),
        SaveSkillAllocation::new("Synth_Siren.Skills.Harmony.SweetRelease", 1),
        SaveSkillAllocation::new("Synth_Siren.Skills.Cataclysm.Flicker", 1),
    ];

    save.ammo_pools = vec![
        SaveAmmoPool::new("Pistol", 265, 300, 1),
        SaveAmmoPool::new("Smg", 480, 540, 2),
        SaveAmmoPool::new("Shotgun", 92, 100, 1),
        SaveAmmoPool::new("AssaultRifle", 280, 280, 0),
        SaveAmmoPool::new("Sniper", 48, 48, 0),
        SaveAmmoPool::new("Launcher", 9, 12, 0),
        SaveAmmoPool::new("Grenade", 4, 4, 1),
    ];

    save.weapons = vec![
        synth_weapon(
            "Synth Sanctuary SMG Lv9",
            1,
            9,
            "Epic",
            Some(0),
            SaveItemMark::Favorite,
            78.5,
            34,
            29,
            Some("fire"),
        ),
        synth_weapon(
            "Synth Corrosive Pistol Lv8",
            0,
            8,
            "Rare",
            Some(1),
            SaveItemMark::Favorite,
            94.0,
            18,
            14,
            Some("corrosive"),
        ),
        synth_weapon(
            "Synth Shock Rifle Lv9",
            2,
            9,
            "Rare",
            Some(2),
            SaveItemMark::None,
            86.0,
            24,
            17,
            Some("shock"),
        ),
        synth_weapon(
            "Synth Slag Sniper Lv8",
            4,
            8,
            "Uncommon",
            Some(3),
            SaveItemMark::None,
            215.0,
            6,
            5,
            Some("slag"),
        ),
        synth_weapon(
            "Synth Backup Shotty Lv8",
            3,
            8,
            "Uncommon",
            None,
            SaveItemMark::Favorite,
            31.0,
            8,
            8,
            None,
        ),
        synth_weapon(
            "Synth Vendor Trash Pistol Lv7",
            0,
            7,
            "Common",
            None,
            SaveItemMark::Junk,
            55.0,
            14,
            14,
            None,
        ),
    ];

    save.gear = vec![
        synth_gear(
            SaveGearSlotKind::Shield,
            "Synth Sanctuary Nova Lv9",
            9,
            "Rare",
            true,
            SaveItemMark::Favorite,
            "Capacity",
            360.0,
        ),
        synth_gear(
            SaveGearSlotKind::GrenadeMod,
            "Synth Singularity Mod Lv8",
            8,
            "Rare",
            true,
            SaveItemMark::Favorite,
            "Damage",
            395.0,
        ),
        synth_gear(
            SaveGearSlotKind::ClassMod,
            "Synth Siren Nurse Mod Lv9",
            9,
            "Uncommon",
            true,
            SaveItemMark::None,
            "TeamRegen",
            12.0,
        ),
        synth_gear(
            SaveGearSlotKind::Relic,
            "Synth Proficiency Relic Lv8",
            8,
            "Uncommon",
            true,
            SaveItemMark::None,
            "CooldownRate",
            16.0,
        ),
        synth_gear(
            SaveGearSlotKind::Shield,
            "Synth Spare Shield Lv7",
            7,
            "Common",
            false,
            SaveItemMark::Junk,
            "Capacity",
            240.0,
        ),
    ];

    let mut fire_mission = SaveMissionRecord::default();
    fire_mission.mission_path = SANCTUARY_FIRE_MISSION_PATH.to_owned();
    fire_mission.status = SaveMissionStatus::Active;
    fire_mission.objective_progress = vec![1, 0];
    fire_mission.active_tracked = true;
    save.missions = vec![fire_mission];

    save.world.last_map_name = "sanctuary_p.upk".to_owned();
    save.world.last_travel_station = "Sanctuary".to_owned();
    save.world.visited_teleporters = vec![
        "Glacial_P".to_owned(),
        "LiarsBerg".to_owned(),
        "IceEast".to_owned(),
        "Sanctuary".to_owned(),
    ];
    save.world.backpack_capacity = 18;
    save.world.backpack_sdu_level = 2;
    save.world.bank_sdu_level = 1;
    save.world.active_weapon_slot = 2;
    save.world.play_time_seconds = 3_645.75;
    save.world.badass_rank = 480;
    save.world.badass_tokens = 4;
    save.world.badass_bonuses_enabled = true;
    save.world.badass_stat_bonuses_pct = [
        3.2, 2.4, 1.8, 3.5, 2.0, 2.9, 1.5, 1.1, 2.2, 3.0, 0.0, 0.0, 0.0, 0.0,
    ];

    let mut camp = CampaignSaveState::new_game_opening();
    camp.new_game_intro_completed = true;
    for flag in [
        FLAG_HUD_BOOTED,
        FLAG_FIRST_GUN_LOOTED,
        FLAG_KNUCKLE_DRAGGER_DEFEATED,
        FLAG_CLAPTRAP_EYE_RETURNED,
        FLAG_LIARS_BERG_POWER_ON,
        FLAG_BOOM_BEWM_DEFEATED,
        FLAG_CAPTAIN_FLYNT_DEFEATED,
        FLAG_CATCH_A_RIDE_ACTIVATED,
        FLAG_POWER_CORE_COLLECTED,
        FLAG_SANCTUARY_GATE_POWERED,
        FLAG_SANCTUARY_POWER_CORE_INSTALLED,
        FLAG_ICE_SANCTUARY_GATE_UNLOCKED,
    ] {
        camp.mark_story_flag(flag);
    }
    for zone in [
        "Synth_Windshear_Waste",
        "Synth_Southern_Shelf",
        "Synth_Three_Horns_Divide",
        "Synth_Sanctuary",
    ] {
        camp.record_zone_visit(zone);
    }
    for boss in ["knuckle_dragger", "boom_bewm", "captain_flynt"] {
        camp.record_boss_intro_shown(boss);
        camp.record_boss_defeated(boss);
    }
    for mission in [
        "my_first_gun",
        "blindsided",
        "cleaning_up_the_berg",
        "best_minion_ever",
        "road_to_sanctuary",
    ] {
        camp.complete_mission(mission);
    }
    camp.unlock_fast_travel("Station_LiarsBerg");
    camp.unlock_fast_travel("Station_ThreeHornsDivide");
    camp.unlock_fast_travel("Station_Sanctuary");
    camp.set_chapter_and_map(
        CampaignChapter::Sanctuary,
        "sanctuary_p",
        Some("Spawn_Sanctuary_Entry"),
    );
    save.campaign = camp;

    save.normalize_for_load();
    save
}

// =================================================================================================
// Synthetic PC `.sav` (WSG v2 + Huffman + CRC-32 + LZO1X + SHA-1) Builders (Rule 9)
// =================================================================================================

struct BitWriter {
    out: Vec<u8>,
    cur: u8,
    bits_used: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self {
            out: Vec::new(),
            cur: 0,
            bits_used: 0,
        }
    }

    fn push_bit(&mut self, bit: bool) {
        self.cur = (self.cur << 1) | u8::from(bit);
        self.bits_used += 1;
        if self.bits_used == 8 {
            self.out.push(self.cur);
            self.cur = 0;
            self.bits_used = 0;
        }
    }

    fn push_u8(&mut self, byte: u8) {
        for shift in (0..8).rev() {
            self.push_bit(((byte >> shift) & 1) != 0);
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.bits_used > 0 {
            self.cur <<= 8 - self.bits_used;
            self.out.push(self.cur);
        }
        self.out
    }
}

#[derive(Clone)]
enum HuffNode {
    Leaf(u8),
    Internal(Box<HuffNode>, Box<HuffNode>),
}

fn encode_huffman(payload: &[u8]) -> Vec<u8> {
    if payload.is_empty() {
        return Vec::new();
    }
    let mut freq = [0usize; 256];
    for &b in payload {
        freq[usize::from(b)] += 1;
    }
    let mut nodes: Vec<HuffNode> = Vec::new();
    let mut heap: BinaryHeap<Reverse<(usize, usize)>> = BinaryHeap::new();
    for (byte, &count) in freq.iter().enumerate() {
        if count > 0 {
            let id = nodes.len();
            nodes.push(HuffNode::Leaf(byte as u8));
            heap.push(Reverse((count, id)));
        }
    }
    while heap.len() > 1 {
        let Reverse((fa, ia)) = heap.pop().expect("node a");
        let Reverse((fb, ib)) = heap.pop().expect("node b");
        let id = nodes.len();
        let left = nodes[ia].clone();
        let right = nodes[ib].clone();
        nodes.push(HuffNode::Internal(Box::new(left), Box::new(right)));
        heap.push(Reverse((fa + fb, id)));
    }
    let Reverse((_, root_id)) = heap.pop().expect("root");
    let tree = &nodes[root_id];

    fn write_tree(node: &HuffNode, w: &mut BitWriter) {
        match node {
            HuffNode::Leaf(b) => {
                w.push_bit(true);
                w.push_u8(*b);
            }
            HuffNode::Internal(l, r) => {
                w.push_bit(false);
                write_tree(l, w);
                write_tree(r, w);
            }
        }
    }
    fn build_codes(node: &HuffNode, prefix: &mut Vec<bool>, table: &mut [Vec<bool>; 256]) {
        match node {
            HuffNode::Leaf(b) => table[usize::from(*b)] = prefix.clone(),
            HuffNode::Internal(l, r) => {
                prefix.push(false);
                build_codes(l, prefix, table);
                prefix.pop();
                prefix.push(true);
                build_codes(r, prefix, table);
                prefix.pop();
            }
        }
    }

    let mut w = BitWriter::new();
    write_tree(tree, &mut w);
    let mut table: [Vec<bool>; 256] = std::array::from_fn(|_| Vec::new());
    let mut prefix = Vec::new();
    build_codes(tree, &mut prefix, &mut table);
    for &b in payload {
        for &bit in &table[usize::from(b)] {
            w.push_bit(bit);
        }
    }
    w.finish()
}

fn encode_lzo1x_literals(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 16);
    if !data.is_empty() {
        if data.len() <= 238 {
            out.push((17 + data.len()) as u8);
            out.extend_from_slice(data);
        } else {
            let rest = data.len() - 19;
            out.push(0x00);
            out.extend(std::iter::repeat_n(0u8, rest / 255));
            out.push((rest % 255) as u8 + 1);
            out.extend_from_slice(data);
        }
    }
    out.extend_from_slice(&[0x11, 0x00, 0x00]);
    out
}

fn encode_synthetic_pc_sav(protobuf_payload: &[u8], lzo_compress: bool) -> Vec<u8> {
    let crc = crc32_ieee(protobuf_payload);
    let huff = encode_huffman(protobuf_payload);
    let mut wsg = Vec::with_capacity(15 + huff.len());
    wsg.extend_from_slice(&WSG_MAGIC);
    wsg.extend_from_slice(&WSG_VERSION.to_le_bytes());
    wsg.extend_from_slice(&crc.to_le_bytes());
    wsg.extend_from_slice(&(protobuf_payload.len() as u32).to_le_bytes());
    wsg.extend_from_slice(&huff);

    let outer = if lzo_compress {
        let mut framed = Vec::with_capacity(4 + wsg.len());
        framed.extend_from_slice(&(wsg.len() as u32).to_be_bytes());
        framed.extend_from_slice(&wsg);
        let lzo = encode_lzo1x_literals(&framed);
        let mut body = Vec::with_capacity(4 + lzo.len());
        body.extend_from_slice(&(framed.len() as u32).to_be_bytes());
        body.extend_from_slice(&lzo);
        body
    } else {
        wsg
    };

    let digest = sha1(&outer);
    let mut sav = Vec::with_capacity(20 + outer.len());
    sav.extend_from_slice(&digest);
    sav.extend_from_slice(&outer);
    sav
}

fn pb_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut b = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            b |= 0x80;
        }
        out.push(b);
        if v == 0 {
            break;
        }
    }
}

fn pb_field_varint(out: &mut Vec<u8>, field: u32, v: u64) {
    pb_varint(out, u64::from(field) << 3);
    pb_varint(out, v);
}

fn pb_field_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    pb_varint(out, (u64::from(field) << 3) | 2);
    pb_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn pb_field_f32(out: &mut Vec<u8>, field: u32, val: f32) {
    pb_varint(out, (u64::from(field) << 3) | 5);
    out.extend_from_slice(&val.to_le_bytes());
}

fn frame_owsv_with_crc(payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(OWSV_HEADER_LEN + payload.len() + OWSV_TRAILER_LEN);
    buf.extend_from_slice(&HOST_SESSION_MAGIC);
    buf.extend_from_slice(&HOST_SESSION_VERSION.to_le_bytes());
    buf.extend_from_slice(payload);
    let crc = crc32_ieee(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_i64(out: &mut Vec<u8>, v: i64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    push_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

struct XorShift64(u64);

impl XorShift64 {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        (self.next_u64() as usize) % bound.max(1)
    }

    fn next_u8(&mut self) -> u8 {
        (self.next_u64() & 0xFF) as u8
    }
}

// =================================================================================================
// 1. Checkpoint 1 — Fresh New Game (Glacial_P Lv 1, $0, 0 weapons, Claptrap intro start)
// =================================================================================================

#[test]
fn checkpoint_1_fresh_new_game_glacial_lv1_roundtrip_and_station_isolation() {
    let tmp = TempDirGuard::new("cp1_fresh_glacial");
    let slot_path = tmp.path().join("slot_01.owsv");

    // 1. Build fresh New Game save directly and verify disk round-trip & determinism.
    let fresh = build_checkpoint_1_fresh_glacial(1);
    assert_eq!(fresh.character.level, 1);
    assert_eq!(fresh.character.experience, 0);
    assert_eq!(fresh.wallet.money, 0);
    assert_eq!(fresh.wallet.eridium, 0);
    assert!(fresh.weapons.is_empty());
    assert!(fresh.gear.is_empty());
    assert_eq!(fresh.world.last_map_name, "Glacial_P");
    assert!(fresh.world.visited_teleporters.is_empty());
    assert!(fresh.campaign.unlocked_fast_travel_stations.is_empty());
    assert_eq!(fresh.campaign.chapter, CampaignChapter::WindshearWaste);
    assert!(!fresh.campaign.new_game_intro_completed);
    assert_eq!(
        fresh.campaign.mission_status("my_first_gun"),
        MissionSaveStatus::Active
    );

    write_host_session_file(&slot_path, &fresh).expect("write checkpoint 1");
    let loaded = read_host_session_file(&slot_path).expect("read checkpoint 1");
    assert_eq!(loaded, fresh);
    assert_eq!(
        loaded.encode_host_session().expect("re-encode"),
        fresh.encode_host_session().expect("encode")
    );

    // 2. Verify live PlayWorld on `glacial_p` (even with default `visited_teleporters = ["Sanctuary"]`)
    //    does NOT leak `"Sanctuary"` or later-chapter stations into an exported Windshear Waste save!
    let mut sim = synth_play_world("Glacial_P")
        .with_campaign_save(CampaignSaveState::new_game_opening());
    sim.import_host_save(&loaded);
    assert_eq!(sim.selected_vault_hunter(), VaultHunterClass::Siren);
    assert_eq!(sim.player_level(), 1);
    assert_eq!(sim.player_experience(), 0);
    assert_eq!(sim.player_money(), 0);
    assert_eq!(sim.player_eridium(), 0);
    assert!(sim.loadout().is_none(), "fresh Windshear Waste Maya must remain unarmed");

    let exported = sim.export_host_save(1, "  glacial_p.upk ");
    assert_eq!(exported.world.last_map_name, "Glacial_P");
    assert_eq!(exported.campaign.current_map, "Glacial_P");
    assert!(
        !exported
            .world
            .visited_teleporters
            .iter()
            .any(|s| s.eq_ignore_ascii_case("Sanctuary")
                || s.eq_ignore_ascii_case("LiarsBerg")
                || s.eq_ignore_ascii_case("IceEast")),
        "fresh Windshear Waste save must NEVER falsely unlock later-chapter stations: {:?}",
        exported.world.visited_teleporters
    );
    assert!(exported.campaign.unlocked_fast_travel_stations.is_empty());
    assert!(exported.weapons.is_empty());
    assert!(exported.gear.is_empty());
    assert_eq!(exported.wallet.money, 0);

    write_host_session_file(&slot_path, &exported).expect("overwrite checkpoint 1");
    let reloaded = read_host_session_file(&slot_path).expect("reload checkpoint 1");
    assert_eq!(reloaded, exported);
}

// =================================================================================================
// 2. Checkpoint 2 — Post-Knuckle Dragger (SouthernShelf_P Lv 3, Hammerlock shield + Liar's Berg)
// =================================================================================================

#[test]
fn checkpoint_2_post_knuckle_dragger_southern_shelf_lv3_roundtrip() {
    let tmp = TempDirGuard::new("cp2_southern_shelf");
    let slot_path = tmp.path().join("slot_02.owsv");

    let cp2 = build_checkpoint_2_post_knuckle_dragger(2);
    assert_eq!(cp2.world.last_map_name, "SouthernShelf_P");
    assert_eq!(cp2.campaign.current_map, "SouthernShelf_P");
    assert_eq!(cp2.campaign.chapter, CampaignChapter::SouthernShelf);
    assert_eq!(
        cp2.campaign.last_spawn_tag.as_deref(),
        Some("Spawn_LiarsBerg_Gate")
    );
    assert_eq!(cp2.campaign.unlocked_fast_travel_stations, vec!["Station_LiarsBerg"]);
    assert!(!cp2.campaign.is_fast_travel_unlocked("Station_Sanctuary"));

    write_host_session_file(&slot_path, &cp2).expect("write checkpoint 2");
    let decoded = read_host_session_file(&slot_path).expect("read checkpoint 2");
    assert_eq!(decoded, cp2);

    // Import into PlayWorld and re-export to verify live host preservation of Hammerlock shield,
    // equipped + backpack guns, favorite/junk marks, ammo reserves, money, and Liar's Berg state.
    let mut world = synth_play_world("SouthernShelf_P");
    world.import_host_save(&decoded);
    assert_eq!(world.selected_vault_hunter(), VaultHunterClass::Siren);
    assert_eq!(world.player_level(), 3);
    assert_eq!(world.player_experience(), 1_850);
    assert_eq!(world.player_money(), 340);
    assert_eq!(world.loadout().expect("loadout restored").len(), 2);
    assert_eq!(world.loadout().expect("loadout").active_index(), 1);

    let reexported = world.export_host_save(2, "SouthernShelf_P");
    assert_eq!(reexported.character.level, 3);
    assert_eq!(reexported.character.experience, 1_850);
    assert_eq!(reexported.wallet.money, 340);
    assert_eq!(reexported.weapons.len(), 3);
    assert_eq!(reexported.weapons[0].mark, SaveItemMark::Favorite);
    assert_eq!(reexported.weapons[2].equipped_slot, None);
    assert_eq!(reexported.weapons[2].mark, SaveItemMark::Junk);
    assert_eq!(reexported.gear.len(), 1);
    assert_eq!(reexported.gear[0].slot_kind, SaveGearSlotKind::Shield);
    assert!(reexported.gear[0].equipped);
    assert_eq!(reexported.gear[0].mark, SaveItemMark::Favorite);
    assert_eq!(reexported.world.last_map_name, "SouthernShelf_P");
    assert_eq!(reexported.world.active_weapon_slot, 1);
    assert_eq!(
        reexported.campaign.mission_status("cleaning_up_the_berg"),
        MissionSaveStatus::Active
    );
    assert_eq!(
        reexported.campaign.mission_progress["cleaning_up_the_berg"].objective_counts
            ["clear_raiders"],
        2
    );
    assert!(reexported.campaign.is_boss_defeated("knuckle_dragger"));
    assert!(reexported.campaign.is_fast_travel_unlocked("Station_LiarsBerg"));
    assert!(!reexported.campaign.is_fast_travel_unlocked("Station_ThreeHornsDivide"));

    let re_bytes = reexported.encode_host_session().expect("re-encode cp2");
    assert_eq!(decode_host_session(&re_bytes).expect("re-decode cp2"), reexported);
}

// =================================================================================================
// 3. Checkpoint 3 — Post-Flynt (Ice_P Lv 6, Phaselock + Tier-1 skills + Outrunner / Power Core)
// =================================================================================================

#[test]
fn checkpoint_3_post_flynt_three_horns_divide_ice_lv6_roundtrip() {
    let tmp = TempDirGuard::new("cp3_ice_divide");
    let slot_path = tmp.path().join("slot_03.owsv");

    let cp3 = build_checkpoint_3_post_flynt_ice(3);
    assert_eq!(cp3.world.last_map_name, "Ice_P");
    assert_eq!(cp3.campaign.current_map, "Ice_P");
    assert_eq!(cp3.campaign.chapter, CampaignChapter::ThreeHornsDivide);
    assert!(cp3.campaign.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    assert!(cp3.campaign.has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert!(cp3.campaign.is_boss_defeated("boom_bewm"));
    assert!(cp3.campaign.is_boss_defeated("captain_flynt"));

    write_host_session_file(&slot_path, &cp3).expect("write checkpoint 3");
    let decoded = read_host_session_file(&slot_path).expect("read checkpoint 3");
    assert_eq!(decoded, cp3);

    // Apply to live PlayWorld and confirm Phaselock + Tier-1 skills, elemental loot, grenade mod,
    // Catch-A-Ride / Power Core flags, Eridium, and Badass Rank all survive export/import cleanly.
    let mut world = synth_play_world("Ice_P");
    world.import_host_save(&decoded);
    assert_eq!(world.selected_vault_hunter(), VaultHunterClass::Siren);
    assert_eq!(world.player_level(), 6);
    assert_eq!(world.player_experience(), 8_600);
    assert_eq!(world.player_money(), 2_480);
    assert_eq!(world.player_eridium(), 4);

    let reexported = world.export_host_save(3, "ice_p");
    assert_eq!(reexported.world.last_map_name, "Ice_P");
    assert_eq!(reexported.skills, cp3.skills);
    assert_eq!(reexported.weapons.len(), 4);
    assert_eq!(
        reexported.weapons[0]
            .detail
            .as_ref()
            .and_then(|d| d.card_element.as_deref()),
        Some("fire")
    );
    assert_eq!(reexported.gear.len(), 3);
    assert!(reexported.gear.iter().any(|g| {
        g.slot_kind == SaveGearSlotKind::GrenadeMod && g.equipped && g.mark == SaveItemMark::Favorite
    }));
    assert_eq!(reexported.world.badass_rank, 145);
    assert_eq!(reexported.world.badass_tokens, 2);
    assert_eq!(reexported.world.badass_stat_bonuses_pct, cp3.world.badass_stat_bonuses_pct);
    assert!(reexported.campaign.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
    assert!(reexported.campaign.has_story_flag(FLAG_POWER_CORE_COLLECTED));
    assert_eq!(
        reexported.campaign.mission_status("road_to_sanctuary"),
        MissionSaveStatus::Active
    );
    assert_eq!(
        reexported.campaign.mission_progress["road_to_sanctuary"].completed_objectives,
        vec!["activate_catch_a_ride", "recover_power_core"]
    );
    assert_eq!(
        reexported.campaign.unlocked_fast_travel_stations,
        vec!["Station_LiarsBerg", "Station_ThreeHornsDivide"]
    );

    let bytes = reexported.encode_host_session().expect("re-encode cp3");
    assert_eq!(decode_host_session(&bytes).expect("re-decode cp3"), reexported);
}

// =================================================================================================
// 4. Checkpoint 4 — Sanctuary Arrival (Sanctuary_P Lv 9, Power Core, 3-tree skills, full gear)
// =================================================================================================

#[test]
fn checkpoint_4_sanctuary_arrival_lv9_multi_tree_full_loadout_roundtrip() {
    let tmp = TempDirGuard::new("cp4_sanctuary");
    let slot_path = tmp.path().join("slot_04.owsv");

    let cp4 = build_checkpoint_4_sanctuary_arrival(4);
    assert_eq!(cp4.world.last_map_name, "Sanctuary_P");
    assert_eq!(cp4.campaign.current_map, "Sanctuary_P");
    assert_eq!(cp4.campaign.chapter, CampaignChapter::Sanctuary);
    assert!(cp4.campaign.has_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
    assert!(cp4.campaign.has_story_flag(FLAG_SANCTUARY_GATE_POWERED));
    assert!(cp4.campaign.has_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED));

    write_host_session_file(&slot_path, &cp4).expect("write checkpoint 4");
    let raw_bytes = fs::read(&slot_path).expect("read raw bytes");
    assert!(
        raw_bytes
            .windows(CAMPAIGN_SECTION_MAGIC.len())
            .any(|w| w == CAMPAIGN_SECTION_MAGIC),
        "checkpoint 4 must include OWCM section"
    );
    assert!(
        raw_bytes
            .windows(HOST_DETAIL_SECTION_MAGIC.len())
            .any(|w| w == HOST_DETAIL_SECTION_MAGIC),
        "checkpoint 4 must include OWHD section"
    );

    let decoded = read_host_session_file(&slot_path).expect("read checkpoint 4");
    assert_eq!(decoded, cp4);

    // Import into live PlayWorld with Sanctuary Fire mission and verify every subsystem restores.
    let mut world = synth_play_world("Sanctuary_P")
        .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None));
    world.import_host_save(&decoded);
    assert_eq!(world.selected_vault_hunter(), VaultHunterClass::Siren);
    assert_eq!(world.player_level(), 9);
    assert_eq!(world.player_experience(), 24_750);
    assert_eq!(world.player_money(), 7_920);
    assert_eq!(world.player_eridium(), 18);
    assert_eq!(world.inventory().capacity(), 18);
    assert_eq!(world.loadout().expect("4-slot loadout").len(), 4);
    assert_eq!(world.loadout().expect("loadout").active_index(), 2);
    assert_eq!(
        world.sanctuary_mission().expect("fire mission").stage(),
        SanctuaryFireMissionStage::KillTargetWithFire
    );

    let reexported = world.export_host_save(4, "SANCTUARY_P.UPK");
    assert_eq!(reexported.world.last_map_name, "Sanctuary_P");
    assert_eq!(reexported.skills, cp4.skills);
    assert_eq!(reexported.weapons.len(), 6, "4 equipped + 2 backpack weapons");
    assert_eq!(reexported.gear.len(), 5, "4 equipped gear slots + 1 backpack shield");
    assert_eq!(reexported.world.backpack_sdu_level, 2);
    assert_eq!(reexported.world.bank_sdu_level, 1);
    assert_eq!(reexported.world.backpack_capacity, 18);
    assert_eq!(reexported.world.active_weapon_slot, 2);
    assert_eq!(reexported.world.badass_rank, 480);
    assert_eq!(reexported.world.badass_tokens, 4);
    assert!(reexported.world.badass_bonuses_enabled);
    assert_eq!(
        reexported.world.badass_stat_bonuses_pct,
        cp4.world.badass_stat_bonuses_pct
    );
    assert_eq!(
        reexported.campaign.unlocked_fast_travel_stations,
        vec![
            "Station_LiarsBerg",
            "Station_Sanctuary",
            "Station_ThreeHornsDivide"
        ]
    );
    assert_eq!(
        reexported.campaign.mission_status("road_to_sanctuary"),
        MissionSaveStatus::Completed
    );

    // Confirm campaign KV encoding is strictly deterministic and idempotent.
    let kv_a = encode_campaign_kv(&reexported.campaign);
    let kv_b = encode_campaign_kv(&reexported.campaign);
    assert_eq!(kv_a, kv_b);
    assert_eq!(decode_campaign_kv(&kv_a).expect("decode kv"), reexported.campaign);
}

// =================================================================================================
// 5. Cross-Map Sequential Progression Chain (Glacial_P -> SouthernShelf_P -> Ice_P -> Sanctuary_P)
// =================================================================================================

#[test]
fn cross_map_progression_chain_glacial_to_sanctuary_preserves_monotonic_state() {
    let tmp = TempDirGuard::new("cross_map_chain");
    let slot_path = tmp.path().join("slot_01.owsv");

    let checkpoints = [
        (build_checkpoint_1_fresh_glacial(1), "Glacial_P", CampaignChapter::WindshearWaste, 1u32, 0usize),
        (build_checkpoint_2_post_knuckle_dragger(1), "SouthernShelf_P", CampaignChapter::SouthernShelf, 3, 1),
        (build_checkpoint_3_post_flynt_ice(1), "Ice_P", CampaignChapter::ThreeHornsDivide, 6, 2),
        (build_checkpoint_4_sanctuary_arrival(1), "Sanctuary_P", CampaignChapter::Sanctuary, 9, 3),
    ];

    let mut prev_level = 0u32;
    let mut prev_xp = -1i64;
    let mut prev_stations = 0usize;

    for (cp, expected_map, expected_chapter, expected_level, expected_ft_count) in checkpoints {
        write_host_session_file(&slot_path, &cp).expect("atomic overwrite slot_01");
        let reloaded = read_host_session_file(&slot_path).expect("reload slot_01");
        assert_eq!(reloaded, cp);
        assert_eq!(reloaded.world.last_map_name, expected_map);
        assert_eq!(reloaded.campaign.current_map, expected_map);
        assert_eq!(reloaded.campaign.chapter, expected_chapter);
        assert_eq!(reloaded.character.level, expected_level);
        assert_eq!(reloaded.campaign.unlocked_fast_travel_stations.len(), expected_ft_count);
        assert!(reloaded.character.level > prev_level);
        assert!(reloaded.character.experience > prev_xp);
        assert!(reloaded.campaign.unlocked_fast_travel_stations.len() >= prev_stations);

        prev_level = reloaded.character.level;
        prev_xp = reloaded.character.experience;
        prev_stations = reloaded.campaign.unlocked_fast_travel_stations.len();
    }

    // Verify atomic renames left zero leftover temp files on disk and rotated the previous save to .bak.
    let mut file_names: Vec<String> = fs::read_dir(tmp.path())
        .expect("list temp dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    file_names.sort();
    assert_eq!(
        file_names,
        vec!["slot_01.owsv".to_string(), "slot_01.owsv.bak".to_string()],
        "only slot_01.owsv and its atomic backup slot_01.owsv.bak may remain on disk"
    );
}

// =================================================================================================
// 6. First-Hour PC BL2 `.sav` Import Parity Across All 4 Maps (Synthetic Fixtures Only)
// =================================================================================================

#[test]
fn first_hour_bl2_pc_sav_import_across_all_four_maps_and_maya_progression() {
    let tmp = TempDirGuard::new("bl2_sav_first_hour");

    struct SavCheckpoint<'a> {
        file_name: &'a str,
        class_token: &'a str,
        level: u32,
        xp: u32,
        unspent_sp: u32,
        money: u32,
        eridium: u32,
        skills: &'a [(&'a str, u64)],
        station_token: &'a str,
        visited: &'a [&'a str],
        expected_map: &'a str,
        expected_visited_len: usize,
        completed_missions: &'a [&'a str],
        active_mission: &'a str,
        lzo: bool,
    }

    let cases = [
        SavCheckpoint {
            file_name: "Save0001.sav",
            class_token: "GD_Siren.Character.CharClass_Siren",
            level: 1,
            xp: 0,
            unspent_sp: 0,
            money: 0,
            eridium: 0,
            skills: &[],
            station_token: "None",
            visited: &["None", "  "],
            expected_map: "Glacial_P",
            expected_visited_len: 0,
            completed_missions: &[],
            active_mission: "my_first_gun",
            lzo: true,
        },
        SavCheckpoint {
            file_name: "Save0002.sav",
            class_token: "gd_siren.character.charclass_siren",
            level: 3,
            xp: 1_850,
            unspent_sp: 0,
            money: 340,
            eridium: 0,
            skills: &[],
            station_token: "LiarsBerg",
            visited: &["GlacialIgloo", "LiarsBerg", "liarsberg"],
            expected_map: "SouthernShelf_P",
            expected_visited_len: 2,
            completed_missions: &["my_first_gun", "blindsided"],
            active_mission: "cleaning_up_the_berg",
            lzo: true,
        },
        SavCheckpoint {
            file_name: "Save0003.sav",
            class_token: "GD_Siren.Character.CharClass_Siren",
            level: 6,
            xp: 8_600,
            unspent_sp: 0,
            money: 2_480,
            eridium: 4,
            skills: &[
                ("Synth_Siren.Skills.ActionSkill_Phaselock", 1),
                ("Synth_Siren.Skills.Motion.Ward", 1),
            ],
            station_token: "IceEast",
            visited: &["LiarsBerg", "IceEast"],
            expected_map: "Ice_P",
            expected_visited_len: 2,
            completed_missions: &["my_first_gun", "blindsided", "best_minion_ever"],
            active_mission: "road_to_sanctuary",
            lzo: false,
        },
        SavCheckpoint {
            file_name: "Save0004.sav",
            class_token: "Maya",
            level: 9,
            xp: 24_750,
            unspent_sp: 1,
            money: 7_920,
            eridium: 18,
            skills: &[
                ("Synth_Siren.Skills.ActionSkill_Phaselock", 1),
                ("Synth_Siren.Skills.Motion.Ward", 2),
                ("Synth_Siren.Skills.Harmony.SweetRelease", 1),
                ("Synth_Siren.Skills.Cataclysm.Flicker", 1),
            ],
            station_token: "Sanctuary",
            visited: &["None", "LiarsBerg", "IceEast", "Sanctuary", "sanctuary"],
            expected_map: "Sanctuary_P",
            expected_visited_len: 3,
            completed_missions: &["my_first_gun", "blindsided", "road_to_sanctuary"],
            active_mission: SANCTUARY_FIRE_MISSION_PATH,
            lzo: true,
        },
    ];

    for (idx, c) in cases.iter().enumerate() {
        let mut pb = Vec::new();
        pb_field_bytes(&mut pb, 1, c.class_token.as_bytes());
        pb_field_varint(&mut pb, 2, u64::from(c.level));
        pb_field_varint(&mut pb, 3, u64::from(c.xp));
        pb_field_varint(&mut pb, 4, u64::from(c.unspent_sp));
        let mut packed_cur = Vec::new();
        pb_varint(&mut packed_cur, u64::from(c.money));
        pb_varint(&mut packed_cur, u64::from(c.eridium));
        pb_field_bytes(&mut pb, 6, &packed_cur);
        pb_field_varint(&mut pb, 7, 0); // Normal Mode

        for (skill_path, grade) in c.skills {
            let mut sub = Vec::new();
            pb_field_bytes(&mut sub, 1, skill_path.as_bytes());
            pb_field_varint(&mut sub, 2, *grade);
            pb_field_bytes(&mut pb, 8, &sub);
        }

        // Resource pool with valid pistol ammo + one corrupted NaN resource entry to confirm hardening.
        {
            let mut sub = Vec::new();
            pb_field_bytes(&mut sub, 1, b"Pistol");
            pb_field_bytes(&mut sub, 2, b"Pistol");
            pb_field_f32(&mut sub, 3, (c.level * 20) as f32);
            pb_field_varint(&mut sub, 4, u64::from(c.level / 8));
            pb_field_bytes(&mut pb, 13, &sub);
        }
        {
            let mut bad_res = Vec::new();
            pb_field_bytes(&mut bad_res, 1, b"Smg");
            pb_field_bytes(&mut bad_res, 2, b"Smg");
            pb_field_f32(&mut bad_res, 3, f32::NAN);
            pb_field_varint(&mut bad_res, 4, 0);
            pb_field_bytes(&mut pb, 13, &bad_res);
        }

        // Mission playthrough 0
        {
            let mut pt = Vec::new();
            pb_field_varint(&mut pt, 1, 0);
            pb_field_bytes(&mut pt, 2, c.active_mission.as_bytes());
            for done in c.completed_missions {
                let mut m = Vec::new();
                pb_field_bytes(&mut m, 1, done.as_bytes());
                pb_field_varint(&mut m, 2, 4); // Complete
                pb_field_bytes(&mut pt, 3, &m);
            }
            let mut act = Vec::new();
            pb_field_bytes(&mut act, 1, c.active_mission.as_bytes());
            pb_field_varint(&mut act, 2, 1); // Active
            pb_field_varint(&mut act, 3, 1);
            pb_field_bytes(&mut pt, 3, &act);
            pb_field_bytes(&mut pb, 18, &pt);
        }

        {
            let mut ui = Vec::new();
            pb_field_bytes(&mut ui, 1, b"Maya\0");
            pb_field_bytes(&mut pb, 19, &ui);
        }
        pb_field_varint(&mut pb, 20, (idx as u64) + 1);
        for station in c.visited {
            pb_field_bytes(&mut pb, 23, station.as_bytes());
        }
        pb_field_bytes(&mut pb, 24, c.station_token.as_bytes());
        pb_field_varint(&mut pb, 29, u64::from(c.level) * 400);

        let sav_bytes = encode_synthetic_pc_sav(&pb, c.lzo);
        let sav_path = tmp.path().join(c.file_name);
        fs::write(&sav_path, &sav_bytes).expect("write synthetic .sav");

        let (imported_save, summary) =
            import_bl2_sav_file(&sav_path).expect("import first-hour .sav");
        assert_eq!(summary.character_class, CharacterClass::Siren);
        assert_eq!(summary.exp_level, c.level);
        assert_eq!(summary.exp_points, c.xp);
        assert_eq!(summary.general_skill_points, c.unspent_sp);
        assert_eq!(summary.money, c.money);
        assert_eq!(summary.eridium, c.eridium);
        assert_eq!(summary.resolved_first_hour_map_name(), Some(c.expected_map));
        assert_eq!(summary.visited_teleporters.len(), c.expected_visited_len);
        assert!(summary.resource_data.iter().all(|r| r.amount.is_finite() && r.amount >= 0.0));

        imported_save.validate().expect("imported save validates");
        assert_eq!(imported_save.world.last_map_name, c.expected_map);
        assert_eq!(imported_save.character.level, c.level);
        assert_eq!(imported_save.character.experience, i64::from(c.xp));
        assert_eq!(imported_save.character.skill_points_unspent, c.unspent_sp);
        assert_eq!(imported_save.skills.len(), c.skills.len());
        assert_eq!(imported_save.world.visited_teleporters.len(), c.expected_visited_len);

        // Persist imported BL2 `.sav` into an `.owsv` slot, reload, and apply to live PlayWorld.
        let owsv_path = tmp.path().join(format!("imported_{}.owsv", idx + 1));
        write_host_session_file(&owsv_path, &imported_save).expect("write imported .owsv");
        let reloaded = read_host_session_file(&owsv_path).expect("reload imported .owsv");
        assert_eq!(reloaded, imported_save);

        let mut world = synth_play_world(c.expected_map)
            .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None));
        world.import_host_save(&reloaded);
        assert_eq!(world.selected_vault_hunter(), VaultHunterClass::Siren);
        assert_eq!(world.player_level(), c.level);
        assert_eq!(world.player_experience(), i64::from(c.xp));
        assert_eq!(world.player_money(), c.money);
        assert_eq!(world.player_eridium(), c.eridium);
    }

    // Verify helper normalization parity across all 4 maps.
    for (raw, expected) in [
        ("glacial_p", "Glacial_P"),
        ("southernshelf_p.upk", "SouthernShelf_P"),
        ("ICE_P", "Ice_P"),
        ("sanctuary_p.UPK", "Sanctuary_P"),
    ] {
        assert_eq!(normalize_first_hour_map_stem(raw), expected);
        assert_eq!(resolve_first_hour_map_from_station_or_map(raw), Some(expected));
    }
}

// =================================================================================================
// 7. Truncation, Corrupted-Byte, NaN/Inf, Out-of-Range & Fuzz-Safety Hardening (OWSV + BL2 .sav)
// =================================================================================================

#[test]
fn owsv_and_bl2_sav_truncation_corruption_nan_bounds_and_fuzz_safety() {
    let cp4 = build_checkpoint_4_sanctuary_arrival(4);
    let encoded_owsv = cp4.encode_host_session().expect("encode cp4");

    // 1. Every truncated prefix of a full OWCM + OWHD OWSV buffer returns Err without panicking.
    for cut in 0..encoded_owsv.len() {
        assert!(
            decode_host_session(&encoded_owsv[..cut]).is_err(),
            "truncated OWSV at len {cut} must fail cleanly"
        );
    }

    // 2. Corrupted byte / single-bit flips across header, body, OWCM, OWHD, and CRC trailer.
    let stride = (encoded_owsv.len() / 64).max(1);
    for pos in (0..encoded_owsv.len()).step_by(stride) {
        let mut flipped = encoded_owsv.clone();
        flipped[pos] ^= 0x10;
        assert!(
            matches!(
                decode_host_session(&flipped),
                Err(SaveError::ChecksumMismatch { .. })
                    | Err(SaveError::InvalidMagic { .. })
                    | Err(SaveError::UnsupportedSchemaVersion { .. })
            ),
            "bit flip at offset {pos} must be strictly rejected"
        );
    }

    // 3. NaN / Inf / negative float injection in play_time, Badass stats, weapon detail, gear detail.
    for bad_f64 in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0] {
        let mut bad_time = cp4.clone();
        bad_time.world.play_time_seconds = bad_f64;
        assert!(matches!(
            bad_time.encode_host_session(),
            Err(SaveError::InvalidPlayTime { .. })
        ));

        let mut bad_dmg = cp4.clone();
        if let Some(d) = bad_dmg.weapons[0].detail.as_mut() {
            d.damage = bad_f64;
        }
        assert!(matches!(
            bad_dmg.encode_host_session(),
            Err(SaveError::InvalidFloat {
                field: "weapons[].detail.damage"
            })
        ));
    }

    for bad_f32 in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5] {
        let mut bad_bar = cp4.clone();
        bad_bar.world.badass_stat_bonuses_pct[3] = bad_f32;
        assert!(matches!(
            bad_bar.encode_host_session(),
            Err(SaveError::InvalidFloat {
                field: "world.badass_stat_bonuses_pct[]"
            })
        ));
    }
    let mut bad_gear_stat = cp4.clone();
    if let Some(d) = bad_gear_stat.gear[0].detail.as_mut() {
        d.stats[0].value = f32::NAN;
    }
    assert!(matches!(
        bad_gear_stat.encode_host_session(),
        Err(SaveError::InvalidFloat {
            field: "gear[].detail.stats[].value"
        })
    ));

    // 4. Out-of-range level, weapon/gear level, active_weapon_slot, equipped_slot, and version.
    let mut bad_lvl = cp4.clone();
    bad_lvl.character.level = 0;
    assert!(matches!(bad_lvl.validate(), Err(SaveError::InvalidLevel { level: 0, .. })));
    bad_lvl.character.level = MAX_LEVEL + 1;
    assert!(matches!(
        bad_lvl.validate(),
        Err(SaveError::InvalidLevel { level: 81, .. })
    ));

    let mut bad_weap_lvl = cp4.clone();
    bad_weap_lvl.weapons[0].level = 0;
    assert!(matches!(
        bad_weap_lvl.validate(),
        Err(SaveError::InvalidLevel { level: 0, .. })
    ));

    let mut bad_gear_lvl = cp4.clone();
    bad_gear_lvl.gear[0].level = MAX_LEVEL + 10;
    assert!(matches!(
        bad_gear_lvl.validate(),
        Err(SaveError::InvalidLevel { level: 90, .. })
    ));

    let mut bad_active = cp4.clone();
    bad_active.world.active_weapon_slot = MAX_WEAPON_SLOTS;
    assert!(matches!(
        bad_active.validate(),
        Err(SaveError::InvalidWeaponSlot {
            slot: MAX_WEAPON_SLOTS,
            max_slots: MAX_WEAPON_SLOTS
        })
    ));

    // Re-signed wire payload with out-of-range active_weapon_slot = 255 rejected on decode.
    let mut raw_active_bad = Vec::new();
    push_u32(&mut raw_active_bad, 1);
    push_u32(&mut raw_active_bad, HOST_SESSION_VERSION);
    for _ in 0..2 {
        push_str(&mut raw_active_bad, "");
    }
    push_u32(&mut raw_active_bad, MIN_LEVEL);
    push_i64(&mut raw_active_bad, 0);
    push_u32(&mut raw_active_bad, 0);
    for _ in 0..2 {
        push_str(&mut raw_active_bad, "");
    }
    for _ in 0..4 {
        push_u32(&mut raw_active_bad, 0);
    }
    for _ in 0..5 {
        push_u32(&mut raw_active_bad, 0);
    }
    push_str(&mut raw_active_bad, "Glacial_P");
    push_str(&mut raw_active_bad, "");
    push_u32(&mut raw_active_bad, 0); // teleporters
    raw_active_bad.push(0); // playthrough_index
    push_u32(&mut raw_active_bad, 12); // backpack_capacity
    raw_active_bad.push(255); // out-of-range active_weapon_slot
    raw_active_bad.extend_from_slice(&0.0_f64.to_bits().to_le_bytes());
    push_u32(&mut raw_active_bad, 0);
    push_u32(&mut raw_active_bad, 0);
    assert!(matches!(
        decode_host_session(&frame_owsv_with_crc(&raw_active_bad)),
        Err(SaveError::InvalidWeaponSlot { slot: 255, .. })
    ));

    // Re-signed wire payload with bad OWHD version rejected cleanly.
    let mut bad_owhd_ver = raw_active_bad.clone();
    // Fix active_weapon_slot to 0 at offset (len - 17).
    let active_offset = bad_owhd_ver.len() - 17;
    bad_owhd_ver[active_offset] = 0;
    bad_owhd_ver.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
    push_u32(&mut bad_owhd_ver, HOST_DETAIL_SECTION_VERSION + 1);
    push_u32(&mut bad_owhd_ver, 0);
    assert!(matches!(
        decode_host_session(&frame_owsv_with_crc(&bad_owhd_ver)),
        Err(SaveError::UnsupportedSchemaVersion { .. })
    ));

    // 5. Dirty in-memory recovery via `normalize_for_load()` repairs every soft/hard dirty field.
    let mut dirty = build_checkpoint_1_fresh_glacial(1);
    dirty.character.level = 0;
    dirty.character.experience = -999;
    dirty.world.play_time_seconds = f64::NAN;
    dirty.world.badass_stat_bonuses_pct[0] = f32::NEG_INFINITY;
    dirty.world.active_weapon_slot = 42;
    dirty.world.last_map_name = "  glacial_p.upk ".to_owned();
    dirty.world.last_travel_station = "Sanctuary".to_owned();
    dirty.world.visited_teleporters = vec![
        "Sanctuary".to_owned(),
        "LiarsBerg".to_owned(),
        "IceEast".to_owned(),
        "None".to_owned(),
    ];
    dirty.campaign.story_flags.push("bad\0flag\n".to_owned());
    dirty.normalize_for_load();
    dirty.validate().expect("normalized dirty save validates");
    assert_eq!(dirty.character.level, MIN_LEVEL);
    assert_eq!(dirty.character.experience, 0);
    assert_eq!(dirty.world.last_map_name, "Glacial_P");
    assert_eq!(dirty.world.last_travel_station, "");
    assert!(dirty.world.visited_teleporters.is_empty());
    assert!(dirty.encode_host_session().is_ok());

    // 6. BL2 `.sav` container + Huffman + protobuf bounds/truncation/fuzz hardening.
    let mut pb_sample = Vec::new();
    pb_field_bytes(&mut pb_sample, 1, b"GD_Siren.Character.CharClass_Siren");
    pb_field_varint(&mut pb_sample, 2, 8);
    pb_field_bytes(&mut pb_sample, 24, b"Sanctuary");
    let valid_sav = encode_synthetic_pc_sav(&pb_sample, true);

    for cut in 0..valid_sav.len() {
        assert!(
            parse_bl2_sav_bytes(&valid_sav[..cut]).is_err(),
            "truncated .sav at len {cut} must return Err"
        );
    }

    // Oversized WSG uncompressed size (> MAX_SAV_DECOMPRESSED_BYTES) rejected before allocation.
    let mut huge_wsg = Vec::new();
    huge_wsg.extend_from_slice(&WSG_MAGIC);
    huge_wsg.extend_from_slice(&WSG_VERSION.to_le_bytes());
    huge_wsg.extend_from_slice(&0u32.to_le_bytes());
    huge_wsg.extend_from_slice(&((MAX_SAV_DECOMPRESSED_BYTES as u32) + 1).to_le_bytes());
    let mut huge_sav = sha1(&huge_wsg).to_vec();
    huge_sav.extend_from_slice(&huge_wsg);
    assert!(matches!(
        parse_bl2_sav_bytes(&huge_sav),
        Err(SavImportError::PayloadTooLarge { .. })
    ));

    // Deterministic seeded mutation fuzz over both `.owsv` and `.sav` — zero panics, zero accepts.
    let mut rng = XorShift64(0x5A7E_F00D_1234_ABCD);
    for _ in 0..256 {
        let len = rng.next_usize(192);
        let mut garbage = Vec::with_capacity(len);
        for _ in 0..len {
            garbage.push(rng.next_u8());
        }
        assert!(decode_host_session(&garbage).is_err());
        assert!(parse_bl2_sav_bytes(&garbage).is_err());

        let mut mut_owsv = encoded_owsv.clone();
        let idx = rng.next_usize(mut_owsv.len());
        mut_owsv[idx] ^= rng.next_u8() | 1;
        assert!(decode_host_session(&mut_owsv).is_err());

        let mut mut_sav = valid_sav.clone();
        let sidx = rng.next_usize(mut_sav.len());
        mut_sav[sidx] ^= rng.next_u8() | 1;
        assert!(parse_bl2_sav_bytes(&mut_sav).is_err());
    }
}
