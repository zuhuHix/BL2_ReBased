//! Wave E Lane WE-11 (Flaw #50b): Automated Full `.sav` / `OWSV` Save-Reload Roundtrip,
//! Legacy Compatibility & Corruption-Rejection Integration Test Suite.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Verification & Clean-Room Boundaries (`AGENTS.md` rules 1, 7, 9)
//!
//! - **Synthetic fixtures only**: 100% programmatically constructed in-memory and isolated
//!   temporary-directory fixtures with invented item titles, paths, and stats. Zero game-derived
//!   payloads or player saves are read, written, or embedded.
//! - **Always-run**: Zero `#[ignore]` tests and zero dependency on an installed Borderlands 2 copy.
//! - **Format verification status (`UNVERIFIED`)**:
//!   - `OWSV` v1 (`ow_save::model`) and optional additive `OWCM` `[campaign]` KV extension
//!     (`ow_save::campaign`) are OpenWillow host stand-in formats (`UNVERIFIED` against live
//!     `Borderlands2.exe`).
//!   - `ow_save::bl2_sav` container framing (SHA-1, LZO1X, `WSG` v2 header + IEEE CRC-32 +
//!     binary Huffman stream) follows the public container layout, while all `WillowTwoPlayerSaveGame`
//!     protobuf field-number mappings remain `UNVERIFIED` against live `Borderlands2.exe`.
//! - **Host verification note**: Passing this suite proves OpenWillow codec, slot persistence,
//!   corruption-guard, and `PlayWorld` save/reload invariants, not real-game save parity.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::cmp::Reverse;
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{Mover, MovementParams};
use ow_host::pause_movie::{FrontEndMenuAction, VaultHunterClass};
use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
use ow_host::sanctuary_slice::{
    SANCTUARY_FIRE_MISSION_PATH, SanctuaryFireMissionStage, SanctuaryFireMissionState,
};
use ow_host::sim::Simulation;
use ow_host::weapon::WeaponStats;
use ow_save::bl2_sav::{
    CharacterClass, MAX_HUFFMAN_DEPTH, MAX_SAV_DECOMPRESSED_BYTES, SavImportError, WSG_MAGIC,
    WSG_VERSION, discover_bl2_saves_in_dir, import_bl2_sav_file, parse_bl2_sav_bytes, sha1,
};
use ow_save::campaign::{
    CAMPAIGN_KV_VERSION, CampaignChapter, CampaignCodecError, CampaignSaveState,
    FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED, FLAG_CLAPTRAP_EYE_RETURNED,
    FLAG_FIRST_GUN_LOOTED, FLAG_HUD_BOOTED, FLAG_KNUCKLE_DRAGGER_DEFEATED,
    FLAG_LIARS_BERG_POWER_ON, FLAG_SANCTUARY_POWER_CORE_INSTALLED, MAX_CAMPAIGN_KV_BYTES,
    MissionSaveStatus, decode_campaign_kv, encode_campaign_kv,
};
use ow_save::model::{
    CAMPAIGN_SECTION_MAGIC, HOST_SESSION_MAGIC, HOST_SESSION_VERSION, LoadStage, MAX_AMMO_POOLS,
    MAX_GEAR, MAX_LEVEL, MAX_MISSIONS, MAX_PARTS_PER_ITEM, MAX_SESSION_BYTES, MAX_SKILLS,
    MAX_STR_LEN, MAX_TELEPORTERS, MAX_WEAPON_SLOTS, MAX_WEAPONS, MIN_LEVEL, PlayerSaveGame,
    SaveAmmoPool, SaveError, SaveGearRecord, SaveGearSlotKind, SaveItemMark, SaveMissionRecord,
    SaveMissionStatus, SaveSkillAllocation, SaveTriggerKind, SaveWeaponRecord, crc32_ieee,
    decode_host_session, read_host_session_file, write_host_session_file,
};

const FRAME_60: Duration = Duration::from_micros(16_667);
const OWSV_HEADER_LEN: usize = 8;
const OWSV_TRAILER_LEN: usize = 4;

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII temporary directory guard isolating each test on disk and always cleaning up on drop.
struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ow_we11_save_roundtrip_{}_{}_{}",
            label,
            std::process::id(),
            seq
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create isolated test temp directory");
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
// Synthetic Builders (PlayerSaveGame, OWSV wire framing, PlayWorld, and synthetic BL2 `.sav` WSG)
// =================================================================================================

fn synth_chapter_for_level(level: u32) -> CampaignChapter {
    match level {
        0..=4 => CampaignChapter::WindshearWaste,
        5..=14 => CampaignChapter::SouthernShelf,
        15..=30 => CampaignChapter::ThreeHornsDivide,
        31..=55 => CampaignChapter::Sanctuary,
        _ => CampaignChapter::OpenWorld,
    }
}

/// Builds a rich, fully populated synthetic `PlayerSaveGame` covering every struct field for the
/// given Vault Hunter class, level tier, and slot ID (`AGENTS.md` rule 9).
fn build_synthetic_save(
    slot_id: u32,
    class: VaultHunterClass,
    level: u32,
    include_campaign: bool,
) -> PlayerSaveGame {
    let preview = class.podium_preview();
    let class_tag = preview.class_title;
    let level_clamped = level.clamp(MIN_LEVEL, MAX_LEVEL);

    let mut save = PlayerSaveGame::new(slot_id);
    save.schema_version = HOST_SESSION_VERSION;

    // Character identity
    save.character.character_class = class.character_class_path().to_owned();
    save.character.character_name = format!("Synth_{}_{}", preview.display_name, level_clamped);
    save.character.level = level_clamped;
    save.character.experience = i64::from(level_clamped) * i64::from(level_clamped) * 185;
    save.character.skill_points_unspent = level_clamped.saturating_sub(4) % 7;
    save.character.head_customization = format!("Synth_Head_{class_tag}_01");
    save.character.skin_customization = format!("Synth_Skin_{class_tag}_02");

    // Wallet
    save.wallet.money = 1_250 * level_clamped + slot_id * 73;
    save.wallet.eridium = (level_clamped * 3 + slot_id) % 500;
    save.wallet.seraph_crystals = if level_clamped >= 50 { 120 + slot_id } else { 0 };
    save.wallet.torgue_tokens = (level_clamped * 5) % 999;

    // All 6 canonical PlayWorld ammo pools
    let sdu = (level_clamped / 12).min(7) as u8;
    save.ammo_pools = vec![
        SaveAmmoPool::new("Pistol", 140 + level_clamped * 2, 200 + level_clamped * 4, sdu),
        SaveAmmoPool::new("SMG", 220 + level_clamped * 3, 360 + level_clamped * 5, sdu),
        SaveAmmoPool::new("AssaultRifle", 180 + level_clamped * 2, 280 + level_clamped * 4, sdu),
        SaveAmmoPool::new("Shotgun", 42 + level_clamped, 80 + level_clamped * 2, sdu),
        SaveAmmoPool::new("SniperRifle", 36 + level_clamped, 72 + level_clamped * 2, sdu),
        SaveAmmoPool::new("Launcher", 8 + (level_clamped / 10), 18 + (level_clamped / 5), sdu),
    ];

    // Skill allocations spanning action skill + all 3 class trees
    let mut skills = vec![SaveSkillAllocation::new(
        format!("Synth_Skills.{class_tag}.ActionSkill"),
        if level_clamped >= 5 { 1 } else { 0 },
    )];
    for (tree_idx, tree_name) in preview.skill_trees.iter().enumerate() {
        let grade = ((level_clamped as usize + tree_idx) % 5 + 1) as u8;
        skills.push(SaveSkillAllocation::new(
            format!("Synth_Skills.{class_tag}.{tree_name}.Tier1_NodeA"),
            grade,
        ));
        if level_clamped >= 15 {
            skills.push(SaveSkillAllocation::new(
                format!("Synth_Skills.{class_tag}.{tree_name}.Tier3_NodeB"),
                grade.min(5),
            ));
        }
    }
    save.skills = skills;

    // Weapons: 4 equipped quick-slots (0..=3) + 2 backpack items (None), covering all marks
    let weapon_specs: [(Option<u8>, u8, &str, &str, SaveItemMark, usize); 6] = [
        (Some(0), 0, "Pistol", "Blue", SaveItemMark::Favorite, 3),
        (Some(1), 1, "SMG", "Purple", SaveItemMark::None, 2),
        (Some(2), 2, "AssaultRifle", "Orange", SaveItemMark::Favorite, 4),
        (Some(3), 3, "Shotgun", "Green", SaveItemMark::None, 1),
        (None, 4, "SniperRifle", "White", SaveItemMark::Junk, 0),
        (None, 5, "Launcher", "Purple", SaveItemMark::None, 2),
    ];
    for (idx, (eq_slot, family, kind, rarity, mark, part_count)) in
        weapon_specs.into_iter().enumerate()
    {
        let mut w = SaveWeaponRecord::default();
        w.balance_path = format!("Synth_Weap.Balance.{kind}_{idx:02}");
        w.definition_path = format!("Synth_Weap.Def.{kind}_{idx:02}");
        w.manufacturer = format!("SynthMfg_{idx}");
        w.title = format!("Synthetic {class_tag} {kind} Mk{}", idx + 1);
        w.weapon_family = family;
        w.level = level_clamped;
        w.rarity_name = rarity.to_owned();
        w.monetary_value = (level_clamped as i32) * 140 + (idx as i32) * 55;
        w.part_paths = (0..part_count)
            .map(|p| format!("Synth_Part.{kind}_Slot{p}"))
            .collect();
        w.equipped_slot = eq_slot;
        w.mark = mark;
        save.weapons.push(w);
    }

    // Gear: all 4 slot kinds equipped + 2 unequipped backpack spares
    let gear_specs: [(SaveGearSlotKind, bool, &str, SaveItemMark); 6] = [
        (SaveGearSlotKind::Shield, true, "Blue", SaveItemMark::Favorite),
        (SaveGearSlotKind::GrenadeMod, true, "Purple", SaveItemMark::None),
        (SaveGearSlotKind::ClassMod, true, "Orange", SaveItemMark::Favorite),
        (SaveGearSlotKind::Relic, true, "Blue", SaveItemMark::None),
        (SaveGearSlotKind::Shield, false, "Green", SaveItemMark::Junk),
        (SaveGearSlotKind::Relic, false, "White", SaveItemMark::None),
    ];
    for (idx, (slot_kind, equipped, rarity, mark)) in gear_specs.into_iter().enumerate() {
        let mut g = SaveGearRecord::default();
        g.slot_kind = slot_kind;
        g.balance_path = format!("Synth_Gear.Balance.{slot_kind:?}_{idx:02}");
        g.definition_path = format!("Synth_Gear.Def.{slot_kind:?}_{idx:02}");
        g.manufacturer = format!("SynthGearMfg_{idx}");
        g.title = format!("Synthetic {class_tag} {slot_kind:?} #{idx}");
        g.level = level_clamped;
        g.rarity_name = rarity.to_owned();
        g.monetary_value = (level_clamped as i32) * 110 + (idx as i32) * 35;
        g.part_paths = vec![
            format!("Synth_GearPart.{slot_kind:?}_Body"),
            format!("Synth_GearPart.{slot_kind:?}_Core"),
        ];
        g.equipped = equipped;
        g.mark = mark;
        save.gear.push(g);
    }

    // Missions: all 4 SaveMissionStatus variants, single active_tracked
    let mut m_complete = SaveMissionRecord::default();
    m_complete.mission_path = "Synth_Missions.Opening_01".to_owned();
    m_complete.status = SaveMissionStatus::Complete;
    m_complete.objective_progress = vec![1, 1];
    m_complete.active_tracked = false;

    let mut m_fire = SaveMissionRecord::default();
    m_fire.mission_path = SANCTUARY_FIRE_MISSION_PATH.to_owned();
    m_fire.status = if level_clamped >= 50 {
        SaveMissionStatus::Complete
    } else if level_clamped >= 15 {
        SaveMissionStatus::ReadyToTurnIn
    } else {
        SaveMissionStatus::Active
    };
    m_fire.objective_progress = if level_clamped >= 15 {
        vec![1, 1]
    } else {
        vec![1, 0]
    };
    m_fire.active_tracked = true;

    let mut m_turnin = SaveMissionRecord::default();
    m_turnin.mission_path = "Synth_Missions.SideQuest_03".to_owned();
    m_turnin.status = SaveMissionStatus::ReadyToTurnIn;
    m_turnin.objective_progress = vec![4, 4, 1];
    m_turnin.active_tracked = false;

    let mut m_future = SaveMissionRecord::default();
    m_future.mission_path = "Synth_Missions.Endgame_04".to_owned();
    m_future.status = SaveMissionStatus::NotStarted;
    m_future.objective_progress = Vec::new();
    m_future.active_tracked = false;

    save.missions = vec![m_complete, m_fire, m_turnin, m_future];

    // World state
    let playthrough_index = match level_clamped {
        0..=30 => 0,
        31..=50 => 1,
        _ => 2,
    };
    save.world.last_map_name = "Sanctuary_P".to_owned();
    save.world.last_travel_station = "Synth_Station_Sanctuary".to_owned();
    save.world.visited_teleporters = vec![
        "Synth_Station_Glacial".to_owned(),
        "Synth_Station_SouthernShelf".to_owned(),
        "Synth_Station_Sanctuary".to_owned(),
    ];
    save.world.playthrough_index = playthrough_index;
    save.world.backpack_capacity = (12 + (level_clamped / 5) * 3).min(39);
    save.world.active_weapon_slot = (slot_id % u32::from(MAX_WEAPON_SLOTS)) as u8;
    save.world.play_time_seconds = f64::from(level_clamped) * 412.25 + f64::from(slot_id) * 0.5;
    save.world.badass_rank = level_clamped * 65 + slot_id * 11;
    save.world.badass_tokens = level_clamped / 4;

    // Optional additive OWCM campaign state
    if include_campaign {
        let mut camp = CampaignSaveState::new_game_opening();
        camp.new_game_intro_completed = level_clamped > 1;
        camp.mark_story_flag(FLAG_HUD_BOOTED);
        camp.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
        if level_clamped >= 15 {
            camp.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
            camp.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
            camp.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
            camp.record_boss_intro_shown("knuckle_dragger");
            camp.record_boss_defeated("knuckle_dragger");
            camp.advance_mission_objective("my_first_gun", "open_cabinet", 1, 1);
            camp.complete_mission("my_first_gun");
            camp.start_mission("best_minion_ever", true);
            camp.advance_mission_objective("best_minion_ever", "reach_ship", 2, 3);
        }
        if level_clamped >= 50 {
            camp.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
            camp.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
            camp.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);
            camp.record_boss_intro_shown("captain_flynt");
            camp.record_boss_defeated("captain_flynt");
            camp.mark_mission_ready_to_turn_in("best_minion_ever");
            camp.complete_mission("best_minion_ever");
            camp.start_mission("road_to_sanctuary", true);
            camp.mark_mission_ready_to_turn_in("road_to_sanctuary");
        }
        camp.record_zone_visit("Synth_Zone_Windshear");
        camp.record_zone_visit("Synth_Zone_Shelf");
        camp.record_zone_visit("Synth_Zone_Sanctuary");
        camp.unlock_fast_travel("Synth_FT_LiarsBerg");
        camp.unlock_fast_travel("Synth_FT_Sanctuary");
        let chapter = synth_chapter_for_level(level_clamped);
        camp.set_chapter_and_map(
            chapter,
            "Sanctuary_P",
            Some(&format!("Synth_Spawn_{class_tag}")),
        );
        save.campaign = camp;
    }

    save
}

/// Wraps a raw `OWSV` v1 payload body with magic, wire version `1`, and a valid IEEE CRC-32.
fn frame_owsv_payload_with_valid_crc(payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(OWSV_HEADER_LEN + payload.len() + OWSV_TRAILER_LEN);
    buf.extend_from_slice(&HOST_SESSION_MAGIC);
    buf.extend_from_slice(&HOST_SESSION_VERSION.to_le_bytes());
    buf.extend_from_slice(payload);
    let crc = crc32_ieee(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fn resign_owsv_crc(buf: &mut [u8]) {
    assert!(buf.len() >= OWSV_HEADER_LEN + OWSV_TRAILER_LEN);
    let body_end = buf.len() - OWSV_TRAILER_LEN;
    let crc = crc32_ieee(&buf[..body_end]);
    buf[body_end..].copy_from_slice(&crc.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, v: u64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_i64(out: &mut Vec<u8>, v: i64) {
    out.extend_from_slice(&v.to_le_bytes());
}

fn push_str(out: &mut Vec<u8>, s: &str) {
    push_u32(out, s.len() as u32);
    out.extend_from_slice(s.as_bytes());
}

/// Builds a minimal empty-collections `OWSV` v1 payload prefix up to `ammo_pools` count.
fn build_minimal_owsv_prefix_before_ammo(slot_id: u32, level: u32, experience: i64) -> Vec<u8> {
    let mut p = Vec::new();
    push_u32(&mut p, slot_id);
    push_u32(&mut p, HOST_SESSION_VERSION);
    push_str(&mut p, "Synth_Class_Siren");
    push_str(&mut p, "Synth_Name");
    push_u32(&mut p, level);
    push_i64(&mut p, experience);
    push_u32(&mut p, 0); // skill_points_unspent
    push_str(&mut p, "");
    push_str(&mut p, "");
    // wallet (4 * u32)
    push_u32(&mut p, 0);
    push_u32(&mut p, 0);
    push_u32(&mut p, 0);
    push_u32(&mut p, 0);
    p
}

/// Builds a complete minimal `OWSV` v1 payload with explicit `play_time_bits` and zero collections
/// (no `OWCM` campaign section — exact legacy `OWSV` v1 wire format).
fn build_legacy_minimal_owsv_payload(slot_id: u32, play_time_bits: u64) -> Vec<u8> {
    let mut p = build_minimal_owsv_prefix_before_ammo(slot_id, 1, 0);
    push_u32(&mut p, 0); // ammo_pools
    push_u32(&mut p, 0); // skills
    push_u32(&mut p, 0); // weapons
    push_u32(&mut p, 0); // gear
    push_u32(&mut p, 0); // missions
    // world state
    push_str(&mut p, "Synth_Map_P");
    push_str(&mut p, "Synth_Station");
    push_u32(&mut p, 0); // visited_teleporters
    p.push(0); // playthrough_index
    push_u32(&mut p, 12); // backpack_capacity
    p.push(0); // active_weapon_slot
    push_u64(&mut p, play_time_bits);
    push_u32(&mut p, 0); // badass_rank
    push_u32(&mut p, 0); // badass_tokens
    p
}

// --- Synthetic PlayWorld Fixture Helpers ---------------------------------------------------------

fn synth_cuboid(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor box")
}

fn synth_collision_world() -> CollisionWorld {
    CollisionWorld::new(vec![synth_cuboid(
        [-2000.0, -2000.0, -100.0],
        [2000.0, 2000.0, 0.0],
        0,
    )])
}

fn synth_mover() -> Mover {
    Mover::spawn(MovementParams::maya(), [0.0, 0.0, 120.0], Rotator::new(0, 0, 0))
}

fn synth_loadout() -> PlayLoadout {
    let families = [
        WeaponFamily::Pistol,
        WeaponFamily::Smg,
        WeaponFamily::AssaultRifle,
        WeaponFamily::Shotgun,
    ];
    let slots = families
        .iter()
        .enumerate()
        .map(|(i, &family)| {
            let mut stats = WeaponStats::new(35.0 + (i as f64) * 15.0, 0.2, None, Some(4000.0));
            stats.clip_size = Some(16);
            stats.reload_time = Some(1.4);
            LoadoutSlot::new(
                format!("SynthGun_{i}"),
                format!("SynthMfg_{i}"),
                family,
                "Blue",
                10,
                stats,
                GestaltParts::default(),
            )
        })
        .collect();
    PlayLoadout::new(slots)
}

// --- Synthetic PC/Console BL2 `.sav` (`WSG` v2) Wire Builders ------------------------------------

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

fn build_huffman_tree(data: &[u8]) -> HuffNode {
    let mut freq = [0usize; 256];
    for &b in data {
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
    if heap.is_empty() {
        return HuffNode::Leaf(0);
    }
    while heap.len() > 1 {
        let Reverse((fa, ida)) = heap.pop().expect("first huffman node");
        let Reverse((fb, idb)) = heap.pop().expect("second huffman node");
        let left = nodes[ida].clone();
        let right = nodes[idb].clone();
        let id = nodes.len();
        nodes.push(HuffNode::Internal(Box::new(left), Box::new(right)));
        heap.push(Reverse((fa + fb, id)));
    }
    let Reverse((_, root_id)) = heap.pop().expect("root huffman node");
    nodes[root_id].clone()
}

fn write_huffman_tree(node: &HuffNode, w: &mut BitWriter) {
    match node {
        HuffNode::Leaf(b) => {
            w.push_bit(true);
            w.push_u8(*b);
        }
        HuffNode::Internal(l, r) => {
            w.push_bit(false);
            write_huffman_tree(l, w);
            write_huffman_tree(r, w);
        }
    }
}

fn build_huffman_codes(node: &HuffNode, prefix: &mut Vec<bool>, table: &mut [Vec<bool>; 256]) {
    match node {
        HuffNode::Leaf(b) => {
            table[usize::from(*b)] = prefix.clone();
        }
        HuffNode::Internal(l, r) => {
            prefix.push(false);
            build_huffman_codes(l, prefix, table);
            prefix.pop();
            prefix.push(true);
            build_huffman_codes(r, prefix, table);
            prefix.pop();
        }
    }
}

fn encode_huffman_stream(payload: &[u8]) -> Vec<u8> {
    if payload.is_empty() {
        return Vec::new();
    }
    let tree = build_huffman_tree(payload);
    let mut writer = BitWriter::new();
    write_huffman_tree(&tree, &mut writer);
    let mut table: [Vec<bool>; 256] = std::array::from_fn(|_| Vec::new());
    let mut prefix = Vec::new();
    build_huffman_codes(&tree, &mut prefix, &mut table);
    for &b in payload {
        for &bit in &table[usize::from(b)] {
            writer.push_bit(bit);
        }
    }
    writer.finish()
}

/// Minimal clean-room LZO1X literal-only encoder matching `ow_container::lzo::decompress`.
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

#[derive(Clone, Copy)]
enum SavContainerMode {
    LzoCompressedLittleEndian,
    UncompressedFramedLittleEndian,
    UncompressedRawLittleEndian,
    LzoCompressedBigEndian,
}

fn encode_synthetic_bl2_sav(protobuf_payload: &[u8], mode: SavContainerMode) -> Vec<u8> {
    let crc = crc32_ieee(protobuf_payload);
    let huffman = encode_huffman_stream(protobuf_payload);
    let big_endian = matches!(mode, SavContainerMode::LzoCompressedBigEndian);

    let push_wsg_u32 = |buf: &mut Vec<u8>, v: u32| {
        if big_endian {
            buf.extend_from_slice(&v.to_be_bytes());
        } else {
            buf.extend_from_slice(&v.to_le_bytes());
        }
    };

    let mut wsg = Vec::with_capacity(15 + huffman.len());
    wsg.extend_from_slice(&WSG_MAGIC);
    push_wsg_u32(&mut wsg, WSG_VERSION);
    push_wsg_u32(&mut wsg, crc);
    push_wsg_u32(&mut wsg, protobuf_payload.len() as u32);
    wsg.extend_from_slice(&huffman);

    let outer_body = match mode {
        SavContainerMode::LzoCompressedLittleEndian | SavContainerMode::LzoCompressedBigEndian => {
            let mut inner = Vec::with_capacity(4 + wsg.len());
            inner.extend_from_slice(&(wsg.len() as u32).to_be_bytes());
            inner.extend_from_slice(&wsg);
            let lzo = encode_lzo1x_literals(&inner);
            let mut body = Vec::with_capacity(4 + lzo.len());
            body.extend_from_slice(&(inner.len() as u32).to_be_bytes());
            body.extend_from_slice(&lzo);
            body
        }
        SavContainerMode::UncompressedFramedLittleEndian => {
            let mut body = Vec::with_capacity(4 + wsg.len());
            body.extend_from_slice(&(wsg.len() as u32).to_be_bytes());
            body.extend_from_slice(&wsg);
            body
        }
        SavContainerMode::UncompressedRawLittleEndian => wsg,
    };

    let digest = sha1(&outer_body);
    let mut sav = Vec::with_capacity(20 + outer_body.len());
    sav.extend_from_slice(&digest);
    sav.extend_from_slice(&outer_body);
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

fn pb_field_fixed32_f32(out: &mut Vec<u8>, field: u32, value: f32) {
    pb_varint(out, (u64::from(field) << 3) | 5);
    out.extend_from_slice(&value.to_le_bytes());
}

fn pb_field_fixed64(out: &mut Vec<u8>, field: u32, value: u64) {
    pb_varint(out, (u64::from(field) << 3) | 1);
    out.extend_from_slice(&value.to_le_bytes());
}

fn build_synthetic_bl2_protobuf(class: VaultHunterClass, level: u32, slot_id: u32) -> Vec<u8> {
    let preview = class.podium_preview();
    let mut pb = Vec::new();
    // Field 1: player_class
    pb_field_bytes(&mut pb, 1, class.character_class_path().as_bytes());
    // Field 2: exp_level
    pb_field_varint(&mut pb, 2, u64::from(level));
    // Field 3: exp_points
    pb_field_varint(&mut pb, 3, u64::from(level) * 1_500);
    // Field 4: general_skill_points
    pb_field_varint(&mut pb, 4, u64::from(level.saturating_sub(4) % 6));
    // Field 6: packed currency_on_hand [money, eridium, seraph, torgue]
    let mut cur = Vec::new();
    pb_varint(&mut cur, u64::from(level) * 900 + u64::from(slot_id));
    pb_varint(&mut cur, u64::from(level) * 2 + 5);
    pb_varint(&mut cur, 12);
    pb_varint(&mut cur, 34);
    pb_field_bytes(&mut pb, 6, &cur);
    // Field 7: playthroughs_completed
    pb_field_varint(&mut pb, 7, if level >= 50 { 2 } else { 0 });
    // Field 8: skill_data
    let mut skill_msg = Vec::new();
    pb_field_bytes(
        &mut skill_msg,
        1,
        format!("Synth_Skill.{}.Core", preview.class_title).as_bytes(),
    );
    pb_field_varint(&mut skill_msg, 2, 5);
    pb_field_bytes(&mut pb, 8, &skill_msg);
    // Field 13: resource_data
    let mut res_msg = Vec::new();
    pb_field_bytes(&mut res_msg, 1, b"Pistol");
    pb_field_bytes(&mut res_msg, 2, b"Pistol");
    pb_field_fixed32_f32(&mut res_msg, 3, 180.0);
    pb_field_varint(&mut res_msg, 4, 2);
    pb_field_bytes(&mut pb, 13, &res_msg);
    // Field 18: mission_playthroughs
    let mut m_entry = Vec::new();
    pb_field_bytes(&mut m_entry, 1, SANCTUARY_FIRE_MISSION_PATH.as_bytes());
    pb_field_varint(&mut m_entry, 2, 3); // ReadyToTurnIn
    let mut pt_msg = Vec::new();
    pb_field_varint(&mut pt_msg, 1, if level >= 50 { 2 } else { 0 });
    pb_field_bytes(&mut pt_msg, 2, SANCTUARY_FIRE_MISSION_PATH.as_bytes());
    pb_field_bytes(&mut pt_msg, 3, &m_entry);
    pb_field_bytes(&mut pb, 18, &pt_msg);
    // Field 19: ui_preferences { 1: character_name }
    let mut ui_msg = Vec::new();
    pb_field_bytes(
        &mut ui_msg,
        1,
        format!("Synth_{}", preview.display_name).as_bytes(),
    );
    pb_field_bytes(&mut pb, 19, &ui_msg);
    // Field 20: save_game_id
    pb_field_varint(&mut pb, 20, u64::from(slot_id));
    // Field 23: visited_teleporters
    pb_field_bytes(&mut pb, 23, b"SouthernShelf_P");
    pb_field_bytes(&mut pb, 23, b"Sanctuary_P");
    // Field 24: last_traveled_teleporter
    pb_field_bytes(&mut pb, 24, b"Sanctuary_P");
    // Field 29: total_play_time_seconds
    pb_field_varint(&mut pb, 29, u64::from(level) * 300);
    // Unknown future fields across wire types 0, 1, 2, 5 to verify forward-compatible skipping
    pb_field_varint(&mut pb, 90, 42);
    pb_field_fixed64(&mut pb, 91, 0x1122_3344_5566_7788);
    pb_field_bytes(&mut pb, 92, b"synthetic_unknown_extension");
    pb_field_fixed32_f32(&mut pb, 93, 1.5);
    pb
}

// =================================================================================================
// Isolated Save Slot Manager (mirrors `ow-host/src/main.rs::host_save_slot_path`: `slot_<N>.owsv`)
// =================================================================================================

struct HostSlotDirectory {
    root: PathBuf,
}

impl HostSlotDirectory {
    fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn slot_path(&self, slot_id: u32) -> PathBuf {
        self.root.join(format!("slot_{slot_id}.owsv"))
    }

    fn save_slot(&self, save: &PlayerSaveGame) -> Result<PathBuf, SaveError> {
        let path = self.slot_path(save.save_slot_id);
        write_host_session_file(&path, save)?;
        Ok(path)
    }

    fn load_slot(&self, slot_id: u32) -> Result<PlayerSaveGame, SaveError> {
        read_host_session_file(&self.slot_path(slot_id))
    }

    fn delete_slot(&self, slot_id: u32) -> std::io::Result<()> {
        fs::remove_file(self.slot_path(slot_id))
    }

    /// Scans `self.root` and returns deterministically ordered `(slot_id -> Result<PlayerSaveGame, SaveError>)`
    /// using `BTreeMap` (N7) so a single corrupted slot never prevents reading healthy sibling slots.
    fn list_and_load_all(&self) -> BTreeMap<u32, Result<PlayerSaveGame, SaveError>> {
        let mut slot_ids = BTreeSet::new();
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_file() {
                    continue;
                }
                if let Some(name) = path.file_name().and_then(|n| n.to_str())
                    && let Some(stem) = name.strip_prefix("slot_").and_then(|s| s.strip_suffix(".owsv"))
                    && let Ok(slot_id) = stem.parse::<u32>()
                {
                    slot_ids.insert(slot_id);
                }
            }
        }

        let mut results = BTreeMap::new();
        for slot_id in slot_ids {
            results.insert(slot_id, self.load_slot(slot_id));
        }
        results
    }

    fn leftover_temp_files(&self) -> Vec<String> {
        let mut leftovers = Vec::new();
        if let Ok(entries) = fs::read_dir(&self.root) {
            for entry in entries.flatten() {
                if let Some(name) = entry.file_name().to_str()
                    && (name.contains(".tmp") || name.starts_with('.'))
                {
                    leftovers.push(name.to_owned());
                }
            }
        }
        leftovers.sort();
        leftovers
    }
}

/// Deterministic PRNG (xorshift64*) for reproducible fuzz-boundary tests (zero external crates).
struct DeterministicRng {
    state: u64,
}

impl DeterministicRng {
    fn new(seed: u64) -> Self {
        Self {
            state: if seed == 0 { 0x9E37_79B9_7F4A_7C15 } else { seed },
        }
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.state = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn next_usize(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() as usize) % bound
        }
    }

    fn next_u8(&mut self) -> u8 {
        (self.next_u64() & 0xFF) as u8
    }
}

// =================================================================================================
// 1. Full OWSV Save/Load Disk Roundtrip Across All 6 Vault Hunter Classes & Levels (1, 15, 50, 72)
// =================================================================================================

#[test]
fn owsv_disk_roundtrip_all_six_vault_hunter_classes_and_level_tiers() {
    let tmp = TempDirGuard::new("all_six_classes");
    let level_tiers: [u32; 5] = [1, 15, 50, 72, MAX_LEVEL];

    let mut total_roundtrips = 0usize;
    for (class_idx, &class) in VaultHunterClass::ALL.iter().enumerate() {
        for (tier_idx, &level) in level_tiers.iter().enumerate() {
            let slot_id = (class_idx as u32) * 10 + (tier_idx as u32) + 1;
            let original = build_synthetic_save(slot_id, class, level, true);

            // Deterministic encoding check.
            let bytes_a = original
                .encode_host_session()
                .expect("valid synthetic save must encode");
            let bytes_b = original
                .encode_host_session()
                .expect("encoding must be repeatable");
            assert_eq!(
                bytes_a, bytes_b,
                "OWSV encoding must be deterministic for {:?} Lv {}",
                class, level
            );
            assert_eq!(&bytes_a[..4], &HOST_SESSION_MAGIC);
            assert_eq!(
                u32::from_le_bytes([bytes_a[4], bytes_a[5], bytes_a[6], bytes_a[7]]),
                HOST_SESSION_VERSION
            );
            assert!(
                bytes_a
                    .windows(CAMPAIGN_SECTION_MAGIC.len())
                    .any(|w| w == CAMPAIGN_SECTION_MAGIC),
                "non-empty campaign state must emit OWCM section"
            );

            // Disk write -> read back raw bytes + decode -> read_host_session_file -> exact equality.
            let file_path = tmp
                .path()
                .join(format!("slot_{}_{}_lv{}.owsv", slot_id, class.class_title(), level));
            write_host_session_file(&file_path, &original)
                .expect("write_host_session_file must succeed");

            let raw_disk = fs::read(&file_path).expect("read raw bytes from disk");
            assert_eq!(raw_disk, bytes_a, "on-disk bytes must match encode_host_session");

            let decoded_from_raw =
                decode_host_session(&raw_disk).expect("decode_host_session must succeed");
            let decoded_via_method = PlayerSaveGame::decode_host_session(&raw_disk)
                .expect("PlayerSaveGame::decode_host_session must succeed");
            let decoded_from_disk =
                read_host_session_file(&file_path).expect("read_host_session_file must succeed");

            assert_eq!(decoded_from_raw, original);
            assert_eq!(decoded_via_method, original);
            assert_eq!(decoded_from_disk, original);

            // Spot-check key invariants across classes and fields.
            assert_eq!(decoded_from_disk.character.character_class, class.character_class_path());
            assert_eq!(decoded_from_disk.character.level, level);
            assert_eq!(decoded_from_disk.ammo_pools.len(), 6);
            assert_eq!(decoded_from_disk.weapons.len(), 6);
            assert_eq!(decoded_from_disk.gear.len(), 6);
            assert_eq!(decoded_from_disk.missions.len(), 4);
            assert_eq!(
                decoded_from_disk.world.play_time_seconds.to_bits(),
                original.world.play_time_seconds.to_bits(),
                "f64 play_time_seconds must round-trip bit-exactly ({:?})",
                decoded_from_disk.world.play_time_seconds
            );
            if level >= 50 {
                assert_eq!(
                    decoded_from_disk.campaign.mission_status("my_first_gun"),
                    MissionSaveStatus::Completed
                );
                assert_eq!(
                    decoded_from_disk.campaign.mission_status("road_to_sanctuary"),
                    MissionSaveStatus::ReadyToTurnIn
                );
            } else if level >= 15 {
                assert_eq!(
                    decoded_from_disk.campaign.mission_status("my_first_gun"),
                    MissionSaveStatus::Completed
                );
            } else {
                assert_eq!(
                    decoded_from_disk.campaign.mission_status("my_first_gun"),
                    MissionSaveStatus::Active
                );
            }
            total_roundtrips += 1;
        }
    }

    assert_eq!(total_roundtrips, 30, "expected 6 classes x 5 level tiers = 30 disk roundtrips");
    let slot_dir = HostSlotDirectory::new(tmp.path().to_path_buf());
    assert!(
        slot_dir.leftover_temp_files().is_empty(),
        "atomic writes must leave zero temporary files: {:?}",
        slot_dir.leftover_temp_files()
    );
}

#[test]
fn play_world_live_export_disk_import_roundtrip_all_six_classes() {
    let tmp = TempDirGuard::new("play_world_six_classes");
    let test_levels: [u32; 6] = [1, 15, 50, 72, 15, 50];

    for (idx, (&class, &level)) in VaultHunterClass::ALL
        .iter()
        .zip(test_levels.iter())
        .enumerate()
    {
        let slot_id = (idx as u32) + 1;
        let seed_save = build_synthetic_save(slot_id, class, level, true);

        // Seed PlayWorld A via `import_host_save`, then export through `PlayWorld::export_host_save`.
        let mut world_a = PlayWorld::new(
            synth_collision_world(),
            synth_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(synth_loadout())
        .with_map_name("Sanctuary_P")
        .with_save_slot(Some(slot_id))
        .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None));
        world_a.import_host_save(&seed_save);

        let exported_a = world_a.export_host_save(slot_id, "Sanctuary_P");
        assert_eq!(exported_a.save_slot_id, slot_id);
        assert_eq!(exported_a.character.character_class, class.character_class_path());
        assert_eq!(exported_a.character.level, level);
        assert_eq!(exported_a.character.experience, seed_save.character.experience);
        assert_eq!(exported_a.wallet.money, seed_save.wallet.money);
        assert_eq!(exported_a.wallet.eridium, seed_save.wallet.eridium);
        assert_eq!(exported_a.world.backpack_capacity, seed_save.world.backpack_capacity);
        assert_eq!(exported_a.world.active_weapon_slot, seed_save.world.active_weapon_slot);
        assert_eq!(exported_a.skills, seed_save.skills);
        assert_eq!(exported_a.campaign, seed_save.campaign);

        // Persist to disk as OWSV v1, reload into a brand-new PlayWorld B, and re-export.
        let disk_path = tmp.path().join(format!("slot_{slot_id}.owsv"));
        write_host_session_file(&disk_path, &exported_a)
            .expect("persist PlayWorld export to disk");
        let reloaded_disk =
            read_host_session_file(&disk_path).expect("reload PlayWorld export from disk");
        assert_eq!(reloaded_disk, exported_a);

        let mut world_b = PlayWorld::new(
            synth_collision_world(),
            synth_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(synth_loadout())
        .with_money(0)
        .with_eridium(0)
        .with_map_name("Sanctuary_P")
        .with_save_slot(Some(slot_id))
        .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None));
        world_b.import_host_save(&reloaded_disk);

        assert_eq!(world_b.selected_vault_hunter(), class);
        assert_eq!(world_b.player_level(), level);
        assert_eq!(world_b.player_experience(), seed_save.character.experience);
        assert_eq!(world_b.player_money(), seed_save.wallet.money);
        assert_eq!(world_b.player_eridium(), seed_save.wallet.eridium);
        assert_eq!(
            world_b.inventory().capacity(),
            seed_save.world.backpack_capacity as usize
        );
        assert_eq!(
            world_b.loadout().expect("loadout attached").active_index(),
            usize::from(seed_save.world.active_weapon_slot)
        );
        for (fam, pool) in WeaponFamily::ALL.iter().zip(seed_save.ammo_pools.iter()) {
            assert_eq!(
                world_b.ammo_reserve_for(*fam),
                pool.current as i32,
                "ammo pool {:?} must round-trip for {:?}",
                fam,
                class
            );
        }
        let expected_stage = if level >= 50 {
            SanctuaryFireMissionStage::Complete
        } else if level >= 15 {
            SanctuaryFireMissionStage::ReadyToTurnIn
        } else {
            SanctuaryFireMissionStage::KillTargetWithFire
        };
        assert_eq!(
            world_b
                .sanctuary_mission()
                .expect("sanctuary mission")
                .stage(),
            expected_stage
        );

        let exported_b = world_b.export_host_save(slot_id, "Sanctuary_P");
        assert_eq!(
            exported_b, exported_a,
            "second PlayWorld export after disk reload must be structurally identical for {:?}",
            class
        );
    }

    // Verify Front-End ContinueSession loads a disk-backed OWSV save cleanly while Quit never overwrites.
    let saved_psycho = build_synthetic_save(6, VaultHunterClass::Psycho, 72, true);
    let slot_path = tmp.path().join("slot_6_continue.owsv");
    write_host_session_file(&slot_path, &saved_psycho).expect("write continue slot");
    let loaded_for_fe = read_host_session_file(&slot_path).expect("read continue slot");

    let bridge_quit = ActionBridge::default();
    {
        let mut sim_quit = PlayWorld::new(
            synth_collision_world(),
            synth_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_action_bridge(bridge_quit.clone())
        .with_save_slot(Some(6))
        .with_front_end_open(true, true, 6, Some("LV 72".into()))
        .with_pending_continue_save(Some(loaded_for_fe.clone()));
        bridge_quit.push_front_end_action(FrontEndMenuAction::Quit);
        let snap = sim_quit.step(&[], FRAME_60).expect("step quit");
        assert!(snap.finished);
    }
    assert!(
        bridge_quit.take_session_save().is_none(),
        "quitting from Front-End without entering live play must not export or clobber save slot"
    );

    let bridge_cont = ActionBridge::default();
    let mut sim_cont = PlayWorld::new(
        synth_collision_world(),
        synth_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_action_bridge(bridge_cont.clone())
    .with_loadout(synth_loadout())
    .with_save_slot(Some(6))
    .with_front_end_open(true, true, 6, Some("LV 72".into()))
    .with_pending_continue_save(Some(loaded_for_fe));
    bridge_cont.push_front_end_action(FrontEndMenuAction::ContinueSession { save_slot: 6 });
    let snap_cont = sim_cont.step(&[], FRAME_60).expect("step continue");
    assert!(snap_cont.front_end_menu.is_none());
    assert_eq!(sim_cont.selected_vault_hunter(), VaultHunterClass::Psycho);
    assert_eq!(sim_cont.player_level(), 72);
    assert_eq!(sim_cont.player_money(), saved_psycho.wallet.money);
    assert_eq!(sim_cont.player_eridium(), saved_psycho.wallet.eridium);
}

// =================================================================================================
// 2. Legacy Compatibility (`OWSV` v1 without `OWCM`, Normalization, & PC/Console BL2 `.sav` WSG v2)
// =================================================================================================

#[test]
fn legacy_owsv_v1_without_campaign_section_and_in_place_upgrade_compatibility() {
    let tmp = TempDirGuard::new("legacy_owsv");

    // 1. Save with default (empty) campaign must OMIT the OWCM section for legacy v1 compatibility.
    let legacy_save = build_synthetic_save(2, VaultHunterClass::Siren, 15, false);
    assert!(legacy_save.campaign.is_default_empty());

    let encoded_legacy = legacy_save
        .encode_host_session()
        .expect("encode legacy v1 save");
    assert!(
        !encoded_legacy
            .windows(CAMPAIGN_SECTION_MAGIC.len())
            .any(|w| w == CAMPAIGN_SECTION_MAGIC),
        "default campaign must omit OWCM section so legacy OWSV v1 layout stays byte-compatible"
    );

    let legacy_path = tmp.path().join("slot_2.owsv");
    write_host_session_file(&legacy_path, &legacy_save).expect("write legacy save");
    let decoded_legacy = read_host_session_file(&legacy_path).expect("read legacy save");
    assert_eq!(decoded_legacy, legacy_save);
    assert_eq!(decoded_legacy.campaign, CampaignSaveState::default());

    // 2. Hand-built minimal legacy OWSV v1 buffer (no OWCM trailer) decodes with default campaign.
    let raw_legacy_payload = build_legacy_minimal_owsv_payload(9, 125.75_f64.to_bits());
    let raw_legacy_bytes = frame_owsv_payload_with_valid_crc(&raw_legacy_payload);
    let raw_legacy_path = tmp.path().join("slot_9_raw_legacy.owsv");
    fs::write(&raw_legacy_path, &raw_legacy_bytes).expect("write raw legacy buffer");
    let parsed_raw = read_host_session_file(&raw_legacy_path).expect("read raw legacy buffer");
    assert_eq!(parsed_raw.save_slot_id, 9);
    assert_eq!(parsed_raw.world.last_map_name, "Synth_Map_P");
    assert_eq!(parsed_raw.world.play_time_seconds, 125.75);
    assert_eq!(parsed_raw.campaign, CampaignSaveState::default());

    // 3. Upgrade legacy save in-place with campaign state (`OWCM` appended) and reload losslessly.
    let mut upgraded = decoded_legacy;
    upgraded.campaign = CampaignSaveState::new_game_opening();
    upgraded.campaign.mark_story_flag(FLAG_HUD_BOOTED);
    upgraded.campaign.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
    upgraded.campaign.record_zone_visit("Synth_Legacy_Upgraded");
    upgraded.campaign.unlock_fast_travel("Synth_FT_Sanctuary");
    write_host_session_file(&legacy_path, &upgraded).expect("atomic upgrade write");
    let upgraded_bytes = fs::read(&legacy_path).expect("read upgraded raw bytes");
    assert!(
        upgraded_bytes
            .windows(CAMPAIGN_SECTION_MAGIC.len())
            .any(|w| w == CAMPAIGN_SECTION_MAGIC),
        "upgraded save with campaign progress must include OWCM section"
    );
    let reloaded_upgraded = read_host_session_file(&legacy_path).expect("reload upgraded save");
    assert_eq!(reloaded_upgraded, upgraded);

    // 4. Verify canonical load order, trigger classification, and soft normalize_for_load repairs.
    assert_eq!(
        PlayerSaveGame::canonical_load_order(),
        &[
            LoadStage::IdentityAndLevel,
            LoadStage::WalletAndSdu,
            LoadStage::Skills,
            LoadStage::EquippedAndBackpackItems,
            LoadStage::AmmoPools,
            LoadStage::MissionsAndObjectives,
            LoadStage::WorldAndTeleporters,
        ]
    );
    assert!(SaveTriggerKind::ManualSaveAndQuit.is_documented_game_trigger());
    assert!(SaveTriggerKind::FastTravel.is_documented_game_trigger());
    assert!(SaveTriggerKind::NewUCheckpoint.is_documented_game_trigger());
    assert!(!SaveTriggerKind::MissionUpdate.is_documented_game_trigger());
    assert!(!SaveTriggerKind::VendorTransaction.is_documented_game_trigger());
    assert!(!SaveTriggerKind::LevelUp.is_documented_game_trigger());

    let mut soft_dirty = build_synthetic_save(4, VaultHunterClass::Commando, 50, true);
    soft_dirty.ammo_pools[0].current = soft_dirty.ammo_pools[0].max + 999;
    soft_dirty.world.active_weapon_slot = 99; // invalid quick-slot -> falls back to min equipped (0)
    soft_dirty.world.visited_teleporters = vec![
        "Station_B".to_owned(),
        "Station_A".to_owned(),
        "Station_B".to_owned(),
        "Station_C".to_owned(),
        "Station_A".to_owned(),
    ];
    for m in &mut soft_dirty.missions {
        m.active_tracked = true;
    }
    soft_dirty.world.play_time_seconds = -0.0;
    soft_dirty.campaign.story_flags.push("dirty\0flag\n".to_owned());

    soft_dirty.normalize_for_load();
    assert_eq!(soft_dirty.ammo_pools[0].current, soft_dirty.ammo_pools[0].max);
    assert_eq!(soft_dirty.world.active_weapon_slot, 0);
    assert_eq!(
        soft_dirty.world.visited_teleporters,
        vec!["Station_B", "Station_A", "Station_C"]
    );
    assert_eq!(
        soft_dirty.missions.iter().filter(|m| m.active_tracked).count(),
        1
    );
    assert_eq!(soft_dirty.world.play_time_seconds.to_bits(), 0.0_f64.to_bits());
    assert!(soft_dirty.campaign.has_story_flag("dirtyflag"));
    assert!(soft_dirty.validate().is_ok());

    // Campaign KV codec standalone determinism and escaping roundtrip.
    let kv = encode_campaign_kv(&soft_dirty.campaign);
    let parsed_kv = decode_campaign_kv(&kv).expect("decode campaign kv");
    assert_eq!(parsed_kv, soft_dirty.campaign);
}

#[test]
fn legacy_bl2_sav_wsg_v2_variants_to_owsv_and_play_world_pipeline() {
    let tmp = TempDirGuard::new("bl2_sav_pipeline");
    let modes = [
        SavContainerMode::LzoCompressedLittleEndian,
        SavContainerMode::UncompressedFramedLittleEndian,
        SavContainerMode::UncompressedRawLittleEndian,
        SavContainerMode::LzoCompressedBigEndian,
    ];

    for (idx, &class) in VaultHunterClass::ALL.iter().enumerate() {
        let mode = modes[idx % modes.len()];
        let level = match idx {
            0 => 1,
            1 => 15,
            2 => 50,
            3 => 72,
            4 => 35,
            _ => 61,
        };
        let slot_id = (idx as u32) + 1;
        let pb = build_synthetic_bl2_protobuf(class, level, slot_id);
        let sav_bytes = encode_synthetic_bl2_sav(&pb, mode);

        let sav_path = tmp.path().join(format!("Save{:04}.sav", slot_id));
        fs::write(&sav_path, &sav_bytes).expect("write synthetic .sav");

        let (imported_save, summary) =
            import_bl2_sav_file(&sav_path).expect("import synthetic .sav from disk");

        let expected_char_class = match class {
            VaultHunterClass::Siren => CharacterClass::Siren,
            VaultHunterClass::Commando => CharacterClass::Soldier,
            VaultHunterClass::Gunzerker => CharacterClass::Mercenary,
            VaultHunterClass::Assassin => CharacterClass::Assassin,
            VaultHunterClass::Mechromancer => CharacterClass::Mechromancer,
            VaultHunterClass::Psycho => CharacterClass::Psycho,
            _ => unreachable!("VaultHunterClass::ALL covers 6 classes"),
        };
        assert_eq!(summary.character_class, expected_char_class);
        assert_eq!(summary.wsg_version, WSG_VERSION);
        assert_eq!(summary.exp_level, level);
        assert_eq!(summary.save_game_id, slot_id);
        assert_eq!(summary.skipped_unknown_fields, 4);
        assert_eq!(
            summary.outer_lzo_compressed,
            matches!(
                mode,
                SavContainerMode::LzoCompressedLittleEndian
                    | SavContainerMode::LzoCompressedBigEndian
            )
        );

        // Persist imported BL2 `.sav` into an OpenWillow `OWSV` slot on disk and reload.
        let owsv_path = tmp.path().join(format!("slot_{slot_id}.owsv"));
        write_host_session_file(&owsv_path, &imported_save)
            .expect("write imported save to OWSV slot");
        let reloaded = read_host_session_file(&owsv_path).expect("reload OWSV slot");
        assert_eq!(reloaded, imported_save);

        // Apply to PlayWorld and verify full class + wallet + level + mission handoff.
        let mut sim = PlayWorld::new(
            synth_collision_world(),
            synth_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(synth_loadout())
        .with_sanctuary_mission(SanctuaryFireMissionState::from_definition(None));
        sim.import_host_save(&reloaded);

        assert_eq!(sim.selected_vault_hunter(), class);
        assert_eq!(sim.player_level(), level);
        assert_eq!(sim.player_money(), summary.money);
        assert_eq!(sim.player_eridium(), summary.eridium);
        assert_eq!(
            sim.sanctuary_mission().unwrap().stage(),
            SanctuaryFireMissionStage::ReadyToTurnIn
        );
    }

    // Confirm deterministic sorted `.sav` discovery ignores `.owsv` siblings.
    let discovered = discover_bl2_saves_in_dir(tmp.path());
    assert_eq!(discovered.len(), 6);
    let names: Vec<String> = discovered
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        names,
        vec![
            "Save0001.sav",
            "Save0002.sav",
            "Save0003.sav",
            "Save0004.sav",
            "Save0005.sav",
            "Save0006.sav",
        ]
    );
}

// =================================================================================================
// 3. Corruption, Truncation & Fuzz-Boundary Rejection
// =================================================================================================

#[test]
fn owsv_single_bit_flips_in_header_payload_and_crc_strictly_rejected() {
    for include_campaign in [false, true] {
        let save = build_synthetic_save(1, VaultHunterClass::Assassin, 50, include_campaign);
        let encoded = save.encode_host_session().expect("encode baseline save");
        assert!(encoded.len() > OWSV_HEADER_LEN + OWSV_TRAILER_LEN + 64);

        // 1. Every single bit of the 4-byte magic (bytes 0..4) -> InvalidMagic.
        for byte_idx in 0..4 {
            for bit in 0..8 {
                let mut corrupted = encoded.clone();
                corrupted[byte_idx] ^= 1u8 << bit;
                assert!(
                    matches!(
                        decode_host_session(&corrupted),
                        Err(SaveError::InvalidMagic { .. })
                    ),
                    "header magic flip at byte {byte_idx} bit {bit} must return InvalidMagic"
                );
            }
        }

        // 2. Every single bit of the 4-byte wire version (bytes 4..8) -> UnsupportedSchemaVersion.
        for byte_idx in 4..8 {
            for bit in 0..8 {
                let mut corrupted = encoded.clone();
                corrupted[byte_idx] ^= 1u8 << bit;
                assert!(
                    matches!(
                        decode_host_session(&corrupted),
                        Err(SaveError::UnsupportedSchemaVersion { .. })
                    ),
                    "header version flip at byte {byte_idx} bit {bit} must return UnsupportedSchemaVersion"
                );
            }
        }

        // 3. Single-bit flip at EVERY byte offset in the payload body (LSB & MSB) -> ChecksumMismatch.
        let body_end = encoded.len() - OWSV_TRAILER_LEN;
        for byte_idx in OWSV_HEADER_LEN..body_end {
            for mask in [0x01u8, 0x80u8] {
                let mut corrupted = encoded.clone();
                corrupted[byte_idx] ^= mask;
                assert!(
                    matches!(
                        decode_host_session(&corrupted),
                        Err(SaveError::ChecksumMismatch { .. })
                    ),
                    "payload bit flip at offset {byte_idx} (mask {mask:#04x}, campaign={include_campaign}) must fail CRC"
                );
            }
        }

        // 4. Every single bit of the trailing 4-byte CRC-32 -> ChecksumMismatch.
        for byte_idx in body_end..encoded.len() {
            for bit in 0..8 {
                let mut corrupted = encoded.clone();
                corrupted[byte_idx] ^= 1u8 << bit;
                assert!(
                    matches!(
                        decode_host_session(&corrupted),
                        Err(SaveError::ChecksumMismatch { .. })
                    ),
                    "CRC trailer flip at byte {byte_idx} bit {bit} must fail CRC"
                );
            }
        }

        // 5. Re-signed bad magic, bad wire version, and bad inner schema_version still rejected.
        let mut bad_magic = encoded.clone();
        bad_magic[0..4].copy_from_slice(b"OWHD");
        resign_owsv_crc(&mut bad_magic);
        assert!(matches!(
            decode_host_session(&bad_magic),
            Err(SaveError::InvalidMagic { found: [b'O', b'W', b'H', b'D'] })
        ));

        let mut bad_wire_ver = encoded.clone();
        bad_wire_ver[4..8].copy_from_slice(&2u32.to_le_bytes());
        resign_owsv_crc(&mut bad_wire_ver);
        assert!(matches!(
            decode_host_session(&bad_wire_ver),
            Err(SaveError::UnsupportedSchemaVersion { found: 2, expected: 1 })
        ));

        let mut bad_inner_ver = encoded.clone();
        // Payload starts at offset 8: [0..4] = save_slot_id, [4..8] = schema_version -> bytes 12..16.
        bad_inner_ver[12..16].copy_from_slice(&99u32.to_le_bytes());
        resign_owsv_crc(&mut bad_inner_ver);
        assert!(matches!(
            decode_host_session(&bad_inner_ver),
            Err(SaveError::UnsupportedSchemaVersion { found: 99, expected: 1 })
        ));
    }
}

#[test]
fn owsv_truncation_at_every_boundary_and_trailing_garbage_rejected() {
    let save = build_synthetic_save(3, VaultHunterClass::Gunzerker, 72, true);
    let encoded = save.encode_host_session().expect("encode save");
    let len = encoded.len();

    // Raw truncation at every specified boundary (0, 1, 4, 16, len/2, len-1) plus header boundaries.
    let raw_boundaries = [
        0,
        1,
        2,
        3,
        4,
        7,
        8,
        11,
        12,
        16,
        32,
        len / 4,
        len / 2,
        len - 5,
        len - 4,
        len - 1,
    ];
    for cut in raw_boundaries {
        let slice = &encoded[..cut];
        let res = decode_host_session(slice);
        assert!(
            res.is_err(),
            "truncated OWSV buffer of len {cut} (full {len}) must be rejected"
        );
        if cut < OWSV_HEADER_LEN + OWSV_TRAILER_LEN {
            assert!(
                matches!(res, Err(SaveError::UnexpectedEof { .. })),
                "sub-header/trailer truncation at {cut} must report UnexpectedEof, got {res:?}"
            );
        }
    }

    // Re-signed payload truncations: bypasses CRC check so the field decoder itself must reject
    // cleanly with UnexpectedEof without panicking or over-allocating.
    let full_payload = &encoded[OWSV_HEADER_LEN..len - OWSV_TRAILER_LEN];
    let payload_len = full_payload.len();
    let payload_cuts = [
        0,
        1,
        4,
        8,
        12,
        16,
        24,
        payload_len / 4,
        payload_len / 2,
        (payload_len * 3) / 4,
        payload_len - 8,
        payload_len - 1,
    ];
    for cut in payload_cuts {
        let framed = frame_owsv_payload_with_valid_crc(&full_payload[..cut]);
        let res = decode_host_session(&framed);
        assert!(
            matches!(res, Err(SaveError::UnexpectedEof { .. })),
            "re-signed truncated payload ({cut}/{payload_len} bytes) must fail with UnexpectedEof, got {res:?}"
        );
    }

    // Trailing garbage bytes after a valid payload (with and without OWCM) -> TrailingBytes.
    for extra in [&[0x00u8][..], &[0xDE, 0xAD, 0xBE][..], b"NOPE"] {
        let mut with_tail = full_payload.to_vec();
        with_tail.extend_from_slice(extra);
        let framed = frame_owsv_payload_with_valid_crc(&with_tail);
        assert!(
            matches!(
                decode_host_session(&framed),
                Err(SaveError::TrailingBytes { remaining }) if remaining == extra.len()
            ),
            "trailing {} bytes after OWCM must return TrailingBytes",
            extra.len()
        );
    }

    // Trailing non-OWCM bytes after a legacy payload without campaign -> TrailingBytes.
    let legacy = build_synthetic_save(3, VaultHunterClass::Gunzerker, 15, false);
    let legacy_enc = legacy.encode_host_session().expect("encode legacy");
    let mut legacy_tail = legacy_enc[OWSV_HEADER_LEN..legacy_enc.len() - OWSV_TRAILER_LEN].to_vec();
    legacy_tail.extend_from_slice(b"JUNK");
    let framed_legacy_tail = frame_owsv_payload_with_valid_crc(&legacy_tail);
    assert!(matches!(
        decode_host_session(&framed_legacy_tail),
        Err(SaveError::TrailingBytes { remaining: 4 })
    ));
}

#[test]
fn owsv_non_finite_floats_absurd_counts_and_domain_boundaries_rejected() {
    let tmp = TempDirGuard::new("bounds_and_floats");

    // 1. Non-finite and negative play_time_seconds rejected BOTH on encode/validate AND on raw wire decode.
    let bad_float_bits: [(&str, u64); 7] = [
        ("quiet_nan", f64::NAN.to_bits()),
        ("signaling_nan", 0x7FF0_0000_0000_0001),
        ("neg_nan", 0xFFF8_0000_0000_0001),
        ("pos_inf", f64::INFINITY.to_bits()),
        ("neg_inf", f64::NEG_INFINITY.to_bits()),
        ("small_negative", (-0.0001_f64).to_bits()),
        ("min_negative", f64::MIN.to_bits()),
    ];
    for (label, bits) in bad_float_bits {
        let val = f64::from_bits(bits);
        let mut save = PlayerSaveGame::new(1);
        save.world.play_time_seconds = val;
        assert!(
            matches!(save.validate(), Err(SaveError::InvalidPlayTime { .. })),
            "validate must reject {label} ({val:?})"
        );
        assert!(
            matches!(save.encode_host_session(), Err(SaveError::InvalidPlayTime { .. })),
            "encode must reject {label} ({val:?})"
        );

        let wire = frame_owsv_payload_with_valid_crc(&build_legacy_minimal_owsv_payload(1, bits));
        assert!(
            matches!(decode_host_session(&wire), Err(SaveError::InvalidPlayTime { .. })),
            "wire decode must reject {label} ({val:?})"
        );
    }

    // Canonical -0.0 encodes to +0.0 bits cleanly.
    let mut neg_zero = PlayerSaveGame::new(1);
    neg_zero.world.play_time_seconds = -0.0;
    let enc_neg_zero = neg_zero.encode_host_session().expect("-0.0 canonicalizes");
    let dec_neg_zero = decode_host_session(&enc_neg_zero).expect("decode canonicalized 0.0");
    assert_eq!(dec_neg_zero.world.play_time_seconds.to_bits(), 0.0_f64.to_bits());

    // 2. Oversized total buffer rejected both in-memory and on-disk without OOM.
    let oversized_mem = vec![0u8; MAX_SESSION_BYTES + 1];
    assert!(matches!(
        decode_host_session(&oversized_mem),
        Err(SaveError::PayloadTooLarge { size, max })
            if size == MAX_SESSION_BYTES + 1 && max == MAX_SESSION_BYTES
    ));
    let oversized_file = tmp.path().join("too_big.owsv");
    fs::write(&oversized_file, &oversized_mem).expect("write oversized file");
    assert!(matches!(
        read_host_session_file(&oversized_file),
        Err(SaveError::PayloadTooLarge { .. })
    ));

    // 3. Absurd string length prefix (u32::MAX, MAX_STR_LEN + 1) rejected before allocation.
    for absurd_str_len in [(MAX_STR_LEN as u32) + 1, 0x7FFF_FFFF, u32::MAX] {
        let mut payload = Vec::new();
        push_u32(&mut payload, 1);
        push_u32(&mut payload, HOST_SESSION_VERSION);
        push_u32(&mut payload, absurd_str_len);
        let framed = frame_owsv_payload_with_valid_crc(&payload);
        assert!(matches!(
            decode_host_session(&framed),
            Err(SaveError::StringTooLong {
                field: "character.character_class",
                ..
            })
        ));
    }

    // 4. Absurd collection counts (MAX + 1, u32::MAX) across every Vec field -> CollectionTooLarge,
    //    AND in-cap count exceeding remaining payload bytes -> UnexpectedEof (never allocates).
    let collection_cases: [(&str, usize, usize); 6] = [
        ("ammo_pools", 0, MAX_AMMO_POOLS),
        ("skills", 1, MAX_SKILLS),
        ("weapons", 2, MAX_WEAPONS),
        ("gear", 3, MAX_GEAR),
        ("missions", 4, MAX_MISSIONS),
        ("world.visited_teleporters", 5, MAX_TELEPORTERS),
    ];
    for (field_name, zero_vecs_before, cap) in collection_cases {
        for bad_count in [(cap as u32) + 1, 0x7FFF_FFFF, u32::MAX] {
            let mut p = build_minimal_owsv_prefix_before_ammo(1, 1, 0);
            for _ in 0..zero_vecs_before.min(5) {
                push_u32(&mut p, 0);
            }
            if zero_vecs_before == 5 {
                // World string fields before visited_teleporters count.
                push_str(&mut p, "Synth_Map_P");
                push_str(&mut p, "Synth_Station");
            }
            push_u32(&mut p, bad_count);
            let framed = frame_owsv_payload_with_valid_crc(&p);
            assert!(
                matches!(
                    decode_host_session(&framed),
                    Err(SaveError::CollectionTooLarge { field, max, .. })
                        if field == field_name && max == cap
                ),
                "collection '{field_name}' count {bad_count} must fail with CollectionTooLarge"
            );
        }

        // In-cap count on truncated tail must fail BEFORE Vec::with_capacity with UnexpectedEof.
        let mut p_short = build_minimal_owsv_prefix_before_ammo(1, 1, 0);
        for _ in 0..zero_vecs_before.min(5) {
            push_u32(&mut p_short, 0);
        }
        if zero_vecs_before == 5 {
            push_str(&mut p_short, "Synth_Map_P");
            push_str(&mut p_short, "Synth_Station");
        }
        push_u32(&mut p_short, cap as u32);
        let framed_short = frame_owsv_payload_with_valid_crc(&p_short);
        assert!(
            matches!(
                decode_host_session(&framed_short),
                Err(SaveError::UnexpectedEof { context }) if context == field_name
            ),
            "in-cap count {cap} for '{field_name}' with empty tail must return UnexpectedEof"
        );
    }

    // 5. Absurd OWCM campaign length & malformed campaign sections rejected cleanly.
    let base_legacy = build_legacy_minimal_owsv_payload(1, 0.0_f64.to_bits());
    for absurd_camp_len in [(MAX_CAMPAIGN_KV_BYTES as u32) + 1, u32::MAX] {
        let mut p = base_legacy.clone();
        p.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        push_u32(&mut p, absurd_camp_len);
        let framed = frame_owsv_payload_with_valid_crc(&p);
        assert!(matches!(
            decode_host_session(&framed),
            Err(SaveError::InvalidCampaign(
                CampaignCodecError::PayloadTooLarge { .. }
            ))
        ));
    }
    let bad_camp_cases: [(&[u8], &str); 4] = [
        (b"[campaign]\nversion=99\n", "unsupported version"),
        (b"version=1\nchapter=Sanctuary\n", "missing header"),
        (b"[campaign]\nversion=1\nunknown_key=abc\n", "unknown key"),
        (b"[campaign]\nversion=1\nflag=bad\0nul\n", "embedded NUL"),
    ];
    for (kv_bytes, desc) in bad_camp_cases {
        let mut p = base_legacy.clone();
        p.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        push_u32(&mut p, kv_bytes.len() as u32);
        p.extend_from_slice(kv_bytes);
        let framed = frame_owsv_payload_with_valid_crc(&p);
        assert!(
            matches!(decode_host_session(&framed), Err(SaveError::InvalidCampaign(_))),
            "malformed OWCM ({desc}) must return InvalidCampaign"
        );
    }

    // 6. Invalid UTF-8 in character string and in OWCM section -> InvalidUtf8.
    let mut bad_utf8_char = Vec::new();
    push_u32(&mut bad_utf8_char, 1);
    push_u32(&mut bad_utf8_char, HOST_SESSION_VERSION);
    push_u32(&mut bad_utf8_char, 3);
    bad_utf8_char.extend_from_slice(&[0xFF, 0xFE, 0xFD]);
    assert!(matches!(
        decode_host_session(&frame_owsv_payload_with_valid_crc(&bad_utf8_char)),
        Err(SaveError::InvalidUtf8 {
            field: "character.character_class"
        })
    ));

    let mut bad_utf8_camp = base_legacy.clone();
    bad_utf8_camp.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
    push_u32(&mut bad_utf8_camp, 3);
    bad_utf8_camp.extend_from_slice(&[0xC0, 0xAF, 0xFF]);
    assert!(matches!(
        decode_host_session(&frame_owsv_payload_with_valid_crc(&bad_utf8_camp)),
        Err(SaveError::InvalidUtf8 {
            field: "campaign.kv"
        })
    ));

    // 7. Invalid domain invariants: level 0 / 81, negative XP, duplicate slots, oversized parts.
    let mut invalid = PlayerSaveGame::new(1);
    invalid.character.level = 0;
    assert!(matches!(invalid.validate(), Err(SaveError::InvalidLevel { level: 0, .. })));
    invalid.character.level = MAX_LEVEL + 1;
    assert!(matches!(invalid.validate(), Err(SaveError::InvalidLevel { level: 81, .. })));
    invalid.character.level = 1;
    invalid.character.experience = -1;
    assert!(matches!(
        invalid.validate(),
        Err(SaveError::NegativeExperience { experience: -1 })
    ));
    invalid.character.experience = 0;

    let mut bad_slot_w = SaveWeaponRecord::default();
    bad_slot_w.equipped_slot = Some(MAX_WEAPON_SLOTS);
    invalid.weapons.push(bad_slot_w);
    assert!(matches!(
        invalid.validate(),
        Err(SaveError::InvalidWeaponSlot { slot: 4, max_slots: 4 })
    ));
    invalid.weapons[0].equipped_slot = Some(2);
    let mut dup_w = SaveWeaponRecord::default();
    dup_w.equipped_slot = Some(2);
    invalid.weapons.push(dup_w);
    assert!(matches!(
        invalid.validate(),
        Err(SaveError::DuplicateEquippedWeaponSlot { slot: 2 })
    ));
    invalid.weapons.clear();

    let mut parts_w = SaveWeaponRecord::default();
    parts_w.part_paths = vec!["Synth.Part".to_owned(); MAX_PARTS_PER_ITEM + 1];
    invalid.weapons.push(parts_w);
    assert!(matches!(
        invalid.validate(),
        Err(SaveError::CollectionTooLarge {
            field: "weapons[].part_paths",
            ..
        })
    ));
    invalid.weapons.clear();

    let mut dup_g1 = SaveGearRecord::default();
    dup_g1.slot_kind = SaveGearSlotKind::ClassMod;
    dup_g1.equipped = true;
    let mut dup_g2 = SaveGearRecord::default();
    dup_g2.slot_kind = SaveGearSlotKind::ClassMod;
    dup_g2.equipped = true;
    invalid.gear.push(dup_g1);
    invalid.gear.push(dup_g2);
    assert!(matches!(
        invalid.validate(),
        Err(SaveError::DuplicateEquippedGearSlot {
            slot_kind: SaveGearSlotKind::ClassMod
        })
    ));

    // 8. Invalid wire enum tags & bool bytes (with valid CRC-32) rejected cleanly.
    let mut bad_enum_payload = build_minimal_owsv_prefix_before_ammo(1, 1, 0);
    push_u32(&mut bad_enum_payload, 0); // ammo
    push_u32(&mut bad_enum_payload, 0); // skills
    push_u32(&mut bad_enum_payload, 0); // weapons
    push_u32(&mut bad_enum_payload, 1); // 1 gear item
    bad_enum_payload.push(9); // invalid SaveGearSlotKind tag (valid 0..=3)
    for _ in 0..4 {
        push_str(&mut bad_enum_payload, "");
    }
    push_u32(&mut bad_enum_payload, 1);
    push_str(&mut bad_enum_payload, "");
    push_i32(&mut bad_enum_payload, 0);
    push_u32(&mut bad_enum_payload, 0);
    bad_enum_payload.push(0); // equipped
    bad_enum_payload.push(0); // mark
    assert!(matches!(
        decode_host_session(&frame_owsv_payload_with_valid_crc(&bad_enum_payload)),
        Err(SaveError::InvalidTag {
            field: "gear[].slot_kind",
            value: 9
        })
    ));

    // Confirm valid campaign KV version constant sanity.
    assert_eq!(CAMPAIGN_KV_VERSION, 1);
}

#[test]
fn bl2_sav_corruption_truncation_and_fuzz_bounds_rejected() {
    let pb = build_synthetic_bl2_protobuf(VaultHunterClass::Mechromancer, 50, 4);
    let valid_sav = encode_synthetic_bl2_sav(&pb, SavContainerMode::LzoCompressedLittleEndian);
    let valid_uncomp =
        encode_synthetic_bl2_sav(&pb, SavContainerMode::UncompressedRawLittleEndian);

    // 1. Single-bit flip in outer SHA-1 digest and body -> DigestMismatch.
    let mut bad_sha = valid_sav.clone();
    bad_sha[0] ^= 0x01;
    assert!(matches!(
        parse_bl2_sav_bytes(&bad_sha),
        Err(SavImportError::DigestMismatch { .. })
    ));
    let mut bad_body = valid_sav.clone();
    let mid = 20 + (bad_body.len() - 20) / 2;
    bad_body[mid] ^= 0x40;
    assert!(matches!(
        parse_bl2_sav_bytes(&bad_body),
        Err(SavImportError::DigestMismatch { .. })
    ));

    // 2. Truncated .sav at every boundary -> clean Err.
    let len = valid_sav.len();
    for cut in [0, 1, 4, 16, 20, 21, len / 2, len - 1] {
        assert!(
            parse_bl2_sav_bytes(&valid_sav[..cut]).is_err(),
            "truncated .sav at len {cut} must fail cleanly"
        );
    }

    // 3. Valid outer SHA-1 with bad WSG magic / bad version / bad CRC-32.
    let mut bad_wsg_magic_body = valid_uncomp[20..].to_vec();
    bad_wsg_magic_body[0..3].copy_from_slice(b"BAD");
    // Ensure outer path doesn't accidentally parse as LZO by giving a tiny body with bad magic.
    let mut bad_magic_sav = Vec::new();
    bad_magic_sav.extend_from_slice(&sha1(&bad_wsg_magic_body));
    bad_magic_sav.extend_from_slice(&bad_wsg_magic_body);
    assert!(parse_bl2_sav_bytes(&bad_magic_sav).is_err());

    let mut bad_wsg_ver_body = valid_uncomp[20..].to_vec();
    bad_wsg_ver_body[3..7].copy_from_slice(&99u32.to_le_bytes());
    let mut bad_ver_sav = Vec::new();
    bad_ver_sav.extend_from_slice(&sha1(&bad_wsg_ver_body));
    bad_ver_sav.extend_from_slice(&bad_wsg_ver_body);
    assert!(matches!(
        parse_bl2_sav_bytes(&bad_ver_sav),
        Err(SavImportError::UnsupportedVersion { found_le: 99, .. })
    ));

    let mut bad_crc_body = valid_uncomp[20..].to_vec();
    bad_crc_body[7] ^= 0xFF;
    let mut bad_crc_sav = Vec::new();
    bad_crc_sav.extend_from_slice(&sha1(&bad_crc_body));
    bad_crc_sav.extend_from_slice(&bad_crc_body);
    assert!(matches!(
        parse_bl2_sav_bytes(&bad_crc_sav),
        Err(SavImportError::Crc32Mismatch { .. })
    ));

    // 4. Absurd declared outer LZO uncompressed size -> PayloadTooLarge (no OOM).
    let mut absurd_lzo_body = Vec::new();
    absurd_lzo_body.extend_from_slice(&((MAX_SAV_DECOMPRESSED_BYTES as u32) + 1).to_be_bytes());
    absurd_lzo_body.extend_from_slice(&[0x11, 0x00, 0x00]);
    let mut absurd_lzo_sav = Vec::new();
    absurd_lzo_sav.extend_from_slice(&sha1(&absurd_lzo_body));
    absurd_lzo_sav.extend_from_slice(&absurd_lzo_body);
    assert!(matches!(
        parse_bl2_sav_bytes(&absurd_lzo_sav),
        Err(SavImportError::PayloadTooLarge { .. })
    ));

    // 5. Absurd inner WSG uncompressed_size -> PayloadTooLarge (no OOM).
    let mut absurd_wsg_body = Vec::new();
    absurd_wsg_body.extend_from_slice(&WSG_MAGIC);
    absurd_wsg_body.extend_from_slice(&WSG_VERSION.to_le_bytes());
    absurd_wsg_body.extend_from_slice(&0u32.to_le_bytes());
    absurd_wsg_body.extend_from_slice(&((MAX_SAV_DECOMPRESSED_BYTES as u32) + 1).to_be_bytes());
    let mut absurd_wsg_sav = Vec::new();
    absurd_wsg_sav.extend_from_slice(&sha1(&absurd_wsg_body));
    absurd_wsg_sav.extend_from_slice(&absurd_wsg_body);
    assert!(matches!(
        parse_bl2_sav_bytes(&absurd_wsg_sav),
        Err(SavImportError::PayloadTooLarge { .. })
    ));

    // 6. Malicious deep Huffman tree exceeding MAX_HUFFMAN_DEPTH -> HuffmanDepthExceeded.
    let mut deep_huff_body = Vec::new();
    deep_huff_body.extend_from_slice(&WSG_MAGIC);
    deep_huff_body.extend_from_slice(&WSG_VERSION.to_le_bytes());
    deep_huff_body.extend_from_slice(&0u32.to_le_bytes());
    deep_huff_body.extend_from_slice(&1u32.to_le_bytes());
    // All-zero bytes = sequence of internal nodes (`0` bits) exceeding MAX_HUFFMAN_DEPTH.
    deep_huff_body.extend(std::iter::repeat_n(0u8, (MAX_HUFFMAN_DEPTH / 8) + 4));
    let mut deep_huff_sav = Vec::new();
    deep_huff_sav.extend_from_slice(&sha1(&deep_huff_body));
    deep_huff_sav.extend_from_slice(&deep_huff_body);
    assert!(matches!(
        parse_bl2_sav_bytes(&deep_huff_sav),
        Err(SavImportError::HuffmanDepthExceeded { .. })
    ));
}

#[test]
fn deterministic_mutation_fuzz_never_panics_or_accepts_corrupted_saves() {
    let seed_save = build_synthetic_save(5, VaultHunterClass::Siren, 72, true);
    let valid_owsv = seed_save.encode_host_session().expect("encode seed OWSV");
    let valid_pb = build_synthetic_bl2_protobuf(VaultHunterClass::Siren, 72, 5);
    let valid_sav =
        encode_synthetic_bl2_sav(&valid_pb, SavContainerMode::LzoCompressedLittleEndian);

    let mut rng = DeterministicRng::new(0x5745_3131_5341_5645);

    // 256 deterministic mutations of valid OWSV (raw + re-signed) and valid BL2 `.sav`.
    for iter in 0..256usize {
        // (a) Single or multi-byte random mutation on OWSV without re-signing -> must Err.
        let mut mutated = valid_owsv.clone();
        let pos = rng.next_usize(mutated.len());
        let flip = (rng.next_u8() | 1).max(1);
        mutated[pos] ^= flip;
        assert!(
            decode_host_session(&mutated).is_err(),
            "raw OWSV mutation #{iter} at byte {pos} must be rejected"
        );

        // (b) Random payload corruption WITH re-signed CRC-32 -> must NEVER panic (may Err or
        //     decode cleanly if it mutated harmless character bytes).
        let mut resigned = valid_owsv.clone();
        let body_span = resigned.len() - OWSV_HEADER_LEN - OWSV_TRAILER_LEN;
        let payload_pos = OWSV_HEADER_LEN + rng.next_usize(body_span);
        resigned[payload_pos] ^= flip;
        resign_owsv_crc(&mut resigned);
        let _ = decode_host_session(&resigned);

        // (c) Fully random byte buffer of length 0..=192 -> both codecs must reject cleanly without panic.
        let rand_len = rng.next_usize(193);
        let mut garbage = Vec::with_capacity(rand_len);
        for _ in 0..rand_len {
            garbage.push(rng.next_u8());
        }
        assert!(decode_host_session(&garbage).is_err());
        assert!(parse_bl2_sav_bytes(&garbage).is_err());

        // (d) Random byte flip on valid BL2 `.sav` -> must be rejected cleanly.
        let mut mut_sav = valid_sav.clone();
        let sav_pos = rng.next_usize(mut_sav.len());
        mut_sav[sav_pos] ^= flip;
        assert!(
            parse_bl2_sav_bytes(&mut_sav).is_err(),
            "BL2 .sav mutation #{iter} at byte {sav_pos} must be rejected"
        );
    }
}

// =================================================================================================
// 4. Save Slot Manager & Atomic Write Safety
// =================================================================================================

#[test]
fn save_slot_manager_multi_slot_ordering_atomic_safety_and_corrupt_slot_recovery() {
    let tmp = TempDirGuard::new("slot_manager");
    let mgr = HostSlotDirectory::new(tmp.path().to_path_buf());

    // Write all 6 Vault Hunter classes into non-sequential slots out of order.
    let slot_plan: [(u32, VaultHunterClass, u32); 6] = [
        (10, VaultHunterClass::Psycho, 72),
        (2, VaultHunterClass::Commando, 15),
        (1, VaultHunterClass::Siren, 1),
        (7, VaultHunterClass::Mechromancer, 50),
        (3, VaultHunterClass::Gunzerker, 50),
        (5, VaultHunterClass::Assassin, 72),
    ];

    let mut expected_by_slot: BTreeMap<u32, PlayerSaveGame> = BTreeMap::new();
    for (slot_id, class, level) in slot_plan {
        let save = build_synthetic_save(slot_id, class, level, true);
        mgr.save_slot(&save).expect("write save slot");
        expected_by_slot.insert(slot_id, save);
        assert!(
            mgr.leftover_temp_files().is_empty(),
            "zero .tmp files allowed after writing slot {slot_id}"
        );
    }

    // Deterministic sorted slot ordering regardless of insertion or filesystem order.
    let listed = mgr.list_and_load_all();
    let ordered_ids: Vec<u32> = listed.keys().copied().collect();
    assert_eq!(ordered_ids, vec![1, 2, 3, 5, 7, 10]);
    for (&slot_id, expected) in &expected_by_slot {
        let loaded = listed
            .get(&slot_id)
            .expect("slot present")
            .as_ref()
            .expect("healthy slot must decode");
        assert_eq!(loaded, expected);
    }

    // Atomic overwrite of slot 2 with progressed character state.
    let mut updated_slot2 = expected_by_slot.get(&2).unwrap().clone();
    updated_slot2.character.level = 28;
    updated_slot2.wallet.money += 25_000;
    updated_slot2.wallet.eridium += 80;
    updated_slot2.world.play_time_seconds += 915.5;
    mgr.save_slot(&updated_slot2).expect("atomic overwrite slot 2");
    expected_by_slot.insert(2, updated_slot2.clone());
    assert_eq!(mgr.load_slot(2).expect("reload updated slot 2"), updated_slot2);
    assert!(mgr.leftover_temp_files().is_empty());

    // Failed write (invalid NaN play time) MUST NOT corrupt or alter the existing slot 2 file.
    let bytes_before_bad_write =
        fs::read(mgr.slot_path(2)).expect("read committed slot 2 bytes before bad write");
    let mut bad_update = updated_slot2.clone();
    bad_update.world.play_time_seconds = f64::NAN;
    assert!(matches!(
        mgr.save_slot(&bad_update),
        Err(SaveError::InvalidPlayTime { .. })
    ));
    let bytes_after_bad_write =
        fs::read(mgr.slot_path(2)).expect("read committed slot 2 bytes after bad write");
    assert_eq!(
        bytes_after_bad_write, bytes_before_bad_write,
        "failed save must leave previously committed slot file byte-identical"
    );
    assert!(mgr.leftover_temp_files().is_empty());

    // Corrupt slot 3 (bit flip) and slot 7 (truncation) on disk; add a garbage slot 9.
    let mut slot3_bytes = fs::read(mgr.slot_path(3)).expect("read slot 3");
    let flip_idx = slot3_bytes.len() / 2;
    slot3_bytes[flip_idx] ^= 0xFF;
    fs::write(mgr.slot_path(3), &slot3_bytes).expect("corrupt slot 3");

    let slot7_bytes = fs::read(mgr.slot_path(7)).expect("read slot 7");
    fs::write(mgr.slot_path(7), &slot7_bytes[..10]).expect("truncate slot 7");

    fs::write(mgr.slot_path(9), b"NOT_AN_OWSV_FILE").expect("write garbage slot 9");

    // Listing all slots isolates corruption cleanly: slots 3, 7, 9 return Err while 1, 2, 5, 10 load cleanly!
    let mixed = mgr.list_and_load_all();
    assert_eq!(
        mixed.keys().copied().collect::<Vec<u32>>(),
        vec![1, 2, 3, 5, 7, 9, 10]
    );
    assert!(matches!(
        mixed.get(&3).unwrap(),
        Err(SaveError::ChecksumMismatch { .. })
    ));
    assert!(matches!(
        mixed.get(&7).unwrap(),
        Err(SaveError::UnexpectedEof { .. })
    ));
    assert!(matches!(
        mixed.get(&9).unwrap(),
        Err(SaveError::InvalidMagic { .. })
    ));
    for healthy_id in [1u32, 2, 5, 10] {
        let loaded = mixed
            .get(&healthy_id)
            .unwrap()
            .as_ref()
            .expect("healthy sibling slot must stay readable despite corrupted neighbor");
        assert_eq!(loaded, expected_by_slot.get(&healthy_id).unwrap());
    }

    // Recovery: delete garbage slot 9, overwrite corrupted slot 3, delete slot 5.
    mgr.delete_slot(9).expect("delete corrupted slot 9");
    mgr.save_slot(expected_by_slot.get(&3).unwrap())
        .expect("recover corrupted slot 3 via atomic overwrite");
    mgr.delete_slot(7).expect("delete truncated slot 7");
    mgr.delete_slot(5).expect("delete healthy slot 5");

    let recovered = mgr.list_and_load_all();
    assert_eq!(
        recovered.keys().copied().collect::<Vec<u32>>(),
        vec![1, 2, 3, 10]
    );
    for id in [1u32, 2, 3, 10] {
        assert_eq!(
            recovered.get(&id).unwrap().as_ref().expect("recovered slot ok"),
            expected_by_slot.get(&id).unwrap()
        );
    }
    assert!(
        mgr.leftover_temp_files().is_empty(),
        "zero leftover .tmp files after full lifecycle & recovery"
    );
}

#[test]
fn atomic_write_repeated_overwrites_and_concurrent_slots_leave_zero_tmp_files() {
    let tmp = TempDirGuard::new("atomic_concurrency");
    let mgr = HostSlotDirectory::new(tmp.path().to_path_buf());

    // 1. 20 sequential overwrites to the same slot file.
    let mut progressive = build_synthetic_save(1, VaultHunterClass::Siren, 1, true);
    for step in 1..=20u32 {
        progressive.character.level = step;
        progressive.character.experience = i64::from(step) * 2_000;
        progressive.wallet.money = step * 500;
        progressive.world.play_time_seconds = f64::from(step) * 30.25;
        mgr.save_slot(&progressive).expect("sequential overwrite");
        assert!(mgr.leftover_temp_files().is_empty());
    }
    assert_eq!(mgr.load_slot(1).expect("read final revision"), progressive);

    // 2. Concurrent atomic writes to distinct sibling slots in the same directory.
    let root_path = tmp.path().to_path_buf();
    let concurrent_expected: BTreeMap<u32, PlayerSaveGame> = VaultHunterClass::ALL
        .iter()
        .enumerate()
        .map(|(i, &cls)| {
            let slot_id = 100 + (i as u32);
            let save = build_synthetic_save(slot_id, cls, 50 + (i as u32) * 4, true);
            (slot_id, save)
        })
        .collect();

    std::thread::scope(|scope| {
        for save in concurrent_expected.values() {
            let dir = root_path.clone();
            scope.spawn(move || {
                let path = dir.join(format!("slot_{}.owsv", save.save_slot_id));
                for _ in 0..4 {
                    write_host_session_file(&path, save).expect("concurrent atomic slot write");
                }
            });
        }
    });

    assert!(
        mgr.leftover_temp_files().is_empty(),
        "concurrent atomic writes must leave zero .tmp files: {:?}",
        mgr.leftover_temp_files()
    );
    for (&slot_id, expected) in &concurrent_expected {
        assert_eq!(
            mgr.load_slot(slot_id).expect("read concurrently written slot"),
            *expected
        );
    }
}
