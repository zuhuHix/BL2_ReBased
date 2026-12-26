//! End-to-end tests for the Wave 17 cross-character profile store (`OWPF` v1, `profile.owpf`).
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! Uses synthetic fixtures only (`AGENTS.md` rule 9).

use std::fs;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_save::model::{
    HostStoredItem, SaveGearRecord, SaveGearSlotKind, SaveItemMark, SaveWeaponRecord, crc32_ieee,
};
use ow_save::{
    MAX_COSMETIC_ID_LEN, MAX_GOLDEN_KEYS, MAX_PROFILE_BYTES, MAX_UNLOCKED_COSMETICS,
    PROFILE_BADASS_STAT_COUNT, PROFILE_MAGIC, PROFILE_VERSION, PlayerProfile, SECRET_STASH_SLOTS,
    SaveError, decode_profile, encode_profile, read_profile_file, write_profile_file,
};

static PROFILE_TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

fn synth_weapon(title: &str, level: u32, equipped_slot: Option<u8>) -> HostStoredItem {
    let mut weapon = SaveWeaponRecord::default();
    weapon.balance_path = "Synth_Pkg.Weapons.Bal_Pistol_01".to_owned();
    weapon.definition_path = "Synth_Pkg.Weapons.Def_Pistol_01".to_owned();
    weapon.manufacturer = "Synth_Mfg".to_owned();
    weapon.title = title.to_owned();
    weapon.weapon_family = 2;
    weapon.level = level;
    weapon.rarity_name = "Rare".to_owned();
    weapon.monetary_value = 1_234;
    weapon.part_paths = vec!["Synth_Pkg.Parts.Barrel_A".to_owned()];
    weapon.equipped_slot = equipped_slot;
    weapon.mark = SaveItemMark::Favorite;
    HostStoredItem::Weapon(weapon)
}

fn synth_gear(slot_kind: SaveGearSlotKind, title: &str, level: u32) -> HostStoredItem {
    let mut gear = SaveGearRecord::default();
    gear.slot_kind = slot_kind;
    gear.balance_path = "Synth_Pkg.Gear.Bal_Shield_01".to_owned();
    gear.definition_path = "Synth_Pkg.Gear.Def_Shield_01".to_owned();
    gear.manufacturer = "Synth_Shields".to_owned();
    gear.title = title.to_owned();
    gear.level = level;
    gear.rarity_name = "Epic".to_owned();
    gear.monetary_value = 4_500;
    gear.part_paths = vec!["Synth_Pkg.Parts.Cap_B".to_owned()];
    gear.equipped = true;
    gear.mark = SaveItemMark::None;
    HostStoredItem::Gear(gear)
}

fn resign_owpf(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len() + 4);
    out.extend_from_slice(&PROFILE_MAGIC);
    out.extend_from_slice(&PROFILE_VERSION.to_le_bytes());
    out.extend_from_slice(payload);
    let crc = crc32_ieee(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

#[test]
fn full_profile_round_trip_is_deterministic() {
    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(42);
    profile.add_badass_rank(15_750, 19);
    profile.set_badass_bonuses_enabled(false);
    profile.badass_stat_bonus_tenths = [
        150, 125, 110, 95, 80, 75, 60, 55, 45, 40, 35, 30, 25, 15,
    ];
    profile
        .deposit_stash_item(synth_weapon("Synth Stash Repeater", 24, Some(1)))
        .expect("deposit weapon");
    profile
        .deposit_stash_item(synth_gear(SaveGearSlotKind::Shield, "Synth Ward", 26))
        .expect("deposit shield");
    profile
        .deposit_stash_item(synth_gear(SaveGearSlotKind::ClassMod, "Synth Mod", 25))
        .expect("deposit class mod");
    profile
        .deposit_stash_item(synth_gear(SaveGearSlotKind::Relic, "Synth Relic", 27))
        .expect("deposit relic");
    assert!(profile.unlock_cosmetic("Synth_Head_Siren_01").expect("head"));
    assert!(profile.unlock_cosmetic("Synth_Skin_Cobalt").expect("skin"));

    let encoded_a = encode_profile(&profile).expect("encode a");
    let encoded_b = profile.encode_profile().expect("encode b");
    assert_eq!(encoded_a, encoded_b);
    assert_eq!(&encoded_a[0..4], &PROFILE_MAGIC);

    let decoded = decode_profile(&encoded_a).expect("decode");
    assert_eq!(decoded, profile);
    assert_eq!(decoded.golden_keys, 42);
    assert_eq!(decoded.badass_rank, 15_750);
    assert_eq!(decoded.badass_tokens_unspent, 19);
    assert!(!decoded.badass_bonuses_enabled);
    assert_eq!(decoded.badass_stat_bonus_tenths.len(), PROFILE_BADASS_STAT_COUNT);
    assert_eq!(decoded.badass_stat_bonus_tenths[0], 150);
    assert_eq!(decoded.badass_stat_bonus_tenths[13], 15);
    assert_eq!(decoded.secret_stash.len(), SECRET_STASH_SLOTS);
    assert!(matches!(
        &decoded.secret_stash[0],
        HostStoredItem::Weapon(w) if w.equipped_slot.is_none()
    ));
    assert!(matches!(
        &decoded.secret_stash[1],
        HostStoredItem::Gear(g) if !g.equipped
    ));
    assert!(decoded.has_cosmetic("synth_head_siren_01"));
    assert!(decoded.has_cosmetic("SYNTH_SKIN_COBALT"));
}

#[test]
fn golden_keys_cap_and_spend_semantics() {
    let mut profile = PlayerProfile::new();
    assert_eq!(profile.golden_keys, 0);
    assert!(!profile.spend_golden_key());
    assert_eq!(profile.golden_keys, 0);

    assert_eq!(profile.add_golden_keys(250), 250);
    assert_eq!(profile.add_golden_keys(50), MAX_GOLDEN_KEYS);
    assert_eq!(profile.add_golden_keys(u16::MAX), MAX_GOLDEN_KEYS);

    assert!(profile.spend_golden_key());
    assert_eq!(profile.golden_keys, 254);

    assert!(!profile.spend_golden_keys(255));
    assert_eq!(profile.golden_keys, 254);

    assert!(profile.spend_golden_keys(254));
    assert_eq!(profile.golden_keys, 0);
    assert!(!profile.spend_golden_key());
}

#[test]
fn secret_stash_enforces_four_slot_limit_and_withdraw() {
    let mut profile = PlayerProfile::new();
    for i in 0..SECRET_STASH_SLOTS {
        profile
            .deposit_stash_item(synth_weapon(&format!("Synth Item {i}"), 10 + i as u32, Some(0)))
            .expect("deposit within 4 slots");
    }
    assert_eq!(profile.secret_stash.len(), SECRET_STASH_SLOTS);

    let overflow = profile.deposit_stash_item(synth_weapon("Synth Overflow", 20, None));
    assert!(matches!(
        overflow,
        Err(SaveError::CollectionTooLarge {
            field: "profile.secret_stash",
            count: 5,
            max: 4
        })
    ));

    let withdrawn = profile.withdraw_stash_item(1).expect("withdraw slot 1");
    assert!(matches!(
        withdrawn,
        HostStoredItem::Weapon(w) if w.title == "Synth Item 1" && w.equipped_slot.is_none()
    ));
    assert_eq!(profile.secret_stash.len(), 3);
    assert!(profile.withdraw_stash_item(9).is_none());

    profile
        .deposit_stash_item(synth_gear(SaveGearSlotKind::GrenadeMod, "Synth Grenade", 15))
        .expect("deposit after withdraw");
    assert_eq!(profile.secret_stash.len(), SECRET_STASH_SLOTS);
}

#[test]
fn badass_toggle_and_fourteen_stat_persistence() {
    let mut profile = PlayerProfile::new();
    assert!(profile.badass_bonuses_enabled);
    assert!(!profile.toggle_badass_bonuses());
    assert!(!profile.badass_bonuses_enabled);
    assert!(profile.toggle_badass_bonuses());
    assert!(profile.badass_bonuses_enabled);

    profile.add_badass_rank(u64::MAX - 5, u32::MAX - 2);
    profile.add_badass_rank(100, 100);
    assert_eq!(profile.badass_rank, u64::MAX);
    assert_eq!(profile.badass_tokens_unspent, u32::MAX);

    for (idx, slot) in profile.badass_stat_bonus_tenths.iter_mut().enumerate() {
        *slot = (idx as u32 + 1) * 17;
    }

    let encoded = encode_profile(&profile).expect("encode");
    let decoded = decode_profile(&encoded).expect("decode");
    assert_eq!(decoded.badass_bonuses_enabled, true);
    assert_eq!(decoded.badass_rank, u64::MAX);
    assert_eq!(decoded.badass_tokens_unspent, u32::MAX);
    assert_eq!(decoded.badass_stat_bonus_tenths, profile.badass_stat_bonus_tenths);
}

#[test]
fn cosmetics_deduplicate_validate_cap_and_normalize() {
    let mut profile = PlayerProfile::new();
    assert!(profile.unlock_cosmetic("  Synth_Head_Alpha  ").expect("first"));
    assert!(!profile.unlock_cosmetic("synth_head_alpha").expect("dup lower"));
    assert!(!profile.unlock_cosmetic("SYNTH_HEAD_ALPHA").expect("dup upper"));
    assert_eq!(profile.unlocked_cosmetics, vec!["Synth_Head_Alpha"]);

    assert!(matches!(
        profile.unlock_cosmetic("   "),
        Err(SaveError::InvalidTag {
            field: "profile.unlocked_cosmetics[]",
            ..
        })
    ));
    assert!(matches!(
        profile.unlock_cosmetic("bad\0id"),
        Err(SaveError::InvalidTag {
            field: "profile.unlocked_cosmetics[]",
            ..
        })
    ));
    let too_long = "x".repeat(MAX_COSMETIC_ID_LEN + 1);
    assert!(matches!(
        profile.unlock_cosmetic(&too_long),
        Err(SaveError::StringTooLong {
            field: "profile.unlocked_cosmetics[]",
            ..
        })
    ));

    for i in 1..MAX_UNLOCKED_COSMETICS {
        assert!(
            profile
                .unlock_cosmetic(&format!("Synth_Cosmetic_{i}"))
                .expect("unlock within cap")
        );
    }
    assert_eq!(profile.unlocked_cosmetics.len(), MAX_UNLOCKED_COSMETICS);
    assert!(matches!(
        profile.unlock_cosmetic("Synth_Cosmetic_Overflow"),
        Err(SaveError::CollectionTooLarge {
            field: "profile.unlocked_cosmetics",
            count: 257,
            max: 256
        })
    ));

    // Dirty in-memory profile is cleaned by normalize_for_load().
    let mut dirty = PlayerProfile::new();
    dirty.schema_version = 99;
    dirty.golden_keys = 999;
    dirty.unlocked_cosmetics = vec![
        "  Synth_One ".to_owned(),
        "synth_one".to_owned(),
        "bad\0ctrl".to_owned(),
        "".to_owned(),
    ];
    dirty.normalize_for_load();
    assert_eq!(dirty.schema_version, PROFILE_VERSION);
    assert_eq!(dirty.golden_keys, MAX_GOLDEN_KEYS);
    assert_eq!(dirty.unlocked_cosmetics, vec!["Synth_One", "badctrl"]);
}

#[test]
fn rejects_corrupt_bad_magic_truncated_oversized_and_invalid_payloads() {
    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(7);
    let valid = encode_profile(&profile).expect("encode valid");

    // 1. Corrupted payload byte -> ChecksumMismatch.
    let mut flipped = valid.clone();
    flipped[9] ^= 0x01;
    assert!(matches!(
        decode_profile(&flipped),
        Err(SaveError::ChecksumMismatch { .. })
    ));

    // 2. Bad magic -> InvalidMagic.
    let mut bad_magic = valid.clone();
    bad_magic[0..4].copy_from_slice(b"OWSV");
    assert!(matches!(
        decode_profile(&bad_magic),
        Err(SaveError::InvalidMagic { found }) if found == *b"OWSV"
    ));

    // 3. Unsupported version -> UnsupportedSchemaVersion.
    let mut bad_ver = valid.clone();
    bad_ver[4..8].copy_from_slice(&2u32.to_le_bytes());
    assert!(matches!(
        decode_profile(&bad_ver),
        Err(SaveError::UnsupportedSchemaVersion {
            found: 2,
            expected: 1
        })
    ));

    // 4. Truncated buffers -> UnexpectedEof (zero panics across all lengths).
    for len in 0..valid.len() {
        let res = decode_profile(&valid[..len]);
        assert!(res.is_err(), "truncated length {len} must fail");
    }

    // 5. Oversized buffer -> PayloadTooLarge.
    let oversized = vec![0u8; MAX_PROFILE_BYTES + 1];
    assert!(matches!(
        decode_profile(&oversized),
        Err(SaveError::PayloadTooLarge { .. })
    ));

    // 6. Resigned payload with golden_keys = 300 (> MAX_GOLDEN_KEYS).
    let mut over_keys_payload = valid[8..valid.len() - 4].to_vec();
    over_keys_payload[0..2].copy_from_slice(&300u16.to_le_bytes());
    assert!(matches!(
        decode_profile(&resign_owpf(&over_keys_payload)),
        Err(SaveError::CollectionTooLarge {
            field: "profile.golden_keys",
            count: 300,
            max: 255
        })
    ));

    // 7. Resigned payload with invalid bool byte (2) for badass_bonuses_enabled.
    let mut bad_bool_payload = valid[8..valid.len() - 4].to_vec();
    bad_bool_payload[14] = 2;
    assert!(matches!(
        decode_profile(&resign_owpf(&bad_bool_payload)),
        Err(SaveError::InvalidBool {
            field: "profile.badass_bonuses_enabled",
            value: 2
        })
    ));

    // 8. Resigned payload with trailing garbage bytes.
    let mut trailing_payload = valid[8..valid.len() - 4].to_vec();
    trailing_payload.extend_from_slice(&[0xDE, 0xAD]);
    assert!(matches!(
        decode_profile(&resign_owpf(&trailing_payload)),
        Err(SaveError::TrailingBytes { remaining: 2 })
    ));
}

#[test]
fn atomic_disk_round_trip_and_oversized_file_rejection() {
    let dir = std::env::temp_dir().join(format!(
        "ow_profile_w17_test_{}_{}",
        std::process::id(),
        PROFILE_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let path = dir.join("profile.owpf");

    let mut profile = PlayerProfile::new();
    profile.add_golden_keys(12);
    profile.add_badass_rank(500, 3);
    profile
        .deposit_stash_item(synth_weapon("Synth Disk Gun", 18, None))
        .expect("deposit");
    profile
        .unlock_cosmetic("Synth_Skin_Disk")
        .expect("unlock cosmetic");

    write_profile_file(&path, &profile).expect("write profile");
    let loaded = read_profile_file(&path).expect("read profile");
    assert_eq!(loaded, profile);

    // Invalid profile write fails before touching the existing valid file.
    let mut invalid = PlayerProfile::new();
    invalid.golden_keys = MAX_GOLDEN_KEYS + 1;
    assert!(write_profile_file(&path, &invalid).is_err());
    let still_valid = read_profile_file(&path).expect("existing profile preserved");
    assert_eq!(still_valid, profile);

    // Oversized file on disk is rejected cleanly before unbounded allocation.
    let big_path = dir.join("oversized.owpf");
    fs::write(&big_path, vec![0u8; MAX_PROFILE_BYTES + 1]).expect("write big file");
    assert!(matches!(
        read_profile_file(&big_path),
        Err(SaveError::PayloadTooLarge { .. })
    ));

    let _ = fs::remove_dir_all(&dir);
}
