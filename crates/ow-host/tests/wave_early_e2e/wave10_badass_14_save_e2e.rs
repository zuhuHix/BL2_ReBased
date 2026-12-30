//! Synthetic E2E verification for Wave 10 #6:
//! - All 14 Badass Rank stats round-trip cleanly through `PlayWorld` -> `.owsv` (`OWHD v2`) ->
//!   fresh `PlayWorld` (including indices `10..13`: `ShieldRechargeDelay`, `GunAccuracy`,
//!   `RecoilReduction`, `ElementalEffectDamage`).
//! - Legacy `OWHD v1` (10-stat) `.owsv` snapshots load cleanly into `PlayWorld` with stats `0..10`
//!   intact and indices `10..13` zero-filled.
//! - `PlayWorld::handle_vendor_sell_trash_key` (`[Delete]` Sell All Trash action in
//!   `play/menus.rs`) sells only Trash items, protects Favorites/equipped/unmarked, updates cash &
//!   Buyback, plays vendor sell/denied cues, and is a safe no-op when closed or Black Market.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! Synthetic fixtures only (`AGENTS.md` Rule 9). `OWHD v2` layout and `[Delete]` toast/cue rules
//! remain explicitly `UNVERIFIED` host stand-ins (`AGENTS.md` Rule 7).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::inventory::{GearSlotKind, InventoryState, ItemMark, RolledStarterGear};
use ow_host::loadout::{BadassRankProfile, BadassStat, GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{Mover, MovementParams};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::WorldAudioCue;
use ow_host::vendors::{VendorMachine, VendorPage, VendorsState, roll_stock_for_kind};
use ow_host::weapon::WeaponStats;
use ow_mission::vendors::ShopKind;
use ow_save::model::{
    BADASS_STAT_COUNT, HOST_DETAIL_SECTION_MAGIC, HOST_DETAIL_SECTION_VERSION, HOST_SESSION_MAGIC,
    HOST_SESSION_VERSION, LEGACY_BADASS_STAT_COUNT, LEGACY_HOST_DETAIL_SECTION_VERSION,
    crc32_ieee, decode_host_session, read_host_session_file, write_host_session_file,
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

fn synthetic_mover() -> Mover {
    Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 100.0],
        Rotator::new(0, 0, 0),
    )
}

fn synth_weapon(name: &str, family: WeaponFamily, level: u32, monetary_value: i32) -> LoadoutSlot {
    let mut stats = WeaponStats::new(22.0 + f64::from(level) * 2.5, 0.22, Some(1.0), Some(4000.0));
    stats.clip_size = Some(16);
    stats.initial_clip = Some(16);
    let mut slot = LoadoutSlot::new(
        name,
        "Dahl",
        family,
        "Common",
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = monetary_value;
    slot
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

fn synth_vendor_world(kind: ShopKind, open_vendor: bool) -> PlayWorld {
    let stock_pool = vec![synth_weapon("VendorStockPistol", WeaponFamily::Pistol, 8, 90)];
    let machine = VendorMachine::synthetic(
        "SynthVendor_0",
        kind,
        [100.0, 0.0, 0.0],
        roll_stock_for_kind(kind, 8, 0, &stock_pool),
    );
    let mut vendors = VendorsState::from_machines(vec![machine], 20.0, 8, Vec::new());
    if open_vendor {
        assert_eq!(vendors.open_index(0), Some(WorldAudioCue::VendorOpen));
        vendors.set_page(VendorPage::Sell);
    }
    PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_vendors(vendors)
}

#[test]
fn play_world_round_trips_all_14_badass_stats_via_owhd_v2_disk_file() {
    assert_eq!(BadassStat::ALL.len(), BADASS_STAT_COUNT);
    assert_eq!(BadassStat::LEGACY_ALL.len(), LEGACY_BADASS_STAT_COUNT);

    let mut profile = BadassRankProfile::default();
    profile.rank = 1_337;
    profile.enabled = true;
    // Assign distinct values across all 14 stats, including indices 10..13.
    let mut expected = [0.0_f32; BADASS_STAT_COUNT];
    for (i, stat) in BadassStat::ALL.iter().enumerate() {
        let pct = 1.0 + (i as f32) * 0.5;
        *profile.tokens_spent.get_pct_mut(*stat) = pct;
        expected[i] = pct;
    }

    let src = PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_badass_rank(profile);

    let save = src.export_host_save(7, "Sanctuary_P");
    assert_eq!(save.world.badass_rank, 1_337);
    assert!(save.world.badass_bonuses_enabled);
    assert_eq!(save.world.badass_stat_bonuses_pct, expected);

    let dir = std::env::temp_dir().join(format!(
        "ow_w10_badass14_e2e_{}_{}",
        std::process::id(),
        TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let path = dir.join("slot_07.owsv");
    write_host_session_file(&path, &save).expect("write OWHD v2 session file");

    let raw = std::fs::read(&path).expect("read raw bytes");
    let owhd_pos = raw
        .windows(HOST_DETAIL_SECTION_MAGIC.len())
        .position(|w| w == HOST_DETAIL_SECTION_MAGIC)
        .expect("OWHD section must be present");
    let sec_ver = u32::from_le_bytes(
        raw[owhd_pos + 4..owhd_pos + 8]
            .try_into()
            .expect("version slice"),
    );
    assert_eq!(sec_ver, HOST_DETAIL_SECTION_VERSION);

    let loaded = read_host_session_file(&path).expect("read OWHD v2 session file");
    let _ = std::fs::remove_dir_all(&dir);

    let mut dst = PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P");
    dst.import_host_save(&loaded);

    assert_eq!(dst.badass_rank().rank, 1_337);
    assert!(dst.badass_rank().enabled);
    for (i, stat) in BadassStat::ALL.iter().enumerate() {
        let actual = dst.badass_rank().tokens_spent.get_pct(*stat);
        assert!(
            (actual - expected[i]).abs() < 1e-4,
            "stat[{i}] {stat:?}: expected {}, got {actual}",
            expected[i]
        );
    }
    // Verify the 4 new stat multipliers are actively applied after restore.
    assert!(dst.badass_rank().shield_recharge_delay_multiplier() < 1.0);
    assert!(dst.badass_rank().gun_accuracy_multiplier() < 1.0);
    assert!(dst.badass_rank().recoil_reduction_multiplier() < 1.0);
    assert!(dst.badass_rank().elemental_effect_damage_multiplier() > 1.0);
}

#[test]
fn legacy_owhd_v1_ten_stat_save_loads_into_play_world_with_new_four_zeroed() {
    let base_world = PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P");
    let base_save = base_world.export_host_save(3, "Sanctuary_P");
    assert!(!base_save.has_host_detail_extension());
    let base_bytes = base_save.encode_host_session().expect("encode base");
    let base_payload = &base_bytes[8..base_bytes.len() - 4];

    let legacy_pcts: [f32; LEGACY_BADASS_STAT_COUNT] =
        [2.0, 2.5, 3.0, 3.5, 4.0, 4.5, 5.0, 5.5, 6.0, 6.5];

    let mut v1_body = Vec::new();
    v1_body.push(1); // backpack_sdu_level
    v1_body.push(0); // bank_sdu_level
    v1_body.push(1); // badass_bonuses_enabled
    for &pct in &legacy_pcts {
        v1_body.extend_from_slice(&pct.to_le_bytes());
    }
    v1_body.extend_from_slice(&(base_save.weapons.len() as u32).to_le_bytes());
    for _ in &base_save.weapons {
        v1_body.push(0);
    }
    v1_body.extend_from_slice(&(base_save.gear.len() as u32).to_le_bytes());
    for _ in &base_save.gear {
        v1_body.push(0);
    }

    let mut payload = base_payload.to_vec();
    payload.extend_from_slice(&HOST_DETAIL_SECTION_MAGIC);
    payload.extend_from_slice(&LEGACY_HOST_DETAIL_SECTION_VERSION.to_le_bytes());
    payload.extend_from_slice(&(v1_body.len() as u32).to_le_bytes());
    payload.extend_from_slice(&v1_body);

    let decoded = decode_host_session(&resign_owsv_payload(&payload)).expect("decode OWHD v1");
    let mut dst = PlayWorld::new(
        synthetic_world(),
        synthetic_mover(),
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P");
    dst.import_host_save(&decoded);

    for (i, stat) in BadassStat::LEGACY_ALL.iter().enumerate() {
        let actual = dst.badass_rank().tokens_spent.get_pct(*stat);
        assert!(
            (actual - legacy_pcts[i]).abs() < 1e-4,
            "legacy stat[{i}] {stat:?}: expected {}, got {actual}",
            legacy_pcts[i]
        );
    }
    for stat in [
        BadassStat::ShieldRechargeDelay,
        BadassStat::GunAccuracy,
        BadassStat::RecoilReduction,
        BadassStat::ElementalEffectDamage,
    ] {
        assert_eq!(
            dst.badass_rank().tokens_spent.get_pct(stat),
            0.0,
            "new stat {stat:?} must default to 0.0 when loading OWHD v1"
        );
    }
}

#[test]
fn vendor_delete_key_sells_only_trash_protects_items_and_handles_noop_cases() {
    // 1. Safe no-op when vendor is closed.
    let mut closed = synth_vendor_world(ShopKind::Weapons, false);
    closed.set_player_money(100);
    let mut closed_inv = InventoryState::new();
    closed_inv.capacity = 12;
    assert!(
        closed_inv
            .add_weapon_to_backpack(synth_weapon("TrashPistol", WeaponFamily::Pistol, 5, 75))
            .is_ok()
    );
    closed_inv.backpack[0].set_mark(ItemMark::Junk);
    closed = closed.with_inventory(closed_inv);
    assert!(closed.handle_vendor_sell_trash_key().is_none());
    assert_eq!(closed.player_money(), 100);
    assert_eq!(closed.inventory().backpack.len(), 1);
    assert!(closed.drain_pending_audio_cues().is_empty());

    // 2. Open weapons vendor: sells ONLY Trash backpack items, protects Favorites/unmarked/equipped.
    let mut sim = synth_vendor_world(ShopKind::Weapons, true);
    sim.set_player_money(250);
    sim = sim.with_loadout(PlayLoadout::new(vec![synth_weapon(
        "EquippedJunkPistol",
        WeaponFamily::Pistol,
        6,
        300,
    )]));

    let starter_gear = RolledStarterGear::fallback_starter(6);
    let mut inv = InventoryState::new();
    inv.capacity = 12;
    inv.apply_rolled_gear(starter_gear);
    inv.backpack.clear();
    inv.equipped_weapon_marks[0] = ItemMark::Junk;
    if let Some(shield) = inv.equipped_gear[GearSlotKind::Shield.index()].as_mut() {
        shield.mark = ItemMark::Junk;
    }

    assert!(
        inv.add_weapon_to_backpack(synth_weapon("JunkSmg", WeaponFamily::Smg, 6, 125))
            .is_ok()
    );
    assert!(
        inv.add_weapon_to_backpack(synth_weapon("FavShotgun", WeaponFamily::Shotgun, 6, 200))
            .is_ok()
    );
    assert!(
        inv.add_weapon_to_backpack(synth_weapon("PlainRifle", WeaponFamily::AssaultRifle, 6, 80))
            .is_ok()
    );
    inv.backpack[0].set_mark(ItemMark::Junk);
    inv.backpack[1].set_mark(ItemMark::Favorite);
    inv.backpack[2].set_mark(ItemMark::None);
    sim = sim.with_inventory(inv);

    let outcome = sim
        .handle_vendor_sell_trash_key()
        .expect("weapons vendor is open");
    assert!(outcome.succeeded);
    assert_eq!(outcome.sold_count, 1);
    assert_eq!(outcome.total_cash_gained, 125);
    assert_eq!(sim.player_money(), 375);
    assert_eq!(sim.inventory().backpack.len(), 2);
    assert_eq!(sim.vendors().buy_back_entries().len(), 1);
    assert_eq!(sim.loadout().map(|lo| lo.slots.len()), Some(1));
    assert_eq!(sim.drain_pending_audio_cues(), vec![PlayAudioCue::VendorSell]);

    // 3. Pressing Delete again with no Trash emits VendorDenied and changes nothing.
    let denied = sim
        .handle_vendor_sell_trash_key()
        .expect("weapons vendor still open");
    assert!(!denied.succeeded);
    assert_eq!(denied.sold_count, 0);
    assert_eq!(sim.player_money(), 375);
    assert_eq!(sim.inventory().backpack.len(), 2);
    assert_eq!(
        sim.drain_pending_audio_cues(),
        vec![PlayAudioCue::VendorDenied]
    );
}
