//! Wave 34 pure-CPU synthetic E2E test suite covering:
//! 1. Multi-slot character load menu discovery, `.bak` recovery, corrupt-slot resilience,
//!    UTF-8 / control-char safe formatting, sorting, and 2-step delete confirmation safety.
//! 2. Cross-character `profile.owpf` round-trips including Golden Keys, 14-stat Badass Rank &
//!    tokens, unlocked heads/skins, 4-slot Claptrap's Secret Stash, `OWOP` user options
//!    (`HostUserOptions` <-> `PlayerProfile::user_options`), and legacy v0/v1 migration.
//! 3. Pause / Options persistence flush edge cases: dirty tracking, failed flush retry safety,
//!    atomic `.bak` rotation, and corrupt-primary fallback.
//! 4. Borderlands 2 PC `.sav` Chapter 1–4 synthetic import fidelity (`Glacial_P`, `SouthernShelf_P`,
//!    `Ice_P`, `Sanctuary_P`, Maya skills, equipped weapon/item counts, currency, Eridium,
//!    mission states, Fast Travel stations, UTF-8 names, and malformed/truncated resilience).
//! 5. `startup_intro.rs` `[FullScreenMovie]` parser & Bink header boundary resilience.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! All fixtures are 100% synthetic (`AGENTS.md` Rules 1 & 9). Zero real player save data, zero
//! Gearbox payloads, and zero Steam/BL2 save directory accesses.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_host::load_character_movie::{
    CharacterPickerSortMode, DeleteConfirmOutcome, DeleteConfirmState, LoadCharacterEntry,
    LoadCharacterOutcome, LoadCharacterState, LoadCharacterStrings, SaveSlotHealthBadge,
    discover_load_character_entries, discover_load_character_entries_with_health,
    human_readable_map_name,
};
use ow_host::pause_movie::{
    FpsCapPreset, HostUserOptions, KeybindAction, KeybindCode, OptionsMenuState,
    PauseMovieState, ShadowQualityPreset, VaultHunterClass,
};
use ow_host::startup_intro::{FullScreenMovieConfig, parse_bink_header};
use ow_save::bl2_sav::{
    CharacterClass, WSG_MAGIC, WSG_VERSION, parse_bl2_sav_bytes, sha1,
};
use ow_save::model::{
    BADASS_STAT_COUNT, HostStoredItem, SaveGearRecord, SaveGearSlotKind, SaveItemMark,
    SaveMissionStatus, SaveWeaponRecord, crc32_ieee, write_host_session_file,
};
use ow_save::profile::{
    MAX_GOLDEN_KEYS, MAX_PROFILE_OPTION_ENTRIES, PROFILE_BADASS_STAT_COUNT,
    PROFILE_OPTIONS_SECTION_MAGIC, PROFILE_OPTIONS_SECTION_VERSION, PROFILE_VERSION,
    PlayerProfile, SECRET_STASH_SLOTS, decode_profile, decode_profile_with_migration,
    encode_profile, read_profile_file_with_backup_fallback, reconcile_profile_and_save,
    write_profile_file,
};
use ow_save::{LoadRecovery, PlayerSaveGame, SaveError, backup_path};

static W34_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn fresh_temp_dir(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow_w34_save_profile_e2e_{label}_{}_{}",
        std::process::id(),
        W34_TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create isolated temp dir");
    dir
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn synth_weapon(name: &str, level: u32, equipped_slot: Option<u8>) -> SaveWeaponRecord {
    let mut rec = SaveWeaponRecord::default();
    rec.definition_path = format!("Synth_Weapon.{name}");
    rec.title = name.to_owned();
    rec.manufacturer = "Synth_Corp".to_owned();
    rec.weapon_family = 2;
    rec.rarity_name = "Rare".to_owned();
    rec.level = level;
    rec.monetary_value = 250;
    rec.equipped_slot = equipped_slot;
    rec.mark = SaveItemMark::None;
    rec
}

fn synth_gear(kind: SaveGearSlotKind, name: &str, level: u32) -> SaveGearRecord {
    let mut rec = SaveGearRecord::default();
    rec.slot_kind = kind;
    rec.definition_path = format!("Synth_Gear.{name}");
    rec.title = name.to_owned();
    rec.manufacturer = "Synth_Corp".to_owned();
    rec.rarity_name = "Uncommon".to_owned();
    rec.level = level;
    rec.monetary_value = 180;
    rec.equipped = false;
    rec.mark = SaveItemMark::Favorite;
    rec
}

fn resign_owpf(body_without_crc: &[u8]) -> Vec<u8> {
    let mut out = body_without_crc.to_vec();
    let crc = crc32_ieee(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

// =================================================================================================
// Minimal Synthetic WSG v2 (SHA-1 + MSB Huffman + Protobuf) Builder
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
    if heap.len() == 1 {
        let only = heap.pop().expect("single node").0.1;
        return EncNode::Internal(Box::new(nodes[only].clone()), Box::new(EncNode::Leaf(0)));
    }
    while heap.len() > 1 {
        let (f1, i1) = heap.pop().expect("first").0;
        let (f2, i2) = heap.pop().expect("second").0;
        let parent_id = nodes.len();
        nodes.push(EncNode::Internal(
            Box::new(nodes[i1].clone()),
            Box::new(nodes[i2].clone()),
        ));
        heap.push(Reverse((f1 + f2, parent_id)));
    }
    let root_id = heap.pop().expect("root").0.1;
    nodes[root_id].clone()
}

fn write_huffman_tree(node: &EncNode, bw: &mut BitWriter, path: &mut Vec<bool>, codes: &mut [Vec<bool>; 256]) {
    match node {
        EncNode::Leaf(byte) => {
            bw.push_bit(true);
            bw.push_u8(*byte);
            codes[usize::from(*byte)] = path.clone();
        }
        EncNode::Internal(left, right) => {
            bw.push_bit(false);
            path.push(false);
            write_huffman_tree(left, bw, path, codes);
            path.pop();
            path.push(true);
            write_huffman_tree(right, bw, path, codes);
            path.pop();
        }
    }
}

fn encode_wsg_sav_uncompressed(pb: &[u8]) -> Vec<u8> {
    let tree = build_huffman_tree(pb);
    let mut bw = BitWriter::new();
    let mut path = Vec::new();
    let mut codes: [Vec<bool>; 256] = std::array::from_fn(|_| Vec::new());
    write_huffman_tree(&tree, &mut bw, &mut path, &mut codes);
    for &b in pb {
        for &bit in &codes[usize::from(b)] {
            bw.push_bit(bit);
        }
    }
    let huff = bw.finish();

    let crc = crc32_ieee(pb);
    let mut wsg = Vec::with_capacity(15 + huff.len());
    wsg.extend_from_slice(&WSG_MAGIC);
    wsg.extend_from_slice(&WSG_VERSION.to_le_bytes());
    wsg.extend_from_slice(&crc.to_le_bytes());
    wsg.extend_from_slice(&(pb.len() as u32).to_le_bytes());
    wsg.extend_from_slice(&huff);

    let mut body = Vec::with_capacity(4 + wsg.len());
    body.extend_from_slice(&(wsg.len() as u32).to_be_bytes());
    body.extend_from_slice(&wsg);

    let digest = sha1(&body);
    let mut out = Vec::with_capacity(20 + body.len());
    out.extend_from_slice(&digest);
    out.extend_from_slice(&body);
    out
}

fn pb_varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let mut byte = (v & 0x7F) as u8;
        v >>= 7;
        if v != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if v == 0 {
            break;
        }
    }
}

fn pb_field_varint(out: &mut Vec<u8>, field: u32, v: u64) {
    pb_varint(out, u64::from((field << 3) | 0));
    pb_varint(out, v);
}

fn pb_field_bytes(out: &mut Vec<u8>, field: u32, bytes: &[u8]) {
    pb_varint(out, u64::from((field << 3) | 2));
    pb_varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

fn pb_field_str(out: &mut Vec<u8>, field: u32, s: &str) {
    pb_field_bytes(out, field, s.as_bytes());
}

fn pb_packed_u32(out: &mut Vec<u8>, field: u32, vals: &[u32]) {
    let mut buf = Vec::new();
    for &v in vals {
        pb_varint(&mut buf, u64::from(v));
    }
    pb_field_bytes(out, field, &buf);
}

#[allow(clippy::too_many_arguments)]
fn build_chapter_maya_sav(
    slot_id: u32,
    name: &str,
    level: u32,
    exp: u32,
    money: u32,
    eridium: u32,
    station: &str,
    visited: &[&str],
    active_mission: &str,
    missions: &[(&str, u32, &[u32])],
    skills: &[(&str, u32)],
    equipped_weapons: u32,
    equipped_items: u32,
    unknown_field_payload: Option<&[u8]>,
) -> Vec<u8> {
    let mut pb = Vec::new();
    pb_field_str(&mut pb, 1, "GD_Siren.Character.CharClass_Siren");
    pb_field_varint(&mut pb, 2, u64::from(level));
    pb_field_varint(&mut pb, 3, u64::from(exp));
    pb_field_varint(&mut pb, 4, u64::from(level.saturating_sub(4)));
    pb_packed_u32(&mut pb, 6, &[money, eridium, 0, 0]);
    pb_field_varint(&mut pb, 7, 0);

    for &(skill_path, grade) in skills {
        let mut s = Vec::new();
        pb_field_str(&mut s, 1, skill_path);
        pb_field_varint(&mut s, 2, u64::from(grade));
        pb_field_bytes(&mut pb, 8, &s);
    }

    for i in 0..equipped_items {
        let mut it = Vec::new();
        pb_field_bytes(&mut it, 1, &[0x01, 0x02, i as u8]);
        pb_field_varint(&mut it, 2, 1);
        pb_field_varint(&mut it, 3, 1);
        pb_field_varint(&mut it, 4, 2);
        pb_field_bytes(&mut pb, 15, &it);
    }
    // One unequipped backpack item.
    {
        let mut it = Vec::new();
        pb_field_bytes(&mut it, 1, &[0xAA, 0xBB]);
        pb_field_varint(&mut it, 2, 1);
        pb_field_varint(&mut it, 3, 0);
        pb_field_bytes(&mut pb, 15, &it);
    }

    for slot in 1..=equipped_weapons {
        let mut w = Vec::new();
        pb_field_bytes(&mut w, 1, &[0x10, 0x20, slot as u8]);
        pb_field_varint(&mut w, 2, u64::from(slot));
        pb_field_varint(&mut w, 3, 1);
        pb_field_bytes(&mut pb, 16, &w);
    }
    // One unequipped backpack weapon.
    {
        let mut w = Vec::new();
        pb_field_bytes(&mut w, 1, &[0xCC, 0xDD]);
        pb_field_varint(&mut w, 2, 0);
        pb_field_bytes(&mut pb, 16, &w);
    }

    let mut pt = Vec::new();
    pb_field_varint(&mut pt, 1, 0);
    pb_field_str(&mut pt, 2, active_mission);
    for &(m_name, m_status, objs) in missions {
        let mut m = Vec::new();
        pb_field_str(&mut m, 1, m_name);
        pb_field_varint(&mut m, 2, u64::from(m_status));
        for &obj in objs {
            pb_field_varint(&mut m, 3, u64::from(obj));
        }
        pb_field_bytes(&mut pt, 3, &m);
    }
    pb_field_bytes(&mut pb, 18, &pt);

    let mut ui = Vec::new();
    pb_field_str(&mut ui, 1, name);
    pb_field_bytes(&mut pb, 19, &ui);

    pb_field_varint(&mut pb, 20, u64::from(slot_id));
    for &st in visited {
        pb_field_str(&mut pb, 23, st);
    }
    pb_field_str(&mut pb, 24, station);
    pb_field_varint(&mut pb, 29, 4_321);

    if let Some(extra) = unknown_field_payload {
        pb_field_bytes(&mut pb, 99, extra);
    }

    encode_wsg_sav_uncompressed(&pb)
}

// =================================================================================================
// 1. Multi-Slot Character Loading, .bak Recovery, UTF-8 Formatting & Delete Guard
// =================================================================================================

#[test]
fn multi_slot_charload_recovers_bak_skips_double_corrupt_and_sanitizes_utf8() {
    let tmp = TempDirGuard(fresh_temp_dir("charload_multislot"));
    let owsv_dir = tmp.0.join("saves");
    let sav_dir = tmp.0.join("bl2");
    fs::create_dir_all(&owsv_dir).expect("owsv dir");
    fs::create_dir_all(&sav_dir).expect("sav dir");

    // Slot 1: Clean UTF-8 + control-char-laden name.
    let mut slot1 = PlayerSaveGame::new(1);
    slot1.character.character_class = "GD_Siren.Character.CharClass_Siren".to_owned();
    slot1.character.character_name = "  Maya\u{0007}_星\u{0000}_★  ".to_owned();
    slot1.character.level = 12;
    slot1.wallet.money = 12_345;
    slot1.wallet.eridium = 27;
    slot1.world.last_map_name = "Sanctuary_P".to_owned();
    slot1.world.play_time_seconds = 7_500.0;
    write_host_session_file(&owsv_dir.join("slot_01.owsv"), &slot1).expect("write slot_01");

    // Slot 2: Clean v1 written, rotated to .bak when v2 written, then primary truncated/corrupted.
    let mut slot2_v1 = PlayerSaveGame::new(2);
    slot2_v1.character.character_class = "GD_Soldier.Character.CharClass_Soldier".to_owned();
    slot2_v1.character.character_name = "SynthAxton_Recovered".to_owned();
    slot2_v1.character.level = 6;
    slot2_v1.wallet.money = 900;
    slot2_v1.world.last_map_name = "SouthernShelf_P".to_owned();
    slot2_v1.world.play_time_seconds = 1_200.0;
    let slot2_path = owsv_dir.join("slot_02.owsv");
    write_host_session_file(&slot2_path, &slot2_v1).expect("write slot_02 v1");
    let mut slot2_v2 = slot2_v1.clone();
    slot2_v2.character.level = 7;
    write_host_session_file(&slot2_path, &slot2_v2).expect("rotate slot_02.bak");
    assert!(backup_path(&slot2_path).is_file());
    fs::write(&slot2_path, b"TRUNCATED_GARBAGE").expect("corrupt primary slot_02");

    // Slot 3: Double-corrupt (both primary and .bak garbage) -> silently skipped, zero panic.
    let slot3_path = owsv_dir.join("slot_03.owsv");
    fs::write(&slot3_path, b"BAD_PRIMARY").expect("corrupt slot_03");
    fs::write(backup_path(&slot3_path), b"BAD_BAK").expect("corrupt slot_03.bak");

    // BL2 .sav in sav_dir mapped via Chapter 2 station alias ("LiarsBerg" -> "SouthernShelf_P").
    let sav = build_chapter_maya_sav(
        9,
        "Synth_Maya_リャ",
        9,
        4_500,
        2_222,
        14,
        "LiarsBerg",
        &["WindshearWaste", "LiarsBerg"],
        "Synth_Missions.M_SouthernShelf",
        &[("Synth_Missions.M_SouthernShelf", 1, &[1, 0])],
        &[("GD_Siren_Skills.Harmony.SweetRelease", 3)],
        2,
        1,
        None,
    );
    fs::write(sav_dir.join("Save0009.sav"), &sav).expect("write synth sav");
    // Corrupt BL2 .sav -> skipped cleanly.
    fs::write(sav_dir.join("Save0010.sav"), b"NOT_A_REAL_SAV").expect("write corrupt sav");

    let strings = LoadCharacterStrings::default();
    let classes = [VaultHunterClass::Siren, VaultHunterClass::Commando];
    let with_health = discover_load_character_entries_with_health(
        Some(&owsv_dir),
        Some(&sav_dir),
        &classes,
        &strings,
    );

    // Expect: slot_01 (Clean), slot_02 (RecoveredFromBackup), Save0009 (ImportedBl2Sav), 2 CreateNew.
    assert_eq!(with_health.len(), 5);
    assert_eq!(with_health[0].1, Some(SaveSlotHealthBadge::Clean));
    assert_eq!(with_health[1].1, Some(SaveSlotHealthBadge::RecoveredFromBackup));
    assert_eq!(with_health[2].1, Some(SaveSlotHealthBadge::ImportedBl2Sav));
    assert_eq!(with_health[3].1, None);
    assert_eq!(with_health[4].1, None);

    // Slot 1 UTF-8 control characters stripped cleanly without mangling CJK/star chars.
    let s1 = with_health[0].0.format_slot_summary();
    assert_eq!(s1.character_name, "Maya_星_★");
    assert_eq!(s1.map_name, "Sanctuary");
    assert_eq!(s1.currency_readout, "$12,345 | 27 Eridium");
    assert!(!s1.summary_line.chars().any(char::is_control));

    // Slot 2 recovered clean v1 from `.bak`.
    let s2 = with_health[1].0.format_slot_summary();
    assert_eq!(s2.character_name, "SynthAxton_Recovered");
    assert_eq!(s2.level, 6);
    assert_eq!(s2.map_name, "Southern Shelf");

    // BL2 .sav station alias mapped cleanly to canonical SouthernShelf_P / "Southern Shelf".
    assert_eq!(with_health[2].0.map_name, "SouthernShelf_P");
    let s_bl2 = with_health[2].0.format_slot_summary();
    assert_eq!(s_bl2.character_name, "Synth_Maya_リャ");
    assert_eq!(s_bl2.map_name, "Southern Shelf");
    assert_eq!(s_bl2.currency_readout, "$2,222 | 14 Eridium");

    // Standard wrapper returns matching entries.
    let plain = discover_load_character_entries(Some(&owsv_dir), Some(&sav_dir), &classes, &strings);
    assert_eq!(plain.len(), 5);

    // Sorting keeps CreateNew anchored at the tail.
    let mut state = LoadCharacterState::new(plain, strings, 2);
    state.sort_entries(CharacterPickerSortMode::Level);
    assert_eq!(state.entries[0].level, 12);
    assert_eq!(state.entries[1].level, 9);
    assert_eq!(state.entries[2].level, 6);
    assert!(state.entries[3].is_create_new());
    assert!(state.entries[4].is_create_new());

    state.sort_entries(CharacterPickerSortMode::Slot);
    assert_eq!(state.entries[0].slot_number(), Some(1));
    assert_eq!(state.entries[1].slot_number(), Some(2));
    assert_eq!(state.entries[2].slot_number(), Some(9));

    state.sort_entries(CharacterPickerSortMode::Recent);
    assert_eq!(state.entries[0].slot_number(), Some(1));
    assert_eq!(state.entries[1].slot_number(), Some(9));
    assert_eq!(state.entries[2].slot_number(), Some(2));

    // DeleteConfirmState refuses CreateNew and cancels on selection drift.
    let mut confirm = DeleteConfirmState::new();
    assert!(!confirm.request_delete_entry(3, &state.entries[3]));
    assert!(confirm.request_delete_entry(0, &state.entries[0]));
    assert_eq!(confirm.step_number(), 1);
    assert_eq!(confirm.confirm_with_index(1), DeleteConfirmOutcome::Cancelled);
    assert!(!confirm.is_open());

    assert!(confirm.request_delete_entry(0, &state.entries[0]));
    assert_eq!(confirm.confirm_step(), DeleteConfirmOutcome::Pending);
    assert!(confirm.is_final_step());
    assert_eq!(
        confirm.confirm_step(),
        DeleteConfirmOutcome::ConfirmedDelete { entry_index: 0 }
    );
    assert!(!confirm.is_open());

    // Navigation wraps cleanly and accept emits Selected.
    assert!(state.move_selection(-1));
    assert_eq!(state.selected_index, 4);
    assert!(matches!(state.accept(), Some(LoadCharacterOutcome::Selected(_))));

    // Human-readable map helper covers all Chapter 1-4 station tokens.
    assert_eq!(human_readable_map_name("WindshearWaste"), "Windshear Waste");
    assert_eq!(human_readable_map_name("Station_LiarsBerg"), "Southern Shelf");
    assert_eq!(human_readable_map_name("ThreeHornsDivide"), "Three Horns - Divide");
    assert_eq!(human_readable_map_name("Station_Sanctuary"), "Sanctuary");
}

// =================================================================================================
// 2. Profile (`profile.owpf`) Golden Keys, 14-stat Badass, Stash, Cosmetics, OWOP Options & Migration
// =================================================================================================

#[test]
fn profile_owpf_roundtrips_all_fields_options_and_migrates_v0_and_legacy_v1() {
    let tmp = TempDirGuard(fresh_temp_dir("profile_owpf_migration"));
    let profile_path = tmp.0.join("profile.owpf");

    // Build custom HostUserOptions and export into profile.user_options (OWOP).
    let mut opts = HostUserOptions::default();
    opts.fov_deg = 102.0;
    opts.mouse_sensitivity = 1.6;
    opts.invert_y = true;
    opts.toggle_crouch = true;
    opts.toggle_ads = true;
    opts.vsync = false;
    opts.fps_cap = FpsCapPreset::Fps144;
    opts.master_volume = 0.75;
    opts.sfx_volume = 0.65;
    opts.music_volume = 0.45;
    opts.voice_volume = 0.95;
    opts.subtitles_enabled = false;
    opts.fast_warp_respawn = true;
    opts.ssao_enabled = false;
    opts.bloom_enabled = false;
    opts.ink_outlines_enabled = true;
    opts.shadow_quality = ShadowQualityPreset::Medium;
    let _ = opts.keybinds.rebind(KeybindAction::Reload, KeybindCode::T);

    // 1. Legacy v1 profile (no user_options) must omit OWOP bytes completely.
    let mut legacy_v1 = PlayerProfile::new();
    legacy_v1.add_golden_keys(17);
    legacy_v1.add_badass_rank(4_200, 11);
    legacy_v1.set_badass_bonuses_enabled(false);
    legacy_v1.badass_stat_bonus_tenths = [10, 20, 30, 40, 50, 60, 70, 80, 90, 100, 15, 25, 35, 45];
    legacy_v1
        .deposit_stash_item(HostStoredItem::Weapon(synth_weapon("Stash_W1", 12, None)))
        .expect("stash 1");
    legacy_v1
        .deposit_stash_item(HostStoredItem::Gear(synth_gear(
            SaveGearSlotKind::Shield,
            "Stash_G1",
            12,
        )))
        .expect("stash 2");
    legacy_v1
        .deposit_stash_item(HostStoredItem::Weapon(synth_weapon("Stash_W2", 14, None)))
        .expect("stash 3");
    legacy_v1
        .deposit_stash_item(HostStoredItem::Gear(synth_gear(
            SaveGearSlotKind::Relic,
            "Stash_G2",
            14,
        )))
        .expect("stash 4");
    assert!(
        legacy_v1
            .deposit_stash_item(HostStoredItem::Weapon(synth_weapon("Overflow", 1, None)))
            .is_err(),
        "5th Secret Stash item must be rejected"
    );
    assert!(legacy_v1.unlock_cosmetic("Synth_Head_01").expect("head"));
    assert!(legacy_v1.unlock_cosmetic("Synth_Skin_02").expect("skin"));
    assert!(!legacy_v1.unlock_cosmetic("synth_head_01").expect("dup head"));

    let legacy_v1_bytes = encode_profile(&legacy_v1).expect("encode legacy v1");
    assert!(
        !legacy_v1_bytes
            .windows(PROFILE_OPTIONS_SECTION_MAGIC.len())
            .any(|w| w == PROFILE_OPTIONS_SECTION_MAGIC),
        "empty user_options must omit OWOP section for OWPF v1 byte parity"
    );

    let (migrated_v1, rep_v1) =
        decode_profile_with_migration(&legacy_v1_bytes).expect("migrate legacy v1");
    assert!(rep_v1.migrated);
    assert!(!rep_v1.had_options_section);
    assert_eq!(rep_v1.source_version, PROFILE_VERSION);
    assert_eq!(rep_v1.options_count, 0);
    assert_eq!(migrated_v1, legacy_v1);

    // 2. Older v0 header migrated cleanly without losing any existing fields.
    let mut v0_body = legacy_v1_bytes[..legacy_v1_bytes.len() - 4].to_vec();
    v0_body[4..8].copy_from_slice(&0u32.to_le_bytes());
    let v0_bytes = resign_owpf(&v0_body);
    assert!(matches!(
        decode_profile(&v0_bytes),
        Err(SaveError::UnsupportedSchemaVersion {
            found: 0,
            expected: 1
        })
    ));
    let (migrated_v0, rep_v0) = decode_profile_with_migration(&v0_bytes).expect("migrate v0");
    assert!(rep_v0.migrated);
    assert_eq!(rep_v0.source_version, 0);
    assert!(!rep_v0.had_options_section);
    assert_eq!(migrated_v0.golden_keys, 17);
    assert_eq!(migrated_v0.badass_rank, 4_200);
    assert_eq!(migrated_v0.badass_tokens_unspent, 11);
    assert!(!migrated_v0.badass_bonuses_enabled);
    assert_eq!(migrated_v0.badass_stat_bonus_tenths, legacy_v1.badass_stat_bonus_tenths);
    assert_eq!(migrated_v0.secret_stash.len(), SECRET_STASH_SLOTS);
    assert_eq!(migrated_v0.unlocked_cosmetics, vec!["Synth_Head_01", "Synth_Skin_02"]);

    // 3. Full profile with OWOP user options round-trips on disk and across reconcile.
    let mut full = legacy_v1.clone();
    for (k, v) in opts.to_profile_options_map() {
        let _ = full.set_user_option(&k, &v).expect("set user option");
    }
    assert!(full.has_user_options());

    write_profile_file(&profile_path, &full).expect("write full profile");
    let (loaded, rec) =
        read_profile_file_with_backup_fallback(&profile_path).expect("read full profile");
    assert_eq!(rec, LoadRecovery::Primary);
    assert_eq!(loaded, full);
    assert_eq!(loaded.golden_keys, 17);
    assert_eq!(loaded.badass_stat_bonus_tenths.len(), PROFILE_BADASS_STAT_COUNT);
    assert_eq!(loaded.secret_stash.len(), SECRET_STASH_SLOTS);

    let roundtrip_opts = HostUserOptions::from_profile_options_map(&loaded.user_options);
    assert_eq!(roundtrip_opts, opts.sanitized());

    // Migration report confirms OWOP present (migrated = false).
    let full_bytes = encode_profile(&full).expect("encode full");
    let (_p, rep_full) = decode_profile_with_migration(&full_bytes).expect("decode full");
    assert!(!rep_full.migrated);
    assert!(rep_full.had_options_section);
    assert_eq!(rep_full.options_count, full.user_options.len());

    // reconcile_profile_and_save preserves user_options untouched.
    let mut merged = loaded.clone();
    let mut save = PlayerSaveGame::new(1);
    save.character.head_customization = "Synth_Head_New".to_owned();
    save.world.badass_stat_bonuses_pct[0] = 3.5;
    let _sync_rep = reconcile_profile_and_save(&mut merged, &mut save).expect("reconcile");
    assert_eq!(merged.user_options, full.user_options);
    assert!(merged.has_cosmetic("Synth_Head_New"));
    assert_eq!(merged.badass_stat_bonus_tenths[0], 35);

    // 4. Atomic .bak rotation preserves clean v1 profile when primary is corrupted.
    let mut v2 = full.clone();
    v2.add_golden_keys(MAX_GOLDEN_KEYS);
    assert_eq!(v2.golden_keys, MAX_GOLDEN_KEYS);
    write_profile_file(&profile_path, &v2).expect("rotate profile.bak");
    fs::write(&profile_path, b"CORRUPT_OWPF").expect("corrupt primary profile");
    let (recovered, rec_bak) =
        read_profile_file_with_backup_fallback(&profile_path).expect("recover from .bak");
    assert_eq!(rec_bak, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered, full);

    // 5. Reject malformed OWOP section (bad version, trailing byte, control char, oversized map).
    let mut bad_owop = legacy_v1_bytes[..legacy_v1_bytes.len() - 4].to_vec();
    bad_owop.extend_from_slice(&PROFILE_OPTIONS_SECTION_MAGIC);
    bad_owop.extend_from_slice(&(PROFILE_OPTIONS_SECTION_VERSION + 1).to_le_bytes());
    bad_owop.extend_from_slice(&0u32.to_le_bytes());
    assert!(matches!(
        decode_profile(&resign_owpf(&bad_owop)),
        Err(SaveError::UnsupportedSchemaVersion { found: 2, expected: 1 })
    ));

    let mut trail_owop = full_bytes[..full_bytes.len() - 4].to_vec();
    trail_owop.push(0xEE);
    assert!(matches!(
        decode_profile(&resign_owpf(&trail_owop)),
        Err(SaveError::TrailingBytes { remaining: 1 })
    ));

    let mut dirty_opts = PlayerProfile::new();
    let mut map = BTreeMap::new();
    map.insert("  good_key ".to_owned(), "ok\0val".to_owned());
    map.insert("bad key".to_owned(), "space_in_key".to_owned());
    for i in 0..(MAX_PROFILE_OPTION_ENTRIES + 5) {
        map.insert(format!("opt_{i:03}"), "v".to_owned());
    }
    dirty_opts.user_options = map;
    dirty_opts.normalize_for_load();
    assert!(dirty_opts.user_options.len() <= MAX_PROFILE_OPTION_ENTRIES);
    assert!(dirty_opts.validate().is_ok());
}

// =================================================================================================
// 3. Pause / Options Persistence Flush Edge Cases & .bak Fallback
// =================================================================================================

#[test]
fn pause_options_flush_dirty_retry_atomic_bak_and_corrupt_recovery() {
    let tmp = TempDirGuard(fresh_temp_dir("pause_options_flush"));
    let cfg_path = tmp.0.join("cfg").join("options.cfg");
    let bak_path = HostUserOptions::backup_config_path(&cfg_path);

    let mut menu = OptionsMenuState::load_from_path(&cfg_path);
    assert!(!menu.is_persist_dirty());
    assert_eq!(menu.flush_options_if_dirty().expect("clean flush"), false);
    assert!(!cfg_path.exists(), "clean flush must perform zero disk writes");

    // Mutate option -> dirty -> flush writes primary file and clears dirty flag.
    assert!(menu.options.adjust_fov(4));
    menu.mark_persist_dirty();
    assert!(menu.is_persist_dirty());
    assert!(menu.flush_options_if_dirty().expect("dirty flush"));
    assert!(!menu.is_persist_dirty());
    assert!(cfg_path.is_file());
    let first_fov = menu.options.fov_deg;

    // Second edit rotates first valid file into `.bak`.
    assert!(menu.options.adjust_fov(2));
    menu.mark_persist_dirty();
    assert!(menu.flush_options_best_effort());
    assert!(bak_path.is_file());

    let (ok_primary, rec_primary) = HostUserOptions::load_from_path_with_backup_fallback(&cfg_path);
    assert!(!rec_primary);
    assert_eq!(ok_primary.fov_deg, menu.options.fov_deg);

    // Corrupt primary with invalid UTF-8 -> fallback recovers clean `.bak` with first_fov!
    fs::write(&cfg_path, [0xFF, 0xFE, 0xFD]).expect("corrupt options.cfg");
    let (rec_opts, recovered) = HostUserOptions::load_from_path_with_backup_fallback(&cfg_path);
    assert!(recovered);
    assert_eq!(rec_opts.fov_deg, first_fov);

    // Failed flush to directory target leaves persist_dirty == true and does not panic.
    let dir_target = tmp.0.join("is_a_dir");
    fs::create_dir_all(&dir_target).expect("create blocking dir");
    let mut pause = PauseMovieState::bl2_default();
    pause.set_options_persist_path(Some(dir_target.clone()));
    assert!(!pause.is_persist_dirty());
    assert!(pause.options_menu.options.adjust_fov(-2));
    pause.options_menu.mark_persist_dirty();
    assert!(pause.flush_options_if_dirty().is_err());
    assert!(pause.is_persist_dirty(), "failed flush must stay dirty for retry");
    assert!(!pause.flush_options_best_effort());
    assert!(pause.is_persist_dirty());

    // Rebinding to a writable path flushes cleanly on retry.
    pause.set_options_persist_path(Some(cfg_path.clone()));
    assert!(pause.flush_options_if_dirty().expect("retry flush"));
    assert!(!pause.is_persist_dirty());
    // Saving over corrupt primary did NOT overwrite the clean `.bak` with garbage!
    let bak_after = HostUserOptions::load_from_path(&bak_path);
    assert_eq!(bak_after.fov_deg, first_fov);
}

// =================================================================================================
// 4. BL2 PC .sav Chapter 1–4 Import Fidelity & Malformed Resilience
// =================================================================================================

#[test]
fn bl2_sav_chapters_1_through_4_import_fidelity_and_resilience() {
    let chapters: &[(
        u32,
        &str,
        u32,
        u32,
        u32,
        u32,
        &str,
        &[&str],
        &str,
        &str,
        &[(&str, u32, &[u32])],
        &[(&str, u32)],
        u32,
        u32,
    )] = &[
        (
            1,
            "Synth_Ch1_Maya",
            1,
            0,
            100,
            0,
            "None",
            &[],
            "Glacial_P",
            "Synth_Missions.M_MyFirstGun",
            &[("Synth_Missions.M_MyFirstGun", 1, &[1, 0])],
            &[],
            1,
            1,
        ),
        (
            2,
            "Synth_Ch2_Maya",
            5,
            3_100,
            780,
            4,
            "LiarsBerg",
            &["WindshearWaste", "LiarsBerg"],
            "SouthernShelf_P",
            "Synth_Missions.M_CleaningUpTheBerg",
            &[
                ("Synth_Missions.M_MyFirstGun", 4, &[1, 1]),
                ("Synth_Missions.M_CleaningUpTheBerg", 3, &[1]),
            ],
            &[("GD_Siren_Skills.Motion.Ward", 1)],
            2,
            2,
        ),
        (
            3,
            "Synth_Ch3_Maya",
            7,
            7_900,
            2_100,
            12,
            "ThreeHornsDivide",
            &["WindshearWaste", "LiarsBerg", "ThreeHornsDivide"],
            "Ice_P",
            "Synth_Missions.M_RoadToSanctuary",
            &[
                ("Synth_Missions.M_CleaningUpTheBerg", 4, &[1]),
                ("Synth_Missions.M_RoadToSanctuary", 1, &[2, 3]),
            ],
            &[
                ("GD_Siren_Skills.Motion.Ward", 2),
                ("GD_Siren_Skills.Cataclysm.Flicker", 1),
            ],
            3,
            3,
        ),
        (
            4,
            "Synth_Ch4_Maya_★",
            10,
            16_400,
            5_400,
            28,
            "Sanctuary",
            &["WindshearWaste", "LiarsBerg", "ThreeHornsDivide", "Sanctuary"],
            "Sanctuary_P",
            "Synth_Missions.M_PlanB",
            &[
                ("Synth_Missions.M_RoadToSanctuary", 4, &[1, 1]),
                ("Synth_Missions.M_PlanB", 2, &[1]),
            ],
            &[
                ("GD_Siren_Skills.Motion.Ward", 3),
                ("GD_Siren_Skills.Harmony.SweetRelease", 2),
                ("GD_Siren_Skills.Cataclysm.Flicker", 2),
            ],
            4,
            4,
        ),
    ];

    for &(
        slot,
        name,
        level,
        exp,
        money,
        eridium,
        station,
        visited,
        expected_map,
        active_mission,
        missions,
        skills,
        eq_weapons,
        eq_items,
    ) in chapters
    {
        let sav = build_chapter_maya_sav(
            slot,
            name,
            level,
            exp,
            money,
            eridium,
            station,
            visited,
            active_mission,
            missions,
            skills,
            eq_weapons,
            eq_items,
            Some(b"UNKNOWN_FUTURE_FIELD_PAYLOAD"),
        );
        let summary = parse_bl2_sav_bytes(&sav).expect("parse synthetic chapter sav");
        assert_eq!(summary.wsg_version, WSG_VERSION);
        assert_eq!(summary.character_class, CharacterClass::Siren);
        assert_eq!(summary.character_name, name);
        assert_eq!(summary.exp_level, level);
        assert_eq!(summary.money, money);
        assert_eq!(summary.eridium, eridium);
        assert_eq!(summary.equipped_weapon_count, eq_weapons as usize);
        assert_eq!(summary.weapon_count, (eq_weapons + 1) as usize);
        assert_eq!(summary.equipped_item_count, eq_items as usize);
        assert_eq!(summary.item_count, (eq_items + 1) as usize);
        assert_eq!(summary.skipped_unknown_fields, 1);
        assert_eq!(summary.resolved_first_hour_map_name(), Some(expected_map));

        let save = summary.to_player_save_game();
        assert_eq!(save.world.last_map_name, expected_map);
        assert_eq!(save.wallet.money, money);
        assert_eq!(save.wallet.eridium, eridium);
        assert_eq!(save.skills.len(), skills.len());
        assert_eq!(save.missions.len(), missions.len());
        assert_eq!(save.world.visited_teleporters.len(), visited.len());
        assert_eq!(BADASS_STAT_COUNT, PROFILE_BADASS_STAT_COUNT);
        assert!(save.missions.iter().any(|m| m.active_tracked));
        if slot == 4 {
            assert!(
                save.missions
                    .iter()
                    .any(|m| m.status == SaveMissionStatus::Complete)
            );
        }

        // LoadCharacterEntry::from_bl2_sav resolves canonical map cleanly.
        let entry = LoadCharacterEntry::from_bl2_sav(
            PathBuf::from(format!("Save{slot:04}.sav")),
            summary,
            false,
        );
        assert_eq!(entry.map_name, expected_map);
        assert_eq!(entry.level, level);
        assert_eq!(entry.wallet_currencies(), (money, eridium));

        // Truncated prefixes never panic.
        for cut in (0..sav.len()).step_by(7) {
            assert!(parse_bl2_sav_bytes(&sav[..cut]).is_err());
        }
    }
}

// =================================================================================================
// 5. startup_intro.rs Parser Boundary Resilience (Pure CPU, Synthetic Only)
// =================================================================================================

#[test]
fn startup_intro_config_and_bink_header_survive_malformed_inputs() {
    let weird = "\u{feff}[]\n[\n]\n[FullScreenMovie]\n+=NoKey\n+StartupMovies=SynthLogo\n-StartupMovies=SynthLogo\n!SkippableMovies=\n";
    let cfg = FullScreenMovieConfig::parse_ini(weird, None);
    assert!(cfg.startup_movies.is_empty());

    assert!(parse_bink_header(&[]).is_none());
    assert!(parse_bink_header(b"BI").is_none());
    assert!(parse_bink_header(b"XXXX0000000000000000000000000000000000000000").is_none());
}
