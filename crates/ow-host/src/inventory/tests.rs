//! Owner: lane INV2 (`lane/inv2-inventory-backpack-state`). Synthetic unit tests for `ow_host::inventory`
//! (AGENTS.md rule 9: invented fixtures only).

use super::*;
use crate::loadout::GestaltParts;
use crate::weapon::WeaponStats;

const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<InventoryOverlayView>();
    is_send::<InventoryItemCardView>();
    is_send::<InventoryStatRowView>();
    is_send::<InventoryAmmoView>();
    is_send::<GearItem>();
    is_send::<BackpackItem>();
    is_send::<DroppedInventoryItem>();
    is_send::<InventoryActionOutcome>();
};

fn synth_weapon(
    name: &str,
    maker: &str,
    family: WeaponFamily,
    rarity: &str,
    level: u32,
    value: i32,
    damage: f64,
    pellets: Option<f64>,
    fire_interval: f64,
    reload: f64,
    clip: i32,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, fire_interval, pellets, Some(5000.0));
    stats.clip_size = Some(clip);
    stats.initial_clip = Some(clip);
    stats.reload_time = Some(reload);
    stats.spread_degrees = 1.2;
    let mut slot = LoadoutSlot::new(name, maker, family, rarity, level, stats, GestaltParts::default());
    slot.monetary_value = value;
    slot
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
        vec![GearStatRow::new(
            "capacity",
            "Capacity",
            320.0,
            "320",
            0,
            Some(true),
        )],
        Some("Synthetic test gear.".to_string()),
    )
}

#[test]
fn starter_siren_inventory_seeds_four_gear_slots_and_backup_items() {
    let extras = vec![
        synth_weapon("Snider", "Maliwan", WeaponFamily::SniperRifle, "Rare", 8, 120, 140.0, None, 0.9, 3.1, 6),
        synth_weapon("Bazooka", "Torgue", WeaponFamily::Launcher, "Uncommon", 8, 150, 420.0, None, 1.5, 4.2, 3),
    ];
    let inv = InventoryState::with_starter_items(8, extras);
    assert!(!inv.is_open());
    assert_eq!(inv.capacity(), DEFAULT_BACKPACK_CAPACITY);
    assert_eq!(inv.used(), 4, "2 backup gear items + 2 extra rolled weapons");
    for kind in GearSlotKind::ALL {
        let g = inv.equipped_gear[kind.index()].as_ref().expect("starter gear slot");
        assert_eq!(g.slot, kind);
        assert_eq!(g.level, 8);
        assert!(g.monetary_value > 0);
        assert!(!g.stats.is_empty());
    }
}

#[test]
fn all_five_bl2_sort_modes_order_filter_and_label_deterministically() {
    let mut inv = InventoryState::new();
    let w_pistol = synth_weapon("Iron", "Jakobs", WeaponFamily::Pistol, "Uncommon", 8, 80, 40.0, None, 0.2, 1.8, 8);
    let w_ar = synth_weapon("Rifle", "Bandit", WeaponFamily::AssaultRifle, "Rare", 8, 220, 32.0, None, 0.12, 2.9, 48);
    let w_smg = synth_weapon("Sub", "Dahl", WeaponFamily::Smg, "Rare", 8, 140, 26.0, None, 0.11, 2.1, 28);
    let g_shield = synth_gear(inv.alloc_id(), GearSlotKind::Shield, "Shield A", "Anshin", "Epic", 8, 300);
    let g_relic = synth_gear(inv.alloc_id(), GearSlotKind::Relic, "Relic B", "Eridian", "Common", 8, 60);

    let id_p = inv.alloc_id();
    let id_a = inv.alloc_id();
    let id_s = inv.alloc_id();
    inv.backpack.push(BackpackItem::Weapon { id: id_p, slot: Box::new(w_pistol), mark: ItemMark::None });
    inv.backpack.push(BackpackItem::Gear(g_shield));
    inv.backpack.push(BackpackItem::Weapon { id: id_a, slot: Box::new(w_ar), mark: ItemMark::None });
    inv.backpack.push(BackpackItem::Gear(g_relic));
    inv.backpack.push(BackpackItem::Weapon { id: id_s, slot: Box::new(w_smg), mark: ItemMark::None });

    inv.open(Some(0));
    let ammo = [100; 6];
    let caps = [200; 6];

    // 1. ALL: weapons first (Rare smg > Rare ar by desc category key tie-break, then Uncommon pistol),
    //    then gear by category key asc (artifact Relic < shield Shield).
    assert_eq!(inv.sort_mode, InventorySortMode::All);
    let v_all = inv.build_overlay_view(None, 250, 8, 8, &ammo, &caps).unwrap();
    let titles_all: Vec<&str> = v_all.backpack_rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles_all,
        vec!["Dahl Sub", "Bandit Rifle", "Jakobs Iron", "Relic B", "Shield A"]
    );
    assert_eq!(v_all.backpack_rows[0].category_header.as_deref(), Some("WEAPONS"));
    assert_eq!(v_all.backpack_rows[3].category_header.as_deref(), Some("RELICS"));
    assert_eq!(v_all.backpack_rows[4].category_header.as_deref(), Some("SHIELDS"));

    // 2. TYPES: weapons only, sorted by category key asc (ar < pistol < smg).
    inv.cycle_sort(1);
    assert_eq!(inv.sort_mode, InventorySortMode::Types);
    let v_types = inv.build_overlay_view(None, 250, 8, 8, &ammo, &caps).unwrap();
    let titles_types: Vec<&str> = v_types.backpack_rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles_types, vec!["Bandit Rifle", "Jakobs Iron", "Dahl Sub"]);
    assert_eq!(v_types.backpack_rows[0].category_header.as_deref(), Some("ASSAULT RIFLES"));
    assert_eq!(v_types.backpack_rows[1].category_header.as_deref(), Some("PISTOLS"));
    assert_eq!(v_types.backpack_rows[2].category_header.as_deref(), Some("SUB-MACHINE GUNS"));

    // 3. BRANDS: alphabetical manufacturer (Anshin, Bandit -> "BANDIT MADE", Dahl, Eridian, Jakobs).
    inv.cycle_sort(1);
    assert_eq!(inv.sort_mode, InventorySortMode::Brands);
    let v_brands = inv.build_overlay_view(None, 250, 8, 8, &ammo, &caps).unwrap();
    let headers_brands: Vec<Option<&str>> = v_brands
        .backpack_rows
        .iter()
        .map(|r| r.category_header.as_deref())
        .collect();
    assert_eq!(
        headers_brands,
        vec![
            Some("ANSHIN"),
            Some("BANDIT MADE"),
            Some("DAHL"),
            Some("ERIDIAN"),
            Some("JAKOBS"),
        ]
    );

    // 4. ITEMS: non-weapons only (Relic before Shield).
    inv.cycle_sort(1);
    assert_eq!(inv.sort_mode, InventorySortMode::Items);
    let v_items = inv.build_overlay_view(None, 250, 8, 8, &ammo, &caps).unwrap();
    let titles_items: Vec<&str> = v_items.backpack_rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(titles_items, vec!["Relic B", "Shield A"]);

    // 5. VALUE: headerless, highest monetary value first (300, 220, 140, 80, 60).
    inv.cycle_sort(1);
    assert_eq!(inv.sort_mode, InventorySortMode::Value);
    let v_val = inv.build_overlay_view(None, 250, 8, 8, &ammo, &caps).unwrap();
    let vals: Vec<i32> = v_val.backpack_rows.iter().map(|r| r.monetary_value).collect();
    assert_eq!(vals, vec![300, 220, 140, 80, 60]);
    assert!(v_val.backpack_rows.iter().all(|r| r.category_header.is_none()));

    // Wraps cleanly back to ALL.
    inv.cycle_sort(1);
    assert_eq!(inv.sort_mode, InventorySortMode::All);
    inv.cycle_sort(-1);
    assert_eq!(inv.sort_mode, InventorySortMode::Value);
}

#[test]
fn card_rounding_and_multipellets_compare_match_bl2_item_card_rules() {
    assert_eq!(card_round_ceil(20.1), 21.0);
    assert_eq!(card_round_floor(12.9), 12.0);
    assert_eq!(card_round_half_up(2.35, 1), 2.4);
    assert_eq!(card_round_half_up(1e-9, 1), 0.0);

    // 21x7 shotgun (147 total) must show Better arrow against 25x2 (50 total), even though 21 < 25!
    // Reload Speed 1.8 must show Better arrow against 2.4 (lower is better)!
    let equipped = synth_weapon("Double", "Jakobs", WeaponFamily::Shotgun, "Uncommon", 8, 100, 24.2, Some(2.0), 0.5, 2.4, 6);
    let candidate = synth_weapon("Octo", "Tediore", WeaponFamily::Shotgun, "Rare", 8, 150, 20.4, Some(7.0), 0.5, 1.8, 6);

    let mut loadout = Some(PlayLoadout::new(vec![equipped]));
    let mut inv = InventoryState::new();
    let id = inv.alloc_id();
    inv.backpack.push(BackpackItem::Weapon {
        id,
        slot: Box::new(candidate),
        mark: ItemMark::None,
    });
    inv.open(Some(0));
    inv.switch_panel();
    inv.toggle_compare();

    let view = inv
        .build_overlay_view(loadout.as_ref(), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    let sel = view.selected_card.as_ref().expect("selected card");
    let cmp = view.compare_card.as_ref().expect("compare card");
    assert_eq!(sel.stats[0].display, "21x7");
    assert_eq!(cmp.stats[0].display, "25x2");
    assert_eq!(sel.stats[0].compare, CompareArrow::Better, "21x7 > 25x2 total damage");
    assert_eq!(sel.stats[2].compare, CompareArrow::Equal, "identical fire rate");
    assert_eq!(sel.stats[3].compare, CompareArrow::Better, "1.8s reload < 2.4s reload");
    assert_eq!(sel.stats[4].compare, CompareArrow::Equal, "identical magazine");
    assert_eq!(view.ammo_pools.len(), 7);
    assert!(view.ammo_pools[3].active, "Shotgun ammo pool must highlight for selected shotgun");

    // Cleanly equips into open slot 2 when < 4 equipped weapons!
    let outcome = inv.confirm_action(&mut loadout);
    assert!(outcome.loadout_changed);
    assert!(outcome.active_slot_changed);
    assert_eq!(outcome.audio_cue, Some(WorldAudioCue::InventoryEquip));
    assert_eq!(loadout.as_ref().unwrap().len(), 2);
    assert_eq!(loadout.as_ref().unwrap().active_index(), 1);
    assert_eq!(inv.used(), 0);
}

#[test]
fn full_loadout_two_step_weapon_swap_gear_swap_marks_and_drop_preserve_integrity() {
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("Gun 1", "Vladof", WeaponFamily::Pistol, "Common", 8, 40, 20.0, None, 0.2, 2.0, 12),
        synth_weapon("Gun 2", "Dahl", WeaponFamily::Smg, "Common", 8, 50, 18.0, None, 0.12, 2.2, 25),
        synth_weapon("Gun 3", "Jakobs", WeaponFamily::AssaultRifle, "Uncommon", 8, 70, 35.0, None, 0.15, 2.5, 20),
        synth_weapon("Gun 4", "Tediore", WeaponFamily::Shotgun, "Uncommon", 8, 80, 15.0, Some(6.0), 0.6, 1.9, 4),
    ]));
    let mut inv = InventoryState::with_starter_items(
        8,
        vec![synth_weapon(
            "Snider",
            "Maliwan",
            WeaponFamily::SniperRifle,
            "Rare",
            8,
            180,
            160.0,
            None,
            0.8,
            3.0,
            6,
        )],
    );
    inv.open(Some(0));

    // Focus Backpack, mark the Sniper Rifle as Favorite, press Confirm -> enters target slot pick!
    inv.switch_panel();
    assert_eq!(inv.focus, InventoryPanelFocus::Backpack);
    assert!(inv.cycle_mark(true, 4));
    let stage = inv.confirm_action(&mut loadout);
    assert!(!stage.loadout_changed);
    assert!(inv.pending_equip_source_id.is_some());
    assert_eq!(inv.focus, InventoryPanelFocus::Equipped);
    assert_eq!(stage.toast.as_deref(), Some("SELECT WEAPON SLOT 1-4 TO SWAP"));

    // Move to slot 2 (index 1) and confirm swap!
    inv.move_selection(1, 4);
    assert_eq!(inv.equipped_cursor, 1);
    let swapped = inv.confirm_action(&mut loadout);
    assert!(swapped.loadout_changed);
    assert_eq!(swapped.audio_cue, Some(WorldAudioCue::InventoryEquip));
    assert_eq!(loadout.as_ref().unwrap().slots[1].formatted_title(), "Maliwan Snider");
    assert_eq!(inv.equipped_weapon_marks[1], ItemMark::Favorite, "mark moves with weapon");
    assert!(
        inv.backpack.iter().any(|i| i.title() == "Dahl Gun 2"),
        "displaced Gun 2 must move into backpack"
    );

    // Switch back to Backpack, select Pangolin Turtle Shield (gear) -> swaps immediately into Shield slot!
    inv.switch_panel();
    inv.cycle_sort(3); // All -> Types -> Brands -> Items (gear only)
    assert_eq!(inv.sort_mode, InventorySortMode::Items);
    // Items order: Grenade Mod ("mod") before Shield ("shield") -> move down 1 to Shield.
    inv.move_selection(1, 4);
    let gear_swap = inv.confirm_action(&mut loadout);
    assert!(gear_swap.gear_changed);
    assert_eq!(inv.equipped_gear[GearSlotKind::Shield.index()].as_ref().unwrap().title, "Pangolin Turtle Shield");
    assert!(inv.backpack.iter().any(|i| i.title() == "Anshin Adaptive Shield"));

    // Mark junk on selected backpack item, then drop it!
    assert!(inv.cycle_mark(false, 4));
    let used_before_drop = inv.used();
    let (dropped, loadout_changed) = inv.drop_selected(&mut loadout).expect("drop backpack item");
    assert!(!loadout_changed);
    assert_eq!(inv.used(), used_before_drop - 1);
    assert!(!dropped.title().is_empty());

    // Cannot drop last remaining equipped weapon.
    let mut single_lo = Some(PlayLoadout::new(vec![synth_weapon(
        "Solo",
        "Vladof",
        WeaponFamily::Pistol,
        "Common",
        8,
        30,
        20.0,
        None,
        0.2,
        2.0,
        10,
    )]));
    inv.switch_panel();
    inv.equipped_cursor = 0;
    assert!(inv.drop_selected(&mut single_lo).is_none());
    assert_eq!(single_lo.as_ref().unwrap().len(), 1);
}

#[test]
fn capacity_upgrades_clamp_at_39_and_full_backpack_refuses_new_weapons() {
    let mut inv = InventoryState::new();
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("W1", "Vladof", WeaponFamily::Pistol, "Common", 8, 20, 10.0, None, 0.2, 2.0, 10),
        synth_weapon("W2", "Vladof", WeaponFamily::Pistol, "Common", 8, 20, 10.0, None, 0.2, 2.0, 10),
        synth_weapon("W3", "Vladof", WeaponFamily::Pistol, "Common", 8, 20, 10.0, None, 0.2, 2.0, 10),
        synth_weapon("W4", "Vladof", WeaponFamily::Pistol, "Common", 8, 20, 10.0, None, 0.2, 2.0, 10),
    ]));
    for i in 0..DEFAULT_BACKPACK_CAPACITY {
        let w = synth_weapon(&format!("BP{i}"), "Dahl", WeaponFamily::Smg, "Common", 8, 25, 12.0, None, 0.15, 2.0, 20);
        let res = inv.add_weapon(w, &mut loadout);
        assert!(matches!(res, Ok(InventoryAddResult::Backpack { .. })));
    }
    assert!(inv.is_full());

    // 13th weapon rejected cleanly with Err(slot).
    let overflow = synth_weapon("Overflow", "Hyperion", WeaponFamily::Pistol, "Rare", 8, 90, 30.0, None, 0.2, 2.0, 14);
    let err = inv.add_weapon(overflow.clone(), &mut loadout).unwrap_err();
    assert_eq!(err.formatted_title(), "Hyperion Overflow");

    // Upgrade capacity +3 -> now accepts the overflow weapon!
    assert_eq!(inv.upgrade_capacity(3), 3);
    assert_eq!(inv.capacity(), 15);
    assert!(inv.add_weapon(overflow, &mut loadout).is_ok());
    assert_eq!(inv.used(), 13);

    // Clamps cleanly at MAX_BACKPACK_CAPACITY (39).
    assert_eq!(inv.upgrade_capacity(100), MAX_BACKPACK_CAPACITY - 15);
    assert_eq!(inv.capacity(), MAX_BACKPACK_CAPACITY);
    assert_eq!(inv.upgrade_capacity(3), 0);
}
