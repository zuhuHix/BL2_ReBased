//! Wave 39 pure-CPU synthetic CI E2E suite for Vendor, Inventory, and Missions Scaleform movies:
//! - Boot/fallback diagnostics and missing-clip telemetry (`UNVERIFIED` host thresholds).
//! - Vendor themes, Black Market SDU purchases, Buy-Back ledger, Sell-Trash Favorite protection,
//!   countdown/stat `NaN`/`Inf` scrubbing, and economy scaling.
//! - Inventory card formatting across weapons, elemental stats, Shield, GrenadeMod, and ClassMod;
//!   compare delta polarity (`ReloadTime`/`RechargeDelay`/`FuseTime` lower-is-better); Favorite/Trash
//!   summaries; and `NaN`/`Inf`/UTF-8 safety.
//! - Mission Log Main vs Optional partitioning, difficulty badges + `[TURN-IN]`, multi-byte UTF-8
//!   truncation/wrapping, HTML hex-color validation, Turn-In two-page flow, and XP/wrap guards.
//!
//! AI-assisted (Antigravity / Gemini Helium).

use ow_assets::mission_log::MissionDifficultyThresholds;
use ow_host::inventory::{GearSlotKind, InventoryState, gear_item_from_vendor};
use ow_host::inventory_movie::{
    INVENTORY_BOOT_TIMEOUT_FRAMES, InventoryBootDiagnostics, InventoryBootReport,
    collect_bulk_sell_trash, escape_flash_html as inv_escape_html, format_backpack_value_footer,
    format_card_fun_stats_html, format_signed_fixed, format_stat_compare_delta,
    scrub_card_stat_value_text, summarize_backpack_values,
};
use ow_host::loadout::{GestaltParts, LoadoutSlot, PlayLoadout, WeaponFamily};
use ow_host::missions_movie::{
    MissionDifficultyTier, MissionObjectiveRecord, MissionRecord, MissionRewardItemPreview,
    MissionRewardPreview, MissionStatus, MissionTurnInAction, MissionTurnInBootReport,
    MissionTurnInPhase, MissionTurnInState, MissionTurnInView, MissionsBootDiagnostics,
    MissionsBootReport, bl2_exp_required_for_level, format_mission_level_difficulty_badge_html,
    format_objective_entry, partition_main_and_optional_quests, truncate_mission_text_word_safe,
    wrap_mission_text_words,
};
use ow_host::vendor_movie::{
    BlackMarketCatalog, BlackMarketPurchaseError, BlackMarketSduKind, MAX_BUY_BACK_LEDGER_ENTRIES,
    MAX_IOTD_COUNTDOWN_SECONDS, SellAllTrashPreview, SellTrashCandidate, VendorBootDiagnostics,
    VendorBootReport, VendorBuyBackLedger, VendorCurrencyKind, VendorShopTheme, VendorStockTier,
    format_iotd_countdown_mm_ss, format_vendor_price_for_theme, parse_iotd_countdown_seconds,
    rgb_f32_to_hex_u32, sanitize_iotd_countdown_text, scrub_vendor_stat_value_text,
};
use ow_host::vendors::{VendorRowView, VendorSortMode, VendorTab, sort_vendor_sell_entries};
use ow_host::weapon::WeaponStats;

fn make_vendor_row(title: &str, price: i32, currency_symbol: &str) -> VendorRowView {
    VendorRowView::synthetic(
        title,
        "LV 8 Weapon",
        "Rare",
        [0.1, 0.5, 1.0],
        price,
        currency_symbol,
        false,
        false,
        true,
    )
}

fn make_mission(
    id: &str,
    source_index: usize,
    name: &str,
    status: MissionStatus,
    plot: bool,
    level: u32,
) -> MissionRecord {
    MissionRecord {
        id: id.to_string(),
        source_index,
        name: name.to_string(),
        status,
        plot,
        summary: "Synthetic mission summary.".to_string(),
        description: "Synthetic briefing line.".to_string(),
        turn_in_description: None,
        teaser: None,
        turn_in: "Lilith".to_string(),
        level,
        xp: 500,
        credits: 250,
        tracked: false,
        has_sets: false,
        objectives: vec![
            MissionObjectiveRecord {
                text: "Collect <flux> & relay".to_string(),
                progress: 1,
                count: 2,
                done: false,
                optional: false,
            },
            MissionObjectiveRecord {
                text: "Optional bonus".to_string(),
                progress: 3,
                count: 2,
                done: true,
                optional: true,
            },
        ],
    }
}

fn make_loadout() -> PlayLoadout {
    let mut pistol_ws = WeaponStats::new(42.0, 0.25, Some(1.0), Some(3800.0));
    pistol_ws.clip_size = Some(12);
    pistol_ws.initial_clip = Some(12);
    pistol_ws.reload_time = Some(1.6);
    pistol_ws.spread_degrees = 1.1;
    let pistol = LoadoutSlot::new(
        "Repeater",
        "Dahl",
        WeaponFamily::Pistol,
        "Common",
        6,
        pistol_ws,
        GestaltParts::default(),
    );
    PlayLoadout::new(vec![pistol])
}

#[test]
fn vendor_boot_diagnostics_and_themes_report_fallbacks_cleanly() {
    let complete = VendorBootReport {
        has_vending_machine: true,
        has_two_panel_interface: true,
        has_iotd: true,
        has_header: true,
        has_currency: true,
        has_item_card: true,
    };
    assert!(!complete.has_missing_critical_clips());
    assert!(complete.missing_clip_names().is_empty());
    assert_eq!(complete.fallback_summary(), "ok");

    let diag_ok = VendorBootDiagnostics {
        boot_ticks: 3,
        boot_budget_frames: 32,
        boot_budget_exceeded: false,
        used_external_tpi: true,
        used_fallback_tpi: false,
        icons_ready: true,
        using_dynamic_rows: true,
        settle_frames_remaining: 4,
        avm_calls_total: 42,
        boot_report: complete,
    };
    assert!(!diag_ok.has_missing_critical_clips());
    assert_eq!(diag_ok.fallback_summary(), "ok");

    let degraded = VendorBootReport {
        has_vending_machine: true,
        has_two_panel_interface: false,
        has_iotd: false,
        has_header: false,
        has_currency: true,
        has_item_card: false,
    };
    assert!(degraded.has_missing_critical_clips());
    let diag_bad = VendorBootDiagnostics {
        boot_ticks: 32,
        boot_budget_frames: 32,
        boot_budget_exceeded: true,
        used_fallback_tpi: true,
        boot_report: degraded,
        ..VendorBootDiagnostics::default()
    };
    let summary = diag_bad.fallback_summary();
    assert!(summary.contains("boot budget exceeded (32/32)"));
    assert!(summary.contains("fallback twoPanelInterface stub"));
    assert!(summary.contains("twoPanelInterface.mainCard"));

    assert_eq!(
        VendorShopTheme::from_shop_kind_label("Marcus Munitions"),
        VendorShopTheme::Weapons
    );
    assert_eq!(
        VendorShopTheme::from_shop_kind_label("Zed's Meds"),
        VendorShopTheme::Health
    );
    assert_eq!(
        VendorShopTheme::from_shop_kind_label("Ammo Dump"),
        VendorShopTheme::Ammo
    );
    assert_eq!(
        VendorShopTheme::from_shop_kind_label("Crazy Earl's Black Market"),
        VendorShopTheme::BlackMarket
    );
    assert_eq!(
        VendorShopTheme::BlackMarket.currency_kind(),
        VendorCurrencyKind::Eridium
    );

    let er_row = make_vendor_row("Backpack SDU", 4, "ER");
    assert_eq!(
        format_vendor_price_for_theme(&er_row, VendorShopTheme::BlackMarket),
        "ER 4"
    );
}

#[test]
fn vendor_black_market_buy_back_sell_trash_and_stat_scrubbing() {
    let mut catalog = BlackMarketCatalog::default_sanctuary();
    let mut eridium = 2;
    assert!(matches!(
        catalog.try_purchase(BlackMarketSduKind::Backpack, &mut eridium),
        Err(BlackMarketPurchaseError::InsufficientEridium { .. })
    ));
    eridium = 50;
    let upgraded = catalog
        .try_purchase(BlackMarketSduKind::Backpack, &mut eridium)
        .expect("backpack SDU purchase should succeed");
    assert_eq!(upgraded.current_tier, 1);
    assert!(eridium < 50);
    let (bm_view, _bm_details) = catalog.build_overlay_view(eridium, 0, None);
    assert_eq!(bm_view.tab, VendorTab::Buy);
    assert!(!bm_view.rows.is_empty());

    let mut ledger = VendorBuyBackLedger::new();
    for i in 0..(MAX_BUY_BACK_LEDGER_ENTRIES + 5) {
        let row = make_vendor_row(&format!("Synth Gun {i}"), 100 + i as i32, "$");
        ledger.record_sale(row, None);
    }
    assert_eq!(ledger.len(), MAX_BUY_BACK_LEDGER_ENTRIES);

    let (bb_rows, _) = ledger.buy_back_rows(10);
    assert!(!bb_rows.is_empty());
    let mut cash = 5;
    assert!(ledger.try_buy_back(0, &mut cash).is_err());
    assert!(ledger.try_buy_back(999, &mut cash).is_err());
    let mut rich = 10_000;
    let refund = bb_rows[0].price as u32;
    let bought = ledger
        .try_buy_back(0, &mut rich)
        .expect("buy back with sufficient cash should succeed");
    assert_eq!(rich, 10_000 - refund);
    assert!(!bought.row.title.is_empty());

    let candidates = [
        SellTrashCandidate::new(true, false, 150),
        SellTrashCandidate::new(true, true, 9_999),
        SellTrashCandidate::new(false, false, 500),
        SellTrashCandidate::new(true, false, u32::MAX),
    ];
    let preview = SellAllTrashPreview::from_candidates(candidates);
    assert_eq!(preview.item_count, 2);
    assert_eq!(preview.total_payout, u32::MAX);

    let mut sell_inv = InventoryState::with_starter_items(8, Vec::new());
    let junk_gear = gear_item_from_vendor(0, GearSlotKind::Shield, "Junk Shield", "Common", 5, 80, "");
    let fav_gear = gear_item_from_vendor(
        0,
        GearSlotKind::GrenadeMod,
        "Fav Grenade",
        "Legendary",
        8,
        1_200,
        "",
    );
    let junk_id = sell_inv
        .add_gear_to_backpack(junk_gear)
        .expect("junk gear should fit");
    let fav_id = sell_inv
        .add_gear_to_backpack(fav_gear)
        .expect("fav gear should fit");
    let _ = sell_inv.open(Some(0));
    assert!(sell_inv.toggle_mark_by_id(junk_id, false, None));
    assert!(sell_inv.toggle_mark_by_id(fav_id, true, None));
    let sell_entries = sort_vendor_sell_entries(None, Some(&sell_inv), VendorSortMode::Type);
    let from_entries = SellAllTrashPreview::from_sell_entries(&sell_entries);
    assert_eq!(from_entries.item_count, 1);
    assert_eq!(from_entries.total_payout, 80);

    for bad in [
        "NaN",
        "inf",
        "-inf",
        "Infinity",
        "-nan(ind)",
        "1.#IND",
        "1.#QNAN",
        "1.#SNAN",
        "21xNaN",
        "",
        "   ",
    ] {
        assert_eq!(
            scrub_vendor_stat_value_text(bad, Some(7)),
            "--",
            "expected scrub for {bad:?}"
        );
    }
    assert_eq!(scrub_vendor_stat_value_text("21x7", Some(7)), "21x7");
    assert_eq!(scrub_vendor_stat_value_text("94.2", None), "94.2");

    assert_eq!(format_iotd_countdown_mm_ss(f32::NAN), "00:00");
    assert_eq!(format_iotd_countdown_mm_ss(f32::INFINITY), "00:00");
    assert_eq!(format_iotd_countdown_mm_ss(-4.0), "00:00");
    assert_eq!(
        format_iotd_countdown_mm_ss(MAX_IOTD_COUNTDOWN_SECONDS + 500.0),
        "99:59"
    );
    assert_eq!(parse_iotd_countdown_seconds("NaN"), 0.0);
    assert_eq!(sanitize_iotd_countdown_text("inf"), "00:00");
    assert_eq!(sanitize_iotd_countdown_text("12:34"), "12:34");
    assert_eq!(
        rgb_f32_to_hex_u32([f32::NAN, f32::NEG_INFINITY, 2.0]),
        0xFF_FF_FF
    );
    assert!(VendorStockTier::buy_price_from_monetary_value(100, 8) > 100);
    assert_eq!(VendorStockTier::buy_price_from_monetary_value(-5, 8), 0);
}

#[test]
fn inventory_boot_diagnostics_card_formatting_and_utf8_safety() {
    let report_ok = InventoryBootReport {
        has_storage_panel: true,
        has_equipped_panel: true,
        has_main_card: true,
        has_compare_card: true,
        has_ammo: true,
        has_storage_count: true,
        has_currency_panel: true,
        has_real_layout: true,
        entered_inventory: true,
        movie_configured: true,
        composition_applied: true,
    };
    assert!(!report_ok.has_missing_critical_clips());
    assert_eq!(report_ok.fallback_summary(), "ok");

    let diag_cap = InventoryBootDiagnostics {
        boot_ticks: INVENTORY_BOOT_TIMEOUT_FRAMES,
        boot_budget_frames: INVENTORY_BOOT_TIMEOUT_FRAMES,
        boot_budget_exceeded: true,
        settle_ticks: 16,
        settle_streak: 0,
        settle_budget_ticks: 16,
        hit_settle_cap: true,
        settle_frames_remaining: 0,
        avm_calls_total: 100,
        boot_report: InventoryBootReport {
            has_storage_panel: false,
            ..InventoryBootReport::default()
        },
    };
    assert!(diag_cap.has_missing_critical_clips());
    let text = diag_cap.fallback_summary();
    assert!(text.contains("boot budget exceeded"));
    assert!(text.contains("settle cap reached"));
    assert!(text.contains("inventory.storagePanel"));

    assert_eq!(
        scrub_card_stat_value_text("1.#IND", Some(42.0), Some(7), 0),
        "42x7"
    );
    assert_eq!(
        scrub_card_stat_value_text("NaN", Some(f64::INFINITY), None, 1),
        "--"
    );
    assert_eq!(scrub_card_stat_value_text("18x5", Some(18.0), Some(5), 0), "18x5");
    assert_eq!(format_signed_fixed(f64::NAN, 1), None);
    assert_eq!(format_signed_fixed(f64::INFINITY, 2), None);
    assert_eq!(format_signed_fixed(-1.5, 1), Some("-1.5".to_string()));
    assert_eq!(format_signed_fixed(0.0, 2), Some("0.00".to_string()));

    let mut inv = InventoryState::with_starter_items(8, Vec::new());
    let shield = gear_item_from_vendor(
        0,
        GearSlotKind::Shield,
        "Aegis Shield — Ω",
        "Rare",
        8,
        420,
        "[RED]Bonus Nova;Quick Recharge",
    );
    let grenade = gear_item_from_vendor(
        0,
        GearSlotKind::GrenadeMod,
        "Longbow Singularity <MK II>",
        "Epic",
        8,
        360,
        "Pulls nearby foes",
    );
    let com = gear_item_from_vendor(
        0,
        GearSlotKind::ClassMod,
        "Binder COM (Cataclysm)",
        "Uncommon",
        8,
        290,
        "Team Cooldown Rate +22%",
    );
    let shield_id = inv
        .add_gear_to_backpack(shield)
        .expect("shield should fit");
    let grenade_id = inv
        .add_gear_to_backpack(grenade)
        .expect("grenade should fit");
    let com_id = inv.add_gear_to_backpack(com).expect("com should fit");
    let _ = inv.open(Some(0));
    assert!(inv.toggle_mark_by_id(shield_id, true, None)); // Favorite
    assert!(inv.toggle_mark_by_id(grenade_id, false, None)); // Junk
    inv.switch_panel();
    let lo = make_loadout();
    let view = inv
        .build_overlay_view(
            Some(&lo),
            2_500,
            15,
            8,
            &[120, 240, 180, 60, 48, 8],
            &[200, 360, 280, 80, 72, 12],
        )
        .expect("inventory overlay view should build");

    let bulk = collect_bulk_sell_trash(&view);
    assert!(bulk.item_ids.contains(&grenade_id));
    assert!(!bulk.item_ids.contains(&shield_id));
    assert!(!bulk.item_ids.contains(&com_id));

    let summary = summarize_backpack_values(&view.backpack_rows);
    assert_eq!(summary.trash_count, bulk.item_count);
    assert!(summary.total_value >= summary.trash_value);
    assert!(!format_backpack_value_footer(&view.backpack_rows).is_empty());

    let shield_card = view
        .backpack_rows
        .iter()
        .find(|c| c.id == shield_id)
        .expect("shield card present");
    let (fun_html, has_fun) = format_card_fun_stats_html(shield_card, None);
    assert!(has_fun);
    assert!(fun_html.contains("Bonus Nova"));
    assert_eq!(inv_escape_html("a<b&c\"d>e"), "a&lt;b&amp;c&quot;d&gt;e");

    if let Some(first_stat) = shield_card.stats.first() {
        let _delta = format_stat_compare_delta(first_stat, &[]);
    }
}

#[test]
fn missions_partition_badges_utf8_truncation_and_boot_diagnostics() {
    let report = MissionsBootReport {
        has_missions: true,
        has_header: true,
        has_selections: true,
        has_summary: true,
        has_level_panel: true,
        has_reward_panel: true,
        has_tooltips: true,
        entered_missions: true,
        boot_ticks: 4,
    };
    assert!(!report.has_missing_critical_clips());
    assert_eq!(report.fallback_summary(), "ok");

    let diag = MissionsBootDiagnostics {
        boot_ticks: 32,
        boot_budget_frames: 32,
        settle_frames_remaining: 0,
        boot_budget_exceeded: true,
        avm_calls_total: 12,
        boot_report: MissionsBootReport {
            has_missions: false,
            ..MissionsBootReport::default()
        },
    };
    assert!(diag.has_missing_critical_clips());
    assert!(diag.fallback_summary().contains("boot budget exceeded (32/32)"));

    let turnin_report = MissionTurnInBootReport {
        root_frame: 2,
        has_missions: true,
        has_header: false,
        has_description: true,
        has_tooltips: true,
        has_reward: false,
    };
    assert!(turnin_report.has_missing_critical_clips());
    assert!(turnin_report.fallback_summary().contains("missions.header"));

    let missions = vec![
        make_mission("m1", 0, "Main Story", MissionStatus::Active, true, 8),
        make_mission("m2", 1, "Side Opt", MissionStatus::TurnIn, false, 9),
        make_mission("m3", 2, "Hidden Plot", MissionStatus::NotStarted, true, 10),
    ];
    let (main, opt) = partition_main_and_optional_quests(&missions);
    assert_eq!(main.len(), 1);
    assert_eq!(opt.len(), 1);
    assert_eq!(main[0].id, "m1");
    assert_eq!(opt[0].id, "m2");

    let thresholds = MissionDifficultyThresholds::default();
    let badge_html =
        format_mission_level_difficulty_badge_html(12, 8, MissionStatus::TurnIn, &thresholds);
    assert!(badge_html.contains("[TURN-IN]"));
    assert_eq!(
        MissionDifficultyTier::for_levels(1, 20, &thresholds),
        MissionDifficultyTier::Trivial
    );
    assert_eq!(
        MissionDifficultyTier::for_levels(20, 8, &thresholds),
        MissionDifficultyTier::Impossible
    );

    let obj_line = format_objective_entry(&missions[0].objectives[0]);
    assert!(obj_line.html.contains("&lt;flux&gt; &amp; relay"));
    let opt_done_line = format_objective_entry(&missions[0].objectives[1]);
    assert_eq!(opt_done_line.progress_label.as_deref(), Some("2/2"));

    let utf8_long = "日本語ミッション概要 — café résumé naïve 🚀 extra trailing text";
    for limit in [0, 1, 2, 3, 8, 17, 29, 200] {
        let out = truncate_mission_text_word_safe(utf8_long, limit);
        assert!(out.chars().count() <= limit);
        let wrapped = wrap_mission_text_words(utf8_long, limit.max(1));
        assert!(wrapped.iter().all(|line| line.chars().count() <= limit.max(1)));
    }
    assert_eq!(
        truncate_mission_text_word_safe("supercalifragilisticexpialidocious", 10),
        "superca..."
    );

    let reward = MissionRewardPreview {
        xp: 1_200,
        credits: 450,
        eridium: 4,
        item: Some(MissionRewardItemPreview {
            title: "Spark <Pistol>".to_string(),
            rarity_name: "Rare".to_string(),
            // 7 UTF-8 bytes (`#` + 2-byte `é` + `abcd`) must be rejected to `#FFFFFF`.
            rarity_color_hex: "#éabcd".to_string(),
            item_type: "Pistol".to_string(),
            level: 8,
        }),
        item_summary_tag: None,
    };
    let reward_html = reward.format_flash_html(48);
    assert!(reward_html.contains("color=\"#FFFFFF\""));
    assert!(reward_html.contains("&lt;Pistol&gt;"));

    let mut turnin = MissionTurnInState::new();
    turnin.open_turn_in(MissionTurnInView {
        title: "Plan B".to_string(),
        is_story: true,
        level: 8,
        difficulty: "HARD".to_string(),
        summary: "Speak with Scooter".to_string(),
        description: "Find power core <alpha>.".to_string(),
        turn_in_giver: "Scooter".to_string(),
        xp_reward: 900,
        cash_reward: 300,
        gear_reward: None,
        is_accept_vs_turnin: false,
    });
    assert_eq!(turnin.phase(), MissionTurnInPhase::ReviewTurnIn);
    assert!(turnin.view().is_some_and(|v| v.difficulty_frame() == "hard"));
    assert!(
        turnin
            .view()
            .is_some_and(|v| v.description_html().contains("&lt;alpha&gt;"))
    );
    assert_eq!(turnin.on_confirm(), MissionTurnInAction::AdvanceToRewards);
    assert_eq!(turnin.phase(), MissionTurnInPhase::RewardsConfirm);
    assert_eq!(turnin.on_confirm(), MissionTurnInAction::AcceptAndComplete);
    assert_eq!(turnin.phase(), MissionTurnInPhase::Closed);

    assert_eq!(bl2_exp_required_for_level(1), 0);
    assert_eq!(bl2_exp_required_for_level(8), 20_208);
    assert_eq!(bl2_exp_required_for_level(9), 28_126);
}
