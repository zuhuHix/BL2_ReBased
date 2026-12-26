//! Wave 18B E2E tests for Vendor ticking `20:00` Item-of-the-Day countdown, `< 60 s` / `< 15 s`
//! urgency tinting, Sell-All-Trash preview with Favorite protection, and Refill-All-Ammo cost
//! calculation (`UNVERIFIED` host stand-ins).
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_host::inventory::{InventoryState, ItemMark};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::vendor_movie::{
    AmmoRefillAllSummary, AmmoRefillPoolSpec, AmmoRefillStatus, IOTD_CRITICAL_THRESHOLD_SECS,
    IOTD_RESTOCK_CYCLE_SECS, IOTD_WARNING_THRESHOLD_SECS, IotdUrgencyTier, SellAllTrashPreview,
    SellTrashCandidate, VendorAmmoKind, VendorAmmoPanelSnapshot, VendorAmmoPoolEntry,
    VendorIotdCountdown, format_u32_with_commas,
};
use ow_host::vendors::VendorsState;
use ow_host::weapon::WeaponStats;

fn assert_send_sync<T: Send + Sync>() {}

fn synthetic_weapon(title: &str, monetary_value: i32) -> LoadoutSlot {
    let mut slot = LoadoutSlot::new(
        title,
        "TestMfg",
        WeaponFamily::Pistol,
        "Common",
        8,
        WeaponStats::new(20.0, 0.25, Some(1.0), Some(4000.0)),
        GestaltParts::default(),
    );
    slot.monetary_value = monetary_value;
    slot
}

#[test]
fn iotd_countdown_formats_full_20_minute_cycle() {
    let mut timer = VendorIotdCountdown::new();
    assert_eq!(timer.cycle_secs(), IOTD_RESTOCK_CYCLE_SECS);
    assert_eq!(timer.remaining_secs(), 1200.0);
    assert_eq!(timer.restock_count(), 0);
    assert_eq!(timer.formatted_mm_ss(), "20:00");
    assert_eq!(timer.urgency_tier(), IotdUrgencyTier::Normal);

    assert!(!timer.tick(1.0));
    assert_eq!(timer.formatted_mm_ss(), "19:59");

    assert!(!timer.tick(1139.0));
    assert_eq!(timer.remaining_secs(), IOTD_WARNING_THRESHOLD_SECS);
    assert_eq!(timer.formatted_mm_ss(), "01:00");
    assert_eq!(timer.urgency_tier(), IotdUrgencyTier::Normal);

    assert!(!timer.tick(0.5));
    assert_eq!(timer.formatted_mm_ss(), "00:59");
    assert_eq!(timer.urgency_tier(), IotdUrgencyTier::WarningUnder60s);

    assert!(!timer.tick(44.5));
    assert_eq!(timer.remaining_secs(), IOTD_CRITICAL_THRESHOLD_SECS);
    assert_eq!(timer.formatted_mm_ss(), "00:15");
    assert_eq!(timer.urgency_tier(), IotdUrgencyTier::WarningUnder60s);

    assert!(!timer.tick(0.1));
    assert_eq!(timer.formatted_mm_ss(), "00:14");
    assert_eq!(timer.urgency_tier(), IotdUrgencyTier::CriticalUnder15s);

    assert!(!timer.tick(14.8));
    assert_eq!(timer.formatted_mm_ss(), "00:00");
    assert_eq!(timer.urgency_tier(), IotdUrgencyTier::CriticalUnder15s);
}

#[test]
fn iotd_urgency_tiers_have_distinct_color_tokens() {
    let normal = IotdUrgencyTier::Normal;
    let warn = IotdUrgencyTier::WarningUnder60s;
    let crit = IotdUrgencyTier::CriticalUnder15s;

    assert_ne!(normal.color_hex(), warn.color_hex());
    assert_ne!(warn.color_hex(), crit.color_hex());
    assert_ne!(normal.color_hex(), crit.color_hex());

    assert_ne!(normal.color_rgb(), warn.color_rgb());
    assert_ne!(warn.color_rgb(), crit.color_rgb());
    assert_ne!(normal.color_rgb(), crit.color_rgb());

    let t_norm = VendorIotdCountdown::with_remaining(120.0);
    assert_eq!(t_norm.frame_style(false).background_style, "normal");
    assert_eq!(t_norm.frame_style(false).urgency_color_hex, normal.color_hex());

    let t_warn = VendorIotdCountdown::with_remaining(59.9);
    assert_eq!(t_warn.frame_style(true).background_style, "highlight");
    assert_eq!(t_warn.frame_style(true).urgency_color_hex, warn.color_hex());

    let t_crit = VendorIotdCountdown::with_remaining(14.9);
    assert_eq!(t_crit.frame_style(false).urgency_color_hex, crit.color_hex());
}

#[test]
fn iotd_exact_wrap_multi_wrap_and_non_finite_guards() {
    let mut timer = VendorIotdCountdown::new();
    let initial = timer.remaining_secs();

    // Non-finite and non-positive steps are strictly ignored.
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
        assert!(!timer.tick(bad_dt));
        assert_eq!(timer.remaining_secs(), initial);
        assert_eq!(timer.restock_count(), 0);
    }

    // Exact wrap resets to 20:00 and increments restock count by 1.
    assert!(timer.tick(1200.0));
    assert_eq!(timer.remaining_secs(), 1200.0);
    assert_eq!(timer.formatted_mm_ss(), "20:00");
    assert_eq!(timer.restock_count(), 1);

    // Overshoot of 2 full cycles + 30 s leaves 19:30 remaining and triggers 2 wraps.
    assert!(timer.tick(2430.0));
    assert_eq!(timer.formatted_mm_ss(), "19:30");
    assert_eq!(timer.restock_count(), 3);

    // with_remaining guards non-finite and out-of-range values.
    let nan_timer = VendorIotdCountdown::with_remaining(f32::NAN);
    assert_eq!(nan_timer.remaining_secs(), IOTD_RESTOCK_CYCLE_SECS);
    let inf_timer = VendorIotdCountdown::with_remaining(f32::INFINITY);
    assert_eq!(inf_timer.remaining_secs(), IOTD_RESTOCK_CYCLE_SECS);
    let neg_timer = VendorIotdCountdown::with_remaining(-42.0);
    assert_eq!(neg_timer.remaining_secs(), 0.0);
    assert_eq!(neg_timer.formatted_mm_ss(), "00:00");
}

#[test]
fn sell_all_trash_preview_protects_favorites_and_formats_badge() {
    let candidates = [
        SellTrashCandidate::new(true, false, 300),
        SellTrashCandidate::new(true, false, 400),
        SellTrashCandidate::new(true, false, 240),
        SellTrashCandidate::new(true, false, 300),
        // Both flags set: Favorite protection MUST win.
        SellTrashCandidate::new(true, true, 9999),
        // Pure favorite: ignored.
        SellTrashCandidate::new(false, true, 5000),
        // Unmarked: ignored.
        SellTrashCandidate::new(false, false, 250),
    ];

    let preview = SellAllTrashPreview::from_candidates(candidates);
    assert!(!preview.is_empty());
    assert_eq!(preview.item_count, 4);
    assert_eq!(preview.total_payout, 1240);
    assert_eq!(preview.badge, "Sell 4 Trash (+$1,240)");

    // Zero eligible trash items produces an empty badge string.
    let empty_preview = SellAllTrashPreview::from_candidates([
        SellTrashCandidate::new(false, true, 100),
        SellTrashCandidate::new(true, true, 200),
        SellTrashCandidate::new(false, false, 50),
    ]);
    assert!(empty_preview.is_empty());
    assert_eq!(empty_preview.item_count, 0);
    assert_eq!(empty_preview.total_payout, 0);
    assert_eq!(empty_preview.badge, "");

    // Overflow-safe saturating sum.
    let overflow_preview = SellAllTrashPreview::from_candidates([
        SellTrashCandidate::new(true, false, u32::MAX - 10),
        SellTrashCandidate::new(true, false, 100),
    ]);
    assert_eq!(overflow_preview.item_count, 2);
    assert_eq!(overflow_preview.total_payout, u32::MAX);
    assert_eq!(
        overflow_preview.badge,
        "Sell 2 Trash (+$4,294,967,295)"
    );
}

#[test]
fn sell_all_trash_preview_from_vendor_sell_entries() {
    let mut inv = InventoryState::new();
    inv.capacity = 12;
    assert!(inv.add_weapon_to_backpack(synthetic_weapon("Junk Pistol", 120)).is_ok());
    assert!(inv.add_weapon_to_backpack(synthetic_weapon("Fav Shield", 800)).is_ok());
    assert!(inv.add_weapon_to_backpack(synthetic_weapon("Normal SMG", 300)).is_ok());
    assert!(inv.add_weapon_to_backpack(synthetic_weapon("Junk Relic", 880)).is_ok());
    inv.backpack[0].set_mark(ItemMark::Junk);
    inv.backpack[1].set_mark(ItemMark::Favorite);
    inv.backpack[2].set_mark(ItemMark::None);
    inv.backpack[3].set_mark(ItemMark::Junk);

    let loadout = PlayLoadout::new(vec![synthetic_weapon("Equipped Starter", 500)]);
    let entries = VendorsState::empty().sorted_sell_entries(Some(&loadout), Some(&inv));
    let preview = SellAllTrashPreview::from_sell_entries(&entries);
    assert_eq!(preview.item_count, 2);
    assert_eq!(preview.total_payout, 1000);
    assert_eq!(preview.badge, "Sell 2 Trash (+$1,000)");
    assert_eq!(format_u32_with_commas(0), "0");
    assert_eq!(format_u32_with_commas(999), "999");
    assert_eq!(format_u32_with_commas(1_234_567), "1,234,567");
}

#[test]
fn ammo_refill_all_summary_covers_all_7_pools_full_partial_and_already_full() {
    let specs = [
        AmmoRefillPoolSpec::new(VendorAmmoKind::Pistol, true, 120, 200, 40, 25),   // 2 packs = $50
        AmmoRefillPoolSpec::new(VendorAmmoKind::Smg, true, 360, 360, 60, 30),      // full = 0
        AmmoRefillPoolSpec::new(VendorAmmoKind::Shotgun, true, 50, 80, 20, 40),    // 2 packs = $80
        AmmoRefillPoolSpec::new(VendorAmmoKind::Ar, true, 200, 280, 40, 35),       // 2 packs = $70
        AmmoRefillPoolSpec::new(VendorAmmoKind::Sniper, true, 36, 48, 12, 50),     // 1 pack  = $50
        AmmoRefillPoolSpec::new(VendorAmmoKind::Launcher, false, 0, 12, 3, 200),   // locked  = 0
        AmmoRefillPoolSpec::new(VendorAmmoKind::Grenade, true, 1, 3, 1, 60),       // 2 packs = $120
    ];

    // Total needed: 2 + 0 + 2 + 2 + 1 + 0 + 2 = 9 packs; $50 + $80 + $70 + $50 + $120 = $370.
    let full = AmmoRefillAllSummary::compute(&specs, 500);
    assert_eq!(full.status, AmmoRefillStatus::AffordableFull);
    assert_eq!(full.pools_needing_refill, 5);
    assert_eq!(full.total_packs_needed, 9);
    assert_eq!(full.total_cost, 370);
    assert_eq!(full.affordable_packs, 9);
    assert_eq!(full.affordable_cost, 370);
    assert_eq!(full.badge, "Refill All ($370)");

    // Partial affordability with $100: buys 2 Pistol ($50) + 1 Shotgun ($40) = 3 packs for $90.
    let partial = AmmoRefillAllSummary::compute(&specs, 100);
    assert_eq!(partial.status, AmmoRefillStatus::PartialAffordable);
    assert_eq!(partial.total_packs_needed, 9);
    assert_eq!(partial.total_cost, 370);
    assert_eq!(partial.affordable_packs, 3);
    assert_eq!(partial.affordable_cost, 90);
    assert_eq!(partial.badge, "Partial Refill (3/9 packs, $90)");

    // Already full across all unlocked pools.
    let full_snap = VendorAmmoPanelSnapshot {
        pistol: VendorAmmoPoolEntry { current: 200, max: 200 },
        smg: VendorAmmoPoolEntry { current: 360, max: 360 },
        shotgun: VendorAmmoPoolEntry { current: 80, max: 80 },
        ar: VendorAmmoPoolEntry { current: 280, max: 280 },
        sniper: VendorAmmoPoolEntry { current: 48, max: 48 },
        launcher: VendorAmmoPoolEntry { current: 0, max: 0 }, // locked
        grenade: VendorAmmoPoolEntry { current: 3, max: 3 },
        highlighted: None,
    };
    let already_full = AmmoRefillAllSummary::from_panel_snapshot(&full_snap, 20, 30, 0);
    assert_eq!(already_full.status, AmmoRefillStatus::AlreadyFull);
    assert_eq!(already_full.pools_needing_refill, 0);
    assert_eq!(already_full.total_packs_needed, 0);
    assert_eq!(already_full.total_cost, 0);
    assert_eq!(already_full.badge, "ALL AMMO FULL");

    // rounds_per_pack == 0 clamps safely to 1, and huge pack_cost saturates cleanly.
    let overflow_specs = [
        AmmoRefillPoolSpec::new(VendorAmmoKind::Pistol, true, 0, 10, 0, u32::MAX / 2),
        AmmoRefillPoolSpec::new(VendorAmmoKind::Smg, true, 0, 5, 1, u32::MAX / 2),
    ];
    let overflow = AmmoRefillAllSummary::compute(&overflow_specs, 100);
    assert_eq!(overflow.total_packs_needed, 15);
    assert_eq!(overflow.total_cost, u32::MAX);
    assert_eq!(overflow.status, AmmoRefillStatus::PartialAffordable);
    assert_eq!(overflow.affordable_packs, 0);
    assert_eq!(overflow.affordable_cost, 0);
}

#[test]
fn new_wave18b_vendor_types_are_send_and_sync() {
    assert_send_sync::<IotdUrgencyTier>();
    assert_send_sync::<VendorIotdCountdown>();
    assert_send_sync::<SellTrashCandidate>();
    assert_send_sync::<SellAllTrashPreview>();
    assert_send_sync::<AmmoRefillPoolSpec>();
    assert_send_sync::<AmmoRefillStatus>();
    assert_send_sync::<AmmoRefillAllSummary>();
}
