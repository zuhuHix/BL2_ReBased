//! Owner: lane I2 (`lane/i2-sanctuary-loot-vendors`). Synthetic unit tests for `ow_host::vendors` (AGENTS.md
//! rule 9: invented fixtures only) plus an `#[ignore]` real-install Sanctuary test verifying all 8 Sanctuary
//! vending machines, authentic BL2 pricing (`Markup::SANCTUARY_LIVE`), countdown timer, and buy/sell flows.

use std::path::{Path, PathBuf};

use ow_assets::movement::collide::{Brush, CollisionWorld};
use ow_core::ParityMode;
use ow_core::units::Rotator;
use ow_mission::vendors::{MapView, Markup, ShopKind, sell_price, shop_price};

use super::*;
use crate::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use crate::loot::build_scoped_map_census;
use crate::weapon::WeaponStats;

fn synthetic_weapon(title: &str, rarity: &str, family: WeaponFamily, monetary_value: i32) -> LoadoutSlot {
    let mut stats = WeaponStats::new(35.0, 0.20, Some(1.0), Some(5000.0));
    stats.clip_size = Some(12);
    stats.initial_clip = Some(12);
    let mut slot = LoadoutSlot::new(title, "Jakobs", family, rarity, 8, stats, GestaltParts::default());
    slot.monetary_value = monetary_value;
    slot
}

fn synthetic_machine(id: &str, kind: ShopKind, loc: [f32; 3], weapons: &[LoadoutSlot]) -> VendorMachine {
    let affine = FramePlacement::new(loc, Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap();
    let (world_min, world_max) = transform_aabb(VENDOR_LOCAL_MIN, VENDOR_LOCAL_MAX, &affine);
    VendorMachine {
        id: id.to_string(),
        point: format!("TheWorld.PersistentLevel.{id}"),
        kind,
        display_name: vendor_display_name(kind).to_string(),
        location: loc,
        rotation: Rotator::default(),
        world_min,
        world_max,
        stock: roll_stock_for_kind(kind, 8, 0, weapons),
        restock_count: 0,
    }
}

#[test]
fn bl2_pricing_and_countdown_formatting_match_sanctuary_live_formula() {
    // VENDORS.md §3: price = trunc(value * (level * 0.14 + 4.1)) at level 8 -> markup = 5.22.
    let expected = shop_price(100, Markup::SANCTUARY_LIVE.at(8)).unwrap();
    assert_eq!(bl2_sanctuary_buy_price(100, 8), expected);
    assert_eq!(expected, 522);
    assert_eq!(format_countdown_mm_ss(1200.0), "20:00");
    assert_eq!(format_countdown_mm_ss(65.9), "01:05");
    assert_eq!(format_countdown_mm_ss(0.0), "00:00");
}

#[test]
fn synthetic_vendors_aim_open_buy_ammo_health_weapon_sell_and_refuse_edge_cases() {
    let pool = vec![
        synthetic_weapon("Iron", "Rare", WeaponFamily::Pistol, 40),
        synthetic_weapon("Coach Gun", "Uncommon", WeaponFamily::Shotgun, 30),
    ];
    let machines = vec![
        synthetic_machine("V_Weapons", ShopKind::Weapons, [200.0, 0.0, 0.0], &pool),
        synthetic_machine("V_Ammo", ShopKind::Items, [600.0, 0.0, 0.0], &[]),
        synthetic_machine("V_Health", ShopKind::Health, [1000.0, 0.0, 0.0], &[]),
        synthetic_machine("V_Earl", ShopKind::BlackMarket, [1400.0, 0.0, 0.0], &[]),
    ];
    let mut state = VendorsState::from_machines(machines, 20.0, 8, pool.clone());
    assert_eq!(state.len(), 4);
    assert_eq!(state.reset_interval_seconds(), 1200.0);

    // Wall-occluded aim check: clear line sees Marcus Munitions.
    let clear_world = CollisionWorld::new(Vec::new());
    let (idx, prompt) = state
        .update_aim(&clear_world, [40.0, 0.0, 60.0], Rotator::default())
        .expect("aimed at Marcus Munitions");
    assert_eq!(idx, 0);
    assert_eq!(prompt, "[E] Marcus Munitions");

    // Solid wall blocks vendor aim.
    let wall = Brush::from_hull(
        &[
            [110.0, -200.0, 0.0],
            [120.0, -200.0, 0.0],
            [120.0, 200.0, 0.0],
            [110.0, 200.0, 0.0],
            [110.0, -200.0, 200.0],
            [120.0, -200.0, 200.0],
            [120.0, 200.0, 200.0],
            [110.0, 200.0, 200.0],
        ],
        &[],
        77,
    )
    .unwrap();
    let blocked_world = CollisionWorld::new(vec![wall]);
    assert!(
        state
            .update_aim(&blocked_world, [40.0, 0.0, 60.0], Rotator::default())
            .is_none()
    );

    // Re-aim and open Marcus Munitions.
    state.update_aim(&clear_world, [40.0, 0.0, 60.0], Rotator::default());
    assert_eq!(state.open_aimed(), Some(WorldAudioCue::VendorOpen));
    assert!(state.is_open());

    let mut money = 250u32;
    let mut eridium = 8u32;
    let mut health = 140.0f32;
    let max_health = 220.0f32;
    let mut ammo = [100, 360, 200, 60, 50, 8];
    let caps = [210, 360, 280, 80, 72, 12];
    let mut loadout = PlayLoadout::new(vec![
        synthetic_weapon("Starter Pistol", "Common", WeaponFamily::Pistol, 25),
    ]);

    // Buy row 1 (Uncommon Coach Gun, mv=30 -> price = trunc(30 * 5.22) = 156 <= 250).
    state.move_selection(1, loadout.len());
    let buy_weap = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("buy weapon outcome");
    assert!(buy_weap.succeeded);
    assert!(buy_weap.loadout_changed);
    assert_eq!(buy_weap.audio_cue, WorldAudioCue::VendorBuy);
    assert_eq!(money, 250 - 156);
    assert_eq!(loadout.len(), 2);

    // Toggle to SELL tab and sell slot 0 (Starter Pistol, mv=25 -> +$25).
    state.toggle_tab();
    assert_eq!(state.tab(), VendorTab::Sell);
    let sold = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("sell weapon outcome");
    assert!(sold.succeeded);
    assert!(sold.loadout_changed);
    assert_eq!(sold.audio_cue, WorldAudioCue::VendorSell);
    assert_eq!(money, 250 - 156 + 25);
    assert_eq!(loadout.len(), 1);

    // Refuses selling last remaining weapon!
    let denied_last = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("refuse last weapon");
    assert!(!denied_last.succeeded);
    assert_eq!(denied_last.audio_cue, WorldAudioCue::VendorDenied);
    assert_eq!(loadout.len(), 1);
    assert_eq!(state.close(), Some(WorldAudioCue::VendorClose));

    // Open Ammo Dump: SMG ammo (row 2) is full (360/360) -> refused with AMMO FULL; Pistol ammo (row 1) succeeds!
    assert_eq!(state.open_index(1), Some(WorldAudioCue::VendorOpen));
    state.move_selection(2, loadout.len()); // SMG ammo row
    let ammo_full = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("ammo full refusal");
    assert!(!ammo_full.succeeded);
    assert_eq!(ammo_full.toast, "AMMO FULL");
    assert_eq!(ammo_full.audio_cue, WorldAudioCue::VendorDenied);

    state.move_selection(-1, loadout.len()); // Pistol ammo row (+54)
    let ammo_ok = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("buy pistol ammo");
    assert!(ammo_ok.succeeded);
    assert_eq!(ammo_ok.ammo_family_refilled, Some(WeaponFamily::Pistol));
    assert_eq!(ammo[0], 154);

    // Open Dr. Zed's Meds: Health Now! (row 1) heals +25% HP (140 -> 195), then heals to 220, then refuses HEALTH FULL!
    assert_eq!(state.open_index(2), Some(WorldAudioCue::VendorOpen));
    state.move_selection(1, loadout.len());
    let heal1 = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("heal 1");
    assert!(heal1.succeeded && heal1.health_changed);
    assert!((health - 195.0).abs() < 1e-3);

    let heal2 = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("heal 2");
    assert!(heal2.succeeded);
    assert!((health - 220.0).abs() < 1e-3);

    let heal_full = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("health full refusal");
    assert!(!heal_full.succeeded);
    assert_eq!(heal_full.toast, "HEALTH FULL");
    assert_eq!(heal_full.audio_cue, WorldAudioCue::VendorDenied);

    // Open Crazy Earl's Black Market: row 0 (Backpack SDU) upgrades inventory capacity using Eridium,
    // while row 1 (Pistol Ammo SDU preview) returns informative denial cleanly.
    assert_eq!(state.open_index(3), Some(WorldAudioCue::VendorOpen));
    let mut inv = crate::inventory::InventoryState::new();
    let sdu_buy = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("backpack sdu buy");
    assert!(sdu_buy.succeeded);
    assert_eq!(sdu_buy.audio_cue, WorldAudioCue::VendorBuy);
    assert_eq!(inv.capacity(), 15);
    assert_eq!(eridium, 4);

    state.move_selection(1, loadout.len());
    let earl = state
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: max_health,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("earl preview");
    assert!(!earl.succeeded);
    assert_eq!(earl.audio_cue, WorldAudioCue::VendorDenied);

    // Countdown timer ticks down and triggers restock when closed!
    state.close();
    let before = state.seconds_until_reset();
    assert!(!state.step(60.0));
    assert!((state.seconds_until_reset() - (before - 60.0)).abs() < 1e-3);
    assert!(state.step(1200.0), "expiring timer while closed must restock");
    assert_eq!(state.machines()[0].restock_count, 1);
}

#[test]
fn vendor_buy_routes_to_backpack_when_loadout_full_and_sell_tab_lists_backpack_plus_equipped() {
    let pool = vec![
        synthetic_weapon("Shop Iron", "Rare", WeaponFamily::Pistol, 40),
        synthetic_weapon("Shop Repeater", "Uncommon", WeaponFamily::Pistol, 20),
    ];
    let machines = vec![synthetic_machine("V_Weapons", ShopKind::Weapons, [200.0, 0.0, 0.0], &pool)];
    let mut vendors = VendorsState::from_machines(machines, 20.0, 8, pool);
    assert_eq!(vendors.open_index(0), Some(WorldAudioCue::VendorOpen));

    let mut loadout = PlayLoadout::new(vec![
        synthetic_weapon("Eq 1", "Common", WeaponFamily::Pistol, 10),
        synthetic_weapon("Eq 2", "Common", WeaponFamily::Smg, 10),
        synthetic_weapon("Eq 3", "Common", WeaponFamily::AssaultRifle, 10),
        synthetic_weapon("Eq 4", "Common", WeaponFamily::Shotgun, 10),
    ]);
    let mut inv = crate::inventory::InventoryState::new();
    inv.capacity = 1;
    let mut money = 1000u32;
    let mut eridium = 8u32;
    let mut health = 200.0f32;
    let mut ammo = [100; 6];
    let caps = [200; 6];

    // Buy row 0 (Shop Iron) -> goes to backpack without replacing active slot 0!
    let bought = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("buy into backpack");
    assert!(bought.succeeded);
    assert!(!bought.loadout_changed, "must not overwrite active weapon when backpack has space");
    assert_eq!(loadout.slots[0].formatted_title(), "Jakobs Eq 1");
    assert_eq!(inv.used(), 1);

    // Backpack is now full (1/1): buying row 1 must refuse WITHOUT deducting money!
    let money_before = money;
    vendors.move_selection(1, loadout.len() + inv.used());
    let denied = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("backpack full refusal");
    assert!(!denied.succeeded);
    assert_eq!(denied.toast, "BACKPACK FULL");
    assert_eq!(denied.audio_cue, WorldAudioCue::VendorDenied);
    assert_eq!(money, money_before, "refused purchase must not deduct funds");

    // Toggle to SELL tab: lists 1 backpack item + 4 equipped weapons = 5 rows; selling row 0 sells the backpack item!
    vendors.toggle_tab();
    let view = vendors
        .overlay_view_with_inventory(money, eridium, Some(&loadout), Some(&inv))
        .expect("sell overlay view");
    assert_eq!(view.rows.len(), 5);
    assert!(view.rows[0].title.starts_with("[BP]"));
    assert!(view.rows[1].title.starts_with("[1]"));

    let sold = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("sell backpack item");
    assert!(sold.succeeded);
    assert!(!sold.loadout_changed);
    assert_eq!(inv.used(), 0);
    assert_eq!(loadout.len(), 4);
    assert!(money > money_before);
}

#[test]
fn vendor_buy_weapon_with_none_loadout_goes_to_backpack_and_refuses_when_full() {
    let pool = vec![
        synthetic_weapon("No-Loadout Iron", "Rare", WeaponFamily::Pistol, 30),
        synthetic_weapon("Overflow Repeater", "Common", WeaponFamily::Pistol, 20),
    ];
    let machines = vec![synthetic_machine("V_Weapons", ShopKind::Weapons, [200.0, 0.0, 0.0], &pool)];
    let mut vendors = VendorsState::from_machines(machines, 20.0, 8, pool);
    assert_eq!(vendors.open_index(0), Some(WorldAudioCue::VendorOpen));

    let mut inv = crate::inventory::InventoryState::new();
    inv.capacity = 1;
    let mut money = 1000u32;
    let mut eridium = 8u32;
    let mut health = 200.0f32;
    let mut ammo = [100; 6];
    let caps = [200; 6];

    // With loadout: None, buying row 0 lands directly in inv.backpack!
    let bought = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        })
        .expect("buy with None loadout");
    assert!(bought.succeeded);
    assert!(!bought.loadout_changed);
    assert_eq!(bought.audio_cue, WorldAudioCue::VendorBuy);
    assert_eq!(inv.used(), 1);
    assert_eq!(inv.backpack[0].title(), "Jakobs No-Loadout Iron");
    assert!(money < 1000);

    // Backpack is now full (1/1): buying row 1 with loadout: None must refuse WITHOUT taking money!
    let money_before = money;
    vendors.move_selection(1, inv.used());
    let denied = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        })
        .expect("backpack full with None loadout");
    assert!(!denied.succeeded);
    assert_eq!(denied.toast, "BACKPACK FULL");
    assert_eq!(denied.audio_cue, WorldAudioCue::VendorDenied);
    assert_eq!(money, money_before, "refused purchase must not deduct funds");
    assert_eq!(inv.used(), 1);

    // Also verify buying into an open equipped slot resets any stale mark on that slot.
    let mut lo = PlayLoadout::new(vec![synthetic_weapon("Slot 1", "Common", WeaponFamily::Pistol, 10)]);
    inv.equipped_weapon_marks[1] = crate::inventory::ItemMark::Favorite;
    let bought_open = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut lo),
            inventory: Some(&mut inv),
        })
        .expect("buy into open equipped slot");
    assert!(bought_open.succeeded && bought_open.loadout_changed);
    assert_eq!(lo.len(), 2);
    assert_eq!(inv.equipped_weapon_marks[1], crate::inventory::ItemMark::None);
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT or default Steam path)"]
fn sanctuary_real_install_vendors_discover_stock_price_and_transact() {
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = crate::find_install(Path::new(&root)).expect("Borderlands 2 install");
    let level_names = ["Sanctuary_P", "Sanctuary_Dynamic", "Sanctuary_Audio", "Sanctuary_Mission"];
    let census = build_scoped_map_census(&install.cooked, &level_names);
    let map_view = MapView::open_for_mode(&census, &install.root, "Sanctuary_P", ParityMode::Off)
        .expect("MapView Sanctuary_P");
    let weapon_pool = crate::loadout::roll_weapon_pool(
        &install.cooked,
        crate::loot::DEFAULT_LOOT_SEED,
        DEFAULT_VENDOR_LEVEL as u32,
        12,
        &[],
    );
    assert!(weapon_pool.len() >= 8, "expected >= 8 rolled BL2 weapons for Marcus Munitions");

    let mut vendors = VendorsState::from_map_view(&map_view, DEFAULT_VENDOR_LEVEL, weapon_pool.clone());
    assert_eq!(vendors.len(), 8, "expected 8 Sanctuary vending machines (2 Weapons, 3 Items, 2 Health, 1 BlackMarket)");
    assert!((vendors.reset_interval_seconds() - 1200.0).abs() < 1e-3);

    let mut weapons_n = 0usize;
    let mut items_n = 0usize;
    let mut health_n = 0usize;
    let mut black_n = 0usize;
    println!("Sanctuary_P vending machines ({} total, restock {} s):", vendors.len(), vendors.reset_interval_seconds());
    for m in vendors.machines() {
        match m.kind {
            ShopKind::Weapons => weapons_n += 1,
            ShopKind::Items => items_n += 1,
            ShopKind::Health => health_n += 1,
            ShopKind::BlackMarket => black_n += 1,
            _ => {}
        }
        println!(
            "  {} [{}] id={} loc={:?} stock={}",
            m.display_name,
            m.kind_label(),
            m.id,
            m.location,
            m.stock.len()
        );
        for row in m.stock.iter().take(3) {
            println!(
                "    - {}{} | {} | {}{} (mv={})",
                if row.featured { "[IOTD] " } else { "" },
                row.title,
                row.rarity_name,
                row.currency.symbol(),
                row.price,
                row.monetary_value
            );
        }
        assert!(!m.stock.is_empty(), "every machine must have rolled stock");
    }
    assert_eq!((weapons_n, items_n, health_n, black_n), (2, 3, 2, 1));

    // Verify end-to-end buy + sell on Marcus Munitions using real rolled BL2 weapons and prices!
    let marcus_idx = vendors
        .machines()
        .iter()
        .position(|m| m.kind == ShopKind::Weapons)
        .expect("Marcus Munitions present");
    assert_eq!(vendors.open_index(marcus_idx), Some(WorldAudioCue::VendorOpen));
    let item_price = vendors.machines()[marcus_idx].stock[0].price as u32;
    let mut money = item_price + 500;
    let mut eridium = 8u32;
    let mut health = 180.0f32;
    let mut ammo = [120, 200, 150, 40, 40, 6];
    let caps = [210, 360, 280, 80, 72, 12];
    let mut loadout = PlayLoadout::new(vec![weapon_pool[0].clone()]);

    let buy = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 220.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("buy real BL2 weapon");
    assert!(buy.succeeded && buy.loadout_changed);
    assert_eq!(money, 500);
    assert_eq!(loadout.len(), 2);
    let expected_sell = sell_price(loadout.slots[0].monetary_value, loadout.slots[0].level as i32).unwrap() as u32;
    vendors.toggle_tab();
    let sell = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 220.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: None,
        })
        .expect("sell real BL2 weapon");
    assert!(sell.succeeded && sell.loadout_changed);
    assert_eq!(money, 500 + expected_sell);
    assert_eq!(loadout.len(), 1);
    println!(
        "  Verified Marcus Munitions transaction: bought for ${item_price}, sold starter for +${expected_sell}, final wallet ${money}"
    );
}

fn synthetic_rolled_gear(slot: GearSlotKind, title: &str, manufacturer: &str, rarity: &str, mv: i32) -> GearItem {
    let stats = vec![
        crate::inventory::GearStatRow::new("capacity", "Capacity", 420.0, "420", 0, Some(true)),
        crate::inventory::GearStatRow::new("recharge_rate", "Recharge Rate", 65.0, "65", 0, Some(true)),
    ];
    let visual = crate::gear_visuals::GearVisualSpec {
        gestalt_def_path: Some("Toy.Gestalt.Def".to_string()),
        gestalt_mesh_path: Some("Toy.Gestalt.Mesh".to_string()),
        gestalt_fragments: vec!["Toy_Part_A".to_string(), "Toy_Part_B".to_string()],
        skeletal_mesh_path: None,
        material_path: Some("Toy.Materials.Mat_Test".to_string()),
    };
    GearItem::new(0, slot, title, manufacturer, rarity, 8, mv, stats, None)
        .with_visual(visual)
        .with_fun_stats_markup(Some("<font color=\"#FFFFFF\">Synthetic test stat</font>".to_string()))
        .with_balance_path(Some("Toy.Balances.Gear_01".to_string()))
}

#[test]
fn buy_back_records_sold_items_newest_first_at_exact_monetary_value_and_restores_them() {
    let pool = vec![synthetic_weapon("Shop Repeater", "Uncommon", WeaponFamily::Pistol, 35)];
    let machines = vec![synthetic_machine("V_Weapons", ShopKind::Weapons, [200.0, 0.0, 0.0], &pool)];
    let mut vendors = VendorsState::from_machines(machines, 20.0, 8, pool);
    assert_eq!(vendors.open_index(0), Some(WorldAudioCue::VendorOpen));
    assert_eq!(vendors.page(), VendorPage::Buy);
    assert!(!vendors.is_buy_back_tab());

    // Verify 3-tab cycling (`Buy -> Sell -> BuyBack -> Buy`) and legacy 2-tab `toggle_tab()`.
    vendors.cycle_tab(1);
    assert_eq!(vendors.page(), VendorPage::Sell);
    vendors.cycle_tab(1);
    assert_eq!(vendors.page(), VendorPage::BuyBack);
    assert!(vendors.is_buy_back_tab());
    vendors.cycle_tab(1);
    assert_eq!(vendors.page(), VendorPage::Buy);
    vendors.toggle_tab();
    assert_eq!(vendors.tab(), VendorTab::Sell);
    vendors.toggle_tab();
    assert_eq!(vendors.tab(), VendorTab::Buy);

    let sold_gear = synthetic_rolled_gear(
        GearSlotKind::Shield,
        "Toy Synthetic Barrier",
        "ToyCorp",
        "Rare",
        115,
    );
    let sold_weapon = synthetic_weapon("Toy Spare Carbine", "Epic", WeaponFamily::AssaultRifle, 88);

    let mut inv = InventoryState::new();
    inv.capacity = 2;
    let _ = inv.add_gear_to_backpack(sold_gear.clone());
    let mut loadout = PlayLoadout::new(vec![
        synthetic_weapon("Starter Sidearm", "Common", WeaponFamily::Pistol, 20),
        sold_weapon.clone(),
    ]);
    let mut money = 10u32;
    let mut eridium = 0u32;
    let mut health = 200.0f32;
    let mut ammo = [100; 6];
    let caps = [200; 6];

    // Switch to SELL tab: row 0 is backpack gear (mv=115), row 2 is equipped Toy Spare Carbine (mv=88).
    vendors.set_tab(VendorTab::Sell);
    let sell_gear_out = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("sell gear");
    assert!(sell_gear_out.succeeded);
    assert_eq!(money, 10 + 115);
    assert_eq!(inv.used(), 0);
    assert_eq!(vendors.buy_back_entries().len(), 1);
    assert_eq!(vendors.buy_back_entries()[0].title, "Toy Synthetic Barrier");
    assert_eq!(vendors.buy_back_entries()[0].monetary_value, 115);

    // Sell equipped Toy Spare Carbine (now at row 1 since backpack is empty).
    vendors.move_selection(1, loadout.len());
    let sell_weap_out = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("sell weapon");
    assert!(sell_weap_out.succeeded && sell_weap_out.loadout_changed);
    assert_eq!(money, 10 + 115 + 88);
    assert_eq!(loadout.len(), 1);

    // Newest-first ordering: index 0 is the weapon (88), index 1 is the gear (115).
    assert_eq!(vendors.buy_back_entries().len(), 2);
    assert_eq!(vendors.buy_back_entries()[0].title, "Jakobs Toy Spare Carbine");
    assert_eq!(vendors.buy_back_entries()[0].monetary_value, 88);
    assert_eq!(vendors.buy_back_entries()[1].title, "Toy Synthetic Barrier");
    assert_eq!(vendors.buy_back_entries()[1].monetary_value, 115);

    // Switch to BUY BACK tab and verify overlay view quotes exact monetary_value (no shop markup!).
    vendors.set_page(VendorPage::BuyBack);
    let view = vendors
        .overlay_view_with_inventory(money, eridium, Some(&loadout), Some(&inv))
        .expect("buy back overlay view");
    assert!(view.featured.is_none());
    assert_eq!(view.rows.len(), 2);
    assert_eq!(view.rows[0].title, "Jakobs Toy Spare Carbine");
    assert_eq!(view.rows[0].price, 88);
    assert_eq!(view.rows[0].currency_symbol, "$");
    assert!(!view.rows[0].featured);
    assert!(!view.rows[0].sold_out);
    assert!(view.rows[0].affordable);
    assert_eq!(view.rows[1].price, 115);

    // Insufficient funds refuses cleanly without popping the buy-back entry!
    let mut broke = 50u32;
    let denied_funds = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut broke,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("insufficient funds buy back");
    assert!(!denied_funds.succeeded);
    assert_eq!(denied_funds.toast, "INSUFFICIENT FUNDS");
    assert_eq!(denied_funds.audio_cue, WorldAudioCue::VendorDenied);
    assert_eq!(broke, 50);
    assert_eq!(vendors.buy_back_entries().len(), 2);

    // Full backpack refuses gear buy-back without deducting funds or popping entry!
    vendors.move_selection(1, loadout.len());
    assert_eq!(vendors.selected_index(), 1);
    inv.capacity = 0;
    let money_before = money;
    let denied_full = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("full backpack buy back");
    assert!(!denied_full.succeeded);
    assert_eq!(denied_full.toast, "BACKPACK FULL");
    assert_eq!(denied_full.audio_cue, WorldAudioCue::VendorDenied);
    assert_eq!(money, money_before);
    assert_eq!(vendors.buy_back_entries().len(), 2);

    // Restore backpack capacity and buy back the gear item (exact monetary_value = 115, exact stats & visual spec!).
    inv.capacity = 2;
    let bb_gear = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("buy back gear");
    assert!(bb_gear.succeeded);
    assert!(!bb_gear.loadout_changed);
    assert_eq!(bb_gear.audio_cue, WorldAudioCue::VendorBuy);
    assert_eq!(money, money_before - 115);
    assert_eq!(vendors.buy_back_entries().len(), 1);
    assert_eq!(vendors.selected_index(), 0, "selected_index must clamp after tail removal");
    assert_eq!(inv.backpack.len(), 1);
    match &inv.backpack[0] {
        BackpackItem::Gear(restored) => {
            assert_eq!(restored.title, sold_gear.title);
            assert_eq!(restored.manufacturer, sold_gear.manufacturer);
            assert_eq!(restored.stats, sold_gear.stats);
            assert_eq!(restored.visual, sold_gear.visual);
            assert_eq!(restored.fun_stats_markup, sold_gear.fun_stats_markup);
            assert_eq!(restored.balance_path, sold_gear.balance_path);
            assert!(restored.id > 0);
        }
        other => panic!("expected restored GearItem, got {other:?}"),
    }

    // Buy back the weapon (exact monetary_value = 88 -> restores into open weapon slot!).
    let bb_weap = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
        })
        .expect("buy back weapon");
    assert!(bb_weap.succeeded && bb_weap.loadout_changed);
    assert_eq!(bb_weap.audio_cue, WorldAudioCue::VendorBuy);
    assert_eq!(money, 10, "sell + buy-back must be net-zero currency");
    assert!(vendors.buy_back_entries().is_empty());
    assert_eq!(loadout.len(), 2);
    assert_eq!(loadout.slots[1].formatted_title(), "Jakobs Toy Spare Carbine");
}

#[test]
fn buy_back_ring_evicts_oldest_beyond_max_capacity() {
    let pool = vec![synthetic_weapon("Shop Pistol", "Common", WeaponFamily::Pistol, 10)];
    let machines = vec![synthetic_machine("V_Weapons", ShopKind::Weapons, [200.0, 0.0, 0.0], &pool)];
    let mut vendors = VendorsState::from_machines(machines, 20.0, 8, pool);
    vendors.open_index(0);
    vendors.set_tab(VendorTab::Sell);

    let total_sold = MAX_BUY_BACK_ENTRIES + 5;
    let mut inv = InventoryState::new();
    inv.capacity = total_sold;
    for i in 0..total_sold {
        let _ = inv.add_weapon_to_backpack(synthetic_weapon(
            &format!("Item_{i:02}"),
            "Common",
            WeaponFamily::Pistol,
            10 + i as i32,
        ));
    }
    let mut loadout = PlayLoadout::new(vec![synthetic_weapon("Keep", "Common", WeaponFamily::Pistol, 5)]);
    let mut money = 0u32;
    let mut eridium = 0u32;
    let mut health = 200.0f32;
    let mut ammo = [100; 6];
    let caps = [200; 6];

    for _ in 0..total_sold {
        let out = vendors
            .confirm(&mut VendorTransactionContext {
                player_money: &mut money,
                player_eridium: &mut eridium,
                player_health: &mut health,
                player_max_health: 200.0,
                ammo_reserves: &mut ammo,
                ammo_caps: &caps,
                loadout: Some(&mut loadout),
                inventory: Some(&mut inv),
            })
            .expect("sell item");
        assert!(out.succeeded);
    }

    assert_eq!(vendors.buy_back_entries().len(), MAX_BUY_BACK_ENTRIES);
    assert_eq!(
        vendors.buy_back_entries()[0].title,
        format!("Jakobs Item_{:02}", total_sold - 1),
        "newest sold item must be at index 0"
    );
    assert_eq!(
        vendors.buy_back_entries()[MAX_BUY_BACK_ENTRIES - 1].title,
        "Jakobs Item_05",
        "oldest 5 entries (00..04) must be evicted"
    );
}

#[test]
fn rolled_gear_purchase_delivers_exact_gear_item_and_marks_sold_out() {
    let gear = synthetic_rolled_gear(
        GearSlotKind::GrenadeMod,
        "Synthetic Cluster Grenade",
        "ToyMunitions",
        "Epic",
        142,
    );
    let stock_row = stock_item_from_rolled_gear(&gear, true);
    let expected_price = bl2_sanctuary_buy_price(142, 8);
    assert_eq!(stock_row.price, expected_price);
    assert!(stock_row.featured);

    let mut machine = synthetic_machine("V_Items", ShopKind::Items, [200.0, 0.0, 0.0], &[]);
    machine.stock = vec![stock_row];
    let mut vendors = VendorsState::from_machines(vec![machine], 20.0, 8, Vec::new());
    assert!(vendors.set_rolled_gear(0, 0, gear.clone()));
    assert_eq!(vendors.rolled_gear_for(0, 0), Some(&gear));
    vendors.open_index(0);

    let mut inv = InventoryState::new();
    let mut money = expected_price as u32 + 100;
    let mut eridium = 0u32;
    let mut health = 200.0f32;
    let mut ammo = [100; 6];
    let caps = [200; 6];

    let bought = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        })
        .expect("buy rolled gear");
    assert!(bought.succeeded);
    assert_eq!(bought.audio_cue, WorldAudioCue::VendorBuy);
    assert_eq!(money, 100);
    assert!(vendors.machines()[0].stock[0].sold_out);
    assert_eq!(inv.backpack.len(), 1);
    match &inv.backpack[0] {
        BackpackItem::Gear(delivered) => {
            assert_eq!(delivered.slot, GearSlotKind::GrenadeMod);
            assert_eq!(delivered.title, "Synthetic Cluster Grenade");
            assert_eq!(delivered.manufacturer, "ToyMunitions");
            assert_eq!(delivered.rarity_name, "Epic");
            assert_eq!(delivered.stats, gear.stats);
            assert_eq!(delivered.visual, gear.visual);
            assert_eq!(delivered.fun_stats_markup, gear.fun_stats_markup);
            assert_eq!(delivered.balance_path, gear.balance_path);
        }
        other => panic!("expected delivered rolled GearItem, got {other:?}"),
    }

    // Attempting to buy again refuses cleanly as SOLD OUT.
    let again = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        })
        .expect("sold out refusal");
    assert!(!again.succeeded);
    assert_eq!(again.toast, "SOLD OUT");
    assert_eq!(again.audio_cue, WorldAudioCue::VendorDenied);
}

#[test]
fn synthetic_pool_drop_classification_and_conversion_cover_all_vendor_categories() {
    // 1. Weapon drop.
    let w_slot = synthetic_weapon("Pool Blaster", "Rare", WeaponFamily::Smg, 60);
    let (w_row, w_gear) = stock_item_from_balance_drop(
        "GD_Weap_SMG.A_Weapons.SMG_Toy_Rare",
        "WillowGame.WeaponBalanceDefinition",
        &["GD_ItemPools_Shop.Weapons.Pool_Shop_Weapons".to_string()],
        8,
        true,
        Some(w_slot),
        None,
    )
    .expect("weapon drop");
    assert!(w_gear.is_none());
    assert!(w_row.featured);
    assert_eq!(w_row.price, bl2_sanctuary_buy_price(60, 8));
    assert!(matches!(w_row.kind, VendorItemKind::Weapon { .. }));

    // 2. Shield drop with rolled GearItem.
    let sh_item = synthetic_rolled_gear(GearSlotKind::Shield, "Pool Shield", "ToyCorp", "Rare", 90);
    let (sh_row, sh_gear) = stock_item_from_balance_drop(
        "GD_Shields.A_Item.Shield_Standard_Rare",
        "WillowGame.InventoryBalanceDefinition",
        &[],
        8,
        false,
        None,
        Some(sh_item.clone()),
    )
    .expect("shield drop");
    assert_eq!(sh_gear, Some(sh_item));
    assert_eq!(sh_row.price, bl2_sanctuary_buy_price(90, 8));

    // 3. Grenade Mod drop (distinct from Grenade Ammo!).
    let gm_item = synthetic_rolled_gear(GearSlotKind::GrenadeMod, "Pool Grenade", "ToyCorp", "Uncommon", 70);
    let (gm_row, gm_gear) = stock_item_from_balance_drop(
        "GD_GrenadeMods.A_Item.GM_Standard_2_Uncommon",
        "WillowGame.InventoryBalanceDefinition",
        &[],
        8,
        false,
        None,
        Some(gm_item.clone()),
    )
    .expect("grenade mod drop");
    assert_eq!(gm_gear, Some(gm_item));
    assert_eq!(gm_row.title, "Pool Grenade");

    // 4. Class Mod drop.
    let cm_item = synthetic_rolled_gear(GearSlotKind::ClassMod, "Pool Siren Mod", "ToyCorp", "Rare", 110);
    let (cm_row, cm_gear) = stock_item_from_balance_drop(
        "GD_ClassMods.A_Item.BalDef_ClassMod_Siren_02_Uncommon",
        "WillowGame.ClassModBalanceDefinition",
        &[],
        8,
        false,
        None,
        Some(cm_item.clone()),
    )
    .expect("class mod drop");
    assert_eq!(cm_gear, Some(cm_item));
    assert_eq!(cm_row.title, "Pool Siren Mod");

    // 5. All 7 live-confirmed Ammo packs (54 / 72 / 54 / 24 / 18 / 12 / 3).
    let ammo_cases = [
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_Pistol", WeaponFamily::Pistol, 54, 0.9),
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_SMG", WeaponFamily::Smg, 72, 0.9),
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_CombatRifle", WeaponFamily::AssaultRifle, 54, 0.9),
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_Shotgun", WeaponFamily::Shotgun, 24, 0.9),
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_Sniper", WeaponFamily::SniperRifle, 18, 0.9),
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_SniperRifle", WeaponFamily::SniperRifle, 18, 0.9),
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_Launcher", WeaponFamily::Launcher, 12, 10.0),
        ("GD_Ammodrops.Shop.ItemGrade_AmmoShop_Grenade", WeaponFamily::Launcher, 3, 5.0),
    ];
    for (bal, expected_fam, expected_amt, expected_base) in ammo_cases {
        let (row, gear) = stock_item_from_balance_drop(bal, "", &[], 8, false, None, None)
            .unwrap_or_else(|| panic!("expected ammo row for {bal}"));
        assert!(gear.is_none());
        assert!(row.infinite_stock);
        assert_eq!(row.monetary_value, bl2_non_weapon_monetary_value(8, expected_base, 1.0));
        assert_eq!(
            row.kind,
            VendorItemKind::Ammo {
                family: expected_fam,
                amount: expected_amt,
            }
        );
    }

    // 6. Health Now! drop.
    let (hp_row, hp_gear) = stock_item_from_balance_drop(
        "GD_BuffDrinks.A_Item.ItemGrade_HealthDrops",
        "",
        &[],
        8,
        false,
        None,
        None,
    )
    .expect("health drop");
    assert!(hp_gear.is_none());
    assert!(hp_row.infinite_stock);
    assert_eq!(hp_row.title, "Health Now!");
    assert_eq!(hp_row.kind, VendorItemKind::Health { heal_fraction: 0.25 });

    // 7. Unsupported Ammo SDU custom items (even under HealthShop chain) are skipped cleanly.
    assert!(
        stock_item_from_balance_drop(
            "GD_CustomItems.Items.CustomItem_AmmoSDU_Pistol",
            "",
            &["GD_Itempools.ShopPools.HealthShop_Items".to_string()],
            8,
            false,
            None,
            None,
        )
        .is_none()
    );

    // 8. Empty PoolProbability struct without BaseValueAttribute/InitDef defaults BaseValueConstant to 0.0.
    assert_eq!(eval_const_init_f32(&ow_items::registry::Pv::Map(Default::default())), Some(0.0));
}

#[test]
fn buy_back_weapon_refuses_when_inventory_and_loadout_unavailable() {
    let mut state = VendorsState::from_machines(
        vec![synthetic_machine("V_BuyBackGuard", ShopKind::Weapons, [200.0, 0.0, 0.0], &[])],
        20.0,
        8,
        vec![],
    );
    let mut money = 500u32;
    let mut eridium = 0u32;
    let mut reserves = [0i32; 6];
    let caps = [100i32; 6];
    let mut hp = 100.0f32;
    let mut inv = InventoryState::default();
    let mut loadout = PlayLoadout::new(vec![
        synthetic_weapon("Toy Keep Pistol", "Common", WeaponFamily::Pistol, 50),
        synthetic_weapon("Toy Sell Rifle", "Uncommon", WeaponFamily::AssaultRifle, 135),
    ]);

    state.open_index(0);
    state.set_page(VendorPage::Sell);
    state.move_selection(1, 2);
    {
        let mut ctx = VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            loadout: Some(&mut loadout),
            inventory: Some(&mut inv),
            ammo_reserves: &mut reserves,
            ammo_caps: &caps,
            player_health: &mut hp,
            player_max_health: 100.0,
        };
        let sold = state.confirm(&mut ctx).expect("sell outcome");
        assert!(sold.succeeded);
    }
    assert_eq!(state.buy_back_entries().len(), 1);
    let money_after_sell = money;

    // Attempt to buy back the weapon with both inventory and loadout absent -> must refuse without charging or losing item.
    state.set_page(VendorPage::BuyBack);
    let mut ctx_none = VendorTransactionContext {
        player_money: &mut money,
        player_eridium: &mut eridium,
        loadout: None,
        inventory: None,
        ammo_reserves: &mut reserves,
        ammo_caps: &caps,
        player_health: &mut hp,
        player_max_health: 100.0,
    };
    let denied = state.confirm(&mut ctx_none).expect("buy back refusal");
    assert!(!denied.succeeded);
    assert_eq!(denied.audio_cue, WorldAudioCue::VendorDenied);
    assert_eq!(denied.toast, "INVENTORY UNAVAILABLE");
    assert_eq!(money, money_after_sell, "funds must not be deducted when unavailable");
    assert_eq!(state.buy_back_entries().len(), 1, "buy-back weapon must not be discarded");
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT or default Steam path)"]
fn sanctuary_real_install_vendors_roll_from_real_item_pools() {
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = crate::find_install(Path::new(&root)).expect("Borderlands 2 install");
    let level_names = ["Sanctuary_P", "Sanctuary_Dynamic", "Sanctuary_Audio", "Sanctuary_Mission"];
    let census = build_scoped_map_census(&install.cooked, &level_names);
    let map_view = MapView::open_for_mode(&census, &install.root, "Sanctuary_P", ParityMode::Off)
        .expect("MapView Sanctuary_P");
    let fallback_pool = crate::loadout::roll_weapon_pool(
        &install.cooked,
        crate::loot::DEFAULT_LOOT_SEED,
        DEFAULT_VENDOR_LEVEL as u32,
        8,
        &[],
    );

    let mut vendors = VendorsState::from_map_view_with_pools(
        &map_view,
        &install.cooked,
        DEFAULT_VENDOR_LEVEL,
        crate::loot::DEFAULT_LOOT_SEED as u32,
        fallback_pool,
    );
    assert_eq!(vendors.len(), 8, "expected 8 Sanctuary vending machines");

    let mut real_weapon_machines = 0usize;
    let mut real_ammo_machines = 0usize;
    let mut real_health_machines = 0usize;
    let mut rolled_shields = 0usize;
    let mut rolled_grenades = 0usize;
    let mut rolled_class_mods = 0usize;
    let mut rolled_weapons = 0usize;

    for (m_idx, m) in vendors.machines().iter().enumerate() {
        let summary = vendors.pool_roll_summary(m_idx).expect("pool roll summary");
        println!(
            "  {} [{}] id={} stock={} rolled_from_pools={} drops={} (weap={} gear={} ammo={} hp={} fb={})",
            m.display_name,
            m.kind_label(),
            m.id,
            m.stock.len(),
            summary.rolled_from_pools,
            summary.pool_drop_count,
            summary.weapon_drops,
            summary.gear_drops,
            summary.ammo_drops,
            summary.health_drops,
            summary.fallback_count
        );
        assert!(!m.stock.is_empty(), "machine {} must not have empty shelf", m.id);
        match m.kind {
            ShopKind::Weapons => {
                assert!(summary.rolled_from_pools, "Marcus Munitions must roll from real ItemPools");
                assert!(summary.weapon_drops > 0, "Marcus Munitions must drop real weapons");
                real_weapon_machines += 1;
            }
            ShopKind::Items => {
                assert!(summary.rolled_from_pools, "Ammo Dump must roll from real ItemPools");
                real_ammo_machines += 1;
                // Verify all 6 standard weapon ammo rows exist on Ammo Dump.
                for fam in WeaponFamily::ALL {
                    assert!(
                        m.stock.iter().any(|r| matches!(r.kind, VendorItemKind::Ammo { family, .. } if family == fam && !r.title.to_ascii_lowercase().contains("grenade"))),
                        "Ammo Dump {} missing standard ammo row for {fam:?}",
                        m.id
                    );
                }
            }
            ShopKind::Health => {
                assert!(summary.rolled_from_pools, "Dr. Zed must roll from real ItemPools");
                real_health_machines += 1;
                assert!(
                    m.stock.iter().any(|r| matches!(r.kind, VendorItemKind::Health { .. })),
                    "Dr. Zed {} missing Health Now!",
                    m.id
                );
            }
            ShopKind::BlackMarket => {
                assert_eq!(m.stock.len(), 6, "Black Market must retain its 6 Eridium SDU rows");
            }
            _ => {}
        }

        for (r_idx, row) in m.stock.iter().enumerate() {
            if matches!(row.kind, VendorItemKind::Weapon { .. }) {
                rolled_weapons += 1;
            }
            if let Some(gear) = vendors.rolled_gear_for(m_idx, r_idx) {
                match gear.slot {
                    GearSlotKind::Shield => rolled_shields += 1,
                    GearSlotKind::GrenadeMod => rolled_grenades += 1,
                    GearSlotKind::ClassMod => rolled_class_mods += 1,
                    GearSlotKind::Relic => {}
                }
            }
            if r_idx < 4 {
                println!(
                    "    - {}{} | {} | {}{} (mv={}) rolled_gear={}",
                    if row.featured { "[IOTD] " } else { "" },
                    row.title,
                    row.rarity_name,
                    row.currency.symbol(),
                    row.price,
                    row.monetary_value,
                    vendors.rolled_gear_for(m_idx, r_idx).is_some()
                );
            }
        }
    }

    println!(
        "Totals across Sanctuary_P real ItemPools: weapons={rolled_weapons} shields={rolled_shields} grenades={rolled_grenades} class_mods={rolled_class_mods}"
    );
    assert_eq!(real_weapon_machines, 2);
    assert_eq!(real_ammo_machines, 3);
    assert_eq!(real_health_machines, 2);
    assert!(rolled_weapons >= 8, "expected real rolled weapons across Marcus Munitions");
    assert!(rolled_shields >= 1, "expected real rolled shields across Dr. Zed");
    assert!(rolled_grenades >= 1, "expected real rolled grenade mods across Ammo Dump");

    // End-to-end buy rolled Shield -> sell -> buy back at exact monetary_value!
    let (zed_idx, shield_row_idx) = vendors
        .machines()
        .iter()
        .enumerate()
        .find_map(|(mi, m)| {
            if m.kind != ShopKind::Health {
                return None;
            }
            m.stock.iter().enumerate().find_map(|(ri, _)| {
                vendors
                    .rolled_gear_for(mi, ri)
                    .filter(|g| g.slot == GearSlotKind::Shield)
                    .map(|_| (mi, ri))
            })
        })
        .expect("at least one Dr. Zed rolled shield");
    let shield_price = vendors.machines()[zed_idx].stock[shield_row_idx].price as u32;
    let shield_mv = vendors.machines()[zed_idx].stock[shield_row_idx].monetary_value as u32;
    let expected_title = vendors.rolled_gear_for(zed_idx, shield_row_idx).unwrap().title.clone();

    vendors.open_index(zed_idx);
    if shield_row_idx > 0 {
        vendors.move_selection(shield_row_idx as i32, 0);
    }
    let mut inv = InventoryState::new();
    let mut money = shield_price + 200;
    let mut eridium = 0u32;
    let mut health = 200.0f32;
    let mut ammo = [100; 6];
    let caps = [200; 6];

    let buy_sh = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        })
        .expect("buy rolled shield");
    assert!(buy_sh.succeeded);
    assert_eq!(money, 200);
    assert_eq!(inv.backpack.len(), 1);
    assert_eq!(inv.backpack[0].title(), expected_title);

    // Sell it on SELL tab -> receives exact monetary_value, recorded on BuyBack!
    vendors.set_page(VendorPage::Sell);
    let sell_sh = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        })
        .expect("sell rolled shield");
    assert!(sell_sh.succeeded);
    assert_eq!(money, 200 + shield_mv);
    assert!(inv.backpack.is_empty());
    assert_eq!(vendors.buy_back_entries().len(), 1);

    // Buy it back on BUY BACK tab for exact monetary_value!
    vendors.set_page(VendorPage::BuyBack);
    let bb_sh = vendors
        .confirm(&mut VendorTransactionContext {
            player_money: &mut money,
            player_eridium: &mut eridium,
            player_health: &mut health,
            player_max_health: 200.0,
            ammo_reserves: &mut ammo,
            ammo_caps: &caps,
            loadout: None,
            inventory: Some(&mut inv),
        })
        .expect("buy back rolled shield");
    assert!(bb_sh.succeeded);
    assert_eq!(money, 200);
    assert_eq!(inv.backpack.len(), 1);
    assert_eq!(inv.backpack[0].title(), expected_title);
    assert!(vendors.buy_back_entries().is_empty());
}
