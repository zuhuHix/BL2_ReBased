//! Wave 21B #4 E2E suite: `ow-save` First-Hour BL2 `.sav` <-> `.owsv` + `profile.owpf`
//! roundtrip, atomic `.bak` rotation & recovery, cross-slot `ProfileSyncReport` reconciliation,
//! and truncated/corrupted binary fuzz resistance.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! All fixtures are 100% synthetic (`AGENTS.md` rule 1 & rule 9). Zero real player save strings,
//! item names, or stats are embedded in this file. This suite never reads or writes any Steam or
//! Borderlands 2 save directory; all disk operations target isolated directories under
//! `std::env::temp_dir()`.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_save::bl2_sav::{
    Bl2SavSummary, CharacterClass, WSG_MAGIC, WSG_VERSION, discover_bl2_saves_in_dir,
    import_bl2_sav_file, parse_bl2_sav_bytes, sha1,
};
use ow_save::campaign::{
    CampaignChapter, CampaignSaveState, FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED,
    FLAG_CLAPTRAP_EYE_RETURNED, FLAG_FIRST_GUN_LOOTED, FLAG_HUD_BOOTED,
    FLAG_KNUCKLE_DRAGGER_DEFEATED, FLAG_LIARS_BERG_POWER_ON, FLAG_POWER_CORE_COLLECTED,
    FLAG_SANCTUARY_POWER_CORE_INSTALLED, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv,
};
use ow_save::model::{
    BADASS_STAT_COUNT, HostStoredItem, MAX_STASH_ITEMS, SaveGearDetail, SaveGearRecord,
    SaveGearSlotKind, SaveGearStatRow, SaveItemMark, SaveMissionStatus, SaveWeaponDetail,
    SaveWeaponRecord, SavedChallengeProgress, crc32_ieee,
};
use ow_save::{
    LoadRecovery, MAX_GOLDEN_KEYS, PROFILE_BADASS_STAT_COUNT, PlayerProfile, PlayerSaveGame,
    ProfileSyncReport, SECRET_STASH_SLOTS, SaveError, backup_path, decode_host_session,
    decode_profile, encode_profile, load_with_backup_fallback, read_host_session_file,
    read_profile_file, read_profile_file_with_backup_fallback, reconcile_profile_and_save,
    validate_profile_sync, write_host_session_file, write_profile_file,
};

static E2E_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn fresh_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow_w21_save_e2e_{label}_{}_{}",
        std::process::id(),
        E2E_TMP_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("create isolated temp dir");
    dir
}

// =================================================================================================
// Minimal Synthetic WSG v2 (SHA-1 + LZO1X literal stream + MSB Huffman + Protobuf) Builder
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

#[derive(Debug, Clone)]
enum EncNode {
    Leaf(u8),
    Internal(Box<EncNode>, Box<EncNode>),
}

fn build_huffman_tree(data: &[u8]) -> EncNode {
    let mut freq = [0usize; 256];
    for &b in data {
        freq[usize::from(b)] += 1;
    }
    let mut nodes: Vec<EncNode> = Vec::new();
    let mut heap: BinaryHeap<Reverse<(usize, usize)>> = BinaryHeap::new();
    for (byte, &count) in freq.iter().enumerate() {
        if count > 0 {
            let id = nodes.len();
            nodes.push(EncNode::Leaf(byte as u8));
            heap.push(Reverse((count, id)));
        }
    }
    if heap.is_empty() {
        return EncNode::Leaf(0);
    }
    while heap.len() > 1 {
        let Reverse((f_a, id_a)) = heap.pop().expect("node a");
        let Reverse((f_b, id_b)) = heap.pop().expect("node b");
        let combined = EncNode::Internal(Box::new(nodes[id_a].clone()), Box::new(nodes[id_b].clone()));
        let new_id = nodes.len();
        nodes.push(combined);
        heap.push(Reverse((f_a + f_b, new_id)));
    }
    let Reverse((_, root_id)) = heap.pop().expect("root node");
    nodes[root_id].clone()
}

fn write_huffman_tree(node: &EncNode, w: &mut BitWriter, path: &mut Vec<bool>, codes: &mut [Vec<bool>; 256]) {
    match node {
        EncNode::Leaf(b) => {
            w.push_bit(true);
            w.push_u8(*b);
            codes[usize::from(*b)] = path.clone();
        }
        EncNode::Internal(left, right) => {
            w.push_bit(false);
            path.push(false);
            write_huffman_tree(left, w, path, codes);
            path.pop();
            path.push(true);
            write_huffman_tree(right, w, path, codes);
            path.pop();
        }
    }
}

fn encode_huffman(data: &[u8]) -> Vec<u8> {
    if data.is_empty() {
        return Vec::new();
    }
    let tree = build_huffman_tree(data);
    let mut w = BitWriter::new();
    let mut codes: [Vec<bool>; 256] = std::array::from_fn(|_| Vec::new());
    let mut path = Vec::new();
    write_huffman_tree(&tree, &mut w, &mut path, &mut codes);
    for &b in data {
        for &bit in &codes[usize::from(b)] {
            w.push_bit(bit);
        }
    }
    w.finish()
}

fn encode_lzo1x_literals(src: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(src.len() + 16);
    if !src.is_empty() {
        let len = src.len();
        if len <= 238 {
            out.push((len + 17) as u8);
        } else {
            out.push(0);
            let mut rem = len - 18;
            while rem > 255 {
                out.push(0);
                rem -= 255;
            }
            out.push(rem as u8);
        }
        out.extend_from_slice(src);
    }
    // LZO1X EOF marker: 0x11, 0x00, 0x00.
    out.extend_from_slice(&[0x11, 0x00, 0x00]);
    out
}

fn pb_write_varint(out: &mut Vec<u8>, mut val: u64) {
    loop {
        let byte = (val & 0x7F) as u8;
        val >>= 7;
        if val == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn pb_varint(out: &mut Vec<u8>, field: u32, val: u64) {
    pb_write_varint(out, u64::from(field << 3));
    pb_write_varint(out, val);
}

fn pb_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    pb_write_varint(out, u64::from((field << 3) | 2));
    pb_write_varint(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn pb_string(out: &mut Vec<u8>, field: u32, s: &str) {
    pb_bytes(out, field, s.as_bytes());
}

fn encode_synthetic_wsg_sav(protobuf: &[u8], lzo_compress: bool) -> Vec<u8> {
    let huffman = encode_huffman(protobuf);
    let crc = crc32_ieee(protobuf);
    let mut wsg = Vec::with_capacity(WSG_MAGIC.len() + 12 + huffman.len());
    wsg.extend_from_slice(&WSG_MAGIC);
    wsg.extend_from_slice(&WSG_VERSION.to_le_bytes());
    wsg.extend_from_slice(&crc.to_le_bytes());
    wsg.extend_from_slice(&(protobuf.len() as u32).to_le_bytes());
    wsg.extend_from_slice(&huffman);

    let body = if lzo_compress {
        let mut inner = Vec::with_capacity(4 + wsg.len());
        inner.extend_from_slice(&(wsg.len() as u32).to_be_bytes());
        inner.extend_from_slice(&wsg);
        let lzo = encode_lzo1x_literals(&inner);
        let mut outer = Vec::with_capacity(4 + lzo.len());
        outer.extend_from_slice(&(inner.len() as u32).to_be_bytes());
        outer.extend_from_slice(&lzo);
        outer
    } else {
        wsg
    };

    let digest = sha1(&body);
    let mut sav = Vec::with_capacity(20 + body.len());
    sav.extend_from_slice(&digest);
    sav.extend_from_slice(&body);
    sav
}

fn build_first_hour_stage_sav(
    slot_id: u32,
    level: u32,
    exp: u32,
    money: u32,
    eridium: u32,
    last_station: &str,
    visited: &[&str],
    active_mission: &str,
    missions: &[(&str, u32, &[i32])],
    equipped_weapon_slots: u32,
    equipped_gear_count: u32,
) -> Vec<u8> {
    let mut pb = Vec::new();
    pb_string(&mut pb, 1, "GD_Siren.Character.CharClass_Siren");
    pb_varint(&mut pb, 2, u64::from(level));
    pb_varint(&mut pb, 3, u64::from(exp));
    pb_varint(&mut pb, 4, u64::from(level.saturating_sub(5)));
    pb_varint(&mut pb, 6, u64::from(money));
    pb_varint(&mut pb, 6, u64::from(eridium));
    pb_varint(&mut pb, 7, 0);

    // One synthetic skill allocation.
    let mut skill = Vec::new();
    pb_string(&mut skill, 1, "Synth_Siren.Skills.Ward");
    pb_varint(&mut skill, 2, 3);
    pb_bytes(&mut pb, 8, &skill);

    // One synthetic ammo resource entry.
    let mut res = Vec::new();
    pb_string(&mut res, 1, "Synth_Res.Pistol");
    pb_string(&mut res, 2, "Synth_Pools.Ammo_Pistol");
    pb_varint(&mut res, 3, 180);
    pb_varint(&mut res, 4, 1);
    pb_bytes(&mut pb, 13, &res);

    // Synthetic non-weapon items (equipped gear + 1 backpack item).
    for i in 0..equipped_gear_count {
        let mut item = Vec::new();
        pb_bytes(&mut item, 1, &[0xA0, i as u8, 0x01, 0x02]);
        pb_varint(&mut item, 2, 1);
        pb_varint(&mut item, 3, 1);
        pb_varint(&mut item, 4, 1);
        pb_bytes(&mut pb, 15, &item);
    }
    {
        let mut bp_item = Vec::new();
        pb_bytes(&mut bp_item, 1, &[0xB0, 0x01]);
        pb_varint(&mut bp_item, 2, 1);
        pb_varint(&mut bp_item, 3, 0);
        pb_varint(&mut bp_item, 4, 0);
        pb_bytes(&mut pb, 15, &bp_item);
    }

    // Synthetic equipped weapons (quick_slot 1..=equipped_weapon_slots) + 1 backpack weapon.
    for slot in 1..=equipped_weapon_slots {
        let mut weap = Vec::new();
        pb_bytes(&mut weap, 1, &[0xC0, slot as u8, 0x11, 0x22, 0x33]);
        pb_varint(&mut weap, 2, u64::from(slot));
        pb_varint(&mut weap, 3, 2);
        pb_bytes(&mut pb, 16, &weap);
    }
    {
        let mut bp_weap = Vec::new();
        pb_bytes(&mut bp_weap, 1, &[0xD0, 0x01]);
        pb_varint(&mut bp_weap, 2, 0);
        pb_varint(&mut bp_weap, 3, 0);
        pb_bytes(&mut pb, 16, &bp_weap);
    }

    // Mission playthrough 0.
    let mut pt = Vec::new();
    pb_varint(&mut pt, 1, 0);
    pb_string(&mut pt, 2, active_mission);
    for (name, status, progress) in missions {
        let mut m = Vec::new();
        pb_string(&mut m, 1, name);
        pb_varint(&mut m, 2, u64::from(*status));
        for &p in *progress {
            pb_varint(&mut m, 3, p as i64 as u64);
        }
        pb_bytes(&mut pt, 3, &m);
    }
    pb_bytes(&mut pb, 18, &pt);

    // UI preferences: synthetic display name.
    let mut ui = Vec::new();
    pb_string(&mut ui, 1, "SynthRunner");
    pb_bytes(&mut pb, 19, &ui);

    pb_varint(&mut pb, 20, u64::from(slot_id));
    for st in visited {
        pb_string(&mut pb, 23, st);
    }
    pb_string(&mut pb, 24, last_station);
    pb_varint(&mut pb, 29, 3_600);

    encode_synthetic_wsg_sav(&pb, true)
}

fn synth_weapon(tag: &str, level: u32, equipped_slot: Option<u8>) -> SaveWeaponRecord {
    let mut w = SaveWeaponRecord::default();
    w.balance_path = format!("Synth_Weap.Bal.{tag}");
    w.definition_path = format!("Synth_Weap.Def.{tag}");
    w.manufacturer = "SynthMfg".to_owned();
    w.title = format!("Synth Weapon {tag}");
    w.weapon_family = 2;
    w.level = level;
    w.rarity_name = "Blue".to_owned();
    w.monetary_value = 750;
    w.part_paths = vec![format!("Synth_Part.Barrel_{tag}")];
    w.equipped_slot = equipped_slot;
    w.mark = SaveItemMark::Favorite;
    let mut wd = SaveWeaponDetail::default();
    wd.damage = 42.5;
    wd.fire_interval = 0.16;
    wd.clip_size = Some(28);
    wd.in_clip = Some(24);
    wd.reload_time = Some(1.8);
    wd.card_accuracy = Some(91.5);
    wd.card_status_chance = Some(12.0);
    wd.card_status_dps = Some(18.0);
    w.detail = Some(wd);
    w
}

fn synth_gear(slot_kind: SaveGearSlotKind, tag: &str, level: u32, equipped: bool) -> SaveGearRecord {
    let mut g = SaveGearRecord::default();
    g.slot_kind = slot_kind;
    g.balance_path = format!("Synth_Gear.Bal.{tag}");
    g.definition_path = format!("Synth_Gear.Def.{tag}");
    g.manufacturer = "SynthGearMfg".to_owned();
    g.title = format!("Synth Gear {tag}");
    g.level = level;
    g.rarity_name = "Purple".to_owned();
    g.monetary_value = 1_100;
    g.part_paths = vec![format!("Synth_GearPart.{tag}")];
    g.equipped = equipped;
    g.mark = SaveItemMark::None;
    let mut row = SaveGearStatRow::default();
    row.key = "capacity".to_owned();
    row.label = "Capacity".to_owned();
    row.value = 320.0;
    row.display = "320".to_owned();
    row.higher_is_better = Some(true);
    let mut gd = SaveGearDetail::default();
    gd.stats.push(row);
    g.detail = Some(gd);
    g
}

fn populate_full_eight_slot_loadout(save: &mut PlayerSaveGame) {
    save.weapons = vec![
        synth_weapon("Slot0_Pistol", 8, Some(0)),
        synth_weapon("Slot1_SMG", 9, Some(1)),
        synth_weapon("Slot2_Shotgun", 8, Some(2)),
        synth_weapon("Slot3_Sniper", 9, Some(3)),
        synth_weapon("Backpack_AR", 7, None),
    ];
    save.gear = vec![
        synth_gear(SaveGearSlotKind::Shield, "Shield_01", 9, true),
        synth_gear(SaveGearSlotKind::ClassMod, "COM_01", 8, true),
        synth_gear(SaveGearSlotKind::GrenadeMod, "Grenade_01", 8, true),
        synth_gear(SaveGearSlotKind::Relic, "Relic_01", 9, true),
        synth_gear(SaveGearSlotKind::Shield, "Shield_BP", 6, false),
    ];
    save.world.active_weapon_slot = 1;
}

// =================================================================================================
// Compile-Time Trait Assertions
// =================================================================================================

#[test]
fn save_profile_sync_and_recovery_types_are_send_sync() {
    fn assert_send_sync_debug<T: Send + Sync + Clone + PartialEq + fmt::Debug>() {}
    assert_send_sync_debug::<LoadRecovery>();
    assert_send_sync_debug::<ProfileSyncReport>();
    assert_send_sync_debug::<PlayerProfile>();
    assert_send_sync_debug::<PlayerSaveGame>();
    assert_send_sync_debug::<Bl2SavSummary>();
    assert_send_sync_debug::<CampaignSaveState>();
    assert_send_sync_debug::<HostStoredItem>();
}

// =================================================================================================
// First-Hour Progression (.sav -> .owsv with OWHD v2 / OWCM / OWBK / OWCH)
// =================================================================================================

#[test]
fn first_hour_bl2_sav_to_owsv_progression_all_four_maps_and_loadout() {
    let stages = [
        (
            "Glacial_P",
            "WindshearWaste",
            CampaignChapter::WindshearWaste,
            1u32,
            0u32,
            0u32,
            0u32,
            vec!["WindshearWaste"],
            "Synth_Missions.MyFirstGun",
            vec![("Synth_Missions.MyFirstGun", 1u32, &[1i32, 0i32][..])],
        ),
        (
            "SouthernShelf_P",
            "LiarsBerg",
            CampaignChapter::SouthernShelf,
            4,
            1_800,
            240,
            2,
            vec!["WindshearWaste", "LiarsBerg"],
            "Synth_Missions.BergCleanup",
            vec![
                ("Synth_Missions.MyFirstGun", 4, &[1, 1]),
                ("Synth_Missions.BergCleanup", 2, &[3, 3]),
            ],
        ),
        (
            "Ice_P",
            "ThreeHornsDivide",
            CampaignChapter::ThreeHornsDivide,
            7,
            6_400,
            880,
            8,
            vec!["WindshearWaste", "LiarsBerg", "ThreeHornsDivide"],
            "Synth_Missions.RoadToHub",
            vec![
                ("Synth_Missions.MyFirstGun", 4, &[1, 1]),
                ("Synth_Missions.BergCleanup", 4, &[3, 3]),
                ("Synth_Missions.RoadToHub", 3, &[1]),
            ],
        ),
        (
            "Sanctuary_P",
            "Sanctuary",
            CampaignChapter::Sanctuary,
            9,
            12_200,
            2_100,
            16,
            vec!["WindshearWaste", "LiarsBerg", "ThreeHornsDivide", "Sanctuary"],
            "Synth_Missions.PlanB",
            vec![
                ("Synth_Missions.MyFirstGun", 4, &[1, 1]),
                ("Synth_Missions.BergCleanup", 4, &[3, 3]),
                ("Synth_Missions.RoadToHub", 4, &[1]),
                ("Synth_Missions.PlanB", 1, &[1, 0]),
            ],
        ),
    ];

    let dir = fresh_temp_dir("first_hour");
    for (
        idx,
        (
            expected_map,
            station,
            chapter,
            level,
            exp,
            money,
            eridium,
            visited,
            active_mission,
            missions,
        ),
    ) in stages.iter().enumerate()
    {
        let sav_bytes = build_first_hour_stage_sav(
            (idx + 1) as u32,
            *level,
            *exp,
            *money,
            *eridium,
            station,
            visited,
            active_mission,
            missions,
            4,
            4,
        );
        let summary = parse_bl2_sav_bytes(&sav_bytes).expect("parse synthetic first-hour .sav");
        assert!(summary.outer_lzo_compressed);
        assert_eq!(summary.character_class, CharacterClass::Siren);
        assert_eq!(summary.resolved_first_hour_map_name(), Some(*expected_map));
        assert_eq!(summary.equipped_weapon_count, 4);
        assert_eq!(summary.weapon_count, 5);
        assert_eq!(summary.equipped_item_count, 4);
        assert_eq!(summary.item_count, 5);

        let mut save = summary.to_player_save_game();
        assert_eq!(save.world.last_map_name, *expected_map);
        assert_eq!(save.world.last_travel_station, *station);
        assert_eq!(save.wallet.money, *money);
        assert_eq!(save.wallet.eridium, *eridium);

        // Populate full 8-slot equipped loadout (4 weapons + Shield + COM + Grenade + Relic).
        populate_full_eight_slot_loadout(&mut save);
        save.character.head_customization = "Synth_Head_Siren_01".to_owned();
        save.character.skin_customization = "Synth_Skin_Cobalt".to_owned();
        save.world.backpack_sdu_level = 2;
        save.world.bank_sdu_level = 1;
        save.world.badass_stat_bonuses_pct[0] = 2.5;
        save.world.badass_stat_bonuses_pct[BADASS_STAT_COUNT - 1] = 1.0;

        // Attach corresponding campaign progression, bank/stash, and challenge progress.
        let mut campaign = CampaignSaveState::new_game_opening();
        campaign.new_game_intro_completed = true;
        campaign.mark_story_flag(FLAG_HUD_BOOTED);
        if *chapter >= CampaignChapter::SouthernShelf {
            campaign.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
            campaign.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
            campaign.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
            campaign.unlock_fast_travel("Station_LiarsBerg");
        }
        if *chapter >= CampaignChapter::ThreeHornsDivide {
            campaign.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
            campaign.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
            campaign.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
            campaign.unlock_fast_travel("Station_ThreeHornsDivide");
        }
        if *chapter >= CampaignChapter::Sanctuary {
            campaign.mark_story_flag(FLAG_POWER_CORE_COLLECTED);
            campaign.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
            campaign.unlock_fast_travel("Station_Sanctuary");
            campaign.start_mission("plan_b", true);
            campaign.advance_mission_objective("plan_b", "meet_leader", 1, 1);
            campaign.mark_mission_ready_to_turn_in("plan_b");
        }
        campaign.set_chapter_and_map(*chapter, expected_map, Some("Spawn_Stage"));
        save.campaign = campaign;

        save.bank_items = vec![HostStoredItem::Weapon(synth_weapon("Bank_01", 8, None))];
        save.stash_items = vec![HostStoredItem::Gear(synth_gear(
            SaveGearSlotKind::ClassMod,
            "Stash_COM",
            7,
            false,
        ))];
        save.challenge_progress = vec![SavedChallengeProgress::new("Synth_Chal_Kills", 42, 2)];

        let slot_path = dir.join(format!("slot_{:02}.owsv", idx + 1));
        write_host_session_file(&slot_path, &save).expect("write .owsv");
        let (loaded, recovery) = load_with_backup_fallback(&slot_path).expect("load .owsv");
        assert_eq!(recovery, LoadRecovery::Primary);
        assert_eq!(loaded, save);
        assert_eq!(loaded.world.last_map_name, *expected_map);
        assert_eq!(
            loaded.weapons.iter().filter(|w| w.equipped_slot.is_some()).count(),
            4
        );
        assert_eq!(loaded.gear.iter().filter(|g| g.equipped).count(), 4);
        assert_eq!(loaded.campaign.chapter, *chapter);

        if *chapter == CampaignChapter::Sanctuary {
            assert_eq!(
                loaded.campaign.mission_status("plan_b"),
                MissionSaveStatus::ReadyToTurnIn
            );
            assert!(loaded.missions.iter().any(|m| m.active_tracked));
            assert!(
                loaded
                    .missions
                    .iter()
                    .any(|m| m.status == SaveMissionStatus::Complete)
            );
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

// =================================================================================================
// Atomic Backup Rotation & Recovery (slot_N.owsv & profile.owpf)
// =================================================================================================

#[test]
fn atomic_owsv_backup_rotation_and_corrupted_primary_recovery() {
    let dir = fresh_temp_dir("owsv_bak");
    let path = dir.join("slot_01.owsv");
    let bak = backup_path(&path);

    let mut v1 = PlayerSaveGame::new(1);
    v1.character.character_name = "Synth_V1".to_owned();
    v1.wallet.money = 100;
    v1.world.last_map_name = "Glacial_P".to_owned();

    let mut v2 = v1.clone();
    v2.character.character_name = "Synth_V2".to_owned();
    v2.wallet.money = 500;
    v2.world.last_map_name = "SouthernShelf_P".to_owned();

    let mut v3 = v2.clone();
    v3.character.character_name = "Synth_V3".to_owned();
    v3.wallet.money = 1_200;
    v3.world.last_map_name = "Sanctuary_P".to_owned();

    // 1. First write creates primary only.
    write_host_session_file(&path, &v1).expect("write v1");
    assert!(path.exists());
    assert!(!bak.exists());

    // 2. Second write rotates v1 -> .bak and writes v2 -> primary.
    write_host_session_file(&path, &v2).expect("write v2");
    assert!(bak.exists());
    assert_eq!(read_host_session_file(&bak).expect("read v1 bak"), v1);
    assert_eq!(
        load_with_backup_fallback(&path).expect("load primary"),
        (v2.clone(), LoadRecovery::Primary)
    );

    // 3. Invalid write fails without touching either primary or backup.
    let mut bad = v3.clone();
    bad.world.play_time_seconds = f64::NAN;
    assert!(matches!(
        write_host_session_file(&path, &bad),
        Err(SaveError::InvalidPlayTime { .. })
    ));
    assert_eq!(read_host_session_file(&path).expect("v2 intact"), v2);
    assert_eq!(read_host_session_file(&bak).expect("v1 bak intact"), v1);

    // 4. Truncated primary recovers cleanly from .bak.
    let raw_v2 = fs::read(&path).expect("read raw v2");
    fs::write(&path, &raw_v2[..raw_v2.len() / 2]).expect("truncate primary");
    let (recovered_trunc, status_trunc) =
        load_with_backup_fallback(&path).expect("recover from truncated primary");
    assert_eq!(status_trunc, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered_trunc, v1);

    // 5. Corrupted byte in primary recovers cleanly from .bak.
    let mut corrupt_v2 = raw_v2;
    corrupt_v2[9] ^= 0xFF;
    fs::write(&path, &corrupt_v2).expect("corrupt primary");
    let (recovered_corrupt, status_corrupt) =
        PlayerSaveGame::load_with_backup_fallback(&path).expect("recover from corrupt primary");
    assert_eq!(status_corrupt, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered_corrupt, v1);

    // 6. Overwriting a corrupted primary MUST NOT clobber the clean v1 backup!
    write_host_session_file(&path, &v3).expect("write v3 over corrupt primary");
    assert_eq!(
        load_with_backup_fallback(&path).expect("load v3"),
        (v3.clone(), LoadRecovery::Primary)
    );
    assert_eq!(
        read_host_session_file(&bak).expect("clean v1 bak preserved"),
        v1
    );

    // 7. Missing primary recovers from .bak.
    fs::remove_file(&path).expect("remove primary");
    assert_eq!(
        load_with_backup_fallback(&path).expect("recover missing primary"),
        (v1, LoadRecovery::RecoveredFromBackup)
    );

    // 8. Corrupt backup + missing primary returns clean Err (zero panics).
    fs::write(&bak, b"garbage").expect("corrupt backup");
    assert!(load_with_backup_fallback(&path).is_err());

    // Verify no stray .tmp files left behind.
    let stray: Vec<_> = fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .collect();
    assert!(stray.is_empty(), "no stray temp files allowed");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn atomic_profile_owpf_backup_rotation_and_corrupted_primary_recovery() {
    let dir = fresh_temp_dir("owpf_bak");
    let path = dir.join("profile.owpf");
    let bak = backup_path(&path);

    let mut p1 = PlayerProfile::new();
    p1.add_golden_keys(5);
    p1.add_badass_rank(250, 2);
    p1.unlock_cosmetic("Synth_Head_01").expect("unlock head");

    let mut p2 = p1.clone();
    p2.add_golden_keys(10);
    p2.badass_stat_bonus_tenths[0] = 35;
    p2.deposit_stash_item(HostStoredItem::Weapon(synth_weapon("ProfV2", 10, None)))
        .expect("deposit");

    let mut p3 = p2.clone();
    p3.add_golden_keys(20);
    p3.set_badass_bonuses_enabled(false);

    write_profile_file(&path, &p1).expect("write p1");
    assert!(!bak.exists());

    write_profile_file(&path, &p2).expect("write p2");
    assert!(bak.exists());
    assert_eq!(read_profile_file(&bak).expect("read p1 bak"), p1);
    assert_eq!(
        read_profile_file_with_backup_fallback(&path).expect("load p2"),
        (p2.clone(), LoadRecovery::Primary)
    );

    // Invalid profile write fails without disturbing primary or backup.
    let mut bad = p3.clone();
    bad.golden_keys = MAX_GOLDEN_KEYS + 1;
    assert!(write_profile_file(&path, &bad).is_err());
    assert_eq!(read_profile_file(&path).expect("p2 intact"), p2);
    assert_eq!(read_profile_file(&bak).expect("p1 bak intact"), p1);

    // Truncate primary -> recovers p1 from .bak.
    let raw_p2 = fs::read(&path).expect("read raw p2");
    fs::write(&path, &raw_p2[..10]).expect("truncate profile");
    assert_eq!(
        PlayerProfile::load_with_backup_fallback(&path).expect("recover profile"),
        (p1.clone(), LoadRecovery::RecoveredFromBackup)
    );

    // Overwriting corrupted primary preserves clean p1 backup.
    write_profile_file(&path, &p3).expect("write p3 over corrupt");
    assert_eq!(
        read_profile_file_with_backup_fallback(&path).expect("load p3"),
        (p3, LoadRecovery::Primary)
    );
    assert_eq!(read_profile_file(&bak).expect("p1 bak preserved"), p1);

    let stray: Vec<_> = fs::read_dir(&dir)
        .expect("read dir")
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
        .collect();
    assert!(stray.is_empty());

    let _ = fs::remove_dir_all(&dir);
}

// =================================================================================================
// Cross-Slot Profile <-> Character Synchronization (ProfileSyncReport)
// =================================================================================================

#[test]
fn profile_sync_reconciles_keys_stash_badass_cosmetics_and_is_idempotent() {
    let item_a = HostStoredItem::Weapon(synth_weapon("Shared_A", 10, Some(2)));
    let item_b = HostStoredItem::Gear(synth_gear(SaveGearSlotKind::Shield, "Shared_B", 11, true));
    let item_c = HostStoredItem::Weapon(synth_weapon("Shared_C", 12, None));
    let item_d = HostStoredItem::Gear(synth_gear(SaveGearSlotKind::Relic, "Shared_D", 13, false));
    let item_e = HostStoredItem::Weapon(synth_weapon("Overflow_E", 14, None));

    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(77);
    profile.badass_rank = u64::MAX; // larger than u32::MAX -> must clamp cleanly on save
    profile.badass_tokens_unspent = 5;
    profile.badass_bonuses_enabled = false;
    profile.badass_stat_bonus_tenths[0] = 45; // 4.5%
    profile.badass_stat_bonus_tenths[3] = 20; // 2.0%
    profile.deposit_stash_item(item_a.clone()).expect("dep a");
    profile.deposit_stash_item(item_b.clone()).expect("dep b");
    profile.deposit_stash_item(item_c.clone()).expect("dep c");
    profile.unlock_cosmetic("Synth_Head_Alpha").expect("head");

    let mut save = PlayerSaveGame::new(3);
    save.character.head_customization = "synth_head_alpha".to_owned(); // case dup
    save.character.skin_customization = "Synth_Skin_Beta".to_owned(); // new unlock
    save.wallet.money = 9_999;
    save.wallet.eridium = 123;
    save.wallet.seraph_crystals = 45;
    save.wallet.torgue_tokens = 67;
    save.world.badass_rank = 500;
    save.world.badass_tokens = 12; // higher than profile -> profile raised
    save.world.badass_bonuses_enabled = true; // aligned to profile (false)
    save.world.badass_stat_bonuses_pct[0] = 1.5; // lower than profile 4.5%
    save.world.badass_stat_bonuses_pct[3] = 3.5; // higher than profile 2.0%
    save.world.badass_stat_bonuses_pct[13] = 1.2; // new stat
    // Include canonical-equivalent duplicate of item_b, new item_d (fills slot 4), and overflow item_e.
    save.stash_items = vec![item_b, item_d, item_e];

    let wallet_before = save.wallet.clone();
    let report = reconcile_profile_and_save(&mut profile, &mut save).expect("sync");

    assert_eq!(report.golden_keys, 77);
    assert_eq!(report.secret_stash_count, SECRET_STASH_SLOTS);
    assert_eq!(report.stash_items_promoted, 1); // item_d promoted
    assert_eq!(report.stash_duplicates_skipped, 1); // item_b skipped
    assert_eq!(report.stash_overflow_retained, 1); // item_e retained on save (zero loss!)
    assert!(report.badass_rank_updated);
    assert!(report.badass_tokens_updated);
    assert!(report.badass_toggle_synced);
    assert_eq!(report.badass_stats_synced, 3); // indices 0, 3, 13
    assert_eq!(report.cosmetics_unlocked_from_save, 1); // Synth_Skin_Beta

    assert_eq!(profile.badass_rank, u64::MAX);
    assert_eq!(save.world.badass_rank, u32::MAX);
    assert_eq!(profile.badass_tokens_unspent, 12);
    assert_eq!(save.world.badass_tokens, 12);
    assert!(!save.world.badass_bonuses_enabled);
    assert_eq!(profile.badass_stat_bonus_tenths[0], 45);
    assert!((save.world.badass_stat_bonuses_pct[0] - 4.5).abs() < 1e-5);
    assert_eq!(profile.badass_stat_bonus_tenths[3], 35);
    assert!((save.world.badass_stat_bonuses_pct[3] - 3.5).abs() < 1e-5);
    assert_eq!(profile.badass_stat_bonus_tenths[13], 12);
    assert!((save.world.badass_stat_bonuses_pct[13] - 1.2).abs() < 1e-5);
    assert_eq!(profile.secret_stash.len(), SECRET_STASH_SLOTS);
    assert_eq!(save.stash_items.len(), 5); // 4 mirrored + 1 overflow retained
    assert!(profile.has_cosmetic("Synth_Skin_Beta"));
    assert_eq!(profile.unlocked_cosmetics.len(), 2);
    assert_eq!(save.wallet, wallet_before, "wallet must never be mutated");

    // Second call must be strictly idempotent.
    let report_2 = reconcile_profile_and_save(&mut profile, &mut save).expect("sync 2");
    assert_eq!(report_2.stash_items_promoted, 0);
    assert_eq!(report_2.stash_overflow_retained, 1);
    assert!(!report_2.badass_rank_updated);
    assert!(!report_2.badass_tokens_updated);
    assert!(!report_2.badass_toggle_synced);
    assert_eq!(report_2.badass_stats_synced, 0);
    assert_eq!(report_2.cosmetics_unlocked_from_save, 0);

    // Transactional rejection checks: invalid inputs must leave BOTH structs untouched.
    let profile_snap = profile.clone();
    let save_snap = save.clone();

    let mut bad_save = save.clone();
    bad_save.world.badass_stat_bonuses_pct[5] = f32::NAN;
    assert!(matches!(
        reconcile_profile_and_save(&mut profile, &mut bad_save),
        Err(SaveError::InvalidFloat { .. })
    ));
    assert_eq!(profile, profile_snap);

    let mut bad_profile = profile.clone();
    bad_profile.golden_keys = MAX_GOLDEN_KEYS + 1;
    assert!(validate_profile_sync(&bad_profile, &save).is_err());

    let mut overflow_save = PlayerSaveGame::new(9);
    for i in 0..MAX_STASH_ITEMS {
        overflow_save
            .stash_items
            .push(HostStoredItem::Weapon(synth_weapon(
                &format!("Distinct_{i}"),
                10,
                None,
            )));
    }
    let profile_before_overflow = profile.clone();
    let save_before_overflow = overflow_save.clone();
    assert!(matches!(
        reconcile_profile_and_save(&mut profile, &mut overflow_save),
        Err(SaveError::CollectionTooLarge {
            field: "stash_items",
            ..
        })
    ));
    assert_eq!(profile, profile_before_overflow);
    assert_eq!(overflow_save, save_before_overflow);

    // Verify "None" cosmetic sentinel is ignored.
    let mut none_save = save_snap;
    none_save.character.head_customization = "None".to_owned();
    none_save.character.skin_customization = "   ".to_owned();
    let r_none = reconcile_profile_and_save(&mut profile, &mut none_save).expect("none sentinel");
    assert_eq!(r_none.cosmetics_unlocked_from_save, 0);
}

#[test]
fn cross_character_secret_stash_transfer_roundtrip_on_disk() {
    let dir = fresh_temp_dir("stash_xfer");
    let profile_path = dir.join("profile.owpf");
    let slot_a_path = dir.join("slot_01.owsv");
    let slot_b_path = dir.join("slot_02.owsv");

    let shared_gun = HostStoredItem::Weapon(synth_weapon("TransferGun", 15, Some(0)));

    // Character A deposits weapon into stash and syncs to profile.owpf.
    let mut profile = PlayerProfile::new();
    let mut char_a = PlayerSaveGame::new(1);
    char_a.character.character_name = "Synth_CharA".to_owned();
    char_a.stash_items.push(shared_gun);
    let rep_a = reconcile_profile_and_save(&mut profile, &mut char_a).expect("sync A");
    assert_eq!(rep_a.stash_items_promoted, 1);
    write_profile_file(&profile_path, &profile).expect("write profile");
    write_host_session_file(&slot_a_path, &char_a).expect("write char A");

    // Character B loads profile.owpf, syncs, sees item, withdraws it, and persists.
    let (mut loaded_profile, _) =
        read_profile_file_with_backup_fallback(&profile_path).expect("load profile");
    let mut char_b = PlayerSaveGame::new(2);
    char_b.character.character_name = "Synth_CharB".to_owned();
    let rep_b = reconcile_profile_and_save(&mut loaded_profile, &mut char_b).expect("sync B");
    assert_eq!(rep_b.secret_stash_count, 1);
    assert_eq!(char_b.stash_items.len(), 1);

    let withdrawn = loaded_profile
        .withdraw_stash_item(0)
        .expect("withdraw transferred item");
    assert!(matches!(
        withdrawn,
        HostStoredItem::Weapon(w) if w.title == "Synth Weapon TransferGun" && w.equipped_slot.is_none()
    ));
    char_b.stash_items.clear();
    write_profile_file(&profile_path, &loaded_profile).expect("write updated profile");
    write_host_session_file(&slot_b_path, &char_b).expect("write char B");

    let final_profile = read_profile_file(&profile_path).expect("read final profile");
    assert!(final_profile.secret_stash.is_empty());
    assert!(backup_path(&profile_path).exists());

    let _ = fs::remove_dir_all(&dir);
}

// =================================================================================================
// Fuzz / Truncation / Corruption Resistance (Zero Panics)
// =================================================================================================

fn xorshift64(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    *state = x;
    x
}

#[test]
fn fuzz_truncated_corrupted_sav_owsv_owpf_and_campaign_kv_zero_panics() {
    let valid_sav = build_first_hour_stage_sav(
        1,
        8,
        8_000,
        1_200,
        15,
        "Sanctuary",
        &["WindshearWaste", "LiarsBerg", "ThreeHornsDivide", "Sanctuary"],
        "Synth_Missions.PlanB",
        &[("Synth_Missions.PlanB", 1, &[1, 0])],
        4,
        4,
    );

    let mut save = PlayerSaveGame::new(1);
    populate_full_eight_slot_loadout(&mut save);
    save.campaign = CampaignSaveState::new_game_opening();
    save.campaign.set_chapter_and_map(
        CampaignChapter::Sanctuary,
        "Sanctuary_P",
        Some("Spawn_Hub"),
    );
    save.bank_items
        .push(HostStoredItem::Weapon(synth_weapon("FuzzBank", 8, None)));
    save.challenge_progress
        .push(SavedChallengeProgress::new("Synth_Fuzz", 5, 1));
    let valid_owsv = save.encode_host_session().expect("encode owsv");

    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(9);
    profile.add_badass_rank(1_000, 4);
    profile.badass_stat_bonus_tenths = [10; PROFILE_BADASS_STAT_COUNT];
    profile
        .deposit_stash_item(HostStoredItem::Weapon(synth_weapon("FuzzStash", 7, None)))
        .expect("deposit");
    profile.unlock_cosmetic("Synth_Fuzz_Head").expect("unlock");
    let valid_owpf = encode_profile(&profile).expect("encode owpf");

    let valid_kv = encode_campaign_kv(&save.campaign);

    // 1. Every single prefix truncation must fail cleanly with zero panics.
    for len in 0..valid_sav.len() {
        assert!(parse_bl2_sav_bytes(&valid_sav[..len]).is_err());
    }
    for len in 0..valid_owsv.len() {
        assert!(decode_host_session(&valid_owsv[..len]).is_err());
    }
    for len in 0..valid_owpf.len() {
        assert!(decode_profile(&valid_owpf[..len]).is_err());
    }
    for len in 0..valid_kv.len() {
        if let Ok(prefix) = std::str::from_utf8(&valid_kv.as_bytes()[..len]) {
            let _ = decode_campaign_kv(prefix);
        }
    }

    // 2. Deterministic bit-flip & random-buffer fuzzing (zero panics across all decoders).
    let mut rng = 0x5EED_21B4_C0DE_CAFEu64;
    for _ in 0..256 {
        let mut s = valid_sav.clone();
        let idx = (xorshift64(&mut rng) as usize) % s.len();
        s[idx] ^= ((xorshift64(&mut rng) & 0xFF) as u8).max(1);
        assert!(parse_bl2_sav_bytes(&s).is_err());

        let mut o = valid_owsv.clone();
        let idx_o = (xorshift64(&mut rng) as usize) % o.len();
        o[idx_o] ^= ((xorshift64(&mut rng) & 0xFF) as u8).max(1);
        assert!(decode_host_session(&o).is_err());

        let mut p = valid_owpf.clone();
        let idx_p = (xorshift64(&mut rng) as usize) % p.len();
        p[idx_p] ^= ((xorshift64(&mut rng) & 0xFF) as u8).max(1);
        assert!(decode_profile(&p).is_err());

        let rand_len = (xorshift64(&mut rng) as usize) % 128;
        let noise: Vec<u8> = (0..rand_len)
            .map(|_| (xorshift64(&mut rng) & 0xFF) as u8)
            .collect();
        let _ = parse_bl2_sav_bytes(&noise);
        let _ = decode_host_session(&noise);
        let _ = decode_profile(&noise);
        if let Ok(text) = std::str::from_utf8(&noise) {
            let _ = decode_campaign_kv(text);
        }
    }

    // 3. Re-signed garbage outer SHA-1 on random bodies must never panic.
    for _ in 0..64 {
        let body_len = (xorshift64(&mut rng) as usize) % 96;
        let body: Vec<u8> = (0..body_len)
            .map(|_| (xorshift64(&mut rng) & 0xFF) as u8)
            .collect();
        let mut framed = sha1(&body).to_vec();
        framed.extend_from_slice(&body);
        let _ = parse_bl2_sav_bytes(&framed);
    }
}

// =================================================================================================
// Read-Only Import Safety & Directory Rejection
// =================================================================================================

#[test]
fn bl2_sav_first_hour_read_only_safety_on_synthetic_dir() {
    let dir = fresh_temp_dir("readonly_sav");
    let sav_path = dir.join("Save0001.sav");
    let sav_bytes = build_first_hour_stage_sav(
        1,
        5,
        2_400,
        350,
        4,
        "LiarsBerg",
        &["WindshearWaste", "LiarsBerg"],
        "Synth_Missions.Berg",
        &[("Synth_Missions.Berg", 1, &[2, 3])],
        2,
        2,
    );
    fs::write(&sav_path, &sav_bytes).expect("write synthetic .sav");

    let before_entries: Vec<_> = fs::read_dir(&dir)
        .expect("list before")
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .collect();

    let discovered = discover_bl2_saves_in_dir(&dir);
    assert_eq!(discovered, vec![sav_path.clone()]);

    let (save, summary) = import_bl2_sav_file(&sav_path).expect("import read-only");
    assert_eq!(summary.resolved_first_hour_map_name(), Some("SouthernShelf_P"));
    assert_eq!(save.world.last_map_name, "SouthernShelf_P");

    let after_bytes = fs::read(&sav_path).expect("read after");
    assert_eq!(after_bytes, sav_bytes, "source .sav must remain byte-identical");

    let after_entries: Vec<_> = fs::read_dir(&dir)
        .expect("list after")
        .filter_map(Result::ok)
        .map(|e| e.file_name())
        .collect();
    assert_eq!(
        after_entries, before_entries,
        "import/discovery must never create or remove files in save dir"
    );

    // Passing a directory path to any file loader must fail cleanly without panicking.
    assert!(import_bl2_sav_file(&dir).is_err());
    assert!(read_host_session_file(&dir).is_err());
    assert!(read_profile_file(&dir).is_err());

    let _ = fs::remove_dir_all(&dir);
}
