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
