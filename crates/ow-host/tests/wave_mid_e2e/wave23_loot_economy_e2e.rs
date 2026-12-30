//! Wave 23 #2 E2E tests: First-Hour Boss Loot Fountain Choreography, Hold-`[E]` Vacuum Sweep,
//! Bounded 12-Item LIFO Buyback Stack, Level-Up Vendor Stock Refresh & `VendorStatCompareSummary`
//! (with inverted `ShieldRechargeDelay` lower-is-better polarity).
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow};
use ow_host::loadout::{GestaltParts, LoadoutSlot, WeaponFamily};
use ow_host::loot::{
    AUTO_PICKUP_SETTLE_SEC, AUTO_PICKUP_VACUUM_MAX_RADIUS_UU, AutoPickupVacuumSweep,
    BOSS_FOUNTAIN_MAX_ITEMS, BOSS_FOUNTAIN_MIN_ITEMS, BossLootFountainArc, BossLootFountainPlan,
    GOLDEN_ANGLE_RAD, LootChimePriority, LootPickupKind, LootRarityTier, LootWorldState,
    StaticPickupFlavor, VacuumPulledItem, VacuumSweepConfig, VacuumSweepResult,
    plan_boss_loot_fountain_arcs,
};
use ow_host::vendor_movie::{
    MAX_BUYBACK_ITEMS, VENDOR_COMPARE_BETTER_HEX, VENDOR_COMPARE_EQUAL_HEX,
    VENDOR_COMPARE_WORSE_HEX, VendorBuybackError, VendorBuybackStack, VendorCompareCardData,
    VendorCompareStatKind, VendorStatCompareRow, VendorStatCompareSummary, VendorStatDeltaKind,
    format_compare_summary_badge_html,
};
use ow_host::vendors::{
    BuyBackEntry, MAX_VENDOR_CREDITS_CAP, VendorMachine, VendorPage,
    VendorSellSource, VendorsState,
};
use ow_host::weapon::WeaponStats;
use ow_mission::vendors::ShopKind;

fn synth_weapon(
    name: &str,
    rarity: &str,
    level: u32,
    damage: f64,
    fire_interval: f64,
    reload_time: f64,
    clip_size: i32,
    spread_degrees: f64,
    monetary_value: i32,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(damage, fire_interval, None, None);
    stats.reload_time = Some(reload_time);
    stats.clip_size = Some(clip_size);
    stats.spread_degrees = spread_degrees;
    let mut slot = LoadoutSlot::new(
        name,
        "Synth",
        WeaponFamily::Pistol,
        rarity,
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = monetary_value;
    slot
}

fn synth_shield(title: &str, capacity: f32, recharge_rate: f32, recharge_delay: f32, value: i32) -> GearItem {
    GearItem::new(
        0,
        GearSlotKind::Shield,
        title,
        "Synth",
        "Uncommon",
        6,
        value,
        vec![
            GearStatRow::new(
                "shield_capacity",
                "Capacity",
                capacity,
                ow_core::fmt::fmt_f(f64::from(capacity), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "shield_recharge_rate",
                "Recharge Rate",
                recharge_rate,
                ow_core::fmt::fmt_f(f64::from(recharge_rate), 0),
                0,
                Some(true),
            ),
            GearStatRow::new(
                "shield_recharge_delay",
                "Recharge Delay",
                recharge_delay,
                ow_core::fmt::fmt_f(f64::from(recharge_delay), 2),
                2,
                Some(false),
            ),
        ],
        None,
    )
}

fn synth_buyback_entry(title: &str, value: i32, level: i32) -> BuyBackEntry {
    BuyBackEntry::from_weapon(
        synth_weapon(
            title,
            "Common",
            level.clamp(1, 80) as u32,
            20.0,
            0.25,
            1.8,
            12,
            2.0,
            value.max(1),
        ),
        value,
    )
}

#[test]
fn boss_loot_fountain_golden_angle_dispersion_cap_and_rarity_loft() {
    let origin = [100.0, -200.0, 50.0];
    let rarities = [
        LootRarityTier::Common,
        LootRarityTier::Uncommon,
        LootRarityTier::Rare,
        LootRarityTier::Epic,
        LootRarityTier::Legendary,
        LootRarityTier::Common,
        LootRarityTier::Rare,
        LootRarityTier::Uncommon,
    ];
    let plan_a = plan_boss_loot_fountain_arcs(origin, 0.4, &rarities, 0xBEEF_CAFE_0023);
    let plan_b = plan_boss_loot_fountain_arcs(origin, 0.4, &rarities, 0xBEEF_CAFE_0023);
    assert_eq!(plan_a, plan_b, "fountain choreography must be deterministic");
    assert!(plan_a.is_valid());
    assert_eq!(plan_a.arcs.len(), 8);
    assert_eq!(plan_a.requested_count, 8);

    // Consecutive items advance near golden angle (~2.40 rad) and stagger monotonically.
    for pair in plan_a.arcs.windows(2) {
        let mut d_ang = (pair[1].azimuth_rad - pair[0].azimuth_rad).rem_euclid(std::f64::consts::TAU);
        if d_ang > std::f64::consts::PI {
            d_ang = std::f64::consts::TAU - d_ang;
        }
        let expected_ga = GOLDEN_ANGLE_RAD.min(std::f64::consts::TAU - GOLDEN_ANGLE_RAD);
        assert!(
            (d_ang - expected_ga).abs() < 0.20,
            "consecutive azimuth delta {d_ang} must track golden angle {expected_ga}"
        );
        assert!(pair[1].stagger_delay_sec > pair[0].stagger_delay_sec);
    }

    // Items fan out instead of stacking at identical coordinates.
    let min_sep = plan_a.min_pairwise_landing_separation_uu();
    assert!(
        min_sep >= 20.0,
        "boss fountain drops must fan out cleanly without stacking (min_sep={min_sep})"
    );

    // Rarity-tiered loft heights rise monotonically across Common -> Legendary.
    let tiered = [
        LootRarityTier::Common,
        LootRarityTier::Uncommon,
        LootRarityTier::Rare,
        LootRarityTier::Epic,
        LootRarityTier::Legendary,
    ];
    let loft_plan = plan_boss_loot_fountain_arcs([0.0, 0.0, 0.0], 0.0, &tiered, 42);
    for pair in loft_plan.arcs.windows(2) {
        assert!(
            pair[1].launch_velocity_uu_s[2] > pair[0].launch_velocity_uu_s[2],
            "higher rarity {:?} vz ({}) must exceed {:?} vz ({})",
            pair[1].rarity,
            pair[1].launch_velocity_uu_s[2],
            pair[0].rarity,
            pair[0].launch_velocity_uu_s[2]
        );
    }

    // Bounds enforcement: 0 and 2 pad to 4; 20 caps at 12.
    let p_empty = plan_boss_loot_fountain_arcs(origin, 0.0, &[], 1);
    assert_eq!(p_empty.arcs.len(), BOSS_FOUNTAIN_MIN_ITEMS);
    assert_eq!(p_empty.requested_count, 0);
    assert!(p_empty.is_valid());

    let p_two = plan_boss_loot_fountain_arcs(origin, 0.0, &[LootRarityTier::Rare, LootRarityTier::Epic], 1);
    assert_eq!(p_two.arcs.len(), BOSS_FOUNTAIN_MIN_ITEMS);
    assert_eq!(p_two.arcs[0].rarity, LootRarityTier::Rare);
    assert_eq!(p_two.arcs[1].rarity, LootRarityTier::Epic);
    assert_eq!(p_two.arcs[2].rarity, LootRarityTier::Common);

    let many = vec![LootRarityTier::Rare; 20];
    let p_many = plan_boss_loot_fountain_arcs(origin, 0.0, &many, 9);
    assert_eq!(p_many.arcs.len(), BOSS_FOUNTAIN_MAX_ITEMS);
    assert_eq!(p_many.requested_count, 20);
    assert!(p_many.is_valid());

    // Spawning planned fountain drops into LootWorldState preserves arc velocities.
    let mut world = LootWorldState::empty();
    let drops: Vec<(LootPickupKind, Option<StaticPickupFlavor>)> = plan_a
        .arcs
        .iter()
        .map(|_| (LootPickupKind::Cash { amount: 25 }, Some(StaticPickupFlavor::CashStack)))
        .collect();
    let ids = world.spawn_planned_boss_fountain(&plan_a, drops);
    assert_eq!(ids.len(), plan_a.arcs.len());
    assert_eq!(world.pickups().len(), plan_a.arcs.len());
    for (p, arc) in world.pickups().iter().zip(plan_a.arcs.iter()) {
        assert_eq!(
            p.ballistic.expect("planned drop must be ballistic").velocity,
            arc.launch_velocity_uu_s
        );
    }
}

#[test]
fn hold_e_vacuum_sweep_radius_cap_pull_curve_filtering_and_chime_ranking() {
    // Chime ranking: Legendary > Epic > Eridium > Rare > Cash > Ammo.
    assert!(LootChimePriority::Legendary > LootChimePriority::Epic);
    assert!(LootChimePriority::Epic > LootChimePriority::Eridium);
    assert!(LootChimePriority::Eridium > LootChimePriority::Rare);
    assert!(LootChimePriority::Rare > LootChimePriority::Cash);
    assert!(LootChimePriority::Cash > LootChimePriority::Ammo);

    let leg_w = LootPickupKind::Weapon {
        slot: Box::new(synth_weapon("Synth Orange", "Legendary", 5, 40.0, 0.2, 1.5, 16, 1.2, 500)),
    };
    let epic_w = LootPickupKind::Weapon {
        slot: Box::new(synth_weapon("Synth Purple", "Epic", 5, 32.0, 0.22, 1.7, 14, 1.5, 300)),
    };
    let eridium = LootPickupKind::Eridium { amount: 4 };
    let rare_w = LootPickupKind::Weapon {
        slot: Box::new(synth_weapon("Synth Blue", "Rare", 5, 25.0, 0.25, 1.9, 12, 2.0, 180)),
    };
    let cash = LootPickupKind::Cash { amount: 50 };
    let ammo = LootPickupKind::Ammo {
        family: WeaponFamily::Pistol,
        amount: 18,
    };
    assert_eq!(LootChimePriority::highest_from_kinds([&ammo, &cash]), Some(LootChimePriority::Cash));
    assert_eq!(LootChimePriority::highest_from_kinds([&ammo, &cash, &rare_w]), Some(LootChimePriority::Rare));
    assert_eq!(LootChimePriority::highest_from_kinds([&rare_w, &eridium]), Some(LootChimePriority::Eridium));
    assert_eq!(LootChimePriority::highest_from_kinds([&eridium, &epic_w]), Some(LootChimePriority::Epic));
    assert_eq!(LootChimePriority::highest_from_kinds([&epic_w, &leg_w]), Some(LootChimePriority::Legendary));

    // Oversized radius clamps strictly to <= 280 uu.
    let mut sweep = AutoPickupVacuumSweep::with_radius(9999.0);
    assert!(sweep.config().radius_uu <= AUTO_PICKUP_VACUUM_MAX_RADIUS_UU);
    assert_eq!(sweep.config().radius_uu, 280.0);

    // Accelerating pull curve: closer items pull faster than outer-rim items.
    let v_outer = sweep.pull_speed_at_distance(270.0);
    let v_mid = sweep.pull_speed_at_distance(140.0);
    let v_inner = sweep.pull_speed_at_distance(20.0);
    assert!(v_outer > 0.0 && v_mid > v_outer && v_inner > v_mid);
    assert_eq!(sweep.pull_speed_at_distance(281.0), 0.0);

    let mut world = LootWorldState::empty();
    let id_cash = world.spawn_pickup([180.0, 0.0, 0.0], cash.clone(), None);
    let id_erid = world.spawn_pickup([120.0, 0.0, 0.0], eridium.clone(), None);
    let id_ammo = world.spawn_pickup([250.0, 0.0, 0.0], ammo.clone(), None);
    let id_far = world.spawn_pickup([340.0, 0.0, 0.0], cash.clone(), None);
    let id_weapon = world.spawn_pickup([80.0, 0.0, 0.0], leg_w.clone(), None);
    let id_perched = world.spawn_perched_pickup(
        [60.0, 0.0, 0.0],
        0.0,
        0.0,
        LootPickupKind::Cash { amount: 99 },
        Some(StaticPickupFlavor::CashStack),
        None,
    );

    // Settle ground pickups past AUTO_PICKUP_SETTLE_SEC.
    let _ = world.step(AUTO_PICKUP_SETTLE_SEC + 0.1);

    // Short tap does not activate vacuum sweep.
    assert!(!sweep.update_hold(true, 0.05));
    let inactive = sweep.step_sweep(&mut world, [0.0, 0.0, 0.0], 0.1);
    assert!(!inactive.active);
    assert!(inactive.pulled_items.is_empty());

    // Holding [E] past threshold activates sweep and pulls only eligible consumables within 280 uu.
    assert!(sweep.update_hold(true, 0.25));
    let first_tick = sweep.step_sweep(&mut world, [0.0, 0.0, 0.0], 0.12);
    assert!(first_tick.active);
    assert_eq!(first_tick.pulled_items.len(), 3, "only cash, eridium, ammo within 280 uu should pull");

    // Step until all 3 swept consumables reach player feet and collect.
    let mut collected_ids = first_tick
        .collected
        .iter()
        .map(|c| c.id)
        .collect::<Vec<_>>();
    let mut best_chime = first_tick.highest_chime;
    for _ in 0..16 {
        let res = sweep.step_sweep(&mut world, [0.0, 0.0, 0.0], 0.12);
        for c in res.collected {
            collected_ids.push(c.id);
        }
        if let Some(ch) = res.highest_chime {
            best_chime = Some(best_chime.map_or(ch, |prev| prev.max(ch)));
        }
    }
    assert!(collected_ids.contains(&id_cash));
    assert!(collected_ids.contains(&id_erid));
    assert!(collected_ids.contains(&id_ammo));
    assert_eq!(best_chime, Some(LootChimePriority::Eridium));

    // Weapon, perched cash, and out-of-range cash (> 280 uu) must remain on the ground.
    assert!(world.pickups().iter().any(|p| p.id == id_far));
    assert!(world.pickups().iter().any(|p| p.id == id_weapon));
    assert!(world.pickups().iter().any(|p| p.id == id_perched));

    // Releasing [E] resets hold state cleanly.
    assert!(!sweep.update_hold(false, 0.1));
    assert!(!sweep.is_active());
    assert_eq!(sweep.hold_elapsed_sec(), 0.0);
}

#[test]
fn vendor_buyback_stack_cap_lifo_repurchase_map_travel_clear_and_currency_safety() {
    assert_eq!(MAX_BUYBACK_ITEMS, 12);
    let mut stack = VendorBuybackStack::new();
    let mut money = 100u32;

    assert_eq!(
        stack.try_repurchase_latest(&mut money),
        Err(VendorBuybackError::Empty)
    );

    // Push 15 items: oldest 3 (0, 1, 2) must be evicted in order, retaining 3..=14 (12 items).
    let mut evicted_titles = Vec::new();
    for i in 0..15 {
        if let Some(ev) = stack.push_sold(synth_buyback_entry(&format!("Gun {i}"), 10 + i * 5, 4)) {
            evicted_titles.push(ev.title);
        }
    }
    assert_eq!(stack.len(), MAX_BUYBACK_ITEMS);
    assert_eq!(evicted_titles, vec!["Synth Gun 0", "Synth Gun 1", "Synth Gun 2"]);
    assert_eq!(stack.peek_latest().expect("latest").title, "Synth Gun 14");

    // LIFO exact sell-price repurchase: Gun 14 costs 10 + 14*5 = 80.
    let rep = stack.try_repurchase_latest(&mut money).expect("affordable");
    assert_eq!(rep.title, "Synth Gun 14");
    assert_eq!(rep.monetary_value, 80);
    assert_eq!(money, 20);
    assert_eq!(stack.len(), 11);

    // Insufficient funds: Gun 13 costs 75, player has 20 -> rejected without mutating wallet/stack.
    assert_eq!(
        stack.try_repurchase_latest(&mut money),
        Err(VendorBuybackError::InsufficientFunds {
            required: 75,
            available: 20,
        })
    );
    assert_eq!(money, 20);
    assert_eq!(stack.len(), 11);
    assert_eq!(stack.peek_latest().expect("still top").title, "Synth Gun 13");

    // Invalid index guard.
    assert_eq!(
        stack.try_repurchase_at(99, &mut money),
        Err(VendorBuybackError::InvalidIndex)
    );

    // Negative / oversized monetary_value sanitize cleanly without underflow/overflow.
    stack.push_sold(synth_buyback_entry("Neg Gun", -500, 1));
    assert_eq!(stack.peek_latest().expect("neg sanitized").monetary_value, 0);
    let free = stack.try_repurchase_latest(&mut money).expect("clamped to 0");
    assert_eq!(free.title, "Synth Neg Gun");
    assert_eq!(money, 20);

    stack.push_sold(synth_buyback_entry("Huge Gun", i32::MAX, 999));
    let huge_entry = stack.peek_latest().expect("huge clamped");
    assert_eq!(huge_entry.monetary_value, MAX_VENDOR_CREDITS_CAP as i32);
    assert_eq!(huge_entry.item_level, 80);

    // Map travel clears buyback stack completely.
    let cleared = stack.on_map_travel();
    assert_eq!(cleared, 12);
    assert!(stack.is_empty());

    // VendorsState::clear_buy_back_for_map_travel resets buy-back tab cursor safely.
    let mut state = VendorsState::from_machines(
        vec![VendorMachine::synthetic("m0", ShopKind::Weapons, [0.0; 3], Vec::new())],
        20.0,
        4,
        vec![synth_weapon("Stock Pistol", "Common", 4, 20.0, 0.25, 1.8, 12, 2.0, 50)],
    );
    assert_eq!(state.clear_buy_back_for_map_travel(), 0);
    assert_eq!(state.page(), VendorPage::Buy);
}

#[test]
fn vendor_level_up_refresh_scales_marcus_zed_and_ammo_across_first_hour_levels() {
    let base_weapon = synth_weapon("Starter Repeater", "Common", 2, 18.0, 0.22, 1.6, 12, 2.0, 45);
    let machines = vec![
        VendorMachine::synthetic("marcus", ShopKind::Weapons, [0.0, 0.0, 0.0], Vec::new()),
        VendorMachine::synthetic("zed", ShopKind::Health, [200.0, 0.0, 0.0], Vec::new()),
        VendorMachine::synthetic("ammo", ShopKind::Items, [400.0, 0.0, 0.0], Vec::new()),
    ];
    let mut state = VendorsState::from_machines(machines, 20.0, 2, vec![base_weapon]);

    let refreshed_lv2 = state.refresh_for_player_level(2);
    assert_eq!(refreshed_lv2, 3);
    let marcus_lv2 = state.machines()[0].stock[0].clone();
    let zed_lv2 = state.machines()[1].stock[0].clone();
    let ammo_lv2 = state.machines()[2].stock[0].clone();
    assert_eq!(marcus_lv2.item_level, 2);
    assert_eq!(zed_lv2.item_level, 2);
    assert_eq!(ammo_lv2.item_level, 2);

    // Level Maya up to Lv 10: stock level, damage, and price all scale immediately.
    let refreshed_lv10 = state.refresh_for_player_level(10);
    assert_eq!(refreshed_lv10, 3);
    assert_eq!(state.item_level(), 10);
    let marcus_lv10 = state.machines()[0].stock[0].clone();
    let zed_lv10 = state.machines()[1].stock[0].clone();
    let ammo_lv10 = state.machines()[2].stock[0].clone();

    assert_eq!(marcus_lv10.item_level, 10);
    assert_eq!(zed_lv10.item_level, 10);
    assert_eq!(ammo_lv10.item_level, 10);
    assert!(marcus_lv10.price > marcus_lv2.price, "Marcus weapon price must scale up Lv2->Lv10");
    assert!(zed_lv10.price > zed_lv2.price, "Zed price must scale up Lv2->Lv10");
    assert!(ammo_lv10.price > ammo_lv2.price, "Ammo price must scale up Lv2->Lv10");

    // Level clamping 0 -> 1 and 999 -> 80.
    state.refresh_for_player_level(0);
    assert_eq!(state.item_level(), 1);
    state.refresh_for_player_level(999);
    assert_eq!(state.item_level(), 80);
}

#[test]
fn vendor_stat_compare_summary_inverts_shield_recharge_delay_and_formats_badge() {
    // Shield candidate has higher capacity (+40), equal recharge rate, and LOWER recharge delay (2.0 < 4.5).
    let shield_summary = VendorStatCompareSummary::from_shields(160.0, 30.0, 2.0, 120.0, 30.0, 4.5);
    let cap_row = shield_summary
        .row_for(VendorCompareStatKind::ShieldCapacity)
        .expect("capacity row");
    assert_eq!(cap_row.arrow, VendorStatDeltaKind::Better);
    assert_eq!(cap_row.color_hex, VENDOR_COMPARE_BETTER_HEX);
    assert_eq!(cap_row.arrow_glyph, "▲");

    let rate_row = shield_summary
        .row_for(VendorCompareStatKind::ShieldRechargeRate)
        .expect("recharge rate row");
    assert_eq!(rate_row.arrow, VendorStatDeltaKind::Equal);
    assert_eq!(rate_row.color_hex, VENDOR_COMPARE_EQUAL_HEX);
    assert_eq!(rate_row.arrow_glyph, "—");

    let delay_row = shield_summary
        .row_for(VendorCompareStatKind::ShieldRechargeDelay)
        .expect("recharge delay row");
    assert!(!delay_row.higher_is_better);
    assert_eq!(
        delay_row.arrow,
        VendorStatDeltaKind::Better,
        "lower ShieldRechargeDelay must be a green upgrade arrow"
    );
    assert_eq!(delay_row.color_hex, VENDOR_COMPARE_BETTER_HEX);
    assert_eq!(shield_summary.upgrades, 2);
    assert_eq!(shield_summary.downgrades, 0);
    assert_eq!(shield_summary.neutrals, 1);
    assert_eq!(shield_summary.overall_arrow, VendorStatDeltaKind::Better);

    let badge = format_compare_summary_badge_html(&shield_summary);
    assert!(badge.contains("#58E058") && badge.contains("▲2 ▼0"), "badge={badge}");

    // Flip polarity: slower recharge delay (5.0 > 2.0) must be a red downgrade.
    let worse_delay = VendorStatCompareSummary::from_shields(120.0, 30.0, 5.0, 120.0, 30.0, 2.0);
    let wd_row = worse_delay
        .row_for(VendorCompareStatKind::ShieldRechargeDelay)
        .expect("delay row");
    assert_eq!(wd_row.arrow, VendorStatDeltaKind::Worse);
    assert_eq!(wd_row.color_hex, VENDOR_COMPARE_WORSE_HEX);
    assert_eq!(wd_row.arrow_glyph, "▼");
    assert_eq!(worse_delay.overall_arrow, VendorStatDeltaKind::Worse);

    // Gear-item path honors ShieldRechargeDelay lower-is-better polarity.
    let s_fast = synth_shield("Fast Shield", 150.0, 28.0, 1.9, 120);
    let s_slow = synth_shield("Slow Shield", 150.0, 28.0, 4.2, 120);
    let gear_summary = VendorStatCompareSummary::from_gear(&s_fast, &s_slow);
    assert_eq!(
        gear_summary
            .row_for(VendorCompareStatKind::ShieldRechargeDelay)
            .expect("gear delay")
            .arrow,
        VendorStatDeltaKind::Better
    );

    // Weapon comparison summary marks faster reload (1.4 < 2.2) as green upgrade.
    let w_better = synth_weapon("Better Gun", "Rare", 6, 40.0, 0.18, 1.4, 18, 1.5, 220);
    let w_base = synth_weapon("Base Gun", "Common", 6, 25.0, 0.24, 2.2, 12, 2.5, 100);
    let w_summary = VendorStatCompareSummary::from_weapons(&w_better, &w_base);
    assert_eq!(
        w_summary
            .row_for(VendorCompareStatKind::ReloadSpeed)
            .expect("reload")
            .arrow,
        VendorStatDeltaKind::Better
    );
    assert_eq!(w_summary.overall_arrow, VendorStatDeltaKind::Better);
}

#[test]
fn nan_inf_overflow_guards_and_send_sync_bounds() {
    // NaN / Inf inputs to boss fountain planner sanitize cleanly.
    let nan_plan = plan_boss_loot_fountain_arcs(
        [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        f64::NAN,
        &[LootRarityTier::Legendary, LootRarityTier::Rare],
        0,
    );
    assert!(nan_plan.is_valid());
    assert_eq!(nan_plan.origin, [0.0, 0.0, 0.0]);
    assert_eq!(nan_plan.base_yaw_rad, 0.0);

    // NaN / Inf / negative inputs to vacuum sweep sanitize cleanly.
    let mut bad_sweep = AutoPickupVacuumSweep::new(VacuumSweepConfig {
        radius_uu: f32::NAN,
        min_pull_speed_uu_s: f32::NEG_INFINITY,
        max_pull_speed_uu_s: f32::INFINITY,
        collect_dist_uu: -50.0,
        vertical_delta_uu: f32::NAN,
        hold_threshold_sec: f32::NAN,
    });
    assert!(bad_sweep.config().radius_uu <= AUTO_PICKUP_VACUUM_MAX_RADIUS_UU);
    assert_eq!(bad_sweep.pull_speed_at_distance(f32::NAN), 0.0);
    assert!(!bad_sweep.update_hold(true, f32::NAN));
    let mut world = LootWorldState::empty();
    let res = bad_sweep.step_sweep(&mut world, [f32::NAN, 0.0, 0.0], f32::INFINITY);
    assert!(res.collected.is_empty());

    // NaN / Inf inputs to shield comparison produce Neutral/None instead of panicking.
    let nan_cmp = VendorStatCompareSummary::from_shields(
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        100.0,
        20.0,
        3.0,
    );
    assert_eq!(nan_cmp.upgrades, 0);
    assert_eq!(nan_cmp.downgrades, 0);
    assert_eq!(nan_cmp.neutrals, 3);

    // Compile-time Send + Sync static assertions for all Wave 23 public types.
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<BossLootFountainArc>();
    assert_send_sync::<BossLootFountainPlan>();
    assert_send_sync::<LootChimePriority>();
    assert_send_sync::<VacuumSweepConfig>();
    assert_send_sync::<VacuumPulledItem>();
    assert_send_sync::<VacuumSweepResult>();
    assert_send_sync::<AutoPickupVacuumSweep>();
    assert_send_sync::<VendorBuybackError>();
    assert_send_sync::<VendorBuybackStack>();
    assert_send_sync::<VendorCompareStatKind>();
    assert_send_sync::<VendorStatCompareRow>();
    assert_send_sync::<VendorStatCompareSummary>();
    assert_send_sync::<VendorCompareCardData>();
    assert_send_sync::<VendorSellSource>();
}
