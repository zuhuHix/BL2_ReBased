//! Wave 41 corruption-recovery, bounds, migration & deterministic fuzz E2E suite for `ow-save`
//! (`OWSV` / `OWHD` v1->v2 / `OWPF` / `OWOP` / BL2 `.sav`).
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Pure-CPU, 100% synthetic fixtures (`AGENTS.md` Rules 1 & 9):
//! - Zero `wgpu`, zero external crates, zero real player saves, zero Gearbox payloads.
//! - Zero raw trig/exp/ln/sqrt, zero fixed-precision float formatters.
//! - Covers deterministic 600+ seed mutation/truncation/bitflip fuzzing across `OWSV`, `OWPF`+`OWOP`,
//!   and BL2 `.sav` decoders proving zero panics and bounded rejection.
//! - Covers `OWHD` v1 (10-stat) -> v2 (14-stat) Badass migration fidelity including weapon/gear
//!   detail preservation and non-finite/negative float sanitization.
//! - Covers `OWPF` + `OWOP` user-options persistence, duplicate-key rejection, `v0` -> `v1`
//!   migration, and atomic `.bak` corruption fallback on both `OWSV` and `OWPF` files.
//! - Covers BL2 `.sav` synthetic edge cases: zero-length, truncated SHA-1/LZO/WSG/Huffman/protobuf,
//!   invalid UTF-8 in every text field, out-of-range level/XP/money/Eridium/skill ranks,
//!   NaN/Inf ammo pool amounts, and duplicate mission/skill/teleporter entries.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};

use ow_save::bl2_sav::{
    CharacterClass, MAX_SAV_DECOMPRESSED_BYTES, SavImportError, WSG_MAGIC, WSG_VERSION,
    parse_bl2_sav_bytes, sha1,
};
use ow_save::campaign::CampaignSaveState;
use ow_save::model::{
    BADASS_STAT_COUNT, BANK_SECTION_MAGIC, BANK_SECTION_VERSION, CHALLENGE_SECTION_MAGIC,
    CHALLENGE_SECTION_VERSION, HOST_DETAIL_SECTION_MAGIC, HOST_DETAIL_SECTION_VERSION,
    HOST_SESSION_MAGIC, HOST_SESSION_VERSION, HostStoredItem, LEGACY_BADASS_STAT_COUNT,
    LEGACY_HOST_DETAIL_SECTION_VERSION, LoadRecovery, MAX_LEVEL, MAX_SESSION_BYTES, MAX_SKILLS,
    MAX_STR_LEN, MAX_TELEPORTERS, MIN_LEVEL, PlayerSaveGame, SaveAmmoPool, SaveError,
    SaveGearDetail, SaveGearRecord, SaveGearSlotKind, SaveGearStatRow, SaveItemMark,
    SaveMissionRecord, SaveMissionStatus, SaveSkillAllocation, SaveWeaponDetail,
    SaveWeaponRecord, SavedChallengeProgress, backup_path, crc32_ieee, decode_host_session,
    read_host_session_file_with_backup_fallback, write_host_session_file,
};
use ow_save::profile::{
    MAX_GOLDEN_KEYS, MAX_PROFILE_BYTES, MAX_PROFILE_OPTION_ENTRIES, MAX_PROFILE_OPTION_KEY_LEN,
    MAX_PROFILE_OPTION_VAL_LEN, PROFILE_MAGIC, PROFILE_OPTIONS_SECTION_MAGIC,
    PROFILE_OPTIONS_SECTION_VERSION, PROFILE_VERSION, PlayerProfile, decode_profile,
    decode_profile_with_migration, encode_profile, read_profile_file_with_backup_fallback,
    write_profile_file,
};

static W41_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

// -------------------------------------------------------------------------------------------------
// Deterministic SplitMix64 PRNG (zero external crates)
// -------------------------------------------------------------------------------------------------

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_usize(&mut self, upper: usize) -> usize {
        if upper == 0 {
            0
        } else {
            (self.next_u64() as usize) % upper
        }
    }

    fn next_u8(&mut self) -> u8 {
        (self.next_u64() & 0xFF) as u8
    }
}

fn mutate_buffer(seed: &[u8], rng: &mut Rng) -> Vec<u8> {
    if seed.is_empty() {
        return Vec::new();
    }
    let mut buf = seed.to_vec();
    match rng.next_usize(6) {
        // 1. Truncate to random prefix
        0 => {
            let cut = rng.next_usize(buf.len() + 1);
            buf.truncate(cut);
        }
        // 2. Flip 1..=8 random bits
        1 => {
            let flips = 1 + rng.next_usize(8);
            for _ in 0..flips {
                let idx = rng.next_usize(buf.len());
                let bit = 1u8 << rng.next_usize(8);
                buf[idx] ^= bit;
            }
        }
        // 3. Splice extreme byte value runs (0x00, 0xFF, 0x80)
        2 => {
            let start = rng.next_usize(buf.len());
            let run = (1 + rng.next_usize(16)).min(buf.len() - start);
            let fill = match rng.next_usize(3) {
                0 => 0x00,
                1 => 0xFF,
                _ => 0x80,
            };
            for slot in &mut buf[start..start + run] {
                *slot = fill;
            }
        }
        // 4. Append random trailing bytes
        3 => {
            let extra = 1 + rng.next_usize(32);
            for _ in 0..extra {
                buf.push(rng.next_u8());
            }
        }
        // 5. Delete a random interior slice
        4 => {
            let start = rng.next_usize(buf.len());
            let rem = (1 + rng.next_usize(16)).min(buf.len() - start);
            buf.drain(start..start + rem);
        }
        // 6. Random byte-swaps / overwrite with random bytes
        _ => {
            let ops = 1 + rng.next_usize(12);
            for _ in 0..ops {
                let idx = rng.next_usize(buf.len());
                buf[idx] = rng.next_u8();
            }
        }
    }
    buf
}

// -------------------------------------------------------------------------------------------------
// Synthetic Framing Helpers
// -------------------------------------------------------------------------------------------------

fn write_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn write_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn write_f32_bits(out: &mut Vec<u8>, v: f32) {
    write_u32(out, v.to_bits());
}

fn write_str(out: &mut Vec<u8>, s: &str) {
    write_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

fn frame_owsv(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len() + 4);
    out.extend_from_slice(&HOST_SESSION_MAGIC);
    write_u32(&mut out, HOST_SESSION_VERSION);
    out.extend_from_slice(payload);
    let crc = crc32_ieee(&out);
    write_u32(&mut out, crc);
    out
}

fn frame_owpf(version: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len() + 4);
    out.extend_from_slice(&PROFILE_MAGIC);
    write_u32(&mut out, version);
    out.extend_from_slice(payload);
    let crc = crc32_ieee(&out);
    write_u32(&mut out, crc);
    out
}

fn resign_crc32_le(bytes: &mut [u8]) {
    if bytes.len() >= 12 {
        let end = bytes.len() - 4;
        let crc = crc32_ieee(&bytes[..end]);
        bytes[end..].copy_from_slice(&crc.to_le_bytes());
    }
}

fn resign_sha1_prefix(bytes: &mut [u8]) {
    if bytes.len() >= 20 {
        let digest = sha1(&bytes[20..]);
        bytes[..20].copy_from_slice(&digest);
    }
}

fn temp_test_dir(tag: &str) -> std::path::PathBuf {
    let id = W41_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("ow_w41_{tag}_{}_{id}", std::process::id()))
}

// -------------------------------------------------------------------------------------------------
// Synthetic Protobuf + Huffman + LZO1X + WSG Helpers
// -------------------------------------------------------------------------------------------------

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

fn encode_huffman(payload: &[u8]) -> Vec<u8> {
    if payload.is_empty() {
        return Vec::new();
    }
    let mut freq = [0usize; 256];
    for &b in payload {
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
    while heap.len() > 1 {
        let Some(Reverse((fa, ia))) = heap.pop() else {
            break;
        };
        let Some(Reverse((fb, ib))) = heap.pop() else {
            break;
        };
        let left = nodes[ia].clone();
        let right = nodes[ib].clone();
        let id = nodes.len();
        nodes.push(EncNode::Internal(Box::new(left), Box::new(right)));
        heap.push(Reverse((fa + fb, id)));
    }
    let Some(Reverse((_, root_id))) = heap.pop() else {
        return Vec::new();
    };
    let root = &nodes[root_id];

    fn write_tree(node: &EncNode, w: &mut BitWriter) {
        match node {
            EncNode::Leaf(b) => {
                w.push_bit(true);
                w.push_u8(*b);
            }
            EncNode::Internal(l, r) => {
                w.push_bit(false);
                write_tree(l, w);
                write_tree(r, w);
            }
        }
    }

    fn fill_codes(node: &EncNode, path: &mut Vec<bool>, table: &mut [Vec<bool>; 256]) {
        match node {
            EncNode::Leaf(b) => table[usize::from(*b)] = path.clone(),
            EncNode::Internal(l, r) => {
                path.push(false);
                fill_codes(l, path, table);
                path.pop();
                path.push(true);
                fill_codes(r, path, table);
                path.pop();
            }
        }
    }

    let mut w = BitWriter::new();
    write_tree(root, &mut w);
    let mut table: [Vec<bool>; 256] = std::array::from_fn(|_| Vec::new());
    let mut path = Vec::new();
    fill_codes(root, &mut path, &mut table);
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

fn encode_synthetic_sav(pb: &[u8], lzo_outer: bool, big_endian_wsg: bool) -> Vec<u8> {
    let crc = crc32_ieee(pb);
    let huff = encode_huffman(pb);
    let mut wsg = Vec::with_capacity(15 + huff.len());
    wsg.extend_from_slice(&WSG_MAGIC);
    if big_endian_wsg {
        wsg.extend_from_slice(&WSG_VERSION.to_be_bytes());
        wsg.extend_from_slice(&crc.to_be_bytes());
        wsg.extend_from_slice(&(pb.len() as u32).to_be_bytes());
    } else {
        wsg.extend_from_slice(&WSG_VERSION.to_le_bytes());
        wsg.extend_from_slice(&crc.to_le_bytes());
        wsg.extend_from_slice(&(pb.len() as u32).to_le_bytes());
    }
    wsg.extend_from_slice(&huff);

    let body = if lzo_outer {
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

fn pb_varint_raw(out: &mut Vec<u8>, mut v: u64) {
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

fn pb_tag(out: &mut Vec<u8>, field: u32, wire: u8) {
    pb_varint_raw(out, (u64::from(field) << 3) | u64::from(wire));
}

fn pb_varint(out: &mut Vec<u8>, field: u32, value: u64) {
    pb_tag(out, field, 0);
    pb_varint_raw(out, value);
}

fn pb_bytes(out: &mut Vec<u8>, field: u32, data: &[u8]) {
    pb_tag(out, field, 2);
    pb_varint_raw(out, data.len() as u64);
    out.extend_from_slice(data);
}

fn pb_str(out: &mut Vec<u8>, field: u32, text: &str) {
    pb_bytes(out, field, text.as_bytes());
}

fn pb_fixed32_f32(out: &mut Vec<u8>, field: u32, value: f32) {
    pb_tag(out, field, 5);
    out.extend_from_slice(&value.to_le_bytes());
}

// -------------------------------------------------------------------------------------------------
// Rich Synthetic Seed Builders
// -------------------------------------------------------------------------------------------------

fn synthetic_rich_save() -> PlayerSaveGame {
    let mut save = PlayerSaveGame::new(9);
    save.character.character_class = "Synth_Class_Siren".to_owned();
    save.character.character_name = "Synth_W41_Maya".to_owned();
    save.character.level = 32;
    save.character.experience = 910_000;
    save.character.skill_points_unspent = 5;
    save.character.head_customization = "Synth_Head_W41".to_owned();
    save.character.skin_customization = "Synth_Skin_W41".to_owned();
    save.wallet.money = 45_678;
    save.wallet.eridium = 120;
    save.wallet.seraph_crystals = 18;
    save.wallet.torgue_tokens = 33;
    save.ammo_pools.push(SaveAmmoPool::new("Ammo_SMG", 300, 480, 3));
    save.skills
        .push(SaveSkillAllocation::new("Synth_Skills.Motion.Ward", 5));
    let mut weap_detail = SaveWeaponDetail::default();
    weap_detail.damage = 215.5;
    weap_detail.fire_interval = 0.125;
    weap_detail.card_element = Some("shock".to_owned());
    weap_detail.card_text_lines = vec!["Synthetic test bonus".to_owned()];
    weap_detail.part_vector_overrides = vec![("p_Glow".to_owned(), [0.2, 0.4, 0.8, 1.0])];

    let mut weap = SaveWeaponRecord::default();
    weap.balance_path = "Synth_Weap.Bal.W41".to_owned();
    weap.definition_path = "Synth_Weap.Def.W41".to_owned();
    weap.manufacturer = "SynthMfg".to_owned();
    weap.title = "Synth Pulse".to_owned();
    weap.weapon_family = 2;
    weap.level = 32;
    weap.rarity_name = "Purple".to_owned();
    weap.monetary_value = 2_400;
    weap.part_paths = vec!["Synth_Part.Barrel".to_owned()];
    weap.equipped_slot = Some(0);
    weap.mark = SaveItemMark::Favorite;
    weap.detail = Some(weap_detail);
    save.weapons.push(weap);

    let mut stat_row = SaveGearStatRow::default();
    stat_row.key = "Capacity".to_owned();
    stat_row.label = "Capacity".to_owned();
    stat_row.value = 1200.0;
    stat_row.display = "1200".to_owned();
    stat_row.decimals = 0;
    stat_row.higher_is_better = Some(true);

    let mut gear_detail = SaveGearDetail::default();
    gear_detail.stats = vec![stat_row];
    gear_detail.flavor = Some("Synthetic barrier".to_owned());

    let mut gear = SaveGearRecord::default();
    gear.slot_kind = SaveGearSlotKind::Shield;
    gear.balance_path = "Synth_Gear.Bal.Shield".to_owned();
    gear.definition_path = "Synth_Gear.Def.Shield".to_owned();
    gear.manufacturer = "SynthMfg".to_owned();
    gear.title = "Synth Barrier".to_owned();
    gear.level = 31;
    gear.rarity_name = "Blue".to_owned();
    gear.monetary_value = 1_500;
    gear.part_paths = vec!["Synth_Part.Cell".to_owned()];
    gear.equipped = true;
    gear.mark = SaveItemMark::None;
    gear.detail = Some(gear_detail);
    save.gear.push(gear);

    let mut mission = SaveMissionRecord::default();
    mission.mission_path = "Synth_Missions.W41_Main".to_owned();
    mission.status = SaveMissionStatus::Active;
    mission.objective_progress = vec![1, 0];
    mission.active_tracked = true;
    save.missions.push(mission);
    save.world.last_map_name = "Sanctuary_P".to_owned();
    save.world.last_travel_station = "Station_Sanctuary".to_owned();
    save.world.visited_teleporters = vec!["Glacial_P".to_owned(), "Station_Sanctuary".to_owned()];
    save.world.backpack_sdu_level = 3;
    save.world.bank_sdu_level = 2;
    save.world.badass_rank = 1_500;
    save.world.badass_tokens = 7;
    save.world.badass_bonuses_enabled = true;
    save.world.badass_stat_bonuses_pct = [
        1.1, 2.2, 3.3, 4.4, 5.5, 6.6, 7.7, 8.8, 9.9, 10.0, 1.5, 2.5, 3.5, 4.5,
    ];
    save.campaign = CampaignSaveState::new_game_opening();
    let mut bank_gun = SaveWeaponRecord::default();
    bank_gun.title = "Synth Bank Gun".to_owned();
    bank_gun.level = 20;
    save.bank_items.push(HostStoredItem::Weapon(bank_gun));
    let mut stash_relic = SaveGearRecord::default();
    stash_relic.slot_kind = SaveGearSlotKind::Relic;
    stash_relic.title = "Synth Stash Relic".to_owned();
    stash_relic.level = 15;
    save.stash_items.push(HostStoredItem::Gear(stash_relic));
    save.challenge_progress
        .push(SavedChallengeProgress::new("synth_challenge_01", 42, 2));
    save
}

fn synthetic_rich_profile() -> PlayerProfile {
    let mut profile = PlayerProfile::new();
    profile.golden_keys = 12;
    profile.badass_rank = 2_500;
    profile.badass_tokens_unspent = 9;
    profile.badass_bonuses_enabled = false;
    profile.badass_stat_bonus_tenths = [
        15, 20, 25, 30, 35, 40, 45, 50, 55, 60, 65, 70, 75, 80,
    ];
    let mut vault_weap = SaveWeaponRecord::default();
    vault_weap.title = "Synth Vault Weapon".to_owned();
    vault_weap.level = 25;
    vault_weap.mark = SaveItemMark::Favorite;
    profile
        .deposit_stash_item(HostStoredItem::Weapon(vault_weap))
        .expect("deposit stash weapon");
    profile
        .unlock_cosmetic("Synth_Head_W41")
        .expect("unlock head");
    profile
        .unlock_cosmetic("Synth_Skin_W41")
        .expect("unlock skin");
    profile
        .set_user_option("display_mode", "windowed")
        .expect("set display_mode");
    profile
        .set_user_option("audio_master_pct", "85")
        .expect("set audio_master_pct");
    profile
        .set_user_option("crosshair_scale", "100")
        .expect("set crosshair_scale");
    profile
}

fn synthetic_rich_sav_pb() -> Vec<u8> {
    let mut pb = Vec::new();
    pb_str(&mut pb, 1, "GD_Siren.Character.CharClass_Siren");
    pb_varint(&mut pb, 2, 28);
    pb_varint(&mut pb, 3, 550_000);
    pb_varint(&mut pb, 4, 4);
    pb_varint(&mut pb, 6, 32_100);
    pb_varint(&mut pb, 6, 77);
    pb_varint(&mut pb, 6, 11);
    pb_varint(&mut pb, 6, 22);
    pb_varint(&mut pb, 7, 1);

    let mut sk = Vec::new();
    pb_str(&mut sk, 1, "Synth_Siren.Phaselock");
    pb_varint(&mut sk, 2, 1);
    pb_bytes(&mut pb, 8, &sk);

    let mut res = Vec::new();
    pb_str(&mut res, 1, "Synth_Res.Ammo_Pistol");
    pb_str(&mut res, 2, "Synth_Pool.Ammo_Pistol");
    pb_fixed32_f32(&mut res, 3, 250.0);
    pb_varint(&mut res, 4, 2);
    pb_bytes(&mut pb, 13, &res);

    let mut ui = Vec::new();
    pb_str(&mut ui, 1, "SynthMaya41");
    pb_bytes(&mut pb, 19, &ui);
    pb_varint(&mut pb, 20, 41);
    pb_str(&mut pb, 23, "Sanctuary");
    pb_str(&mut pb, 24, "Sanctuary");
    pb_varint(&mut pb, 29, 4_200);
    pb
}

// -------------------------------------------------------------------------------------------------
// 1. Deterministic 600-seed Fuzz Suite (Zero Panics & Bounded Rejection)
// -------------------------------------------------------------------------------------------------

#[test]
fn w41_deterministic_fuzz_owsv_owpf_owop_and_bl2_sav_zero_panics() {
    let owsv_seed = synthetic_rich_save()
        .encode_host_session()
        .expect("encode owsv seed");
    let owpf_seed = encode_profile(&synthetic_rich_profile()).expect("encode owpf seed");
    let pb_seed = synthetic_rich_sav_pb();
    let sav_lzo_seed = encode_synthetic_sav(&pb_seed, true, false);
    let sav_raw_seed = encode_synthetic_sav(&pb_seed, false, true);

    let mut rng = Rng(0x5A41_4157_4F57_5356);

    // 600 mutated inputs per codec (2,400 total executions, including re-signed CRC/SHA1 variants
    // so the fuzzers penetrate deep into every inner decoder branch).
    for i in 0..600usize {
        // OWSV: half raw mutations (CRC check + framing), half re-signed CRC (body/section fuzzing)
        let mut owsv_mut = mutate_buffer(&owsv_seed, &mut rng);
        if i % 2 == 1 {
            resign_crc32_le(&mut owsv_mut);
        }
        let owsv_res = catch_unwind(AssertUnwindSafe(|| decode_host_session(&owsv_mut)));
        assert!(owsv_res.is_ok(), "decode_host_session panicked on seed {i}");

        // OWPF + OWOP: half raw mutations, half re-signed CRC
        let mut owpf_mut = mutate_buffer(&owpf_seed, &mut rng);
        if i % 2 == 1 {
            resign_crc32_le(&mut owpf_mut);
        }
        let owpf_strict = catch_unwind(AssertUnwindSafe(|| decode_profile(&owpf_mut)));
        assert!(owpf_strict.is_ok(), "decode_profile panicked on seed {i}");
        let owpf_mig = catch_unwind(AssertUnwindSafe(|| {
            decode_profile_with_migration(&owpf_mut)
        }));
        assert!(
            owpf_mig.is_ok(),
            "decode_profile_with_migration panicked on seed {i}"
        );

        // BL2 .sav (LZO outer and uncompressed BE WSG outer): half re-signed SHA-1
        let base_sav = if i % 2 == 0 {
            &sav_lzo_seed
        } else {
            &sav_raw_seed
        };
        let mut sav_mut = mutate_buffer(base_sav, &mut rng);
        if i % 3 == 0 {
            resign_sha1_prefix(&mut sav_mut);
        }
        let sav_res = catch_unwind(AssertUnwindSafe(|| parse_bl2_sav_bytes(&sav_mut)));
        assert!(sav_res.is_ok(), "parse_bl2_sav_bytes panicked on seed {i}");
        if let Ok(Ok(summary)) = sav_res {
            let converted = summary.to_player_save_game();
            assert!(
                converted.validate().is_ok(),
                "fuzz-accepted .sav summary must convert to a valid PlayerSaveGame (seed {i})"
            );
        }
    }

    // Pure random short buffers (0..=96 bytes) across all codecs.
    for len in 0..=96usize {
        let mut noise = Vec::with_capacity(len);
        for _ in 0..len {
            noise.push(rng.next_u8());
        }
        assert!(decode_host_session(&noise).is_err());
        assert!(decode_profile(&noise).is_err());
        assert!(decode_profile_with_migration(&noise).is_err());
        assert!(parse_bl2_sav_bytes(&noise).is_err());
    }
}

// -------------------------------------------------------------------------------------------------
// 2. OWSV / OWHD v1 (10-stat) -> v2 (14-stat) Migration Fidelity & Bounds
// -------------------------------------------------------------------------------------------------

#[test]
fn w41_owhd_v1_to_v2_migration_preserves_details_and_sanitizes_floats() {
    let mut base = synthetic_rich_save();
    let saved_weapon_detail = base.weapons[0].detail.take();
    let saved_gear_detail = base.gear[0].detail.take();
    base.world.backpack_sdu_level = 0;
    base.world.bank_sdu_level = 0;
    base.world.badass_bonuses_enabled = true;
    base.world.badass_stat_bonuses_pct = [0.0; BADASS_STAT_COUNT];
    base.bank_items.clear();
    base.stash_items.clear();
    base.challenge_progress.clear();
    base.campaign = CampaignSaveState::default();

    let base_bytes = base.encode_host_session().expect("encode base v1");
    let base_payload = &base_bytes[8..base_bytes.len() - 4];

    // Hand-encode legacy OWHD v1 with 10 stats including NaN, -Inf, negative, and valid stats.
    let mut owhd_v1 = Vec::new();
    owhd_v1.push(4); // backpack_sdu_level
    owhd_v1.push(3); // bank_sdu_level
    owhd_v1.push(0); // badass_bonuses_enabled = false
    let v1_stats: [f32; LEGACY_BADASS_STAT_COUNT] = [
        1.25,
        f32::NAN,
        2.5,
        -4.0,
        f32::INFINITY,
        f32::NEG_INFINITY,
        3.75,
        -0.0,
        6.0,
        8.5,
    ];
    for &s in &v1_stats {
        write_f32_bits(&mut owhd_v1, s);
    }
    write_u32(&mut owhd_v1, base.weapons.len() as u32);
    for _ in &base.weapons {
        owhd_v1.push(0);
    }
    write_u32(&mut owhd_v1, base.gear.len() as u32);
    for _ in &base.gear {
        owhd_v1.push(0);
    }

    let mut payload = base_payload.to_vec();
    payload.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
    write_u32(&mut payload, LEGACY_HOST_DETAIL_SECTION_VERSION);
    write_u32(&mut payload, owhd_v1.len() as u32);
    payload.extend_from_slice(&owhd_v1);

    let framed = frame_owsv(&payload);
    let mut migrated = decode_host_session(&framed).expect("decode legacy OWHD v1");

    assert_eq!(migrated.world.backpack_sdu_level, 4);
    assert_eq!(migrated.world.bank_sdu_level, 3);
    assert!(!migrated.world.badass_bonuses_enabled);
    assert_eq!(
        migrated.world.badass_stat_bonuses_pct,
        [
            1.25, 0.0, 2.5, 0.0, 0.0, 0.0, 3.75, 0.0, 6.0, 8.5, 0.0, 0.0, 0.0, 0.0
        ]
    );
    // Ensure -0.0 was canonicalized to +0.0 bits.
    assert_eq!(migrated.world.badass_stat_bonuses_pct[7].to_bits(), 0);

    // Attach weapon/gear details + set the 4 new stat slots, re-encode as OWHD v2, and confirm
    // wire version upgraded to 2 and round-trips cleanly.
    migrated.weapons[0].detail = saved_weapon_detail;
    migrated.gear[0].detail = saved_gear_detail;
    migrated.world.badass_stat_bonuses_pct[10] = 1.75;
    migrated.world.badass_stat_bonuses_pct[11] = 2.25;
    migrated.world.badass_stat_bonuses_pct[12] = 3.25;
    migrated.world.badass_stat_bonuses_pct[13] = 4.25;

    let v2_bytes = migrated.encode_host_session().expect("re-encode as v2");
    let magic_pos = v2_bytes
        .windows(HOST_DETAIL_SECTION_MAGIC.len())
        .position(|w| w == HOST_DETAIL_SECTION_MAGIC)
        .expect("OWHD section present");
    let wire_ver = u32::from_le_bytes([
        v2_bytes[magic_pos + 4],
        v2_bytes[magic_pos + 5],
        v2_bytes[magic_pos + 6],
        v2_bytes[magic_pos + 7],
    ]);
    assert_eq!(wire_ver, HOST_DETAIL_SECTION_VERSION);

    let redecoded = decode_host_session(&v2_bytes).expect("decode upgraded v2");
    assert_eq!(redecoded, migrated);

    // Duplicate OWBK / OWCH sections must be rejected cleanly with TrailingBytes.
    let mut rich_dup = base_payload.to_vec();
    rich_dup.extend_from_slice(&BANK_SECTION_MAGIC);
    write_u32(&mut rich_dup, BANK_SECTION_VERSION);
    write_u32(&mut rich_dup, 8);
    write_u32(&mut rich_dup, 0);
    write_u32(&mut rich_dup, 0);
    rich_dup.extend_from_slice(&BANK_SECTION_MAGIC);
    write_u32(&mut rich_dup, BANK_SECTION_VERSION);
    write_u32(&mut rich_dup, 8);
    write_u32(&mut rich_dup, 0);
    write_u32(&mut rich_dup, 0);
    assert!(matches!(
        decode_host_session(&frame_owsv(&rich_dup)),
        Err(SaveError::TrailingBytes { .. })
    ));

    let mut ch_dup = base_payload.to_vec();
    ch_dup.extend_from_slice(&CHALLENGE_SECTION_MAGIC);
    write_u32(&mut ch_dup, CHALLENGE_SECTION_VERSION);
    write_u32(&mut ch_dup, 4);
    write_u32(&mut ch_dup, 0);
    ch_dup.extend_from_slice(&CHALLENGE_SECTION_MAGIC);
    write_u32(&mut ch_dup, CHALLENGE_SECTION_VERSION);
    write_u32(&mut ch_dup, 4);
    write_u32(&mut ch_dup, 0);
    assert!(matches!(
        decode_host_session(&frame_owsv(&ch_dup)),
        Err(SaveError::TrailingBytes { .. })
    ));

    // Oversized in-memory teleporters vector normalizes safely to MAX_TELEPORTERS.
    let mut big_tp = PlayerSaveGame::new(1);
    big_tp.world.visited_teleporters = (0..5_000).map(|n| format!("Synth_Station_{n}")).collect();
    big_tp.normalize_for_load();
    assert_eq!(big_tp.world.visited_teleporters.len(), MAX_TELEPORTERS);
    assert!(big_tp.validate().is_ok());

    // Oversized OWSV payload (> MAX_SESSION_BYTES) is rejected before allocation.
    let huge = vec![0u8; MAX_SESSION_BYTES + 1];
    assert!(matches!(
        decode_host_session(&huge),
        Err(SaveError::PayloadTooLarge { .. })
    ));
}

// -------------------------------------------------------------------------------------------------
// 3. OWPF / OWOP User Options, Duplicate-Key Rejection, v0 Migration & Atomic .bak Recovery
// -------------------------------------------------------------------------------------------------

#[test]
fn w41_profile_owop_bounds_duplicate_key_rejection_and_v0_migration() {
    let profile = synthetic_rich_profile();
    let encoded = encode_profile(&profile).expect("encode rich profile");
    let (decoded, report) = decode_profile_with_migration(&encoded).expect("decode with report");
    assert_eq!(decoded, profile);
    assert_eq!(report.source_version, PROFILE_VERSION);
    assert!(!report.migrated);
    assert!(report.had_options_section);
    assert_eq!(report.options_count, 3);

    // Build a bare OWPF v0 payload (no OWOP section).
    let mut core_payload = Vec::new();
    core_payload.extend_from_slice(&42u16.to_le_bytes());
    write_u64(&mut core_payload, 9_999);
    write_u32(&mut core_payload, 17);
    core_payload.push(1);
    for i in 0..14u32 {
        write_u32(&mut core_payload, i * 5);
    }
    write_u32(&mut core_payload, 0); // secret_stash count
    write_u32(&mut core_payload, 1); // unlocked_cosmetics count
    write_str(&mut core_payload, "Synth_Legacy_Head");

    let v0_bytes = frame_owpf(0, &core_payload);
    // Strict decode rejects v0.
    assert!(matches!(
        decode_profile(&v0_bytes),
        Err(SaveError::UnsupportedSchemaVersion {
            found: 0,
            expected: PROFILE_VERSION
        })
    ));
    // Migrating decode upgrades v0 -> v1 cleanly.
    let (migrated_v0, mig_report) =
        decode_profile_with_migration(&v0_bytes).expect("migrate v0 profile");
    assert_eq!(migrated_v0.schema_version, PROFILE_VERSION);
    assert_eq!(migrated_v0.golden_keys, 42);
    assert_eq!(migrated_v0.badass_rank, 9_999);
    assert_eq!(migrated_v0.badass_tokens_unspent, 17);
    assert_eq!(migrated_v0.unlocked_cosmetics, vec!["Synth_Legacy_Head"]);
    assert!(migrated_v0.user_options.is_empty());
    assert!(mig_report.migrated);
    assert!(!mig_report.had_options_section);
    assert_eq!(mig_report.source_version, 0);

    // v0 payload with trailing OWOP bytes must be rejected with TrailingBytes.
    let mut v0_with_owop = core_payload.clone();
    v0_with_owop.extend_from_slice(&PROFILE_OPTIONS_SECTION_MAGIC);
    write_u32(&mut v0_with_owop, PROFILE_OPTIONS_SECTION_VERSION);
    write_u32(&mut v0_with_owop, 0);
    assert!(matches!(
        decode_profile_with_migration(&frame_owpf(0, &v0_with_owop)),
        Err(SaveError::TrailingBytes { .. })
    ));

    // OWPF v1 with duplicate OWOP key must be rejected instead of silently overwriting.
    let mut dup_key_payload = core_payload.clone();
    dup_key_payload.extend_from_slice(&PROFILE_OPTIONS_SECTION_MAGIC);
    write_u32(&mut dup_key_payload, PROFILE_OPTIONS_SECTION_VERSION);
    write_u32(&mut dup_key_payload, 2);
    write_str(&mut dup_key_payload, "fov_deg");
    write_str(&mut dup_key_payload, "90");
    write_str(&mut dup_key_payload, "fov_deg");
    write_str(&mut dup_key_payload, "110");
    assert!(matches!(
        decode_profile(&frame_owpf(PROFILE_VERSION, &dup_key_payload)),
        Err(SaveError::InvalidTag {
            field: "profile.user_options[].key",
            value: 1
        })
    ));

    // OWPF v1 with unsupported OWOP version must be rejected.
    let mut bad_opt_ver = core_payload.clone();
    bad_opt_ver.extend_from_slice(&PROFILE_OPTIONS_SECTION_MAGIC);
    write_u32(&mut bad_opt_ver, 99);
    write_u32(&mut bad_opt_ver, 0);
    assert!(matches!(
        decode_profile(&frame_owpf(PROFILE_VERSION, &bad_opt_ver)),
        Err(SaveError::UnsupportedSchemaVersion {
            found: 99,
            expected: PROFILE_OPTIONS_SECTION_VERSION
        })
    ));

    // OWPF v1 with duplicate OWOP section must be rejected with TrailingBytes.
    let mut dup_owop = core_payload.clone();
    for _ in 0..2 {
        dup_owop.extend_from_slice(&PROFILE_OPTIONS_SECTION_MAGIC);
        write_u32(&mut dup_owop, PROFILE_OPTIONS_SECTION_VERSION);
        write_u32(&mut dup_owop, 0);
    }
    assert!(matches!(
        decode_profile(&frame_owpf(PROFILE_VERSION, &dup_owop)),
        Err(SaveError::TrailingBytes { .. })
    ));

    // OWOP entry cap, key length cap, value length cap, and golden key cap checks.
    let mut cap_profile = PlayerProfile::new();
    for i in 0..MAX_PROFILE_OPTION_ENTRIES {
        assert!(
            cap_profile
                .set_user_option(&format!("k_{i}"), "ok")
                .expect("insert option within cap")
        );
    }
    assert!(matches!(
        cap_profile.set_user_option("k_overflow", "nope"),
        Err(SaveError::CollectionTooLarge {
            field: "profile.user_options",
            ..
        })
    ));
    // Updating an existing key at full capacity still succeeds.
    assert!(
        cap_profile
            .set_user_option("k_0", "updated")
            .expect("update existing key at cap")
    );
    assert!(matches!(
        cap_profile.set_user_option(&"x".repeat(MAX_PROFILE_OPTION_KEY_LEN + 1), "v"),
        Err(SaveError::StringTooLong {
            field: "profile.user_options[].key",
            ..
        })
    ));
    assert!(matches!(
        cap_profile.set_user_option("k_0", &"v".repeat(MAX_PROFILE_OPTION_VAL_LEN + 1)),
        Err(SaveError::StringTooLong {
            field: "profile.user_options[].value",
            ..
        })
    ));
    cap_profile.golden_keys = MAX_GOLDEN_KEYS + 1;
    assert!(matches!(
        cap_profile.validate(),
        Err(SaveError::CollectionTooLarge {
            field: "profile.golden_keys",
            ..
        })
    ));

    // Oversized OWPF payload (> MAX_PROFILE_BYTES) rejected immediately.
    let huge = vec![0u8; MAX_PROFILE_BYTES + 1];
    assert!(matches!(
        decode_profile(&huge),
        Err(SaveError::PayloadTooLarge { .. })
    ));
}

#[test]
fn w41_atomic_backup_recovery_for_corrupted_primary_profile_and_session() {
    let dir = temp_test_dir("bak_recovery");
    fs::create_dir_all(&dir).expect("create temp dir");

    // 1. Profile atomic write -> update (rotates clean .bak) -> corrupt primary -> recover .bak.
    let profile_path = dir.join("profile.owpf");
    let mut p1 = synthetic_rich_profile();
    p1.golden_keys = 5;
    write_profile_file(&profile_path, &p1).expect("write initial profile");

    let mut p2 = p1.clone();
    p2.golden_keys = 9;
    p2.set_user_option("subtitle_enabled", "1")
        .expect("set option");
    write_profile_file(&profile_path, &p2).expect("write updated profile");

    // Corrupt primary with truncated garbage.
    fs::write(&profile_path, b"CORRUPT").expect("corrupt primary profile");
    let (recovered_p, recovery_p) =
        read_profile_file_with_backup_fallback(&profile_path).expect("recover profile from bak");
    assert_eq!(recovery_p, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered_p, p1);

    // Writing a new clean profile over the corrupted primary MUST NOT overwrite the good .bak!
    let mut p3 = p2.clone();
    p3.golden_keys = 14;
    write_profile_file(&profile_path, &p3).expect("overwrite corrupt primary");
    let (bak_after_write, _) =
        read_profile_file_with_backup_fallback(&backup_path(&profile_path))
            .expect("bak must stay clean p1");
    assert_eq!(bak_after_write, p1);
    let (primary_after_write, recovery_after) =
        read_profile_file_with_backup_fallback(&profile_path).expect("read new primary");
    assert_eq!(recovery_after, LoadRecovery::Primary);
    assert_eq!(primary_after_write, p3);

    // 2. Session atomic write -> update (rotates clean .bak) -> corrupt primary -> recover .bak.
    let save_path = dir.join("slot_09.owsv");
    let mut s1 = synthetic_rich_save();
    s1.wallet.money = 1_111;
    write_host_session_file(&save_path, &s1).expect("write initial save");

    let mut s2 = s1.clone();
    s2.wallet.money = 2_222;
    write_host_session_file(&save_path, &s2).expect("write updated save");

    // Flip a byte in primary save to trigger CRC mismatch.
    let mut raw_save = fs::read(&save_path).expect("read primary save");
    let mid = raw_save.len() / 2;
    raw_save[mid] ^= 0x5A;
    fs::write(&save_path, &raw_save).expect("write corrupted primary save");

    let (recovered_s, recovery_s) =
        read_host_session_file_with_backup_fallback(&save_path).expect("recover save from bak");
    assert_eq!(recovery_s, LoadRecovery::RecoveredFromBackup);
    assert_eq!(recovered_s, s1);

    // Missing both primary and backup fails cleanly.
    let missing_path = dir.join("nonexistent.owpf");
    assert!(read_profile_file_with_backup_fallback(&missing_path).is_err());

    let _ = fs::remove_dir_all(&dir);
}

// -------------------------------------------------------------------------------------------------
// 4. Synthetic BL2 `.sav` Edge Cases
// -------------------------------------------------------------------------------------------------

#[test]
fn w41_bl2_sav_edge_cases_utf8_bounds_duplicates_and_headers() {
    // 1. Zero-length and short headers.
    for len in [0usize, 1, 10, 19, 20, 23] {
        let buf = vec![0u8; len];
        assert!(matches!(
            parse_bl2_sav_bytes(&buf),
            Err(SavImportError::UnexpectedEof { .. }) | Err(SavImportError::DigestMismatch { .. })
        ));
    }

    // 2. Truncated LZO header (valid SHA-1, only 2 bytes after SHA-1).
    let short_body = [0x00u8, 0x10];
    let mut trunc_lzo = sha1(&short_body).to_vec();
    trunc_lzo.extend_from_slice(&short_body);
    assert!(matches!(
        parse_bl2_sav_bytes(&trunc_lzo),
        Err(SavImportError::UnexpectedEof { .. })
    ));

    // 3. Oversized LZO uncompressed size (MAX + 1).
    let mut big_lzo = (MAX_SAV_DECOMPRESSED_BYTES as u32 + 1)
        .to_be_bytes()
        .to_vec();
    big_lzo.extend_from_slice(&[0x11, 0x00, 0x00]);
    let mut big_sav = sha1(&big_lzo).to_vec();
    big_sav.extend_from_slice(&big_lzo);
    assert!(matches!(
        parse_bl2_sav_bytes(&big_sav),
        Err(SavImportError::PayloadTooLarge { .. })
    ));

    // 4. Invalid UTF-8 in nested protobuf text fields must fail with InvalidUtf8.
    let bad_utf8: &[u8] = &[0xFF, 0xFE, 0x80];
    let mut bad_skill = Vec::new();
    let mut sk_sub = Vec::new();
    pb_bytes(&mut sk_sub, 1, bad_utf8);
    pb_bytes(&mut bad_skill, 8, &sk_sub);
    assert!(matches!(
        parse_bl2_sav_bytes(&encode_synthetic_sav(&bad_skill, false, false)),
        Err(SavImportError::InvalidUtf8 {
            field: "skill_data.skill_path"
        })
    ));

    let mut bad_res = Vec::new();
    let mut res_sub = Vec::new();
    pb_bytes(&mut res_sub, 2, bad_utf8);
    pb_bytes(&mut bad_res, 13, &res_sub);
    assert!(matches!(
        parse_bl2_sav_bytes(&encode_synthetic_sav(&bad_res, false, false)),
        Err(SavImportError::InvalidUtf8 {
            field: "resource_data.pool"
        })
    ));

    let mut bad_mission = Vec::new();
    let mut m_sub = Vec::new();
    pb_bytes(&mut m_sub, 1, bad_utf8);
    let mut pt_sub = Vec::new();
    pb_bytes(&mut pt_sub, 3, &m_sub);
    pb_bytes(&mut bad_mission, 18, &pt_sub);
    assert!(matches!(
        parse_bl2_sav_bytes(&encode_synthetic_sav(&bad_mission, false, false)),
        Err(SavImportError::InvalidUtf8 {
            field: "mission_data.mission_name"
        })
    ));

    let mut bad_name = Vec::new();
    let mut ui_sub = Vec::new();
    pb_bytes(&mut ui_sub, 1, bad_utf8);
    pb_bytes(&mut bad_name, 19, &ui_sub);
    assert!(matches!(
        parse_bl2_sav_bytes(&encode_synthetic_sav(&bad_name, false, false)),
        Err(SavImportError::InvalidUtf8 {
            field: "ui_preferences.character_name"
        })
    ));

    // 5. Extreme levels, XP, money, Eridium, skill grades, NaN/Inf ammo, and duplicate entries.
    let mut extreme = Vec::new();
    pb_str(&mut extreme, 1, &"S".repeat(MAX_STR_LEN + 100));
    pb_varint(&mut extreme, 2, 999); // level -> clamps to MAX_LEVEL (80)
    pb_varint(&mut extreme, 3, (-123i64) as u64); // negative XP -> clamps to 0
    // currency_on_hand: [neg money, huge eridium, valid seraph, neg torgue]
    pb_varint(&mut extreme, 6, (-50i64) as u64);
    pb_varint(&mut extreme, 6, u64::from(u32::MAX) + 500);
    pb_varint(&mut extreme, 6, 42);
    pb_varint(&mut extreme, 6, (-1i64) as u64);
    // Overflow skills past MAX_SKILLS with out-of-range grades (negative and > 255)
    for i in 0..(MAX_SKILLS + 20) {
        let mut sk = Vec::new();
        pb_str(&mut sk, 1, &format!("Synth.Skill.{i}"));
        let grade = if i % 2 == 0 {
            (-10i64) as u64
        } else {
            999u64
        };
        pb_varint(&mut sk, 2, grade);
        pb_bytes(&mut extreme, 8, &sk);
    }
    // Resource entries with NaN, +Inf, -Inf, negative
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -9.5] {
        let mut r = Vec::new();
        pb_str(&mut r, 2, "Synth.AmmoPool");
        pb_fixed32_f32(&mut r, 3, bad);
        pb_varint(&mut r, 4, 999); // sdu > 255 -> clamps to 255
        pb_bytes(&mut extreme, 13, &r);
    }
    // Duplicate mission entries matching active_mission (only first remains active_tracked).
    let mut pt = Vec::new();
    pb_varint(&mut pt, 1, 0);
    pb_str(&mut pt, 2, "Synth.DupMission");
    for _ in 0..3 {
        let mut m = Vec::new();
        pb_str(&mut m, 1, "Synth.DupMission");
        pb_varint(&mut m, 2, 1);
        pb_bytes(&mut pt, 3, &m);
    }
    pb_bytes(&mut extreme, 18, &pt);
    // Duplicate visited teleporters (mixed case)
    pb_str(&mut extreme, 23, "Sanctuary");
    pb_str(&mut extreme, 23, "sanctuary");
    pb_str(&mut extreme, 23, "SANCTUARY");
    pb_str(&mut extreme, 24, "Sanctuary");

    let summary =
        parse_bl2_sav_bytes(&encode_synthetic_sav(&extreme, true, true)).expect("parse extreme");
    assert_eq!(summary.character_class, CharacterClass::Unknown);
    assert_eq!(summary.exp_level, MAX_LEVEL);
    assert_eq!(summary.exp_points, 0);
    assert_eq!(summary.money, 0);
    assert_eq!(summary.eridium, u32::MAX);
    assert_eq!(summary.seraph_crystals, 42);
    assert_eq!(summary.torgue_tokens, 0);
    assert_eq!(summary.skill_data.len(), MAX_SKILLS);
    assert_eq!(summary.visited_teleporters, vec!["Sanctuary"]);

    let save = summary.to_player_save_game();
    save.validate().expect("converted extreme save validates");
    assert_eq!(save.character.character_class.len(), MAX_STR_LEN);
    assert!(save.character.level >= MIN_LEVEL && save.character.level <= MAX_LEVEL);
    assert_eq!(save.skills.len(), MAX_SKILLS);
    assert_eq!(save.skills[0].grade, 0);
    assert_eq!(save.skills[1].grade, u8::MAX);
    for pool in &save.ammo_pools {
        assert_eq!(pool.current, 0);
        assert_eq!(pool.sdu_level, u8::MAX);
    }
    assert_eq!(
        save.missions.iter().filter(|m| m.active_tracked).count(),
        1,
        "only one duplicate mission entry may remain tracked"
    );
}
