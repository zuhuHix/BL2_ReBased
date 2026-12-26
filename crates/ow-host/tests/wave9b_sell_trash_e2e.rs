//! Synthetic E2E verification for Wave 9B #3 — One-Button **Sell All Trash** in live vendors
//! (`PlayWorld::sell_all_trash_to_active_vendor` + `vendor_movie::format_sell_trash_toast`).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Synthetic fixtures only (`AGENTS.md` Rule 9). Host-tuned toast copy & overflow guard remain
//! explicitly labelled `UNVERIFIED` (`AGENTS.md` Rule 7).

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::inventory::{GearSlotKind, InventoryState, ItemMark, RolledStarterGear};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::movement::collide::CollisionWorld;
use ow_host::movement::mover::{Mover, MovementParams};
use ow_host::play::{PlayStats, PlayWorld};
use ow_host::sim::WorldAudioCue;
use ow_host::vendor_movie::{VendorMovieTab, format_sell_trash_toast, format_vendor_feedback_trigger};
use ow_host::vendors::{
    BuyBackItemKind, MAX_VENDOR_CREDITS_CAP, VendorMachine, VendorPage, VendorsState,
    roll_stock_for_kind,
};
use ow_host::weapon::WeaponStats;
use ow_mission::vendors::ShopKind;

fn synth_weapon(name: &str, family: WeaponFamily, level: u32, monetary_value: i32) -> LoadoutSlot {
    let mut stats = WeaponStats::new(24.0 + f64::from(level) * 3.0, 0.25, Some(1.0), Some(4000.0));
    stats.clip_size = Some(12);
    stats.initial_clip = Some(12);
    let mut slot = LoadoutSlot::new(
        name,
        "Vladof",
        family,
        "Common",
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = monetary_value;
    slot
}

fn synth_play_world(open_vendor: bool) -> PlayWorld {
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    let stock_pool = vec![synth_weapon("StockPistol", WeaponFamily::Pistol, 8, 95)];
    let machine = VendorMachine::synthetic(
        "SynthWeaponsVendor_0",
        ShopKind::Weapons,
        [100.0, 0.0, 0.0],
        roll_stock_for_kind(ShopKind::Weapons, 8, 0, &stock_pool),
    );
    let mut vendors = VendorsState::from_machines(vec![machine], 20.0, 8, Vec::new());
    if open_vendor {
        assert_eq!(vendors.open_index(0), Some(WorldAudioCue::VendorOpen));
        vendors.set_page(VendorPage::Sell);
    }

    PlayWorld::new(
        CollisionWorld::new(Vec::new()),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Synth_SellTrash_P")
    .with_vendors(vendors)
}

#[test]
fn sell_all_trash_noop_when_no_vendor_open() {
    let mut sim = synth_play_world(false);
    sim.set_player_money(100);
    let mut inv = InventoryState::new();
    inv.capacity = 12;
    assert!(
        inv.add_weapon_to_backpack(synth_weapon("TrashPistol", WeaponFamily::Pistol, 5, 80))
            .is_ok()
    );
    inv.backpack[0].set_mark(ItemMark::Junk);
    sim = sim.with_inventory(inv);

    assert!(sim.sell_all_trash_to_active_vendor().is_none());
    assert_eq!(sim.player_money(), 100);
    assert_eq!(sim.inventory().backpack.len(), 1);
    assert_eq!(sim.status_toast_text(), None);
    assert!(sim.drain_pending_audio_cues().is_empty());
}

#[test]
fn sell_all_trash_skips_favorites_unmarked_and_equipped_and_populates_buyback() {
    let mut sim = synth_play_world(true);
    sim.set_player_money(500);

    // Equipped weapon marked Junk/Trash must NEVER be sold!
    let equipped_wpn = synth_weapon("EquippedSirenPistol", WeaponFamily::Pistol, 6, 400);
    let loadout = PlayLoadout::new(vec![equipped_wpn]);
    sim = sim.with_loadout(loadout);

    let starter_gear = RolledStarterGear::fallback_starter(6);
    let mut inv = InventoryState::new();
    inv.capacity = 12;
    let starter_shield = starter_gear.equipped_slot(GearSlotKind::Shield).clone();
    inv.apply_rolled_gear(starter_gear);
    // Clear starter backup gear so the backpack contains ONLY our exact 4 test items.
    inv.backpack.clear();
    // Mark equipped weapon and equipped shield as Junk to prove equipped items are strictly safe.
    inv.equipped_weapon_marks[0] = ItemMark::Junk;
    if let Some(shield) = inv.equipped_gear[GearSlotKind::Shield.index()].as_mut() {
        shield.mark = ItemMark::Junk;
    }

    // Backpack mix:
    // - 1 Junk weapon ($120)
    // - 1 Junk gear ($60)
    // - 1 Favorite weapon ($300)
    // - 1 Unmarked weapon ($90)
    assert!(
        inv.add_weapon_to_backpack(synth_weapon("JunkSmg", WeaponFamily::Smg, 6, 120))
            .is_ok()
    );
    let mut junk_shield = starter_shield;
    junk_shield.id = 9001;
    junk_shield.title = "JunkShield".to_string();
    junk_shield.monetary_value = 60;
    junk_shield.mark = ItemMark::Junk;
    assert!(inv.add_gear_to_backpack(junk_shield).is_ok());

    assert!(
        inv.add_weapon_to_backpack(synth_weapon("FavoriteShotgun", WeaponFamily::Shotgun, 6, 300))
            .is_ok()
    );
    assert!(
        inv.add_weapon_to_backpack(synth_weapon("UnmarkedRifle", WeaponFamily::AssaultRifle, 6, 90))
            .is_ok()
    );

    inv.backpack[0].set_mark(ItemMark::Junk);
    inv.backpack[1].set_mark(ItemMark::Junk);
    inv.backpack[2].set_mark(ItemMark::Favorite);
    inv.backpack[3].set_mark(ItemMark::None);

    let (expected_count, expected_payout) = VendorsState::trash_summary(&inv);
    assert_eq!(expected_count, 2);
    assert_eq!(expected_payout, 180);

    sim = sim.with_inventory(inv);
    let outcome = sim
        .sell_all_trash_to_active_vendor()
        .expect("vendor is open so Sell All Trash must return Some(outcome)");

    assert!(outcome.succeeded);
    assert_eq!(outcome.sold_count, 2);
    assert_eq!(outcome.total_cash_gained, 180);
    assert_eq!(outcome.audio_cue, WorldAudioCue::VendorSell);
    assert_eq!(outcome.toast, "Sold 2 Trash Items for $180");
    assert_eq!(sim.status_toast_text(), Some("Sold 2 Trash Items for $180"));
    assert_eq!(
        format_vendor_feedback_trigger(&outcome.toast, false, VendorMovieTab::Sell),
        ("sold", "SOLD")
    );
    assert_eq!(sim.drain_pending_audio_cues(), vec![PlayAudioCue::VendorSell]);
    assert_eq!(sim.player_money(), 680);

    // Equipped weapon & gear remain completely intact.
    assert_eq!(
        sim.loadout().map(|lo| lo.slots.len()),
        Some(1),
        "equipped weapon must never be sold"
    );
    assert_eq!(
        sim.loadout().map(|lo| lo.slots[0].display_name.as_str()),
        Some("EquippedSirenPistol")
    );
    assert_eq!(sim.inventory().equipped_weapon_marks[0], ItemMark::Junk);
    assert_eq!(
        sim.inventory().equipped_gear[GearSlotKind::Shield.index()]
            .as_ref()
            .map(|g| g.mark),
        Some(ItemMark::Junk)
    );

    // Backpack retains ONLY FavoriteShotgun + UnmarkedRifle.
    assert_eq!(sim.inventory().backpack.len(), 2);
    assert_eq!(sim.inventory().backpack[0].title(), "Vladof FavoriteShotgun");
    assert_eq!(sim.inventory().backpack[0].mark(), ItemMark::Favorite);
    assert_eq!(sim.inventory().backpack[1].title(), "Vladof UnmarkedRifle");
    assert_eq!(sim.inventory().backpack[1].mark(), ItemMark::None);

    // Both sold trash items were pushed into Buyback with Junk mark cleared.
    let buyback = sim.vendors().buy_back_entries();
    assert_eq!(buyback.len(), 2);
    assert!(buyback.iter().any(|entry| match &entry.kind {
        BuyBackItemKind::Weapon(slot) => slot.display_name == "JunkSmg",
        _ => false,
    }));
    assert!(buyback.iter().any(|entry| match &entry.kind {
        BuyBackItemKind::Gear(gear) => gear.title == "JunkShield" && gear.mark == ItemMark::None,
        _ => false,
    }));

    // Calling Sell All Trash again with 0 trash items emits VendorDenied + exact empty toast.
    let denied = sim
        .sell_all_trash_to_active_vendor()
        .expect("vendor still open");
    assert!(!denied.succeeded);
    assert_eq!(denied.sold_count, 0);
    assert_eq!(denied.total_cash_gained, 0);
    assert_eq!(denied.audio_cue, WorldAudioCue::VendorDenied);
    assert_eq!(denied.toast, "No Trash Items to Sell");
    assert_eq!(sim.status_toast_text(), Some("No Trash Items to Sell"));
    assert_eq!(
        format_vendor_feedback_trigger(&denied.toast, true, VendorMovieTab::Sell),
        ("bad", "NO TRASH")
    );
    assert_eq!(
        sim.drain_pending_audio_cues(),
        vec![PlayAudioCue::VendorDenied]
    );
    assert_eq!(sim.player_money(), 680);
    assert_eq!(sim.inventory().backpack.len(), 2);
}

#[test]
fn sell_all_trash_buyback_recovery_and_u32_cash_saturation() {
    // 1. Direct Buyback recovery of a sold trash item.
    let vendor_machine = VendorMachine::synthetic(
        "SynthRecoveryVendor_0",
        ShopKind::Weapons,
        [0.0, 0.0, 0.0],
        Vec::new(),
    );
    let mut vendors = VendorsState::from_machines(vec![vendor_machine], 20.0, 5, Vec::new());
    assert_eq!(vendors.open_index(0), Some(WorldAudioCue::VendorOpen));

    let mut inv = InventoryState::new();
    inv.capacity = 12;
    assert!(
        inv.add_weapon_to_backpack(synth_weapon("AccidentalTrash", WeaponFamily::SniperRifle, 5, 110))
            .is_ok()
    );
    inv.backpack[0].set_mark(ItemMark::Junk);

    let mut money = 200u32;
    let (sold, gained) = vendors.sell_all_trash(&mut money, &mut inv);
    assert_eq!((sold, gained), (1, 110));
    assert_eq!(money, 310);
    assert!(inv.backpack.is_empty());
    assert_eq!(vendors.buy_back_entries().len(), 1);
    assert_eq!(format_sell_trash_toast(sold, gained), "Sold 1 Trash Item for $110");

    // Buy it back immediately via BuyBack page (selected_index defaults to 0 on tab switch).
    vendors.set_page(VendorPage::BuyBack);
    let mut eridium = 0u32;
    let mut health = 100.0f32;
    let mut ammo = [0i32; 6];
    let caps = [100i32; 6];
    let mut ctx = ow_host::vendors::VendorTransactionContext {
        player_money: &mut money,
        player_eridium: &mut eridium,
        player_health: &mut health,
        player_max_health: 100.0,
        ammo_reserves: &mut ammo,
        ammo_caps: &caps,
        loadout: None,
        inventory: Some(&mut inv),
    };
    let buyback_outcome = vendors
        .confirm(&mut ctx)
        .expect("buyback confirmation must succeed");
    assert!(buyback_outcome.succeeded);
    assert_eq!(money, 200);
    assert_eq!(inv.backpack.len(), 1);
    assert_eq!(inv.backpack[0].title(), "Vladof AccidentalTrash");
    assert_eq!(inv.backpack[0].mark(), ItemMark::None);
    assert!(vendors.buy_back_entries().is_empty());

    // 2. Saturating u32 cash overflow safety on PlayWorld::sell_all_trash_to_active_vendor.
    let mut sim = synth_play_world(true);
    let start_cash = u32::MAX - 5;
    assert!(start_cash > MAX_VENDOR_CREDITS_CAP);
    sim.set_player_money(start_cash);

    let mut overflow_inv = InventoryState::new();
    overflow_inv.capacity = 12;
    assert!(
        overflow_inv
            .add_weapon_to_backpack(synth_weapon("OverflowTrash", WeaponFamily::Launcher, 10, 500))
            .is_ok()
    );
    overflow_inv.backpack[0].set_mark(ItemMark::Junk);
    sim = sim.with_inventory(overflow_inv);

    let outcome = sim
        .sell_all_trash_to_active_vendor()
        .expect("vendor is open");
    assert!(outcome.succeeded);
    assert_eq!(outcome.sold_count, 1);
    assert_eq!(outcome.total_cash_gained, 5);
    assert_eq!(sim.player_money(), u32::MAX);
    assert_eq!(outcome.toast, "Sold 1 Trash Item for $5");
    assert_eq!(sim.status_toast_text(), Some("Sold 1 Trash Item for $5"));
    assert_eq!(sim.drain_pending_audio_cues(), vec![PlayAudioCue::VendorSell]);
    assert!(sim.inventory().backpack.is_empty());
    assert_eq!(sim.vendors().buy_back_entries().len(), 1);
}
