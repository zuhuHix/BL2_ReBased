//! Synthetic E2E verification for Wave 13 #1:
//! - Backward-compatible `.owsv` trailing sections `OWBK` (Sanctuary Bank & Claptrap's Secret Stash
//!   items) and `OWCH` (Badass Challenge counters/tiers).
//! - Full `PlayWorld` + `BankVault` + `SecretStash` -> `.owsv` -> fresh `PlayWorld` + `BankVault`
//!   + `SecretStash` round-trip alongside all 14 Badass Rank stats (`OWHD v2`).
//! - Legacy `OWHD v2` snapshots lacking `OWBK` / `OWCH` decode cleanly with empty defaults.
//! - Truncated, corrupt, unsupported-version, duplicate, and oversized `OWBK` / `OWCH` sections
//!   return clean `Err(SaveError)` with zero panics.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! Synthetic fixtures only (`AGENTS.md` Rule 9). `OWBK`, `OWCH`, and `OWHD v2` layouts remain
//! explicitly `UNVERIFIED` host stand-ins (`AGENTS.md` Rule 7).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_core::units::Rotator;
use ow_host::challenges_movie::{FirstHourChallengeKind, TrackedChallenge};
use ow_host::inventory::{
    BackpackItem, BankVault, GearItem, GearStatRow, InventoryState, ItemMark, SecretStash,
};
use ow_host::loadout::{BadassRankProfile, BadassStat, GestaltParts, LoadoutSlot, WeaponFamily};
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{Mover, MovementParams};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::weapon::WeaponStats;
use ow_save::model::{
    BADASS_STAT_COUNT, BANK_SECTION_MAGIC, BANK_SECTION_VERSION, CHALLENGE_SECTION_MAGIC,
    CHALLENGE_SECTION_VERSION, HOST_SESSION_MAGIC, HOST_SESSION_VERSION, MAX_BANK_ITEMS,
    MAX_CHALLENGE_ID_LEN, MAX_CHALLENGE_TIER, MAX_SAVED_CHALLENGES, MAX_STASH_ITEMS, SaveError,
    SavedChallengeProgress, crc32_ieee, decode_host_session, read_host_session_file,
    write_host_session_file,
};

static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn synthetic_world() -> CollisionWorld {
    let lo = [-2000.0, -2000.0, -100.0];
    let hi = [2000.0, 2000.0, 0.0];
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    CollisionWorld::new(vec![Brush::from_hull(&pts, &[], 0).expect("floor brush")])
}

fn synthetic_play_world(map_name: &str) -> PlayWorld {
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 100.0],
        Rotator::new(0, 0, 0),
    );
    PlayWorld::new(
        synthetic_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name(map_name)
}

fn synth_weapon(name: &str, family: WeaponFamily, level: u32, monetary_value: i32) -> LoadoutSlot {
    let mut stats = WeaponStats::new(30.0 + f64::from(level) * 4.0, 0.18, Some(1.0), Some(5000.0));
    stats.clip_size = Some(24);
    stats.initial_clip = Some(24);
    let mut slot = LoadoutSlot::new(
        name,
        "SynthArms",
        family,
        "Rare",
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = monetary_value;
    slot
}

fn synth_shield(id: u64, title: &str, level: u32, capacity: f32, mark: ItemMark) -> GearItem {
    let mut item = GearItem::new(
        id,
        ow_host::inventory::GearSlotKind::Shield,
        title,
        "SynthShieldCo",
        "Uncommon",
        level,
        (level as i32) * 95,
        vec![GearStatRow::new(
            "Capacity",
            "Capacity",
            capacity,
            format!("{}", capacity as i32),
            0,
            Some(true),
        )],
        None,
    );
    item.mark = mark;
    item
}

fn resign_owsv_payload(payload: &[u8]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(8 + payload.len() + 4);
    buf.extend_from_slice(&HOST_SESSION_MAGIC);
    buf.extend_from_slice(&HOST_SESSION_VERSION.to_le_bytes());
    buf.extend_from_slice(payload);
    let crc = crc32_ieee(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fn append_section(payload: &mut Vec<u8>, magic: [u8; 4], version: u32, body: &[u8]) {
    payload.extend_from_slice(&magic);
    payload.extend_from_slice(&version.to_le_bytes());
    payload.extend_from_slice(&(body.len() as u32).to_le_bytes());
    payload.extend_from_slice(body);
}

#[test]
fn play_world_round_trips_bank_stash_challenges_and_14_badass_stats() {
    let mut profile = BadassRankProfile::default();
    profile.rank = 420;
    profile.enabled = true;
    let mut expected_stats = [0.0_f32; BADASS_STAT_COUNT];
    for (i, stat) in BadassStat::ALL.iter().enumerate() {
        let pct = 0.5 + (i as f32) * 0.4;
        *profile.tokens_spent.get_pct_mut(*stat) = pct;
        expected_stats[i] = pct;
    }

    let mut src = synthetic_play_world("Sanctuary_P").with_badass_rank(profile);
    // Advance built-in First-Hour challenges and register a custom challenge.
    let _ = src
        .challenge_tracker_mut()
        .record_first_hour_progress(FirstHourChallengeKind::PistolKills, 37);
    let _ = src
        .challenge_tracker_mut()
        .record_first_hour_progress(FirstHourChallengeKind::CriticalHits, 14);
    let mut custom = TrackedChallenge::new(
        "synth_sanctuary_range_master",
        "Synth Range Master",
        "Combat",
        "Synthetic challenge",
        [5, 15, 30, 50, 100],
        [1, 5, 10, 25, 50],
    );
    let _ = custom.add_progress(22);
    assert!(src.challenge_tracker_mut().add_challenge(custom));

    let expected_pistol = src
        .challenge_tracker()
        .challenges()
        .iter()
        .find(|c| c.id == FirstHourChallengeKind::PistolKills.id())
        .expect("pistol challenge")
        .clone();
    let expected_custom = src
        .challenge_tracker()
        .challenges()
        .iter()
        .find(|c| c.id == "synth_sanctuary_range_master")
        .expect("custom challenge")
        .clone();

    // Populate Sanctuary Bank (SDU tier 2 -> 12 slots) and Claptrap's Secret Stash (4 slots).
    let mut scratch = InventoryState::new();
    scratch.capacity = 12;
    let mut bank = BankVault::with_sdu_tier(2);
    assert!(
        scratch
            .add_weapon_to_backpack(synth_weapon("Banked SMG Lv9", WeaponFamily::Smg, 9, 640))
            .is_ok()
    );
    scratch.backpack[0].set_mark(ItemMark::Favorite);
    assert!(bank.deposit_from_backpack(&mut scratch, 0).is_ok());

    scratch
        .backpack
        .push(BackpackItem::Gear(synth_shield(
            901,
            "Banked Shield Lv8",
            8,
            312.0,
            ItemMark::Junk,
        )));
    assert!(bank.deposit_from_backpack(&mut scratch, 0).is_ok());

    let mut stash = SecretStash::new();
    assert!(
        scratch
            .add_weapon_to_backpack(synth_weapon("Stash Sniper Lv10", WeaponFamily::SniperRifle, 10, 920))
            .is_ok()
    );
    scratch.backpack[0].set_mark(ItemMark::Favorite);
    assert!(stash.deposit_from_backpack(&mut scratch, 0).is_ok());

    let save = src.export_host_save_with_storage(13, "Sanctuary_P", Some(&bank), Some(&stash));
    assert!(save.has_bank_section());
    assert!(save.has_challenge_section());
    assert_eq!(save.bank_items.len(), 2);
    assert_eq!(save.stash_items.len(), 1);
    assert_eq!(save.world.bank_sdu_level, 2);
    assert!(save.challenge_progress.len() >= 3);

    let dir = std::env::temp_dir().join(format!(
        "ow_w13_bank_ch_e2e_{}_{}",
        std::process::id(),
        TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let path = dir.join("slot_13.owsv");
    write_host_session_file(&path, &save).expect("write OWBK+OWCH session file");

    let raw = std::fs::read(&path).expect("read raw bytes");
    assert!(
        raw.windows(BANK_SECTION_MAGIC.len())
            .any(|w| w == BANK_SECTION_MAGIC),
        "OWBK section must be written when bank/stash non-empty"
    );
    assert!(
        raw.windows(CHALLENGE_SECTION_MAGIC.len())
            .any(|w| w == CHALLENGE_SECTION_MAGIC),
        "OWCH section must be written when challenges progressed"
    );

    let loaded = read_host_session_file(&path).expect("read OWBK+OWCH session file");
    let _ = std::fs::remove_dir_all(&dir);

    let mut dst = synthetic_play_world("Sanctuary_P");
    let mut dst_bank = BankVault::new();
    let mut dst_stash = SecretStash::new();
    dst.import_host_save_with_storage(&loaded, Some(&mut dst_bank), Some(&mut dst_stash));

    // Verify all 14 Badass Rank stats stayed intact.
    for (i, stat) in BadassStat::ALL.iter().enumerate() {
        let actual = dst.badass_rank().tokens_spent.get_pct(*stat);
        assert!(
            (actual - expected_stats[i]).abs() < 1e-4,
            "stat[{i}] {stat:?}: expected {}, got {actual}",
            expected_stats[i]
        );
    }

    // Verify Sanctuary Bank items & SDU tier restored.
    assert_eq!(dst_bank.sdu_tier(), 2);
    assert_eq!(dst_bank.used(), 2);
    match &dst_bank.items()[0] {
        BackpackItem::Weapon { slot, mark, .. } => {
            assert_eq!(slot.display_name, "Banked SMG Lv9");
            assert_eq!(slot.level, 9);
            assert_eq!(*mark, ItemMark::Favorite);
        }
        other => panic!("expected banked weapon, got {other:?}"),
    }
    match &dst_bank.items()[1] {
        BackpackItem::Gear(gear) => {
            assert_eq!(gear.title, "Banked Shield Lv8");
            assert_eq!(gear.level, 8);
            assert_eq!(gear.mark, ItemMark::Junk);
            assert_eq!(gear.stats[0].value, 312.0);
        }
        other => panic!("expected banked shield, got {other:?}"),
    }

    // Verify Claptrap's Secret Stash restored.
    assert_eq!(dst_stash.used(), 1);
    match &dst_stash.items()[0] {
        BackpackItem::Weapon { slot, mark, .. } => {
            assert_eq!(slot.display_name, "Stash Sniper Lv10");
            assert_eq!(slot.level, 10);
            assert_eq!(*mark, ItemMark::Favorite);
        }
        other => panic!("expected stashed weapon, got {other:?}"),
    }

    // Verify Badass Challenge progress & tiers restored (both built-in and custom).
    let restored_pistol = dst
        .challenge_tracker()
        .challenges()
        .iter()
        .find(|c| c.id == FirstHourChallengeKind::PistolKills.id())
        .expect("restored pistol challenge");
    assert_eq!(restored_pistol.progress, expected_pistol.progress);
    assert_eq!(
        restored_pistol.completed_tiers,
        expected_pistol.completed_tiers
    );
    let restored_custom = dst
        .challenge_tracker()
        .challenges()
        .iter()
        .find(|c| c.id == "synth_sanctuary_range_master")
        .expect("restored custom challenge");
    assert_eq!(restored_custom.progress, expected_custom.progress);
    assert_eq!(
        restored_custom.completed_tiers,
        expected_custom.completed_tiers
    );
}

#[test]
fn legacy_owhd_v2_without_owbk_or_owch_decodes_cleanly_with_empty_defaults() {
    let mut profile = BadassRankProfile::default();
    profile.rank = 99;
    *profile.tokens_spent.get_pct_mut(BadassStat::GunDamage) = 3.5;

    let src = synthetic_play_world("Sanctuary_P").with_badass_rank(profile);
    let legacy = src.export_host_save(4, "Sanctuary_P");
    assert!(!legacy.has_bank_section());
    assert!(!legacy.has_challenge_section());

    let encoded = legacy.encode_host_session().expect("encode legacy OWHD v2");
    assert!(
        !encoded
            .windows(BANK_SECTION_MAGIC.len())
            .any(|w| w == BANK_SECTION_MAGIC)
    );
    assert!(
        !encoded
            .windows(CHALLENGE_SECTION_MAGIC.len())
            .any(|w| w == CHALLENGE_SECTION_MAGIC)
    );

    let decoded = decode_host_session(&encoded).expect("decode legacy OWHD v2");
    assert!(decoded.bank_items.is_empty());
    assert!(decoded.stash_items.is_empty());
    assert!(decoded.challenge_progress.is_empty());

    let mut dst = synthetic_play_world("Sanctuary_P");
    let mut dst_bank = BankVault::new();
    let mut dst_stash = SecretStash::new();
    dst.import_host_save_with_storage(&decoded, Some(&mut dst_bank), Some(&mut dst_stash));
    assert_eq!(dst_bank.used(), 0);
    assert_eq!(dst_stash.used(), 0);
    assert_eq!(dst.badass_rank().rank, 99);
    assert!(
        !dst.challenge_tracker().challenges().is_empty(),
        "default built-in challenges must remain intact when OWCH is absent"
    );
}

#[test]
fn corrupt_truncated_oversized_and_duplicate_owbk_owch_return_save_errors() {
    let base_save = synthetic_play_world("Sanctuary_P").export_host_save(5, "Sanctuary_P");
    let base_bytes = base_save.encode_host_session().expect("encode base");
    let base_payload = &base_bytes[8..base_bytes.len() - 4];

    // 1. Truncated OWBK body -> UnexpectedEof.
    let mut p = base_payload.to_vec();
    append_section(&mut p, BANK_SECTION_MAGIC, BANK_SECTION_VERSION, &[1, 0]);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::UnexpectedEof { .. })
    ));

    // 2. Unsupported OWBK version -> UnsupportedSchemaVersion.
    let mut p = base_payload.to_vec();
    append_section(&mut p, BANK_SECTION_MAGIC, 99, &[]);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::UnsupportedSchemaVersion { found: 99, .. })
    ));

    // 3. Oversized bank_items count (> MAX_BANK_ITEMS) -> CollectionTooLarge.
    let mut body = Vec::new();
    body.extend_from_slice(&((MAX_BANK_ITEMS as u32) + 1).to_le_bytes());
    let mut p = base_payload.to_vec();
    append_section(&mut p, BANK_SECTION_MAGIC, BANK_SECTION_VERSION, &body);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::CollectionTooLarge { .. })
    ));

    // 4. Oversized stash_items count (> MAX_STASH_ITEMS) -> CollectionTooLarge.
    let mut body = Vec::new();
    body.extend_from_slice(&0u32.to_le_bytes()); // bank_count = 0
    body.extend_from_slice(&((MAX_STASH_ITEMS as u32) + 1).to_le_bytes());
    let mut p = base_payload.to_vec();
    append_section(&mut p, BANK_SECTION_MAGIC, BANK_SECTION_VERSION, &body);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::CollectionTooLarge { .. })
    ));

    // 5. Truncated OWCH body -> UnexpectedEof.
    let mut p = base_payload.to_vec();
    append_section(&mut p, CHALLENGE_SECTION_MAGIC, CHALLENGE_SECTION_VERSION, &[1]);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::UnexpectedEof { .. })
    ));

    // 6. Oversized challenge_progress count (> MAX_SAVED_CHALLENGES) -> CollectionTooLarge.
    let mut body = Vec::new();
    body.extend_from_slice(&((MAX_SAVED_CHALLENGES as u32) + 1).to_le_bytes());
    let mut p = base_payload.to_vec();
    append_section(&mut p, CHALLENGE_SECTION_MAGIC, CHALLENGE_SECTION_VERSION, &body);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::CollectionTooLarge { .. })
    ));

    // 7. Invalid completed_tier (> 5) in OWCH -> InvalidTag.
    let mut body = Vec::new();
    body.extend_from_slice(&1u32.to_le_bytes());
    let id = b"bad_tier";
    body.extend_from_slice(&(id.len() as u32).to_le_bytes());
    body.extend_from_slice(id);
    body.extend_from_slice(&42u64.to_le_bytes());
    body.push(MAX_CHALLENGE_TIER + 1);
    let mut p = base_payload.to_vec();
    append_section(&mut p, CHALLENGE_SECTION_MAGIC, CHALLENGE_SECTION_VERSION, &body);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::InvalidTag {
            field: "challenge_progress[].completed_tier",
            ..
        })
    ));

    // 8. Oversized challenge id (> MAX_CHALLENGE_ID_LEN) in OWCH -> StringTooLong.
    let mut body = Vec::new();
    body.extend_from_slice(&1u32.to_le_bytes());
    let long_id = vec![b'a'; MAX_CHALLENGE_ID_LEN + 1];
    body.extend_from_slice(&(long_id.len() as u32).to_le_bytes());
    body.extend_from_slice(&long_id);
    body.extend_from_slice(&1u64.to_le_bytes());
    body.push(0);
    let mut p = base_payload.to_vec();
    append_section(&mut p, CHALLENGE_SECTION_MAGIC, CHALLENGE_SECTION_VERSION, &body);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::StringTooLong { .. })
    ));

    // 9. Duplicate OWCH section -> TrailingBytes.
    let mut valid_ch = Vec::new();
    valid_ch.extend_from_slice(&0u32.to_le_bytes());
    let mut p = base_payload.to_vec();
    append_section(&mut p, CHALLENGE_SECTION_MAGIC, CHALLENGE_SECTION_VERSION, &valid_ch);
    append_section(&mut p, CHALLENGE_SECTION_MAGIC, CHALLENGE_SECTION_VERSION, &valid_ch);
    assert!(matches!(
        decode_host_session(&resign_owsv_payload(&p)),
        Err(SaveError::TrailingBytes { .. })
    ));

    // 10. Duplicate challenge IDs deduplicate cleanly during normalize_for_load().
    let mut dup_save = base_save;
    dup_save.challenge_progress = vec![
        SavedChallengeProgress::new("dup_id", 10, 1),
        SavedChallengeProgress::new("DUP_ID", 25, 2),
        SavedChallengeProgress::new("  ", 99, 5),
    ];
    dup_save.normalize_for_load();
    assert_eq!(dup_save.challenge_progress.len(), 1);
    assert_eq!(dup_save.challenge_progress[0].current_value, 25);
    assert_eq!(dup_save.challenge_progress[0].completed_tier, 2);
}
