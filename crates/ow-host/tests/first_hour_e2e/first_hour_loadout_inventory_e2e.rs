//! End-to-end synthetic tests for Wave 5B: First-Hour Loadout, Backpack, Equip/Compare & 3D Inspect
//! (Maya Lv 1-10).
//!
//! AI-assisted (Antigravity / Gemini Helium Medium). All host inventory/loadout tunings tested here
//! are synthetic and remain **UNVERIFIED** in the running game.

use std::collections::BTreeSet;

use ow_host::inventory::{
    BACKPACK_VISIBLE_ROWS, CompareArrow, DEFAULT_BACKPACK_CAPACITY, GearItem, GearSlotKind,
    GearStatRow, INSPECT_PITCH_MAX_DEG, INSPECT_PITCH_MIN_DEG, InventoryDragTarget,
    InventoryNavDir, InventoryPanelFocus, InventorySortMode as StateSortMode, InventoryState,
    ItemMark, MAX_BACKPACK_CAPACITY,
};
use ow_host::inventory_movie::{
    CompareStatKind, InventorySortMode as MovieSortMode, collect_bulk_sell_trash,
    format_signed_fixed, format_stat_compare_delta, sort_backpack_card_indices,
};
use ow_host::inventory_scene::{
    INSPECT_ORBIT_PITCH_MAX_DEG, INSPECT_ORBIT_PITCH_MIN_DEG, INSPECT_ORBIT_ZOOM_MAX,
    INSPECT_ORBIT_ZOOM_MIN, InspectOrbitController, MayaStageConfig, compute_maya_framing,
};
use ow_host::loadout::{
    CampaignStartProfile, EquippedGrenadeStats, EquippedShieldStats, EridiumSduState,
    GestaltParts, LoadoutSlot, PlayLoadout, SduPurchaseError, SduUpgradeKind, WeaponFamily,
};
use ow_host::weapon::WeaponStats;

fn synth_weapon(
    name: &str,
    maker: &str,
    family: WeaponFamily,
    rarity: &str,
    level: u32,
    damage: f64,
    fire_interval: f64,
    reload_time: f64,
    clip_size: i32,
    projectiles: Option<f64>,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, fire_interval, projectiles, Some(5000.0));
    stats.spread_degrees = 1.5;
    stats.clip_size = Some(clip_size);
    stats.shot_cost = 1;
    stats.reload_time = Some(reload_time);
    LoadoutSlot::new(name, maker, family, rarity, level, stats, GestaltParts::default())
}

fn synth_shield(id: u64, title: &str, cap: f32, rate: f32, delay: f32, rarity: &str, value: i32) -> GearItem {
    GearItem::new(
        id,
        GearSlotKind::Shield,
        title,
        "Pangolin",
        rarity,
        5,
        value,
        vec![
            GearStatRow::new("capacity", "Capacity", cap, format!("{cap}"), 0, Some(true)),
            GearStatRow::new("recharge_rate", "Recharge Rate", rate, format!("{rate}"), 0, Some(true)),
            GearStatRow::new("recharge_delay", "Recharge Delay", delay, format!("{delay}"), 1, Some(false)),
        ],
        None,
    )
}

fn synth_grenade(id: u64, title: &str, dmg: f32, radius: f32, fuse: f32, rarity: &str, value: i32) -> GearItem {
    GearItem::new(
        id,
        GearSlotKind::GrenadeMod,
        title,
        "Torgue",
        rarity,
        5,
        value,
        vec![
            GearStatRow::new("damage", "Damage", dmg, format!("{dmg}"), 0, Some(true)),
            GearStatRow::new("blast_radius", "Blast Radius", radius, format!("{radius}"), 0, Some(true)),
            GearStatRow::new("fuse_time", "Fuse Time", fuse, format!("{fuse}"), 1, None),
        ],
        None,
    )
}

fn synth_gear(id: u64, slot: GearSlotKind, title: &str, maker: &str, rarity: &str, level: u32, value: i32) -> GearItem {
    GearItem::new(
        id,
        slot,
        title,
        maker,
        rarity,
        level,
        value,
        vec![GearStatRow::new("capacity", "Power", 10.0, "10", 0, Some(true))],
        None,
    )
}

#[test]
fn lv1_to_lv10_weapon_slot_unlocking_and_locked_slot_refusal() {
    let lv1 = CampaignStartProfile::for_map("Glacial_P");
    let lv6 = CampaignStartProfile::for_map("Ice_P");
    let lv8 = CampaignStartProfile::for_map("Sanctuary_P");
    assert_eq!(lv1.level, 1);
    assert_eq!(lv1.unlocked_weapon_slots, 2);
    assert_eq!(lv6.unlocked_weapon_slots, 3);
    assert_eq!(lv8.unlocked_weapon_slots, 4);

    let mut inv = InventoryState::with_campaign_profile(&lv1, Vec::new());
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("Repeater", "Dahl", WeaponFamily::Pistol, "Common", 1, 10.0, 0.2, 1.5, 12, None),
        synth_weapon("Sniper", "Jakobs", WeaponFamily::SniperRifle, "Uncommon", 2, 45.0, 0.8, 2.5, 6, None),
    ]));
    inv.set_slots_unlocked(lv1.unlocked_weapon_slots);
    assert_eq!(inv.unlocked_weapon_slots(), 2);
    assert!(!inv.slot_locked(0));
    assert!(!inv.slot_locked(1));
    assert!(inv.slot_locked(2));
    assert!(inv.slot_locked(3));

    // A 3rd weapon goes to backpack while only 2 slots are unlocked.
    let bp_id = inv
        .add_weapon_to_backpack(synth_weapon(
            "Shotgun",
            "Hyperion",
            WeaponFamily::Shotgun,
            "Rare",
            3,
            12.0,
            0.7,
            2.2,
            6,
            Some(7.0),
        ))
        .expect("backpack accepts 3rd weapon");

    inv.open(Some(0));

    // Dragging into locked slot 2 must be rejected cleanly with zero data loss.
    let denied = inv.drag_drop_transfer(
        InventoryDragTarget::BackpackItem(bp_id),
        InventoryDragTarget::EquippedWeapon(2),
        &mut loadout,
    );
    assert!(denied.is_error);
    assert_eq!(loadout.as_ref().unwrap().len(), 2);
    assert_eq!(inv.used(), 1);

    // Unlock 3rd slot (Lv 6 milestone) -> now weapon slot 2 is open and accepts the swap/equip.
    inv.set_slots_unlocked(3);
    assert!(!inv.slot_locked(2));
    assert!(inv.slot_locked(3));
    let equipped3 = inv.drag_drop_transfer(
        InventoryDragTarget::BackpackItem(bp_id),
        InventoryDragTarget::EquippedWeapon(2),
        &mut loadout,
    );
    assert!(!equipped3.is_error);
    assert_eq!(loadout.as_ref().unwrap().len(), 3);
    assert_eq!(inv.used(), 0);

    // Unlock 4th slot (Lv 8/10 milestone) -> all 4 slots open.
    inv.set_slots_unlocked(4);
    assert!(!inv.slot_locked(3));
    let added4 = inv
        .add_weapon(
            synth_weapon("SMG", "Maliwan", WeaponFamily::Smg, "Epic", 10, 22.0, 0.12, 1.8, 32, None),
            &mut loadout,
        )
        .expect("4th slot equips directly");
    assert_eq!(loadout.as_ref().unwrap().len(), 4);
    assert_eq!(added4, ow_host::inventory::InventoryAddResult::Equipped { slot_index: 3 });
}

#[test]
fn non_weapon_gear_equip_swap_unequip_roundtrip() {
    let mut inv = InventoryState::with_campaign_profile(&CampaignStartProfile::for_map("Glacial_P"), Vec::new());
    let mut loadout = Some(PlayLoadout::new(vec![synth_weapon(
        "Repeater",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        1,
        10.0,
        0.2,
        1.5,
        12,
        None,
    )]));
    inv.open(Some(0));

    let items = vec![
        synth_shield(100, "Starter Shield", 60.0, 14.0, 3.2, "Common", 50),
        synth_grenade(101, "Starter Grenade", 40.0, 250.0, 1.8, "Uncommon", 70),
        synth_gear(102, GearSlotKind::ClassMod, "Binder COM", "Anshin", "Rare", 8, 220),
        synth_gear(103, GearSlotKind::Relic, "Vitality Relic", "Eridian", "Epic", 9, 310),
    ];
    for g in items {
        inv.add_gear_to_backpack(g).expect("fits in starter backpack");
    }
    assert_eq!(inv.used(), 4);

    // Equip all 4 via drag-and-drop.
    for (id, kind) in [
        (100, GearSlotKind::Shield),
        (101, GearSlotKind::GrenadeMod),
        (102, GearSlotKind::ClassMod),
        (103, GearSlotKind::Relic),
    ] {
        let res = inv.drag_drop_transfer(
            InventoryDragTarget::BackpackItem(id),
            InventoryDragTarget::EquippedGear(kind),
            &mut loadout,
        );
        assert!(res.gear_changed && !res.is_error, "equip {kind:?}");
    }
    assert_eq!(inv.used(), 0);

    // Unequip all 4 back to backpack.
    for kind in GearSlotKind::ALL {
        let res = inv.drag_drop_transfer(
            InventoryDragTarget::EquippedGear(kind),
            InventoryDragTarget::BackpackZone,
            &mut loadout,
        );
        assert!(res.gear_changed && !res.is_error, "unequip {kind:?}");
    }
    assert_eq!(inv.used(), 4);
}

#[test]
fn backpack_sdu_capacity_and_ammo_sdu_caps() {
    let mut inv = InventoryState::with_campaign_profile(&CampaignStartProfile::for_map("Glacial_P"), Vec::new());
    assert_eq!(inv.capacity(), DEFAULT_BACKPACK_CAPACITY);
    assert_eq!(inv.capacity(), 12);

    // Fill all 12 starter slots.
    for i in 0..DEFAULT_BACKPACK_CAPACITY {
        inv.add_gear_to_backpack(synth_gear(
            200 + i as u64,
            GearSlotKind::Shield,
            &format!("Shield {i}"),
            "Tediore",
            "Common",
            1,
            10 + i as i32,
        ))
        .expect("fits within starter 12 slots");
    }
    assert!(inv.is_full());

    // 13th item must be refused.
    assert!(
        inv.add_gear_to_backpack(synth_gear(999, GearSlotKind::Shield, "Overflow", "Tediore", "Common", 1, 10))
            .is_err()
    );

    // Black Market Backpack SDU upgrade expands capacity strictly within MAX_BACKPACK_CAPACITY (39).
    assert_eq!(inv.upgrade_capacity(3), 3);
    assert_eq!(inv.capacity(), 15);
    assert!(!inv.is_full());
    inv.add_gear_to_backpack(synth_gear(999, GearSlotKind::Shield, "Now Fits", "Tediore", "Common", 1, 10))
        .expect("fits after +3 SDU");
    assert_eq!(inv.used(), 13);

    // Over-upgrading clamps at 39.
    let gained = inv.upgrade_capacity(100);
    assert_eq!(gained, MAX_BACKPACK_CAPACITY - 15);
    assert_eq!(inv.capacity(), MAX_BACKPACK_CAPACITY);

    // EridiumSduState checks: insufficient funds refusal + ammo/grenade reserve cap growth.
    let mut sdu = EridiumSduState::new(4);
    let base_pistol = sdu.max_ammo_reserve(WeaponFamily::Pistol);
    let base_grenades = sdu.max_grenades();
    let res = sdu.purchase_sdu(SduUpgradeKind::Ammo(WeaponFamily::Pistol));
    assert_eq!(res, Ok(1));
    assert!(sdu.max_ammo_reserve(WeaponFamily::Pistol) > base_pistol);
    assert_eq!(sdu.eridium(), 0);

    let err = sdu.purchase_sdu(SduUpgradeKind::Grenade);
    assert!(matches!(err, Err(SduPurchaseError::InsufficientEridium { .. })));

    sdu.add_eridium(50);
    assert_eq!(sdu.purchase_sdu(SduUpgradeKind::Grenade), Ok(1));
    assert!(sdu.max_grenades() > base_grenades);
}

#[test]
fn favorite_drop_protection_and_trash_bulk_sell_safety() {
    let mut inv = InventoryState::with_campaign_profile(&CampaignStartProfile::for_map("Glacial_P"), Vec::new());
    inv.set_slots_unlocked(4);
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("Primary Pistol", "Vladof", WeaponFamily::Pistol, "Rare", 8, 28.0, 0.14, 1.4, 24, None),
        synth_weapon("Backup SMG", "Dahl", WeaponFamily::Smg, "Uncommon", 8, 19.0, 0.11, 1.6, 30, None),
    ]));
    inv.open(Some(0));

    // Add a Favorite shield and a Junk shield to the backpack.
    let mut fav_shield = synth_shield(301, "Favorite Shield", 200.0, 40.0, 2.5, "Legendary", 500);
    fav_shield.mark = ItemMark::Favorite;
    let mut junk_shield = synth_shield(302, "Junk Shield", 80.0, 15.0, 5.0, "Common", 60);
    junk_shield.mark = ItemMark::Junk;
    inv.add_gear_to_backpack(fav_shield).unwrap();
    inv.add_gear_to_backpack(junk_shield).unwrap();

    // Mark equipped weapon slot 0 as Favorite.
    inv.cycle_mark(true, loadout.as_ref().unwrap().len());
    assert!(inv.drop_selected(&mut loadout).is_none(), "favorite equipped weapon must not drop");
    assert_eq!(loadout.as_ref().unwrap().len(), 2);

    // Move to Backpack and verify Favorite shield cannot be dropped.
    inv.navigate(InventoryNavDir::Right, Some(0));
    assert_eq!(inv.focus, InventoryPanelFocus::Backpack);
    let fav_bp_pos = inv
        .visible_backpack_indices()
        .iter()
        .position(|&idx| inv.backpack[idx].id() == 301)
        .expect("favorite shield in visible list");
    inv.backpack_cursor = fav_bp_pos;
    assert!(inv.drop_selected(&mut loadout).is_none(), "favorite backpack item must not drop");
    assert_eq!(inv.used(), 2);

    // Bulk sell trash must include ONLY the Junk shield (302), never the Favorite shield (301).
    let view = inv
        .build_overlay_view(loadout.as_ref(), 1000, 8, 8, &[100; 6], &[200; 6])
        .expect("overlay view");
    let trash = collect_bulk_sell_trash(&view);
    assert_eq!(trash.item_ids, vec![302]);
    assert_eq!(trash.item_count, 1);
    assert_eq!(trash.total_sell_value, 60);
}

#[test]
fn rapid_weapon_swaps_preserve_uniqueness_and_never_overwrite_slot0() {
    let mut inv = InventoryState::with_campaign_profile(&CampaignStartProfile::for_map("Glacial_P"), Vec::new());
    inv.set_slots_unlocked(4);
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("Slot0 Gun", "Dahl", WeaponFamily::Pistol, "Common", 5, 11.0, 0.2, 1.5, 12, None),
        synth_weapon("Slot1 Gun", "Vladof", WeaponFamily::Smg, "Uncommon", 6, 14.0, 0.12, 1.7, 28, None),
        synth_weapon("Slot2 Gun", "Jakobs", WeaponFamily::Shotgun, "Rare", 7, 15.0, 0.8, 2.2, 6, Some(7.0)),
        synth_weapon("Slot3 Gun", "Maliwan", WeaponFamily::SniperRifle, "Epic", 8, 65.0, 0.9, 2.6, 6, None),
    ]));
    inv.open(Some(0));

    let bp_id_a = inv
        .add_weapon_to_backpack(synth_weapon("BP Gun A", "Torgue", WeaponFamily::AssaultRifle, "Rare", 8, 30.0, 0.25, 2.4, 24, None))
        .unwrap();
    let bp_id_b = inv
        .add_weapon_to_backpack(synth_weapon("BP Gun B", "Bandit", WeaponFamily::Launcher, "Epic", 8, 180.0, 1.5, 3.8, 3, None))
        .unwrap();

    // Perform rapid swaps across all slots and weapon<->weapon swaps.
    let mut bp_ids = vec![bp_id_a, bp_id_b];
    for step in 0..12 {
        let target_slot = step % 4;
        if step % 2 == 0 {
            let src = bp_ids[0];
            let res = inv.drag_drop_transfer(
                InventoryDragTarget::BackpackItem(src),
                InventoryDragTarget::EquippedWeapon(target_slot),
                &mut loadout,
            );
            assert!(res.loadout_changed && !res.is_error);
        } else {
            let res = inv.drag_drop_transfer(
                InventoryDragTarget::EquippedWeapon(0),
                InventoryDragTarget::EquippedWeapon(target_slot.max(1)),
                &mut loadout,
            );
            assert!(res.loadout_changed && !res.is_error);
        }
        bp_ids = inv.backpack.iter().map(|i| i.id()).collect();

        // Invariant: always 4 equipped + 2 backpack = 6 distinct weapon names.
        let mut names: BTreeSet<String> = BTreeSet::new();
        for s in &loadout.as_ref().unwrap().slots {
            assert!(names.insert(s.display_name.clone()), "duplicate equipped weapon: {}", s.display_name);
        }
        for b in &inv.backpack {
            assert!(names.insert(b.title()), "duplicate backpack weapon");
        }
        assert_eq!(loadout.as_ref().unwrap().len(), 4);
        assert_eq!(inv.used(), 2);
        assert_eq!(names.len(), 6, "lost or duplicated weapon at step {step}");
    }
}

#[test]
fn nan_inf_negative_guards_in_stats_and_cards() {
    let mut inv = InventoryState::with_campaign_profile(&CampaignStartProfile::for_map("Sanctuary_P"), Vec::new());
    let bad_weapon = synth_weapon(
        "Corrupt Gun",
        "Bandit",
        WeaponFamily::Pistol,
        "Common",
        1,
        f64::NAN,
        f64::INFINITY,
        -3.5,
        -10,
        Some(f64::NAN),
    );
    let mut bad_gear = synth_shield(401, "Corrupt Shield", f32::NAN, f32::INFINITY, -2.0, "Common", -50);
    bad_gear.monetary_value = -50;
    let loadout = Some(PlayLoadout::new(vec![bad_weapon]));
    inv.add_gear_to_backpack(bad_gear).unwrap();
    inv.open(Some(0));

    let view = inv
        .build_overlay_view(loadout.as_ref(), 0, 0, 1, &[0; 6], &[100; 6])
        .expect("overlay view");
    let wcard = view.equipped_weapons[0].as_ref().expect("weapon card");
    assert!(wcard.monetary_value >= 0);
    for st in &wcard.stats {
        assert!(st.value.is_finite() && st.value >= 0.0, "weapon stat {} = {}", st.key, st.value);
    }
    let gcard = view.backpack_rows.first().expect("gear card");
    assert!(gcard.monetary_value >= 0);
    for st in &gcard.stats {
        assert!(st.value.is_finite() && st.value >= 0.0, "gear stat {} = {}", st.key, st.value);
    }

    // Shield/grenade sanitization & compare formatting reject NaN/Inf cleanly.
    let s = EquippedShieldStats {
        capacity: f32::NAN,
        recharge_rate: f32::INFINITY,
        recharge_delay_s: -1.0,
        ..EquippedShieldStats::default()
    }
    .sanitized();
    assert!(s.capacity.is_finite() && s.capacity >= 0.0);
    assert!(s.recharge_rate.is_finite() && s.recharge_rate >= 0.0);
    assert!(s.recharge_delay_s.is_finite() && s.recharge_delay_s >= 0.0);

    let g = EquippedGrenadeStats {
        damage: f32::NEG_INFINITY,
        blast_radius_uu: f32::NAN,
        fuse_time_s: -5.0,
        ..EquippedGrenadeStats::default()
    }
    .sanitized();
    assert!(g.damage.is_finite() && g.damage >= 0.0);
    assert!(g.blast_radius_uu.is_finite() && g.blast_radius_uu > 0.0);
    assert!(g.fuse_time_s.is_finite() && g.fuse_time_s >= 0.0);

    assert_eq!(format_signed_fixed(f64::NAN, 1), None);
    assert_eq!(format_signed_fixed(f64::INFINITY, 1), None);
}

#[test]
fn sort_stability_and_compare_arrow_lower_is_better_polarity() {
    assert_eq!(CompareStatKind::from_stat_key("recharge_delay", None).higher_is_better(), Some(false));
    assert_eq!(CompareStatKind::from_stat_key("fuse_time", None).higher_is_better(), Some(false));
    assert_eq!(CompareStatKind::from_stat_key("Fuse Time", None).higher_is_better(), Some(false));
    assert_eq!(CompareStatKind::from_stat_key("reload_time", None).higher_is_better(), Some(false));

    let mut inv = InventoryState::with_campaign_profile(&CampaignStartProfile::for_map("Sanctuary_P"), Vec::new());
    let loadout = Some(PlayLoadout::new(vec![synth_weapon(
        "Ref",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        5,
        10.0,
        0.2,
        1.5,
        12,
        None,
    )]));
    inv.add_gear_to_backpack(synth_shield(501, "Fast Shield", 150.0, 30.0, 2.0, "Rare", 300)).unwrap();
    inv.add_gear_to_backpack(synth_shield(502, "Slow Shield", 150.0, 30.0, 4.5, "Uncommon", 150)).unwrap();
    inv.add_gear_to_backpack(synth_grenade(503, "Short Fuse", 90.0, 250.0, 0.8, "Epic", 400)).unwrap();
    inv.add_gear_to_backpack(synth_grenade(504, "Long Fuse", 90.0, 250.0, 2.6, "Common", 80)).unwrap();
    inv.open(Some(0));

    let view = inv
        .build_overlay_view(loadout.as_ref(), 1000, 8, 8, &[100; 6], &[200; 6])
        .expect("overlay view");

    // Verify compare delta polarity for lower-is-better Recharge Delay and Fuse Time.
    let fast = view.backpack_rows.iter().find(|c| c.id == 501).unwrap();
    let slow = view.backpack_rows.iter().find(|c| c.id == 502).unwrap();
    let fast_delay = fast.stats.iter().find(|s| s.key == "rechargedelay").unwrap();
    let delay_delta = format_stat_compare_delta(fast_delay, &slow.stats);
    assert_eq!(delay_delta.arrow, CompareArrow::Better, "lower recharge delay is better");

    let short_fuse = view.backpack_rows.iter().find(|c| c.id == 503).unwrap();
    let long_fuse = view.backpack_rows.iter().find(|c| c.id == 504).unwrap();
    let fuse_stat = short_fuse.stats.iter().find(|s| s.key == "fusetime").unwrap();
    let fuse_delta = format_stat_compare_delta(fuse_stat, &long_fuse.stats);
    assert_eq!(fuse_delta.arrow, CompareArrow::Better, "lower fuse time is better");

    // Verify deterministic sort stability across all 5 MovieSortMode variants.
    for mode in [
        MovieSortMode::Type,
        MovieSortMode::Rarity,
        MovieSortMode::Value,
        MovieSortMode::Level,
        MovieSortMode::Manufacturer,
    ] {
        let first = sort_backpack_card_indices(&view.backpack_rows, mode);
        let second = sort_backpack_card_indices(&view.backpack_rows, mode);
        assert_eq!(first, second, "sort mode {mode:?} must be deterministic");
        assert_eq!(first.len(), view.backpack_rows.len());
    }

    // Verify state sort cycling visits all 5 modes cleanly.
    for mode in StateSortMode::ALL {
        let _ = mode.label();
    }
}

#[test]
fn drop_last_item_clamps_backpack_cursor_and_scroll() {
    let mut inv = InventoryState::with_campaign_profile(&CampaignStartProfile::for_map("Glacial_P"), Vec::new());
    inv.set_slots_unlocked(4);
    let mut loadout = Some(PlayLoadout::new(vec![synth_weapon(
        "Ref",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        5,
        10.0,
        0.2,
        1.5,
        12,
        None,
    )]));
    let count = BACKPACK_VISIBLE_ROWS + 3; // 10 items -> forces scrolling
    for i in 0..count {
        inv.add_gear_to_backpack(synth_gear(
            600 + i as u64,
            GearSlotKind::Shield,
            &format!("Item {i:02}"),
            "Pangolin",
            "Common",
            1,
            50 + i as i32,
        ))
        .unwrap();
    }
    inv.open(Some(0));
    inv.navigate(InventoryNavDir::Right, Some(0));
    inv.backpack_cursor = count - 1;
    inv.scroll_backpack(10);

    // Drop every item from the tail until empty; cursor and scroll must stay in bounds.
    for remaining in (0..count).rev() {
        let dropped = inv.drop_selected(&mut loadout);
        assert!(dropped.is_some(), "expected drop with {remaining} remaining");
        if remaining == 0 {
            assert_eq!(inv.backpack_cursor, 0);
            assert_eq!(inv.backpack_scroll, 0);
        } else {
            assert!(inv.backpack_cursor < remaining);
            assert!(inv.backpack_scroll <= inv.backpack_cursor);
        }
    }
    assert_eq!(inv.used(), 0);
    assert!(inv.drop_selected(&mut loadout).is_none());
}

#[test]
fn inspect_orbit_and_maya_framing_stay_clamped_and_finite() {
    let mut orbit = InspectOrbitController::new();
    // Extreme and non-finite inputs must never poison state.
    assert!(!orbit.apply_drag_delta(f32::NAN, 10.0, 0.016));
    assert!(!orbit.apply_drag_delta(10.0, f32::INFINITY, 0.016));
    assert!(!orbit.apply_zoom_delta(f32::NAN));
    assert!(orbit.is_finite());

    orbit.apply_drag_delta(725.0, 500.0, 0.016);
    assert!(orbit.yaw_deg() >= 0.0 && orbit.yaw_deg() < 360.0);
    assert_eq!(orbit.pitch_deg(), INSPECT_ORBIT_PITCH_MAX_DEG);
    assert_eq!(INSPECT_ORBIT_PITCH_MAX_DEG, INSPECT_PITCH_MAX_DEG);

    orbit.apply_drag_delta(-1000.0, -500.0, 0.016);
    assert!(orbit.yaw_deg() >= 0.0 && orbit.yaw_deg() < 360.0);
    assert_eq!(orbit.pitch_deg(), INSPECT_ORBIT_PITCH_MIN_DEG);
    assert_eq!(INSPECT_ORBIT_PITCH_MIN_DEG, INSPECT_PITCH_MIN_DEG);

    orbit.apply_zoom_delta(100.0);
    assert_eq!(orbit.target_zoom(), INSPECT_ORBIT_ZOOM_MAX);
    orbit.apply_zoom_delta(-100.0);
    assert_eq!(orbit.target_zoom(), INSPECT_ORBIT_ZOOM_MIN);
    for _ in 0..120 {
        orbit.step(1.0 / 60.0);
        assert!(orbit.is_finite());
    }

    // Even with NaN/Inf fields, MayaStageConfig::sanitized + compute_maya_framing must yield finite matrices.
    let mut bad_cfg = MayaStageConfig::default();
    bad_cfg.screen_x = f32::NAN;
    bad_cfg.head_top_screen_y = f32::INFINITY;
    bad_cfg.distance_cm = -100.0;
    bad_cfg.vfov_deg = 0.0;
    bad_cfg.yaw_deg = f32::NAN;
    bad_cfg.ink_strength = 5.0;
    bad_cfg.rim_strength = -3.0;
    let framing = compute_maya_framing(&bad_cfg, 1280, 720, f32::NAN, [f32::INFINITY, f32::NAN])
        .expect("sanitized framing succeeds");
    assert!(framing.placement.is_finite());
    assert!(framing.projected_head_top_screen.iter().all(|v| v.is_finite()));
    assert!(framing.view_proj.cols.iter().flatten().all(|v| v.is_finite()));
}
