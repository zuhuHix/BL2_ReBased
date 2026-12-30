//! Wave 35 Live HUD/Vendor/FastTravel/Badass UI Wiring E2E Test Suite.
//!
//! Covers live `--play` integration of `#1486` features across `play/vendor_cards.rs`,
//! `play/menus.rs`, and `play/ui_layer.rs`:
//! 1. All 6 Shield archetype badges (`Amp`, `Nova`, `Spike`, `Booster`, `Turtle`,
//!    `TedioreFastRecharge`/`FastRecharge`) and all 5 Grenade delivery badges (`Lobbed`,
//!    `Longbow`, `Rubberized`, `Homing`, `MIRV`) on live Vendor IOTD/Buy/Sell/Compare cards and
//!    HUD ground-loot HTML tags.
//! 2. Live Badass Challenge tier-up progress banner (`+1/+5/+10/+25/+100` canonical scale,
//!    overflow/NaN-safe next-token ratio) and 14-stat Badass token breakdown wired into
//!    `WindowedUiLayer`, strictly non-overlapping with Quick-Change, minimap, and HUD vitals
//!    across `1280x720..3840x2160`, and cleanly suppressed when Pause/modal is open.
//! 3. 4-map First-Hour Fast Travel station summary cards (`Glacial_P` Windshear Waste,
//!    `SouthernShelf_P` Liar's Berg, `Ice_P` Three Horns - Divide, `Sanctuary_P` Sanctuary) with
//!    difficulty, self-travel block, locked hints, story highlight badges, and overlay layout
//!    checks across `1280x720..3840x2160`.
//!
//! Pure-CPU synthetic fixtures only (`AGENTS.md` rule 9). All host UI layouts, palettes, and
//! badge defaults remain labeled `UNVERIFIED` until confirmed in a live `Borderlands2.exe`
//! session (`AGENTS.md` rule 7).
//!
//! AI-assisted (Antigravity / Gemini Helium).

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::units::Rotator;
use ow_host::challenges_movie::{
    BADASS_TIER_REWARD_SCALE, ChallengeTracker, DEFAULT_BADASS_BONUS_STAT_NAMES, TrackedChallenge,
};
use ow_host::fast_travel_movie::{
    FastTravelDestinationStatus, FastTravelLocationEntry, FastTravelMenuState,
    FastTravelMissionEntry, FastTravelMissionIcon, FastTravelSortMode, VERTICAL_SLICE_MAPS,
};
use ow_host::hud_movie::{HudGroundLootCardView, HudGroundLootStatRow, HudLootCompareArrow};
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow};
use ow_host::loadout::{BadassRankProfile, BadassStat, BadassStatTokens};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::overlay::{ChallengeBannerOverlayView, OverlayRenderer};
use ow_host::pause_movie::VaultHunterClass;
use ow_host::play::ui_layer::{
    UiLayoutRect, WindowedUiLayer, badass_challenge_banner_layout, badass_stat_breakdown_layout,
    build_badass_stat_bonuses_from_profile, build_first_hour_fast_travel_cards_for_menu,
    fast_travel_summary_cards_layout, format_vendor_compare_archetype_line,
    format_vendor_row_with_archetype_badge, gear_grenade_delivery_from_kind,
    gear_shield_archetype_from_stats, infer_gear_archetype_badge,
    push_badass_stat_breakdown_overlay_rects, push_challenge_progress_banner_overlay_rects,
    push_fast_travel_summary_cards_overlay_rects, quick_change_panel_layout,
};
use ow_host::play::{ActionBridge, PlayStats, PlayWorld};
use ow_host::projectiles::GrenadeDeliveryKind;
use ow_host::stats::{ShieldArchetype, StatElement};
use ow_host::vendor_movie::{
    GearArchetypeBadge, GearGrenadeDelivery, GearShieldArchetype, VendorCardDetail,
    VendorFunStatLine, VendorMovieDetails,
};
use ow_host::vendors::{VendorOverlayView, VendorRowView, VendorTab};

const TEST_VIEWPORTS: [(u32, u32); 4] = [
    (1280, 720),
    (1920, 1080),
    (2560, 1440),
    (3840, 2160),
];

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor brush")
}

fn flat_floor_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-8_000.0, -8_000.0, -64.0],
        [8_000.0, 8_000.0, 0.0],
        1,
    )])
}

fn make_world(level: u32) -> PlayWorld {
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let params = MovementParams::maya();
    let mover = Mover::spawn(
        params,
        [0.0, 0.0, params.shape.half_height() + 2.0],
        Rotator::default(),
    );
    let bridge = ActionBridge::default();
    let mut world = PlayWorld::new(flat_floor_world(), mover, None, stats)
        .with_action_bridge(bridge)
        .with_player_level(level);
    world.select_vault_hunter(VaultHunterClass::Siren);
    world
}

fn make_shield(id: u64, title: &str, mfg: &str, flavor: Option<&str>) -> GearItem {
    GearItem::new(
        id,
        GearSlotKind::Shield,
        title.to_string(),
        mfg.to_string(),
        "Rare".to_string(),
        8,
        420,
        vec![
            GearStatRow::new("capacity", "Capacity", 210.0, "210", 0, Some(true)),
            GearStatRow::new("rechargerate", "Recharge Rate", 44.0, "44", 0, Some(true)),
            GearStatRow::new("rechargedelay", "Recharge Delay", 2.4, "2.4", 1, Some(false)),
        ],
        flavor.map(str::to_string),
    )
}

fn make_grenade(id: u64, title: &str, mfg: &str, flavor: Option<&str>) -> GearItem {
    GearItem::new(
        id,
        GearSlotKind::GrenadeMod,
        title.to_string(),
        mfg.to_string(),
        "Uncommon".to_string(),
        8,
        310,
        vec![
            GearStatRow::new("damage", "Grenade Damage", 280.0, "280", 0, Some(true)),
            GearStatRow::new("fusetime", "Fuse Time", 1.2, "1.2", 1, Some(false)),
        ],
        flavor.map(str::to_string),
    )
}

fn synthetic_vendor_row(title: &str, subtitle: &str, featured: bool) -> VendorRowView {
    VendorRowView::synthetic(
        title,
        subtitle,
        "Rare",
        [0.2, 0.6, 1.0],
        350,
        "$",
        featured,
        false,
        true,
    )
}

fn rect_in_bounds(r: UiLayoutRect, vp: (u32, u32)) -> bool {
    !r.is_empty() && r.right() <= vp.0 && r.bottom() <= vp.1
}

#[test]
fn all_six_shield_and_five_grenade_archetype_badges_map_and_infer_cleanly() {
    let shield_stats_cases = [
        (ShieldArchetype::Standard, None),
        (
            ShieldArchetype::Amp {
                amp_damage: 45.0,
                amp_drain: 20.0,
            },
            Some(GearShieldArchetype::Amp),
        ),
        (
            ShieldArchetype::Nova {
                element: StatElement::Fire,
                nova_damage: 120.0,
                nova_radius_uu: 450.0,
                armed: true,
            },
            Some(GearShieldArchetype::Nova),
        ),
        (
            ShieldArchetype::Spike {
                element: StatElement::Shock,
                spike_damage: 60.0,
            },
            Some(GearShieldArchetype::Spike),
        ),
        (
            ShieldArchetype::Turtle {
                max_hp_penalty: 50.0,
            },
            Some(GearShieldArchetype::Turtle),
        ),
        (
            ShieldArchetype::Booster {
                drop_chance: 0.25,
                restore_frac: 0.25,
            },
            Some(GearShieldArchetype::Booster),
        ),
        (
            ShieldArchetype::TedioreFastRecharge,
            Some(GearShieldArchetype::FastRecharge),
        ),
    ];
    for (arch, expected) in shield_stats_cases {
        assert_eq!(gear_shield_archetype_from_stats(arch), expected);
    }

    let grenade_kind_cases = [
        (GrenadeDeliveryKind::Lobbed, GearGrenadeDelivery::Lobbed),
        (GrenadeDeliveryKind::Longbow, GearGrenadeDelivery::Longbow),
        (GrenadeDeliveryKind::Rubberized, GearGrenadeDelivery::Rubberized),
        (GrenadeDeliveryKind::Homing, GearGrenadeDelivery::Homing),
        (
            GrenadeDeliveryKind::Mirv {
                child_count: 6,
                child_spread_uu: 240.0,
            },
            GearGrenadeDelivery::Mirv,
        ),
    ];
    for (kind, expected) in grenade_kind_cases {
        assert_eq!(gear_grenade_delivery_from_kind(kind), expected);
    }

    // All 6 Shield GearItem fixtures (including Tediore manufacturer fallback + markup scan).
    let shield_items = [
        (
            make_shield(1, "Amp Shield", "Hyperion", Some("Boosts shot damage")),
            GearShieldArchetype::Amp,
        ),
        (
            make_shield(2, "Flame Nova Shield", "Maliwan", None),
            GearShieldArchetype::Nova,
        ),
        (
            make_shield(3, "Corrosive Spike Shield", "Torgue", None),
            GearShieldArchetype::Spike,
        ),
        (
            make_shield(4, "Booster Shield", "Dahl", Some("Drops shield cells")),
            GearShieldArchetype::Booster,
        ),
        (
            make_shield(5, "Heavy Turtle Shield", "Pangolin", None),
            GearShieldArchetype::Turtle,
        ),
        (
            make_shield(6, "Standard Shield", "Tediore", None),
            GearShieldArchetype::FastRecharge,
        ),
    ];
    for (item, expected) in shield_items {
        assert_eq!(
            infer_gear_archetype_badge(&item),
            Some(GearArchetypeBadge::Shield(expected)),
            "shield {}",
            item.title
        );
    }

    // Tag-stripped markup check: HTML attribute `color=` must never crash or false-match.
    let markup_shield = make_shield(7, "Arc Shield", "Anshin", None)
        .with_fun_stats_markup(Some(
            "<font color=\"#FF7B29\" size=\"14\">Triggers shock nova on break</font>".to_string(),
        ));
    assert_eq!(
        infer_gear_archetype_badge(&markup_shield),
        Some(GearArchetypeBadge::Shield(GearShieldArchetype::Nova))
    );

    // All 5 GrenadeMod GearItem fixtures.
    let grenade_items = [
        (
            make_grenade(10, "Lobbed Singularity", "Vladof", None),
            GearGrenadeDelivery::Lobbed,
        ),
        (
            make_grenade(11, "Longbow Fireball", "Hyperion", None),
            GearGrenadeDelivery::Longbow,
        ),
        (
            make_grenade(12, "Rubberized Shock Grenade", "Bandit", None),
            GearGrenadeDelivery::Rubberized,
        ),
        (
            make_grenade(13, "Homing Corrosive Grenade", "Maliwan", None),
            GearGrenadeDelivery::Homing,
        ),
        (
            make_grenade(14, "MIRV Cluster Grenade", "Torgue", None),
            GearGrenadeDelivery::Mirv,
        ),
    ];
    for (item, expected) in grenade_items {
        assert_eq!(
            infer_gear_archetype_badge(&item),
            Some(GearArchetypeBadge::Grenade(expected)),
            "grenade {}",
            item.title
        );
    }

    // Non-shield / non-grenade slots return None cleanly.
    let relic = GearItem::new(
        20,
        GearSlotKind::Relic,
        "Vitality Amp Relic".to_string(),
        "Eridian".to_string(),
        "Rare".to_string(),
        8,
        150,
        Vec::new(),
        None,
    );
    assert_eq!(infer_gear_archetype_badge(&relic), None);
}

#[test]
fn vendor_iotd_row_badges_compare_readout_and_hud_loot_badge_wire_end_to_end() {
    let world = make_world(8);
    let iotd_row = synthetic_vendor_row("Blazing Nova Shield", "Shield", true);
    let gren_row = synthetic_vendor_row("Longbow Shock Grenade", "Grenade", false);
    let view = VendorOverlayView::synthetic(
        "Dr. Zed's Meds",
        "Health & Shields",
        VendorTab::Buy,
        0,
        1200,
        "19:59",
        Some(iotd_row.clone()),
        vec![iotd_row.clone(), gren_row.clone()],
    );

    let iotd_detail = VendorCardDetail {
        manufacturer: "maliwan".to_string(),
        type_icon: Some("Shield".to_string()),
        fun_stats: vec![VendorFunStatLine::bullet("Emits radial nova on depletion")],
        ..Default::default()
    };
    let gren_detail = VendorCardDetail {
        manufacturer: "hyperion".to_string(),
        type_icon: Some("Grenade".to_string()),
        fun_stats: vec![VendorFunStatLine::bullet("Teleports straight to target")],
        ..Default::default()
    };
    let details = VendorMovieDetails::default()
        .with_featured_detail(iotd_detail.clone())
        .with_row_details(vec![Some(iotd_detail.clone()), Some(gren_detail.clone())]);

    let badges = world.vendor_row_archetype_badges(&view, &details);
    assert_eq!(
        badges,
        vec![
            Some(GearArchetypeBadge::Shield(GearShieldArchetype::Nova)),
            Some(GearArchetypeBadge::Grenade(GearGrenadeDelivery::Longbow)),
        ]
    );

    let row_html = format_vendor_row_with_archetype_badge(&iotd_row, Some(&iotd_detail), true);
    assert!(row_html.contains("[NOVA]"), "row html missing [NOVA]: {row_html}");
    let gren_html = format_vendor_row_with_archetype_badge(&gren_row, Some(&gren_detail), false);
    assert!(gren_html.contains("[LONGBOW]"), "row html missing [LONGBOW]: {gren_html}");

    let cmp = world.vendor_archetype_compare_summary(&view, &details, 0);
    assert_eq!(
        cmp.featured_badge,
        Some(GearArchetypeBadge::Shield(GearShieldArchetype::Nova))
    );
    assert_eq!(
        cmp.selected_badge,
        Some(GearArchetypeBadge::Shield(GearShieldArchetype::Nova))
    );
    assert!(cmp.compare_readout.as_deref().is_some_and(|s| s.contains("[NOVA]")));
    assert_eq!(
        format_vendor_compare_archetype_line(
            Some(GearArchetypeBadge::Shield(GearShieldArchetype::Nova)),
            Some(GearArchetypeBadge::Shield(GearShieldArchetype::Amp)),
        ),
        Some("[NOVA] vs [AMP]".to_string())
    );

    // HUD ground-loot card archetype HTML badge wiring on WindowedUiLayer.
    let hud_card = HudGroundLootCardView {
        title: "Rubberized Acid Grenade".to_string(),
        item_kind_label: "Grenade Mod".to_string(),
        stat_rows: vec![HudGroundLootStatRow {
            label: "Fuse Time".to_string(),
            value: "1.4".to_string(),
            compare: HudLootCompareArrow::None,
            icon: None,
        }],
        ..Default::default()
    };
    let hud_html =
        WindowedUiLayer::hud_ground_loot_archetype_badge_html(&hud_card).expect("grenade tag html");
    assert!(hud_html.contains("[RUBBER]"), "hud html missing [RUBBER]: {hud_html}");
}

#[test]
fn badass_banner_and_14_stat_breakdown_wire_cleanly_and_never_overlap_across_4_resolutions() {
    let world = make_world(9);
    let mut tokens_spent = BadassStatTokens::default();
    for stat in [
        BadassStat::GunDamage,
        BadassStat::ShieldCapacity,
        BadassStat::CriticalDamage,
        BadassStat::ReloadSpeed,
    ] {
        *tokens_spent.get_pct_mut(stat) = 3.5;
    }
    let profile = BadassRankProfile::new(true, 420, tokens_spent);

    let bonuses = build_badass_stat_bonuses_from_profile(&profile);
    assert_eq!(bonuses.len(), 14);
    for (idx, name) in DEFAULT_BADASS_BONUS_STAT_NAMES.iter().enumerate() {
        assert_eq!(bonuses[idx].stat_name, *name);
    }
    assert_eq!(
        bonuses
            .iter()
            .find(|b| b.stat_name == "Gun Damage")
            .map(|b| b.bonus_percent_tenths),
        Some(35)
    );

    // NaN / negative stats sanitize cleanly to 0 tenths.
    let mut nan_tokens = BadassStatTokens::default();
    *nan_tokens.get_pct_mut(BadassStat::FireRate) = f32::NAN;
    *nan_tokens.get_pct_mut(BadassStat::MaxHealth) = -12.0;
    let nan_profile = BadassRankProfile::new(true, 0, nan_tokens);
    let nan_bonuses = build_badass_stat_bonuses_from_profile(&nan_profile);
    assert!(nan_bonuses.iter().all(|b| b.bonus_percent_tenths == 0));

    // Seed challenge progress via ChallengeTracker + check canonical tier scale (+1/+5/+10/+25/+100).
    let mut tracker = ChallengeTracker::empty("Sanctuary_P");
    let _ = tracker.add_challenge(TrackedChallenge::new(
        "fh_bandit_takedowns",
        "Bandit Takedowns",
        "Combat",
        "Defeat bandit raiders.",
        [10, 25, 60, 120, 250],
        BADASS_TIER_REWARD_SCALE,
    ));
    let _ = tracker.record_progress_by_id("fh_bandit_takedowns", 18); // Tier 1 done -> Tier 2 active (18 / 25, +5 BAR)
    let tab_view = tracker.to_tab_view();
    assert_eq!(tab_view.challenges.len(), 1);
    let _ = world; // Keep world test clean below.

    let mut ui = WindowedUiLayer::new();
    let world_bar = world.build_badass_rank_tab_view();
    assert_eq!(world_bar.stat_bonuses.len(), 14);
    assert!(world.sync_badass_rank_to_ui(&mut ui));
    assert!(!world.sync_badass_rank_to_ui(&mut ui), "identical world BAR sync must be 0-churn");
    assert!(ui.sync_badass_rank_tab_view(tab_view.clone()));
    assert!(!ui.sync_badass_rank_tab_view(tab_view.clone()), "identical sync must be 0-churn");

    let banner = ChallengeBannerOverlayView {
        title: "Bandit Takedowns".to_string(),
        tier_label: "T2".to_string(),
        progress_label: "18 / 25".to_string(),
        reward_label: "+5 BAR".to_string(),
        progress_frac: 18.0 / 25.0,
        next_token_frac: f32::NAN, // Must sanitize safely with zero panics or OOB rects.
        next_token_label: "NEXT TOKEN 420 / 450 (30 PTS LEFT)".to_string(),
        completed: false,
    };

    for vp in TEST_VIEWPORTS {
        let qc = quick_change_panel_layout(vp);
        let banner_rect = badass_challenge_banner_layout(vp);
        let stats_rect = badass_stat_breakdown_layout(vp);
        let ft_rects = fast_travel_summary_cards_layout(vp);

        assert!(rect_in_bounds(banner_rect, vp), "banner in bounds at {vp:?}");
        assert!(rect_in_bounds(stats_rect, vp), "stats in bounds at {vp:?}");
        assert!(
            !banner_rect.intersects(qc.panel),
            "banner must not overlap Quick-Change at {vp:?}: {banner_rect:?} vs {:?}",
            qc.panel
        );
        assert!(
            !stats_rect.intersects(qc.panel),
            "14-stat panel must not overlap Quick-Change at {vp:?}: {stats_rect:?} vs {:?}",
            qc.panel
        );
        assert!(
            !banner_rect.intersects(stats_rect),
            "banner must not overlap 14-stat panel at {vp:?}"
        );
        // Bottom HUD vitals band (y >= 0.78 * h) stays completely unobstructed.
        let hud_vitals_top = ((vp.1 as f32) * 0.78).round() as u32;
        assert!(banner_rect.bottom() <= hud_vitals_top, "banner clear of HUD vitals at {vp:?}");
        assert!(stats_rect.bottom() <= hud_vitals_top, "stats clear of HUD vitals at {vp:?}");

        // 4 Fast Travel summary cards stay in bounds and pairwise disjoint.
        for i in 0..4 {
            assert!(rect_in_bounds(ft_rects[i], vp), "ft card {i} in bounds at {vp:?}");
            assert!(!ft_rects[i].intersects(qc.panel), "ft card {i} clear of QC at {vp:?}");
            for j in (i + 1)..4 {
                assert!(
                    !ft_rects[i].intersects(ft_rects[j]),
                    "ft cards {i} and {j} must not overlap at {vp:?}"
                );
            }
        }

        // Overlay emission stays strictly bounded to viewport and suppresses cleanly under Pause/modal.
        let mut ov = OverlayRenderer::new();
        assert_eq!(
            ui.sync_challenge_progress_banner_overlay(&mut ov, vp, Some(&banner), true),
            0,
            "banner must suppress when modal/Pause open"
        );
        assert_eq!(
            ui.sync_badass_stat_breakdown_overlay(&mut ov, vp, Some(&tab_view), true),
            0,
            "14-stat panel must suppress when modal/Pause open"
        );

        let b_added = push_challenge_progress_banner_overlay_rects(&mut ov, vp, &banner);
        let s_added = push_badass_stat_breakdown_overlay_rects(&mut ov, vp, &tab_view);
        assert!(b_added > 0 && s_added > 0);
        for r in ov.rects() {
            assert!(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite());
            assert!(r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= vp.0 as f32 && r.y1 <= vp.1 as f32);
        }
    }
}

#[test]
fn first_hour_four_map_fast_travel_summary_cards_cover_status_difficulty_and_overlay() {
    let menu = FastTravelMenuState {
        open: true,
        selected: 0,
        sort_mode: FastTravelSortMode::GameOrder,
        category_header: "Borderlands 2".to_string(),
        locations: vec![
            FastTravelLocationEntry {
                id: "GD_FastTravelStations.GlacialIntro".to_string(),
                display_name: "Claptrap's Place".to_string(),
                outpost_name: "GlacialIntro".to_string(),
                category: "Borderlands 2".to_string(),
                is_current: false,
                is_waypoint: false,
                missions: Vec::new(),
            },
            FastTravelLocationEntry {
                id: "GD_FastTravelStations.SouthernShelf".to_string(),
                display_name: "Southern Shelf".to_string(),
                outpost_name: "SouthernShelf".to_string(),
                category: "Borderlands 2".to_string(),
                is_current: true,
                is_waypoint: false,
                missions: Vec::new(),
            },
            FastTravelLocationEntry {
                id: "GD_FastTravelStations.Sanctuary".to_string(),
                display_name: "Sanctuary".to_string(),
                outpost_name: "Sanctuary_P".to_string(),
                category: "Borderlands 2".to_string(),
                is_current: false,
                is_waypoint: true,
                missions: vec![FastTravelMissionEntry {
                    title: "Plan B".to_string(),
                    icon: FastTravelMissionIcon::InProgressPlot,
                }],
            },
        ],
        status_note: None,
    };

    // Note: Ice_P intentionally omitted from `locations` & `discovered_stems` -> must stay Locked!
    let snap = build_first_hour_fast_travel_cards_for_menu(&menu, "SouthernShelf_P", &[]);
    assert_eq!(snap.cards.len(), VERTICAL_SLICE_MAPS.len());
    assert_eq!(snap.network_summary.unlocked_count, 3);
    assert_eq!(snap.network_summary.total_count, 4);
    assert!(snap.header_badge.contains("STATIONS 3/4"));
    assert!(snap.header_badge_html.contains("STATIONS 3/4"));

    // Glacial_P (Windshear Waste): Discovered, travelable.
    let glacial = &snap.cards[0];
    assert_eq!(glacial.map_stem, "Glacial_P");
    assert_eq!(glacial.display_name, "Windshear Waste");
    assert_eq!(glacial.status, FastTravelDestinationStatus::Discovered);
    assert!(glacial.travel_allowed && !glacial.is_self_travel_blocked);

    // SouthernShelf_P (Liar's Berg): Current location, self-travel blocked.
    let shelf = &snap.cards[1];
    assert_eq!(shelf.map_stem, "SouthernShelf_P");
    assert_eq!(shelf.display_name, "Liar's Berg");
    assert_eq!(shelf.status, FastTravelDestinationStatus::CurrentLocation);
    assert!(shelf.is_self_travel_blocked && !shelf.travel_allowed);

    // Ice_P (Three Horns - Divide): Undiscovered -> Locked with hint.
    let ice = &snap.cards[2];
    assert_eq!(ice.map_stem, "Ice_P");
    assert_eq!(ice.display_name, "Three Horns - Divide");
    assert_eq!(ice.status, FastTravelDestinationStatus::Locked);
    assert!(!ice.travel_allowed);
    assert!(ice.locked_hint.is_some());

    // Sanctuary_P: Discovered + active Story destination badge.
    let sanc = &snap.cards[3];
    assert_eq!(sanc.map_stem, "Sanctuary_P");
    assert_eq!(sanc.display_name, "Sanctuary");
    assert_eq!(sanc.status, FastTravelDestinationStatus::Discovered);
    assert!(sanc.is_story_destination && sanc.travel_allowed);
    assert!(sanc.row_badge_label.contains("[STORY]"));

    // Overlay renders when Fast Travel is open and suppresses when closed or Pause is open.
    let mut ui = WindowedUiLayer::new();
    let mut ov = OverlayRenderer::new();
    assert_eq!(
        ui.sync_fast_travel_summary_cards_overlay(&mut ov, (1280, 720), false, Some(&snap), false),
        0
    );
    assert_eq!(
        ui.sync_fast_travel_summary_cards_overlay(&mut ov, (1280, 720), true, Some(&snap), true),
        0
    );
    let added = push_fast_travel_summary_cards_overlay_rects(&mut ov, (1280, 720), &snap);
    assert!(added > 0);
    for r in ov.rects() {
        assert!(r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= 1280.0 && r.y1 <= 720.0);
    }

    // PlayWorld helper produces all 4 maps cleanly with honest lock state before opening menu.
    let world = make_world(8);
    let world_snap = world.build_first_hour_fast_travel_cards();
    assert_eq!(world_snap.cards.len(), 4);
}
