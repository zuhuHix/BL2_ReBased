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
    is_send::<BankVault>();
    is_send::<SecretStash>();
    is_send::<StorageTransferError>();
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

#[test]
fn weapon_card_view_emits_element_status_rows_exact_accuracy_flavor_and_markup() {
    let mut fire_gun = synth_weapon("Ember", "Maliwan", WeaponFamily::Smg, "Rare", 8, 180, 28.0, None, 0.12, 2.2, 24);
    fire_gun.card_element = Some("fire".to_string());
    fire_gun.card_status_dps = Some(19.34);
    fire_gun.card_status_chance = Some(14.56);
    fire_gun.card_accuracy = Some(93.45);
    fire_gun.card_text_lines = vec![
        "Burns bright.".to_string(),
        "2.2x Weapon Zoom".to_string(),
        "Consumes 2 ammo per shot.".to_string(),
    ];
    fire_gun.card_fun_stats_markup = Some("\u{2022} <font color=\"#FF0000\">Burns bright.</font>".to_string());

    let mut shock_gun = synth_weapon("Arc", "Maliwan", WeaponFamily::Pistol, "Rare", 8, 160, 32.0, None, 0.25, 1.8, 12);
    shock_gun.card_element = Some("shock".to_string());
    shock_gun.card_status_dps = Some(22.1);
    shock_gun.card_status_chance = Some(18.0);

    let mut corr_gun = synth_weapon("Acid", "Dahl", WeaponFamily::AssaultRifle, "Rare", 8, 170, 30.0, None, 0.15, 2.5, 30);
    corr_gun.card_element = Some("corrosive".to_string());
    corr_gun.card_status_dps = Some(16.8);
    corr_gun.card_status_chance = Some(12.4);

    let mut slag_gun = synth_weapon("Slagger", "Maliwan", WeaponFamily::SniperRifle, "Epic", 8, 220, 120.0, None, 0.9, 3.0, 6);
    slag_gun.card_element = Some("slag".to_string());
    slag_gun.card_status_chance = Some(48.7);

    let mut expl_gun = synth_weapon("Boom", "Torgue", WeaponFamily::Shotgun, "Uncommon", 8, 110, 40.0, Some(6.0), 0.7, 2.8, 6);
    expl_gun.card_element = Some("explosive".to_string());

    let loadout = PlayLoadout::new(vec![fire_gun, shock_gun, corr_gun, slag_gun]);
    let mut inv = InventoryState::new();
    let _ = inv.add_weapon_to_backpack(expl_gun);
    inv.open(Some(0));
    let view = inv
        .build_overlay_view(Some(&loadout), 100, 5, 8, &[100; 6], &[200; 6])
        .unwrap();

    // Fire gun: exact accuracy (93.5 overrides spread 1.2 -> 88.0), 2 elemental status rows, flavor & HTML markup.
    let fire = view.equipped_weapons[0].as_ref().unwrap();
    assert_eq!(fire.element.as_deref(), Some("fire"));
    assert_eq!(fire.stats[1].key, "accuracy");
    assert_eq!(fire.stats[1].display, "93.5");
    assert_eq!(fire.stats.len(), 7);
    assert_eq!(fire.stats[5].label, "Burn Damage / sec.");
    assert_eq!(fire.stats[5].display, "19.3");
    assert_eq!(fire.stats[5].icon, "elementFire");
    assert_eq!(fire.stats[6].label, "Ignite Chance");
    assert_eq!(fire.stats[6].display, "14.6%");
    assert_eq!(fire.stats[6].icon, "elementFire");
    assert_eq!(
        fire.flavor.as_deref(),
        Some("Burns bright.; 2.2x Weapon Zoom; Consumes 2 ammo per shot.")
    );
    assert_eq!(
        fire.fun_stats_markup.as_deref(),
        Some("\u{2022} <font color=\"#FF0000\">Burns bright.</font>")
    );

    // Shock gun status rows + fallback accuracy from spread_degrees (1.2 -> 88.0).
    let shock = view.equipped_weapons[1].as_ref().unwrap();
    assert_eq!(shock.element.as_deref(), Some("shock"));
    assert_eq!(shock.stats[1].display, "88.0");
    assert_eq!(shock.stats[5].label, "Shock Damage / sec.");
    assert_eq!(shock.stats[5].icon, "elementShock");
    assert_eq!(shock.stats[6].label, "Electrocute Chance");
    assert_eq!(shock.stats[6].icon, "elementShock");

    // Corrosive gun status rows.
    let corr = view.equipped_weapons[2].as_ref().unwrap();
    assert_eq!(corr.element.as_deref(), Some("corrosive"));
    assert_eq!(corr.stats[5].label, "Corrode Damage / sec.");
    assert_eq!(corr.stats[5].icon, "elementCorrosive");
    assert_eq!(corr.stats[6].label, "Corrode Chance");
    assert_eq!(corr.stats[6].icon, "elementCorrosive");

    // Slag gun emits only Slag chance row with elementSlag icon.
    let slag = view.equipped_weapons[3].as_ref().unwrap();
    assert_eq!(slag.element.as_deref(), Some("slag"));
    assert_eq!(slag.stats.len(), 6);
    assert_eq!(slag.stats[5].label, "Chance to Slag");
    assert_eq!(slag.stats[5].display, "48.7%");
    assert_eq!(slag.stats[5].icon, "elementSlag");

    // Explosive gun carries element badge with no DoT status rows.
    let expl = &view.backpack_rows[0];
    assert_eq!(expl.element.as_deref(), Some("explosive"));
    assert_eq!(expl.stats.len(), 5);

    // Gear stat icon parity (`item_card.js:46`).
    assert_eq!(gear_stat_icon("ampshotdrain"), "impactshield");
    assert_eq!(gear_stat_icon("ampdamage"), "weaponDamage");
}

#[test]
fn single_card_backpack_compare_arrows_always_computed_without_compare_active() {
    let equipped_w = synth_weapon("Base", "Dahl", WeaponFamily::Pistol, "Common", 8, 50, 20.0, None, 0.25, 2.5, 10);
    let better_w = synth_weapon("Upgrade", "Vladof", WeaponFamily::Pistol, "Rare", 8, 120, 35.0, None, 0.25, 1.9, 8);
    let loadout = PlayLoadout::new(vec![equipped_w]);

    let mut inv = InventoryState::with_starter_items(8, vec![better_w]);
    inv.open(Some(0));
    inv.switch_panel();
    assert!(!inv.compare_active);

    // Selected item 0 in ALL is the backpack weapon ("Vladof Upgrade") -> compare_card is None, yet arrows are populated!
    let view = inv
        .build_overlay_view(Some(&loadout), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert!(!view.compare_active);
    assert!(view.compare_card.is_none());
    let sel = view.selected_card.as_ref().expect("selected backpack weapon");
    assert_eq!(sel.stats[0].compare, CompareArrow::Better, "35 > 20 damage");
    assert_eq!(sel.stats[2].compare, CompareArrow::Equal, "identical fire rate");
    assert_eq!(sel.stats[3].compare, CompareArrow::Better, "1.9s < 2.5s reload");
    assert_eq!(sel.stats[4].compare, CompareArrow::Worse, "8 < 10 magazine");

    // Move down to the backup Shield in backpack -> arrows still computed against equipped Shield without compare_active!
    inv.move_selection(2, 1); // 0: weapon, 1: Longbow MIRV, 2: Pangolin Turtle Shield
    let view_gear = inv
        .build_overlay_view(Some(&loadout), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert!(view_gear.compare_card.is_none());
    let sel_shield = view_gear.selected_card.as_ref().expect("selected backup shield");
    assert_eq!(sel_shield.gear_slot, Some(GearSlotKind::Shield));
    assert_eq!(sel_shield.stats[0].compare, CompareArrow::Better, "higher Turtle capacity");
    assert_eq!(sel_shield.stats[1].compare, CompareArrow::Worse, "lower Turtle recharge rate");
    assert_eq!(sel_shield.stats[2].compare, CompareArrow::Worse, "longer Turtle recharge delay");
}

#[test]
fn monotonic_revision_and_zero_clone_cached_view_arc() {
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let mut loadout = Some(PlayLoadout::new(vec![synth_weapon(
        "Gun1",
        "Vladof",
        WeaponFamily::Pistol,
        "Common",
        8,
        40,
        20.0,
        None,
        0.2,
        2.0,
        12,
    )]));
    assert!(inv.revision >= 1);
    let ammo = [100; 6];
    let caps = [200; 6];
    assert!(inv.build_overlay_view_arc(loadout.as_ref(), 250, 8, 8, &ammo, &caps, 1).is_none());

    let r0 = inv.revision;
    inv.open(Some(0));
    assert!(inv.revision > r0);

    // Idle frames with identical inputs must return the exact same Arc pointer (O(1) cache hit).
    let a1 = inv
        .build_overlay_view_arc(loadout.as_ref(), 250, 8, 8, &ammo, &caps, 1)
        .unwrap();
    let a2 = inv
        .build_view_arc(loadout.as_ref(), 250, 8, 8, &ammo, &caps, 1)
        .unwrap();
    assert!(Arc::ptr_eq(&a1, &a2), "idle frames must reuse cached Arc<InventoryOverlayView>");
    assert_eq!(a1.revision, inv.revision);

    // Changing money, ammo, or loadout_revision invalidates the cache.
    let a_money = inv
        .build_overlay_view_arc(loadout.as_ref(), 300, 8, 8, &ammo, &caps, 1)
        .unwrap();
    assert!(!Arc::ptr_eq(&a1, &a_money));
    let mut ammo2 = ammo;
    ammo2[0] = 99;
    let a_ammo = inv
        .build_overlay_view_arc(loadout.as_ref(), 300, 8, 8, &ammo2, &caps, 1)
        .unwrap();
    assert!(!Arc::ptr_eq(&a_money, &a_ammo));
    let a_lo = inv
        .build_overlay_view_arc(loadout.as_ref(), 300, 8, 8, &ammo2, &caps, 2)
        .unwrap();
    assert!(!Arc::ptr_eq(&a_ammo, &a_lo));

    // Every state mutation must strictly bump revision.
    let mut prev = inv.revision;
    let mut assert_bumped = |inv: &InventoryState, label: &str| {
        assert!(inv.revision > prev, "expected revision bump on {label}");
        prev = inv.revision;
    };
    inv.move_selection(1, 1);
    assert_bumped(&inv, "move_selection");
    inv.switch_panel();
    assert_bumped(&inv, "switch_panel");
    inv.cycle_sort(1);
    assert_bumped(&inv, "cycle_sort");
    inv.toggle_compare();
    assert_bumped(&inv, "toggle_compare");
    assert!(inv.cycle_mark(true, 1) || inv.hover_equipped(0));
    assert_bumped(&inv, "mark or hover");
    assert!(inv.open_inspect(loadout.as_ref()));
    assert_bumped(&inv, "open_inspect");
    assert!(inv.orbit_inspect(15.0, 10.0));
    assert_bumped(&inv, "orbit_inspect");
    assert!(inv.zoom_inspect(0.25));
    assert_bumped(&inv, "zoom_inspect");
    assert!(inv.close_inspect());
    assert_bumped(&inv, "close_inspect");

    // Toast tick does NOT churn revision while active, only when it expires!
    inv.set_toast("HELLO", false);
    assert_bumped(&inv, "set_toast");
    let before_tick = inv.revision;
    inv.step(0.5);
    assert_eq!(inv.revision, before_tick, "active toast countdown must not invalidate cache");
    inv.step(DEFAULT_TOAST_SECONDS);
    assert_bumped(&inv, "toast expiry");

    let _ = inv.add_weapon_to_backpack(synth_weapon(
        "Spare",
        "Dahl",
        WeaponFamily::Smg,
        "Common",
        8,
        50,
        15.0,
        None,
        0.15,
        2.0,
        20,
    ));
    assert_bumped(&inv, "add_weapon_to_backpack");
    let _ = inv.drop_selected(&mut loadout);
    inv.close();
    assert!(inv.revision > prev);
}

#[test]
fn bl2_2x2_gear_spatial_navigation_and_analogue_return_without_wrap() {
    let mut inv = InventoryState::with_starter_items(
        8,
        vec![synth_weapon(
            "Rifle",
            "Dahl",
            WeaponFamily::AssaultRifle,
            "Rare",
            8,
            120,
            30.0,
            None,
            0.15,
            2.2,
            24,
        )],
    );
    inv.open(Some(1));
    assert_eq!(inv.equipped_cursor, 1);

    // Up from 1 -> 0 -> stays 0 (no wrap).
    inv.move_selection(-1, 4);
    assert_eq!(inv.equipped_cursor, 0);
    inv.move_selection(-1, 4);
    assert_eq!(inv.equipped_cursor, 0);

    // Down through 0 -> 1 -> 2 -> 3 -> 4 (Shield) -> 5 (GrenadeMod) -> stays 5 (no wrap).
    for expected in [1, 2, 3, 4, 5, 5] {
        inv.move_selection(1, 4);
        assert_eq!(inv.equipped_cursor, expected);
    }
    // Left on left-hand gear column is a no-op; Right moves 5 -> 7 (Relic).
    assert!(!inv.move_left(Some(1)));
    assert!(inv.move_right());
    assert_eq!(inv.equipped_cursor, 7);
    // Down from 7 stays 7; Up moves 7 -> 6 (ClassMod) -> 3 (last unlocked weapon).
    inv.move_selection(1, 4);
    assert_eq!(inv.equipped_cursor, 7);
    inv.move_selection(-1, 4);
    assert_eq!(inv.equipped_cursor, 6);
    assert!(inv.move_left(Some(1)));
    assert_eq!(inv.equipped_cursor, 4);
    assert!(inv.move_right());
    assert_eq!(inv.equipped_cursor, 6);
    inv.move_selection(-1, 4);
    assert_eq!(inv.equipped_cursor, 3);

    // Right from weapon slot enters Backpack; returning from Backpack focuses the selected item's analogue!
    assert!(inv.move_right());
    assert_eq!(inv.focus, InventoryPanelFocus::Backpack);
    // Row 0 is the weapon -> returning with active slot 2 focuses weapon slot 2!
    assert!(inv.move_left(Some(2)));
    assert_eq!(inv.focus, InventoryPanelFocus::Equipped);
    assert_eq!(inv.equipped_cursor, 2);

    // Enter Backpack, select Grenade Mod (row 1) -> Left focuses Grenade Mod slot (5)!
    assert!(inv.move_right());
    inv.move_selection(1, 4);
    assert!(inv.move_left(Some(2)));
    assert_eq!(inv.equipped_cursor, 5);

    // From Grenade Mod (5): first Right moves to Relic (7), second Right enters Backpack!
    assert!(inv.move_right());
    assert_eq!(inv.focus, InventoryPanelFocus::Equipped);
    assert_eq!(inv.equipped_cursor, 7);
    assert!(inv.move_right());
    assert_eq!(inv.focus, InventoryPanelFocus::Backpack);
    inv.move_selection(1, 4); // row 1 (GrenadeMod) -> row 2 (Shield)
    inv.switch_panel();
    assert_eq!(inv.focus, InventoryPanelFocus::Equipped);
    assert_eq!(inv.equipped_cursor, 4);

    // With slots_unlocked == 2, Up from Shield (4) or ClassMod (6) jumps to last unlocked weapon (1), skipping 2..3!
    inv.set_slots_unlocked(2);
    inv.move_selection(-1, 2);
    assert_eq!(inv.equipped_cursor, 1);
    inv.move_selection(1, 2);
    assert_eq!(inv.equipped_cursor, 4);
}

#[test]
fn equipped_origin_gear_swap_and_dedicated_unequip_selected() {
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("W1", "Vladof", WeaponFamily::Pistol, "Common", 8, 40, 20.0, None, 0.2, 2.0, 12),
        synth_weapon("W2", "Dahl", WeaponFamily::Smg, "Common", 8, 50, 18.0, None, 0.12, 2.2, 25),
    ]));
    inv.open(Some(0));

    // Move to Shield (slot 4) and confirm -> enters Equipped-origin gear transfer/compare, NOT blind unequip!
    assert!(inv.hover_equipped(4));
    let stage = inv.confirm_action(&mut loadout);
    assert!(!stage.gear_changed);
    assert_eq!(inv.focus, InventoryPanelFocus::Backpack);
    assert_eq!(inv.pending_equip_gear_slot, Some(GearSlotKind::Shield));
    let view = inv
        .build_overlay_view(loadout.as_ref(), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert!(view.transfer_from_equipped);
    assert!(view.compare_active);
    assert_eq!(view.backpack_rows.len(), 1, "only compatible Shields shown during Shield transfer");
    assert_eq!(view.backpack_rows[0].title, "Pangolin Turtle Shield");
    assert_eq!(view.compare_card.as_ref().unwrap().title, "Anshin Adaptive Shield");

    // Cancel returns focus to Shield slot without closing inventory.
    assert!(inv.cancel_or_close().is_none());
    assert!(inv.is_open());
    assert_eq!(inv.focus, InventoryPanelFocus::Equipped);
    assert_eq!(inv.equipped_cursor, 4);
    assert!(inv.pending_equip_gear_slot.is_none());

    // Confirm again and complete the Shield swap!
    let _ = inv.confirm_action(&mut loadout);
    let done = inv.confirm_action(&mut loadout);
    assert!(done.gear_changed);
    assert_eq!(done.audio_cue, Some(WorldAudioCue::InventoryEquip));
    assert_eq!(inv.focus, InventoryPanelFocus::Equipped);
    assert_eq!(inv.equipped_cursor, 4);
    assert_eq!(inv.equipped_gear[0].as_ref().unwrap().title, "Pangolin Turtle Shield");
    assert!(inv.backpack.iter().any(|i| i.title() == "Anshin Adaptive Shield"));

    // Confirm on Relic (slot 7) with NO compatible backpack Relic announces toast and keeps Relic equipped.
    assert!(inv.hover_equipped(7));
    let no_compat = inv.confirm_action(&mut loadout);
    assert!(!no_compat.gear_changed);
    assert_eq!(no_compat.toast.as_deref(), Some("NO COMPATIBLE BACKPACK ITEMS"));
    assert!(inv.equipped_gear[GearSlotKind::Relic.index()].is_some());

    // Dedicated unequip_selected unequips Relic into backpack, and unequips Weapon 2 into backpack!
    let un_gear = inv.unequip_selected(&mut loadout);
    assert!(un_gear.gear_changed);
    assert!(inv.equipped_gear[GearSlotKind::Relic.index()].is_none());
    assert!(inv.backpack.iter().any(|i| i.title() == "Proficiency Relic"));

    assert!(inv.hover_equipped(1));
    let un_weap = inv.unequip_selected(&mut loadout);
    assert!(un_weap.loadout_changed);
    assert_eq!(loadout.as_ref().unwrap().len(), 1);
    // Refuses to unequip the last remaining weapon.
    assert!(inv.hover_equipped(0));
    let denied = inv.unequip_selected(&mut loadout);
    assert!(!denied.loadout_changed);
    assert!(denied.is_error);
}

#[test]
fn selectable_trailing_empty_backpack_slot_hides_card() {
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let mut loadout = Some(PlayLoadout::new(vec![synth_weapon(
        "W1",
        "Vladof",
        WeaponFamily::Pistol,
        "Common",
        8,
        40,
        20.0,
        None,
        0.2,
        2.0,
        12,
    )]));
    inv.open(Some(0));
    inv.switch_panel();
    // 2 starter backup gear items (indices 0, 1) + 1 trailing (EMPTY) slot (index 2).
    inv.move_selection(1, 1); // -> 1
    inv.move_selection(1, 1); // -> 2 ((EMPTY))
    assert_eq!(inv.backpack_cursor, 2);
    // Clamps at (EMPTY) without wrapping.
    inv.move_selection(1, 1);
    assert_eq!(inv.backpack_cursor, 2);

    let view = inv
        .build_overlay_view(loadout.as_ref(), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert!(view.selected_empty_backpack_slot);
    assert!(view.selected_card.is_none());
    assert!(view.compare_card.is_none());
    assert!(!inv.open_inspect(loadout.as_ref()), "empty slot cannot be inspected");
    assert!(inv.drop_selected(&mut loadout).is_none());
    assert!(!inv.cycle_mark(true, 1));

    // Moving Up returns cleanly onto the last real item.
    inv.move_selection(-1, 1);
    let view_back = inv
        .build_overlay_view(loadout.as_ref(), 250, 8, 8, &[100; 6], &[200; 6])
        .unwrap();
    assert!(!view_back.selected_empty_backpack_slot);
    assert!(view_back.selected_card.is_some());
}

#[test]
fn sort_parity_mission_weapons_and_brands_grade_level_title_tie_breaks() {
    let mut inv = InventoryState::new();
    let mut regular_leg = synth_weapon("Volcano", "Maliwan", WeaponFamily::SniperRifle, "Legendary", 8, 500, 150.0, None, 1.0, 3.0, 6);
    regular_leg.grade_index = 2;

    let mut mission_common = synth_weapon("Quest Gun", "Maliwan", WeaponFamily::Pistol, "Common", 5, 10, 15.0, None, 0.3, 2.0, 8);
    mission_common.mission_weapon = true;
    mission_common.grade_index = 0;

    let mut brand_a_lv10 = synth_weapon("Alpha", "Maliwan", WeaponFamily::Smg, "Rare", 10, 200, 30.0, None, 0.12, 2.0, 25);
    brand_a_lv10.grade_index = 1;
    let mut brand_b_lv10 = synth_weapon("Beta", "Maliwan", WeaponFamily::Smg, "Rare", 10, 200, 30.0, None, 0.12, 2.0, 25);
    brand_b_lv10.grade_index = 1;
    let mut brand_lv8 = synth_weapon("Aardvark", "Maliwan", WeaponFamily::Smg, "Rare", 8, 180, 25.0, None, 0.12, 2.0, 25);
    brand_lv8.grade_index = 1;

    let _ = inv.add_weapon_to_backpack(regular_leg);
    let _ = inv.add_weapon_to_backpack(brand_b_lv10);
    let _ = inv.add_weapon_to_backpack(brand_lv8);
    let _ = inv.add_weapon_to_backpack(brand_a_lv10);
    let _ = inv.add_weapon_to_backpack(mission_common);

    inv.open(Some(0));
    let v_all = inv
        .build_overlay_view(None, 0, 0, 10, &[0; 6], &[0; 6])
        .unwrap();
    assert_eq!(v_all.backpack_rows[0].title, "Maliwan Quest Gun");
    assert_eq!(v_all.backpack_rows[0].category_header.as_deref(), Some("MISSION WEAPONS"));
    assert_eq!(v_all.backpack_rows[1].title, "Maliwan Volcano");
    assert_eq!(v_all.backpack_rows[1].category_header.as_deref(), Some("WEAPONS"));

    // BRANDS: grade_index asc (0 -> 1 -> 2), then within grade 1: level desc (10 > 8), then title asc (Alpha < Beta)!
    inv.cycle_sort(2); // ALL -> TYPES -> BRANDS
    assert_eq!(inv.sort_mode, InventorySortMode::Brands);
    let v_brands = inv
        .build_overlay_view(None, 0, 0, 10, &[0; 6], &[0; 6])
        .unwrap();
    let titles: Vec<&str> = v_brands.backpack_rows.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(
        titles,
        vec![
            "Maliwan Quest Gun",
            "Maliwan Alpha",
            "Maliwan Beta",
            "Maliwan Aardvark",
            "Maliwan Volcano",
        ]
    );
}

#[test]
fn inspect_mode_open_close_toggle_orbit_zoom_and_escape_cancel() {
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let loadout = PlayLoadout {
        slots: vec![synth_weapon(
            "Dart",
            "Vladof",
            WeaponFamily::Pistol,
            "Rare",
            8,
            200,
            70.0,
            None,
            0.12,
            2.2,
            20,
        )],
        active: 0,
    };
    inv.open(Some(0));
    assert!(!inv.inspect_open);
    // Empty unlocked weapon slot (slot 1 with only 1 equipped weapon) must not open Inspect.
    inv.equipped_cursor = 1;
    assert!(!inv.open_inspect(Some(&loadout)), "empty unlocked weapon slot cannot open Inspect");
    inv.equipped_cursor = 0;
    assert!(inv.toggle_inspect(Some(&loadout)));
    assert!(inv.inspect_open);
    assert_eq!(inv.inspect_zoom, INSPECT_ZOOM_DEFAULT);

    // Orbit wraps yaw 0..360 and clamps pitch -70..=70; NaN is safely ignored.
    assert!(inv.orbit_inspect(-30.0, 95.0));
    assert!((inv.inspect_yaw_deg - 330.0).abs() < 1e-4);
    assert!((inv.inspect_pitch_deg - INSPECT_PITCH_MAX_DEG).abs() < 1e-4);
    assert!(inv.orbit_inspect(60.0, -200.0));
    assert!((inv.inspect_yaw_deg - 30.0).abs() < 1e-4);
    assert!((inv.inspect_pitch_deg - INSPECT_PITCH_MIN_DEG).abs() < 1e-4);
    assert!(!inv.orbit_inspect(f32::NAN, f32::INFINITY));

    // Zoom clamps 0.6..=2.0.
    assert!(inv.zoom_inspect(5.0));
    assert!((inv.inspect_zoom - INSPECT_ZOOM_MAX).abs() < 1e-4);
    assert!(inv.zoom_inspect(-5.0));
    assert!((inv.inspect_zoom - INSPECT_ZOOM_MIN).abs() < 1e-4);
    assert!(!inv.zoom_inspect(f32::NAN));

    // Navigation is frozen while Inspect is open.
    let cursor_before = inv.equipped_cursor;
    inv.move_selection(1, 4);
    assert_eq!(inv.equipped_cursor, cursor_before);

    // Overlay view surfaces inspect state.
    let view = inv.build_overlay_view(None, 0, 0, 8, &[0; 6], &[0; 6]).unwrap();
    assert!(view.inspect_open);
    assert!((view.inspect_zoom - INSPECT_ZOOM_MIN).abs() < 1e-4);

    // Escape closes Inspect without closing inventory.
    assert!(inv.cancel_or_close().is_none());
    assert!(!inv.inspect_open);
    assert!(inv.is_open());
}

#[test]
fn mouse_hover_click_scroll_mark_by_id_and_drag_drop_transfers() {
    let mut loadout = Some(PlayLoadout::new(vec![
        synth_weapon("W1", "Vladof", WeaponFamily::Pistol, "Common", 8, 40, 20.0, None, 0.2, 2.0, 12),
        synth_weapon("W2", "Dahl", WeaponFamily::Smg, "Uncommon", 8, 60, 22.0, None, 0.12, 2.0, 25),
    ]));
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let mut extra_ids = Vec::new();
    for i in 0..8 {
        let id = inv
            .add_weapon_to_backpack(synth_weapon(
                &format!("Gun{i}"),
                "Jakobs",
                WeaponFamily::Pistol,
                "Rare",
                8,
                100 + i * 10,
                35.0,
                None,
                0.25,
                1.8,
                6,
            ))
            .unwrap();
        extra_ids.push(id);
    }
    inv.open(Some(0));

    // Hover equipped & hover backpack row return true on change and false on repeat.
    assert!(inv.hover_equipped(4));
    assert!(!inv.hover_equipped(4));
    assert!(inv.hover_backpack_row(1));
    assert!(!inv.hover_backpack_row(1));

    // Scroll backpack clamps cleanly.
    assert!(inv.scroll_backpack(2));
    assert_eq!(inv.backpack_scroll, 2);
    assert!(inv.scroll_backpack(-10));
    assert_eq!(inv.backpack_scroll, 0);

    // toggle_mark_by_id works for equipped weapons (1..=4), equipped gear, and backpack items.
    assert!(inv.toggle_mark_by_id(1, true, loadout.as_ref()));
    assert_eq!(inv.equipped_weapon_marks[0], ItemMark::Favorite);
    let shield_id = inv.equipped_gear[GearSlotKind::Shield.index()].as_ref().unwrap().id;
    assert!(inv.toggle_mark_by_id(shield_id, false, loadout.as_ref()));
    assert_eq!(inv.equipped_gear[GearSlotKind::Shield.index()].as_ref().unwrap().mark, ItemMark::Junk);
    assert!(inv.toggle_mark_by_id(extra_ids[0], true, loadout.as_ref()));
    assert_eq!(inv.backpack.iter().find(|i| i.id() == extra_ids[0]).unwrap().mark(), ItemMark::Favorite);

    // Double-click equipped slot 1 activates weapon slot 1.
    let act = inv.click_equipped(1, true, &mut loadout);
    assert!(act.active_slot_changed);
    assert_eq!(loadout.as_ref().unwrap().active_index(), 1);

    // Drag-and-drop: swap equipped weapon slots 0 <-> 1 (marks follow weapons).
    let swap_eq = inv.drag_drop_transfer(
        InventoryDragTarget::EquippedWeapon(0),
        InventoryDragTarget::EquippedWeapon(1),
        &mut loadout,
    );
    assert!(swap_eq.loadout_changed);
    assert_eq!(loadout.as_ref().unwrap().slots[1].formatted_title(), "Vladof W1");
    assert_eq!(inv.equipped_weapon_marks[1], ItemMark::Favorite);

    // Drag-and-drop: backpack weapon onto equipped slot 0.
    let bp_to_eq = inv.drag_drop_transfer(
        InventoryDragTarget::BackpackItem(extra_ids[0]),
        InventoryDragTarget::EquippedWeapon(0),
        &mut loadout,
    );
    assert!(bp_to_eq.loadout_changed);
    assert_eq!(loadout.as_ref().unwrap().slots[0].formatted_title(), "Jakobs Gun0");

    // Drag-and-drop: backup Shield onto EquippedGear(Shield).
    let backup_shield_id = inv
        .backpack
        .iter()
        .find(|i| i.gear_slot() == Some(GearSlotKind::Shield))
        .unwrap()
        .id();
    let gear_drop = inv.drag_drop_transfer(
        InventoryDragTarget::BackpackItem(backup_shield_id),
        InventoryDragTarget::EquippedGear(GearSlotKind::Shield),
        &mut loadout,
    );
    assert!(gear_drop.gear_changed);
    assert_eq!(inv.equipped_gear[0].as_ref().unwrap().title, "Pangolin Turtle Shield");

    // Wrong gear slot drop is safely refused (no-op).
    let bad_drop = inv.drag_drop_transfer(
        InventoryDragTarget::BackpackItem(extra_ids[1]),
        InventoryDragTarget::EquippedGear(GearSlotKind::Relic),
        &mut loadout,
    );
    assert!(!bad_drop.gear_changed && !bad_drop.loadout_changed);

    // Drag-and-drop: equipped weapon & gear -> BackpackZone unequips cleanly.
    let un_w = inv.drag_drop_transfer(
        InventoryDragTarget::EquippedWeapon(1),
        InventoryDragTarget::BackpackZone,
        &mut loadout,
    );
    assert!(un_w.loadout_changed);
    assert_eq!(loadout.as_ref().unwrap().len(), 1);
    let un_g = inv.drag_drop_transfer(
        InventoryDragTarget::EquippedGear(GearSlotKind::Relic),
        InventoryDragTarget::BackpackZone,
        &mut loadout,
    );
    assert!(un_g.gear_changed);
    assert!(inv.equipped_gear[GearSlotKind::Relic.index()].is_none());

    // Double-click backpack weapon row equips into open weapon slot!
    let eq_click = inv.click_backpack_row(0, true, &mut loadout);
    assert!(eq_click.loadout_changed);
    assert_eq!(loadout.as_ref().unwrap().len(), 2);
}

#[test]
fn early_return_clears_compare_and_invalidates_cached_view() {
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let mut loadout: Option<PlayLoadout> = None;
    inv.open(Some(0));
    inv.toggle_compare();
    let v1 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(v1.compare_active);

    // drop_selected early-returns on empty weapon loadout, but cleared compare_active must bump revision & drop cache.
    assert!(inv.drop_selected(&mut loadout).is_none());
    let v2 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(!v2.compare_active);
    assert!(v2.revision > v1.revision);

    // Same for unequip_selected and drag_drop_transfer on early returns.
    inv.toggle_compare();
    let v3 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(v3.compare_active);
    let _ = inv.unequip_selected(&mut loadout);
    let v4 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(!v4.compare_active);
    assert!(v4.revision > v3.revision);

    inv.toggle_compare();
    let v5 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(v5.compare_active);
    let _ = inv.drag_drop_transfer(
        InventoryDragTarget::EquippedWeapon(0),
        InventoryDragTarget::EquippedWeapon(1),
        &mut loadout,
    );
    let v6 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(!v6.compare_active);
    assert!(v6.revision > v5.revision);
}

#[test]
fn cancel_or_close_clears_standalone_compare_before_closing() {
    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let loadout: Option<PlayLoadout> = None;
    inv.open(Some(0));
    inv.toggle_compare();
    let v1 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(v1.compare_active);

    // First Esc cancels standalone Compare mode without closing Inventory.
    assert!(inv.cancel_or_close().is_none());
    assert!(inv.is_open());
    let v2 = inv
        .build_overlay_view_arc(loadout.as_ref(), 100, 0, 8, &[0; 6], &[0; 6], 1)
        .unwrap();
    assert!(!v2.compare_active);
    assert!(v2.revision > v1.revision);

    // Second Esc closes Inventory and emits the close cue.
    assert!(inv.cancel_or_close().is_some());
    assert!(!inv.is_open());
}

#[test]
fn apply_rolled_gear_replaces_slots_preserves_weapons_assigns_ids_and_publishes_views() {
    let extra_gun = synth_weapon(
        "Repeater",
        "Vladof",
        WeaponFamily::Pistol,
        "Rare",
        8,
        140,
        36.0,
        None,
        0.15,
        1.9,
        18,
    );
    let mut inv = InventoryState::with_starter_items(8, vec![extra_gun]);
    inv.open(Some(0));
    let rev_before = inv.revision;

    let shield = GearCardData::new(
        0,
        GearSlotKind::Shield,
        "Rolled Synth Ward",
        "Anshin",
        "Epic",
        8,
        340,
        vec![
            GearStatRow::new("capacity", "Capacity", 412.0, "412", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", 62.0, "62", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", 2.1, "2.1", 1, Some(false)),
        ],
        Some("Rolled shield note.".to_string()),
    )
    .with_visual(GearVisualSpec {
        gestalt_def_path: Some("Syn.GestaltDef_Shields".to_string()),
        gestalt_mesh_path: None,
        gestalt_fragments: vec!["Body_Synth".to_string(), "Battery_Synth".to_string()],
        skeletal_mesh_path: None,
        material_path: Some("Syn.Mati_ShieldSynth".to_string()),
    });

    let grenade = GearCardData::new(
        0,
        GearSlotKind::GrenadeMod,
        "Rolled Arc Burst",
        "Maliwan",
        "Rare",
        8,
        290,
        vec![
            GearStatRow::new("damage", "Grenade Damage", 310.0, "310", 0, Some(true)),
            GearStatRow::new("blastradius", "Blast Radius", 440.0, "440", 0, Some(true)),
            GearStatRow::new("fusetime", "Fuse Time", 1.1, "1.1", 1, Some(false)),
        ],
        Some("Shock burst.".to_string()),
    )
    .with_element(Some("shock".to_string()))
    .with_fun_stats_markup(Some("\u{2022} <font color=\"#FFFFFF\">Shock burst.</font>".to_string()));

    let class_mod = GearCardData::new(
        0,
        GearSlotKind::ClassMod,
        "Rolled Swift Binder Class Mod",
        "Maliwan",
        "Rare",
        8,
        310,
        vec![
            GearStatRow::new("cooldownrate", "Cooldown Rate", 22.0, "+22%", 0, Some(true)),
            GearStatRow::new("wreck", "Wreck Skill", 2.0, "+2", 0, Some(true)),
        ],
        None,
    );

    let relic = GearCardData::new(
        0,
        GearSlotKind::Relic,
        "Rolled Focus Relic",
        "Eridian",
        "Uncommon",
        8,
        215,
        vec![GearStatRow::new(
            "cooldownrate",
            "Cooldown Rate",
            19.0,
            "+19%",
            0,
            Some(true),
        )],
        None,
    );

    let backup_shield = GearCardData::new(
        0,
        GearSlotKind::Shield,
        "Rolled Backup Turtle",
        "Pangolin",
        "Rare",
        8,
        380,
        vec![GearStatRow::new("capacity", "Capacity", 520.0, "520", 0, Some(true))],
        None,
    );

    let rolled = RolledStarterGear::new([shield, grenade, class_mod, relic], vec![backup_shield]);
    inv.apply_rolled_gear(rolled);

    assert!(inv.revision > rev_before, "apply_rolled_gear must bump revision");
    assert_eq!(inv.used(), 2, "1 preserved backpack weapon + 1 rolled backup shield");
    assert!(
        inv.backpack.iter().any(|i| i.is_weapon() && i.title() == "Vladof Repeater"),
        "existing backpack weapon must be preserved"
    );
    assert!(
        inv.backpack.iter().any(|i| !i.is_weapon() && i.title() == "Rolled Backup Turtle"),
        "rolled backup gear must replace old hardcoded starter backup gear"
    );

    // Every equipped and backpack gear item must have a distinct non-zero ID.
    let mut ids = std::collections::BTreeSet::new();
    for kind in GearSlotKind::ALL {
        let g = inv.equipped_gear[kind.index()].as_ref().expect("equipped slot");
        assert!(g.id > 0);
        assert!(ids.insert(g.id), "duplicate gear id {}", g.id);
    }
    for item in &inv.backpack {
        assert!(item.id() > 0);
        assert!(ids.insert(item.id()), "duplicate backpack id {}", item.id());
    }

    // Overlay view surfaces element, fun_stats_markup, and custom part-driven GearVisualSpec.
    let view = inv.build_overlay_view(None, 500, 8, 8, &[100; 6], &[200; 6]).unwrap();
    let eq_shield = view.equipped_gear[GearSlotKind::Shield.index()].as_ref().unwrap();
    assert_eq!(eq_shield.title, "Rolled Synth Ward");
    let vis = view.gear_visual(eq_shield.id).expect("shield visual spec");
    assert_eq!(vis.gestalt_fragments, vec!["Body_Synth", "Battery_Synth"]);

    let eq_gren = view.equipped_gear[GearSlotKind::GrenadeMod.index()].as_ref().unwrap();
    assert_eq!(eq_gren.element.as_deref(), Some("shock"));
    assert_eq!(
        eq_gren.fun_stats_markup.as_deref(),
        Some("\u{2022} <font color=\"#FFFFFF\">Shock burst.</font>")
    );

    // r1 Finding #2: reserved weapon IDs (`1..=4`) and existing backpack weapon IDs must be reassigned,
    // and active pending transfers + Inspect state must be cleared cleanly.
    let existing_weapon_id = inv
        .backpack
        .iter()
        .find(|i| i.is_weapon())
        .expect("preserved backpack weapon")
        .id();
    inv.pending_equip_source_id = Some(existing_weapon_id);
    inv.pending_equip_target_slot = Some(0);
    inv.pending_equip_gear_slot = Some(GearSlotKind::Shield);
    inv.compare_active = true;
    inv.inspect_open = true;
    inv.inspect_yaw_deg = 42.0;
    inv.inspect_pitch_deg = -12.0;
    inv.inspect_zoom = 1.5;

    let colliding = RolledStarterGear::new(
        [
            GearCardData::new(1, GearSlotKind::Shield, "S1", "Anshin", "Common", 5, 100, vec![], None),
            GearCardData::new(2, GearSlotKind::GrenadeMod, "G2", "Vladof", "Common", 5, 100, vec![], None),
            GearCardData::new(3, GearSlotKind::ClassMod, "C3", "Maliwan", "Common", 5, 100, vec![], None),
            GearCardData::new(4, GearSlotKind::Relic, "R4", "Eridian", "Common", 5, 100, vec![], None),
        ],
        vec![GearCardData::new(
            existing_weapon_id,
            GearSlotKind::Shield,
            "CollideWithWeapon",
            "Pangolin",
            "Common",
            5,
            100,
            vec![],
            None,
        )],
    );
    inv.apply_rolled_gear(colliding);

    assert_eq!(inv.pending_equip_source_id, None);
    assert_eq!(inv.pending_equip_target_slot, None);
    assert_eq!(inv.pending_equip_gear_slot, None);
    assert!(!inv.compare_active);
    assert!(!inv.inspect_open);
    assert_eq!(inv.inspect_yaw_deg, 0.0);
    assert_eq!(inv.inspect_pitch_deg, 0.0);
    assert_eq!(inv.inspect_zoom, INSPECT_ZOOM_DEFAULT);

    let mut all_ids = std::collections::BTreeSet::new();
    for kind in GearSlotKind::ALL {
        let g = inv.equipped_gear[kind.index()].as_ref().unwrap();
        assert!(g.id > MAX_LOADOUT_SLOTS as u64, "equipped gear id {} collided with reserved weapon IDs", g.id);
        assert!(all_ids.insert(g.id), "duplicate equipped gear id {}", g.id);
    }
    for item in &inv.backpack {
        assert!(item.id() > MAX_LOADOUT_SLOTS as u64, "backpack id {} collided with reserved weapon IDs", item.id());
        assert!(all_ids.insert(item.id()), "duplicate backpack id {}", item.id());
    }
}

#[test]
fn with_campaign_profile_and_apply_rolled_gear_for_profile_honor_all_four_maps() {
    use crate::loadout::CampaignStartProfile;

    let extra_weapons = vec![
        synth_weapon("Snider", "Maliwan", WeaponFamily::SniperRifle, "Rare", 8, 120, 140.0, None, 0.9, 3.1, 6),
    ];
    let full_rolled = RolledStarterGear::new(
        [
            synth_gear(0, GearSlotKind::Shield, "Rolled Shield", "Anshin", "Common", 3, 45),
            synth_gear(0, GearSlotKind::GrenadeMod, "Rolled Grenade", "Tediore", "Common", 6, 65),
            synth_gear(0, GearSlotKind::ClassMod, "Rolled Mod", "Maliwan", "Uncommon", 8, 95),
            synth_gear(0, GearSlotKind::Relic, "Rolled Relic", "Eridian", "Uncommon", 8, 110),
        ],
        vec![synth_gear(0, GearSlotKind::Shield, "Backup Shield", "Pangolin", "Rare", 8, 140)],
    );

    // 1. Glacial_P: 0 shield, 0 grenade mod, 0 class mod, 0 relic, 0 grenades, 0 eridium, $0, 2 unlocked slots, empty backpack.
    let glacial_profile = CampaignStartProfile::for_map("Glacial_P");
    let mut glacial_inv = InventoryState::with_campaign_profile(&glacial_profile, extra_weapons.clone());
    assert_eq!(glacial_inv.unlocked_weapon_slots(), 2);
    assert_eq!(glacial_inv.starting_money, 0);
    assert_eq!(glacial_inv.starting_eridium, 0);
    assert_eq!(glacial_inv.grenade_count, 0);
    assert_eq!(glacial_inv.grenade_cap, 0);
    assert_eq!(glacial_inv.used(), 0, "Glacial_P must not seed starter backpack weapons or gear");
    for kind in GearSlotKind::ALL {
        assert!(
            glacial_inv.equipped_gear[kind.index()].is_none(),
            "Glacial_P must leave {:?} empty",
            kind
        );
    }
    glacial_inv.open(Some(0));
    let glacial_view = glacial_inv
        .build_overlay_view(None, glacial_inv.starting_money, glacial_inv.starting_eridium, 1, &[24; 6], &[200; 6])
        .unwrap();
    assert_eq!(glacial_view.money, 0);
    assert_eq!(glacial_view.eridium, 0);
    assert_eq!(glacial_view.slots_unlocked, 2);
    assert_eq!(glacial_view.ammo_pools[6].current, 0);
    assert_eq!(glacial_view.ammo_pools[6].max, 0);

    // Applying a 4-slot rolled gear bundle under Glacial_P still leaves all 4 gear slots empty!
    glacial_inv.apply_rolled_gear_for_profile(full_rolled.clone(), &glacial_profile);
    for kind in GearSlotKind::ALL {
        assert!(glacial_inv.equipped_gear[kind.index()].is_none());
    }
    assert_eq!(glacial_inv.used(), 0);

    // 2. SouthernShelf_P: Level 3 Common Shield ONLY, no grenade mod / class mod / relic, 0 grenades, 0 eridium, $120.
    let shelf_profile = CampaignStartProfile::for_map("SouthernShelf_P");
    let mut shelf_inv = InventoryState::with_campaign_profile(&shelf_profile, extra_weapons.clone());
    assert_eq!(shelf_inv.unlocked_weapon_slots(), 2);
    assert_eq!(shelf_inv.starting_money, 120);
    assert_eq!(shelf_inv.starting_eridium, 0);
    assert_eq!(shelf_inv.grenade_count, 0);
    assert_eq!(shelf_inv.grenade_cap, 0);
    assert_eq!(shelf_inv.used(), 0);
    let shelf_shield = shelf_inv.equipped_gear[GearSlotKind::Shield.index()]
        .as_ref()
        .expect("SouthernShelf_P equips starter shield");
    assert_eq!(shelf_shield.level, 3);
    assert_eq!(shelf_shield.rarity_name, "Common");
    assert!(shelf_inv.equipped_gear[GearSlotKind::GrenadeMod.index()].is_none());
    assert!(shelf_inv.equipped_gear[GearSlotKind::ClassMod.index()].is_none());
    assert!(shelf_inv.equipped_gear[GearSlotKind::Relic.index()].is_none());

    shelf_inv.apply_rolled_gear_for_profile(full_rolled.clone(), &shelf_profile);
    assert_eq!(
        shelf_inv.equipped_gear[GearSlotKind::Shield.index()]
            .as_ref()
            .map(|g| g.title.as_str()),
        Some("Rolled Shield")
    );
    assert!(shelf_inv.equipped_gear[GearSlotKind::GrenadeMod.index()].is_none());
    assert!(shelf_inv.equipped_gear[GearSlotKind::ClassMod.index()].is_none());
    assert!(shelf_inv.equipped_gear[GearSlotKind::Relic.index()].is_none());
    assert_eq!(shelf_inv.used(), 0);

    // 3. Ice_P: Level 6 Shield + GrenadeMod, 3/3 grenades, 2 eridium, $600, 3 slots, backpack weapons kept.
    let ice_profile = CampaignStartProfile::for_map("Ice_P");
    let mut ice_inv = InventoryState::with_campaign_profile(&ice_profile, extra_weapons.clone());
    assert_eq!(ice_inv.unlocked_weapon_slots(), 3);
    assert_eq!(ice_inv.starting_money, 600);
    assert_eq!(ice_inv.starting_eridium, 2);
    assert_eq!(ice_inv.grenade_count, 3);
    assert_eq!(ice_inv.grenade_cap, 3);
    assert_eq!(ice_inv.used(), 1, "Ice_P keeps passed starter backpack weapons");
    assert!(ice_inv.equipped_gear[GearSlotKind::Shield.index()].is_some());
    assert!(ice_inv.equipped_gear[GearSlotKind::GrenadeMod.index()].is_some());
    assert!(ice_inv.equipped_gear[GearSlotKind::ClassMod.index()].is_none());
    assert!(ice_inv.equipped_gear[GearSlotKind::Relic.index()].is_none());

    ice_inv.apply_rolled_gear_for_profile(full_rolled.clone(), &ice_profile);
    assert_eq!(
        ice_inv.equipped_gear[GearSlotKind::Shield.index()].as_ref().map(|g| g.title.as_str()),
        Some("Rolled Shield")
    );
    assert_eq!(
        ice_inv.equipped_gear[GearSlotKind::GrenadeMod.index()].as_ref().map(|g| g.title.as_str()),
        Some("Rolled Grenade")
    );
    assert!(ice_inv.equipped_gear[GearSlotKind::ClassMod.index()].is_none());
    assert!(ice_inv.equipped_gear[GearSlotKind::Relic.index()].is_none());
    assert_eq!(ice_inv.used(), 1, "backpack weapon preserved, backup gear not injected");

    // 4. Sanctuary_P: byte-for-byte unchanged compared to with_starter_items(8, ...) and apply_rolled_gear.
    let sanc_profile = CampaignStartProfile::for_map("Sanctuary_P");
    let mut sanc_from_profile = InventoryState::with_campaign_profile(&sanc_profile, extra_weapons.clone());
    let mut sanc_legacy = InventoryState::with_starter_items(8, extra_weapons);
    assert_eq!(sanc_from_profile.equipped_gear, sanc_legacy.equipped_gear);
    assert_eq!(sanc_from_profile.backpack, sanc_legacy.backpack);
    assert_eq!(sanc_from_profile.slots_unlocked, sanc_legacy.slots_unlocked);
    assert_eq!(sanc_from_profile.starting_money, sanc_legacy.starting_money);
    assert_eq!(sanc_from_profile.starting_eridium, sanc_legacy.starting_eridium);
    assert_eq!(sanc_from_profile.grenade_count, sanc_legacy.grenade_count);
    assert_eq!(sanc_from_profile.grenade_cap, sanc_legacy.grenade_cap);
    assert_eq!(sanc_from_profile.next_item_id, sanc_legacy.next_item_id);

    sanc_from_profile.apply_rolled_gear_for_profile(full_rolled.clone(), &sanc_profile);
    sanc_legacy.apply_rolled_gear(full_rolled);
    assert_eq!(sanc_from_profile.equipped_gear, sanc_legacy.equipped_gear);
    assert_eq!(sanc_from_profile.backpack, sanc_legacy.backpack);
}

#[test]
fn sanctuary_bank_vault_sdu_scaling_roundtrip_marks_and_zero_loss_guards() {
    let mut vault = BankVault::new();
    assert_eq!(vault.sdu_tier(), 0);
    assert_eq!(vault.capacity(), BANK_BASE_CAPACITY);
    assert_eq!(vault.capacity(), 6);
    assert_eq!(vault.used(), 0);
    assert_eq!(vault.free_slots(), 6);
    assert!(vault.is_empty());
    assert!(!vault.is_full());

    // Seed backpack with 7 items (weapons + gear with Favorite/Junk marks).
    let mut inv = InventoryState::new();
    let mut fav_weapon = synth_weapon(
        "Vault Rifle",
        "Dahl",
        WeaponFamily::AssaultRifle,
        "Epic",
        12,
        410,
        64.0,
        None,
        0.14,
        2.3,
        32,
    );
    fav_weapon.card_element = Some("shock".to_string());
    let fav_id = inv.add_weapon_to_backpack(fav_weapon).unwrap();
    inv.backpack
        .iter_mut()
        .find(|i| i.id() == fav_id)
        .unwrap()
        .set_mark(ItemMark::Favorite);

    let mut junk_gear = synth_gear(
        0,
        GearSlotKind::Shield,
        "Vault Shield",
        "Pangolin",
        "Rare",
        11,
        280,
    );
    junk_gear.mark = ItemMark::Junk;
    let junk_id = inv.add_gear_to_backpack(junk_gear).unwrap();

    let mut extra_ids = Vec::new();
    for i in 0..5 {
        let id = inv
            .add_weapon_to_backpack(synth_weapon(
                &format!("VaultGun{i}"),
                "Vladof",
                WeaponFamily::Pistol,
                "Uncommon",
                10,
                120 + i * 15,
                32.0,
                None,
                0.2,
                1.9,
                14,
            ))
            .unwrap();
        extra_ids.push(id);
    }
    assert_eq!(inv.used(), 7);

    // Deposit 6 items into the 6-slot Bank Vault -> vault becomes full, backpack drops to 1.
    let stored_fav = vault.deposit_from_backpack_by_id(&mut inv, fav_id).unwrap();
    let stored_junk = vault.deposit_from_backpack_by_id(&mut inv, junk_id).unwrap();
    for &id in &extra_ids[..4] {
        assert!(vault.deposit_from_backpack_by_id(&mut inv, id).is_ok());
    }
    assert!(vault.is_full());
    assert_eq!(vault.used(), 6);
    assert_eq!(inv.used(), 1);
    assert_eq!(vault.items()[0].mark(), ItemMark::Favorite);
    assert_eq!(vault.items()[1].mark(), ItemMark::Junk);

    // 7th deposit fails cleanly with StorageFull and leaves item untouched in backpack (zero loss/duplication).
    let err = vault
        .deposit_from_backpack_by_id(&mut inv, extra_ids[4])
        .unwrap_err();
    assert_eq!(err, StorageTransferError::StorageFull { capacity: 6 });
    assert_eq!(vault.used(), 6);
    assert_eq!(inv.used(), 1);
    assert_eq!(inv.backpack[0].id(), extra_ids[4]);

    // Invalid ID/index errors leave both containers untouched.
    assert_eq!(
        vault.deposit_from_backpack(&mut inv, 99),
        Err(StorageTransferError::ItemNotFound)
    );
    assert_eq!(
        vault.withdraw_to_backpack(&mut inv, 99),
        Err(StorageTransferError::ItemNotFound)
    );

    // Upgrade Bank SDU tier 0 -> 1 (+3 slots -> 9) and deposit the 7th item cleanly!
    assert_eq!(vault.upgrade_sdu(), 3);
    assert_eq!(vault.sdu_tier(), 1);
    assert_eq!(vault.capacity(), 9);
    assert!(vault.deposit_from_backpack_by_id(&mut inv, extra_ids[4]).is_ok());
    assert_eq!(vault.used(), 7);
    assert_eq!(inv.used(), 0);

    // Scale remaining Bank SDU tiers 2..=6 -> 12, 15, 18, 21, 24, then clamp cleanly at 24.
    for (expected_tier, expected_cap) in [(2, 12), (3, 15), (4, 18), (5, 21), (6, 24)] {
        assert_eq!(vault.upgrade_sdu(), BANK_SLOTS_PER_SDU);
        assert_eq!(vault.sdu_tier(), expected_tier);
        assert_eq!(vault.capacity(), expected_cap);
    }
    assert_eq!(vault.capacity(), BANK_MAX_CAPACITY);
    assert_eq!(vault.upgrade_sdu(), 0, "tier 6 / 24 slots must clamp cleanly");

    // Fill backpack to capacity -> withdraw fails with BackpackFull, zero loss in vault!
    for i in 0..inv.capacity() {
        let _ = inv
            .add_weapon_to_backpack(synth_weapon(
                &format!("Filler{i}"),
                "Bandit",
                WeaponFamily::Smg,
                "Common",
                8,
                30,
                14.0,
                None,
                0.15,
                2.5,
                30,
            ))
            .unwrap();
    }
    assert!(inv.is_full());
    let vault_used_before = vault.used();
    let full_err = vault
        .withdraw_to_backpack_by_id(&mut inv, stored_fav)
        .unwrap_err();
    assert_eq!(
        full_err,
        StorageTransferError::BackpackFull {
            capacity: inv.capacity()
        }
    );
    assert_eq!(vault.used(), vault_used_before);
    assert!(vault.items().iter().any(|i| i.id() == stored_fav));

    // Free two backpack slots and withdraw Favorite weapon + Junk shield -> verify full preservation!
    let _ = inv.remove_backpack_at(0);
    let _ = inv.remove_backpack_at(0);
    let back_fav_id = vault.withdraw_to_backpack_by_id(&mut inv, stored_fav).unwrap();
    let back_junk_id = vault.withdraw_to_backpack_by_id(&mut inv, stored_junk).unwrap();
    assert_eq!(vault.used(), 5);

    let withdrawn_weapon = inv
        .backpack
        .iter()
        .find(|i| i.id() == back_fav_id)
        .expect("withdrawn favorite weapon");
    assert_eq!(withdrawn_weapon.title(), "Dahl Vault Rifle");
    assert_eq!(withdrawn_weapon.mark(), ItemMark::Favorite);
    assert_eq!(withdrawn_weapon.monetary_value(), 410);
    assert_eq!(withdrawn_weapon.level(), 12);

    let withdrawn_gear = inv
        .backpack
        .iter()
        .find(|i| i.id() == back_junk_id)
        .expect("withdrawn junk shield");
    assert_eq!(withdrawn_gear.title(), "Vault Shield");
    assert_eq!(withdrawn_gear.mark(), ItemMark::Junk);
    assert_eq!(withdrawn_gear.gear_slot(), Some(GearSlotKind::Shield));
    assert_eq!(withdrawn_gear.monetary_value(), 280);

    // Cards projection works cleanly for UI rendering.
    let cards = vault.build_item_cards();
    assert_eq!(cards.len(), vault.used());
}

#[test]
fn claptrap_secret_stash_four_slots_cross_character_transfer_and_zero_loss() {
    let mut stash = SecretStash::new();
    assert_eq!(stash.capacity(), SECRET_STASH_CAPACITY);
    assert_eq!(stash.capacity(), 4);
    assert!(stash.is_empty());

    // Character A prepares 5 items (weapons + gear with marks).
    let mut char_a = InventoryState::new();
    let mut a_ids = Vec::new();
    for i in 0..4 {
        let id = char_a
            .add_weapon_to_backpack(synth_weapon(
                &format!("TwinkGun{i}"),
                "Jakobs",
                WeaponFamily::Shotgun,
                "Rare",
                15,
                500 + i * 50,
                95.0,
                Some(6.0),
                0.7,
                2.4,
                4,
            ))
            .unwrap();
        if i == 0 {
            char_a
                .backpack
                .iter_mut()
                .find(|item| item.id() == id)
                .unwrap()
                .set_mark(ItemMark::Favorite);
        }
        a_ids.push(id);
    }
    let fifth_gear_id = char_a
        .add_gear_to_backpack(synth_gear(
            0,
            GearSlotKind::Relic,
            "Overflow Relic",
            "Eridian",
            "Epic",
            15,
            600,
        ))
        .unwrap();

    // Deposit 4 items to fill Claptrap's 4-slot Secret Stash.
    let mut stashed_ids = Vec::new();
    for &id in &a_ids {
        let sid = stash.deposit_from_backpack_by_id(&mut char_a, id).unwrap();
        stashed_ids.push(sid);
    }
    assert!(stash.is_full());
    assert_eq!(stash.used(), 4);
    assert_eq!(stash.free_slots(), 0);
    assert_eq!(char_a.used(), 1);

    // 5th deposit is refused with StorageFull { capacity: 4 } without losing or duplicating the relic.
    let overflow_err = stash
        .deposit_from_backpack_by_id(&mut char_a, fifth_gear_id)
        .unwrap_err();
    assert_eq!(overflow_err, StorageTransferError::StorageFull { capacity: 4 });
    assert_eq!(stash.used(), 4);
    assert_eq!(char_a.used(), 1);
    assert_eq!(char_a.backpack[0].id(), fifth_gear_id);

    // Character B starts with overlapping monotonic IDs (`100..104`) already in their backpack!
    let mut char_b = InventoryState::new();
    for i in 0..4 {
        let _ = char_b
            .add_weapon_to_backpack(synth_weapon(
                &format!("CharBGun{i}"),
                "Maliwan",
                WeaponFamily::Smg,
                "Uncommon",
                9,
                120,
                28.0,
                None,
                0.12,
                2.1,
                24,
            ))
            .unwrap();
    }
    assert_eq!(char_b.used(), 4);

    // Withdraw all 4 items from Secret Stash into Character B -> zero ID collisions, marks preserved!
    for sid in stashed_ids {
        let transferred_id = stash.withdraw_to_backpack_by_id(&mut char_b, sid).unwrap();
        assert!(char_b.backpack.iter().any(|item| item.id() == transferred_id));
    }
    assert!(stash.is_empty());
    assert_eq!(char_b.used(), 8);

    // Verify all 8 IDs in Character B's backpack are strictly unique and Favorite mark survived!
    let mut unique_ids = std::collections::BTreeSet::new();
    for item in &char_b.backpack {
        assert!(unique_ids.insert(item.id()), "duplicate ID {} after cross-char transfer", item.id());
    }
    let fav_shotgun = char_b
        .backpack
        .iter()
        .find(|item| item.title() == "Jakobs TwinkGun0")
        .expect("transferred favorite shotgun");
    assert_eq!(fav_shotgun.mark(), ItemMark::Favorite);
    assert_eq!(fav_shotgun.level(), 15);
    assert_eq!(fav_shotgun.monetary_value(), 500);

    // Deposit 1 item back into stash, fill Character B's backpack, confirm BackpackFull leaves stash intact.
    let back_sid = stash.deposit_from_backpack(&mut char_b, 0).unwrap();
    assert_eq!(stash.used(), 1);
    while !char_b.is_full() {
        let _ = char_b
            .add_weapon_to_backpack(synth_weapon(
                "Pad",
                "Tediore",
                WeaponFamily::Pistol,
                "Common",
                5,
                20,
                10.0,
                None,
                0.2,
                1.5,
                10,
            ))
            .unwrap();
    }
    assert_eq!(
        stash.withdraw_to_backpack_by_id(&mut char_b, back_sid),
        Err(StorageTransferError::BackpackFull {
            capacity: char_b.capacity()
        })
    );
    assert_eq!(stash.used(), 1);
}

#[test]
fn wave6_equipped_focus_compare_populates_matching_backpack_compare_card() {
    let mut inv = InventoryState::new();
    let eq_weapon = synth_weapon(
        "Starter Pistol", "Vladof", WeaponFamily::Pistol, "Rare", 8, 200, 73.0, None, 0.22, 2.4, 29,
    );
    let bp_weapon = synth_weapon(
        "Backpack Rifle", "Dahl", WeaponFamily::AssaultRifle, "Epic", 8, 350, 92.0, None, 0.15, 2.8, 34,
    );
    let loadout = PlayLoadout {
        slots: vec![eq_weapon],
        active: 0,
    };
    let _ = inv.add_weapon_to_backpack(bp_weapon).unwrap();
    inv.open(Some(0));
    assert_eq!(inv.focus, InventoryPanelFocus::Equipped);

    inv.toggle_compare();
    let view = inv
        .build_view_arc(Some(&loadout), 1000, 0, 8, &[100; 6], &[200; 6], 1)
        .expect("open inventory overlay view");
    assert!(view.compare_active, "compare_active must stay true on Equipped focus");
    let sel = view.selected_card.as_ref().expect("equipped selected card");
    let cmp = view
        .compare_card
        .as_ref()
        .expect("Equipped-focus compare must pair against a compatible Backpack card");
    assert_eq!(sel.title, "Vladof Starter Pistol");
    assert_eq!(cmp.title, "Dahl Backpack Rifle");
    assert!(
        sel.stats.iter().any(|s| s.compare != CompareArrow::None),
        "selected equipped card should carry per-stat compare deltas against the paired backpack weapon"
    );
}
