//! Wave 31 pure-CPU integration tests: First-Hour UI visual polish — shield/grenade archetype
//! badges, Badass Challenge live progress banner & category summary, 4-map ECHO Map / Fast Travel
//! / Missions tracking clarity, and Sanctuary Pillar finite-bounds hardening.
//!
//! AI-assisted (Antigravity / swarm worker w31-sanc-living).
//! All fixtures are synthetic clean-room values; all UI layouts/palettes remain `UNVERIFIED`.
//! Pure-CPU only: zero `wgpu::Instance` or `request_device` calls.

use ow_host::challenges_movie::{
    BADASS_TIER_REWARD_SCALE, DEFAULT_TIER_REWARD_POINTS, badass_tier_reward_for_tier,
    build_challenge_progress_banner, build_challenge_progress_banner_with_scale,
    format_challenge_category_summary_html, format_challenge_progress_banner_html,
    format_challenge_progress_banner_text, next_badass_token_progress_ratio,
    summarize_challenge_categories,
};
use ow_host::fast_travel_movie::{
    FastTravelDestinationStatus, FastTravelLocationEntry, FastTravelMissionEntry,
    FastTravelMissionIcon, FastTravelStationMeta, format_first_hour_station_row_badge,
    summarize_first_hour_fast_travel,
};
use ow_host::hud_movie::{
    GroundLootCardSnapshot, GroundLootStatRow, HudGroundLootCardView, HudGroundLootStatRow,
    HudLootCompareArrow, format_hud_gear_archetype_badge_html, ground_loot_snapshot_archetype_tag,
    hud_ground_loot_archetype_tag, infer_hud_gear_archetype_tag, truncate_utf8_chars,
};
use ow_host::inventory_movie::status_tabs::ChallengeRowView;
use ow_host::map_movie::{
    FIRST_HOUR_MAP_IDS, MapPoiKind, MapPoiMarker, format_first_hour_map_header_html,
    is_mission_turn_in_marker, summarize_map_mission_markers,
};
use ow_host::missions_movie::{
    MissionRecord, MissionStatus, format_mission_chapter_header_html,
    format_mission_tracking_badge_html, group_missions_by_chapter_or_map,
    summarize_mission_chapter_group,
};
use ow_host::overlay::{ChallengeBannerOverlayView, rects_challenge_progress_banner};
use ow_host::sanctuary_pillar::{Aabb, PillarChoreography, bake_spire_diffuse_rgba};
use ow_host::vendor_movie::{
    GearArchetypeBadge, GearGrenadeDelivery, GearShieldArchetype, VendorCardDetail,
    VendorFunStatLine, format_gear_archetype_badge_html, format_gear_archetype_card_line_html,
    format_vendor_row_html_with_archetype,
};
use ow_host::vendors::VendorRowView;

fn synthetic_vendor_row(title: &str, subtitle: &str) -> VendorRowView {
    VendorRowView::synthetic(
        title,
        subtitle,
        "Uncommon",
        [0.2, 0.9, 0.3],
        250,
        "$",
        false,
        false,
        true,
    )
}

fn synthetic_challenge(
    title: &str,
    category: &str,
    current_tier: u8,
    max_tiers: u8,
    progress: u32,
    goal: u32,
    reward_points: u32,
    completed: bool,
) -> ChallengeRowView {
    ChallengeRowView {
        title: title.to_string(),
        category: category.to_string(),
        description: "Synthetic test challenge".to_string(),
        current_tier,
        max_tiers,
        progress,
        goal,
        reward_points,
        completed,
    }
}

fn synthetic_mission(
    id: &str,
    name: &str,
    status: MissionStatus,
    plot: bool,
    tracked: bool,
    source_index: usize,
) -> MissionRecord {
    MissionRecord {
        id: id.to_string(),
        source_index,
        name: name.to_string(),
        status,
        plot,
        summary: "Synthetic mission summary".to_string(),
        description: "Synthetic description".to_string(),
        turn_in_description: None,
        teaser: None,
        turn_in: "Sanctuary".to_string(),
        level: 4,
        xp: 200,
        credits: 50,
        tracked,
        has_sets: false,
        objectives: Vec::new(),
    }
}

fn synthetic_station(
    id: &str,
    display_name: &str,
    outpost_name: &str,
    discovered: bool,
    send_only: bool,
    is_current: bool,
    is_waypoint: bool,
    missions: Vec<FastTravelMissionEntry>,
) -> FastTravelStationMeta {
    FastTravelStationMeta {
        entry: FastTravelLocationEntry {
            id: id.to_string(),
            display_name: display_name.to_string(),
            outpost_name: outpost_name.to_string(),
            category: "Pandora".to_string(),
            is_current,
            is_waypoint,
            missions,
        },
        discovered,
        send_only,
        discovery_order: 0,
    }
}

// ------------------------------------------------------------------------------------------------ vendor & HUD archetype badges

#[test]
fn vendor_shield_archetypes_cover_all_six_and_ignore_weapons() {
    let cases = [
        ("Amp Shield", "Shield", GearShieldArchetype::Amp, "[AMP]"),
        (
            "Nova Burst",
            "Shield",
            GearShieldArchetype::Nova,
            "[NOVA]",
        ),
        (
            "Roid Spike Plate",
            "Shield",
            GearShieldArchetype::Spike,
            "[SPIKE]",
        ),
        (
            "Turtle Aegis",
            "Shield",
            GearShieldArchetype::Turtle,
            "[TURTLE]",
        ),
        (
            "Booster Matrix",
            "Shield",
            GearShieldArchetype::Booster,
            "[BOOSTER]",
        ),
        (
            "Quick Shell",
            "Shield",
            GearShieldArchetype::FastRecharge,
            "[FAST-RECH]",
        ),
    ];

    assert_eq!(GearShieldArchetype::ALL.len(), 6);
    for (title, ty, expected, tag) in cases {
        let row = synthetic_vendor_row(title, ty);
        let detail = VendorCardDetail {
            type_icon: Some(ty.to_string()),
            fun_stats: if title == "Quick Shell" {
                vec![VendorFunStatLine::bullet("Fast recharge cycle")]
            } else {
                Vec::new()
            },
            ..VendorCardDetail::default()
        };
        let badge = GearArchetypeBadge::infer_from_vendor_card(&row, Some(&detail))
            .expect("shield archetype must classify");
        assert_eq!(badge, GearArchetypeBadge::Shield(expected));
        assert_eq!(badge.short_tag(), tag);
        assert!(badge.is_shield());
        assert!(!badge.summary_hint().is_empty());

        let html = format_gear_archetype_badge_html(&badge);
        assert!(html.contains(tag));
        let card_line = format_gear_archetype_card_line_html(&badge);
        assert!(card_line.contains(expected.summary_hint()));
    }

    // Weapons containing words like "amp" or "nova" must not be tagged as shields.
    let weapon_row = synthetic_vendor_row("Vamped Repeater", "Pistol");
    let weapon_detail = VendorCardDetail {
        type_icon: Some("Pistol".to_string()),
        fun_stats: vec![VendorFunStatLine::bullet("Amped magazine capacity")],
        ..VendorCardDetail::default()
    };
    assert_eq!(
        GearArchetypeBadge::infer_from_vendor_card(&weapon_row, Some(&weapon_detail)),
        None
    );

    // Multi-byte UTF-8 and HTML metacharacters remain safely escaped.
    let utf8_row = synthetic_vendor_row("Nova <Shield> ★ café", "Shield");
    let rendered = format_vendor_row_html_with_archetype(&utf8_row, None, true);
    assert!(rendered.contains("&lt;Shield&gt;"));
    assert!(rendered.contains("[NOVA]"));
    assert!(rendered.contains("café"));
}

#[test]
fn vendor_grenade_delivery_modes_cover_all_five() {
    let cases = [
        ("Lobbed Frag", GearGrenadeDelivery::Lobbed, "[LOBBED]"),
        ("Longbow Transfusion", GearGrenadeDelivery::Longbow, "[LONGBOW]"),
        ("Rubberized Bouncer", GearGrenadeDelivery::Rubberized, "[RUBBER]"),
        ("Homing Seeker", GearGrenadeDelivery::Homing, "[HOMING]"),
        ("Cluster MIRV", GearGrenadeDelivery::Mirv, "[MIRV]"),
    ];

    assert_eq!(GearGrenadeDelivery::ALL.len(), 5);
    for (title, expected, tag) in cases {
        let row = synthetic_vendor_row(title, "Grenade Mod");
        let badge = GearArchetypeBadge::infer_from_vendor_card(&row, None)
            .expect("grenade delivery must classify");
        assert_eq!(badge, GearArchetypeBadge::Grenade(expected));
        assert_eq!(badge.short_tag(), tag);
        assert!(!badge.is_shield());
        let html = format_vendor_row_html_with_archetype(&row, None, false);
        assert!(html.contains(tag));
    }

    // Perk-line fallback when title omits delivery name.
    let row = synthetic_vendor_row("Basic Mod", "Grenade Mod");
    let detail = VendorCardDetail {
        type_icon: Some("Grenade".to_string()),
        fun_stats: vec![VendorFunStatLine::bullet("Splits into child grenades on impact")],
        ..VendorCardDetail::default()
    };
    assert_eq!(
        GearArchetypeBadge::infer_from_vendor_card(&row, Some(&detail)),
        Some(GearArchetypeBadge::Grenade(GearGrenadeDelivery::Mirv))
    );
}

#[test]
fn hud_archetype_tags_delegate_cleanly_and_stay_utf8_safe() {
    let card = HudGroundLootCardView {
        title: "Longbow Test Mod".to_string(),
        item_kind_label: "Grenade Mod".to_string(),
        stat_rows: vec![HudGroundLootStatRow::new(
            "Damage",
            "120",
            HudLootCompareArrow::Better,
        )],
        ..HudGroundLootCardView::default()
    };
    let tag = hud_ground_loot_archetype_tag(&card).expect("longbow tag expected");
    assert_eq!(tag.tag, "[LONGBOW]");
    assert!(!tag.is_shield);

    let html = format_hud_gear_archetype_badge_html(&tag);
    assert!(html.is_ascii());
    assert!(html.contains("[LONGBOW]"));

    let snap = GroundLootCardSnapshot {
        title: "Basic Plate".to_string(),
        item_type: "Shield".to_string(),
        stat_rows: vec![GroundLootStatRow::new("Booster Chance", "12%", 1)],
        ..GroundLootCardSnapshot::default()
    };
    let shield_tag = ground_loot_snapshot_archetype_tag(&snap).expect("booster tag expected");
    assert_eq!(shield_tag.tag, "[BOOSTER]");
    assert!(shield_tag.is_shield);

    assert_eq!(
        infer_hud_gear_archetype_tag("Shotgun", "Nova Blaster", &[]),
        None
    );

    // Multi-byte UTF-8 truncation never splits a scalar value or panics.
    assert_eq!(truncate_utf8_chars("ééééé", 4), "é...");
    assert_eq!(truncate_utf8_chars("★★", 2), "★★");
    assert_eq!(truncate_utf8_chars("abcdef", 0), "");
    assert_eq!(truncate_utf8_chars("abcdef", 2), "ab");
}

// ------------------------------------------------------------------------------------------------ badass challenges & overlay banner

#[test]
fn badass_challenge_progress_banner_and_category_summary_handle_bounds_and_overflow() {
    assert_eq!(DEFAULT_TIER_REWARD_POINTS, [1, 5, 10, 25, 50]);
    assert_eq!(BADASS_TIER_REWARD_SCALE, [1, 5, 10, 25, 100]);
    assert_eq!(badass_tier_reward_for_tier(0), 0);
    assert_eq!(badass_tier_reward_for_tier(1), 1);
    assert_eq!(badass_tier_reward_for_tier(2), 5);
    assert_eq!(badass_tier_reward_for_tier(3), 10);
    assert_eq!(badass_tier_reward_for_tier(4), 25);
    assert_eq!(badass_tier_reward_for_tier(5), 100);
    assert_eq!(badass_tier_reward_for_tier(9), 0);

    // Next-token ratio across zero, mid, and u32::MAX stays strictly finite in 0.0..=1.0.
    for rank in [0u32, 1, 4, 5, 16, 17, 500, u32::MAX - 1, u32::MAX] {
        let (prev, next, ratio) = next_badass_token_progress_ratio(rank);
        assert!(ratio.is_finite(), "non-finite ratio for rank {rank}");
        assert!(
            (0.0..=1.0).contains(&ratio),
            "ratio out of range for rank {rank}: {ratio}"
        );
        assert!(next >= prev);
    }

    let row_t5 = synthetic_challenge("Close <Quarters>", "Shotgun", 4, 5, 300, 500, 50, false);
    let banner_default = build_challenge_progress_banner(&row_t5, 10, 1);
    assert_eq!(banner_default.tier_label, "T5");
    assert_eq!(banner_default.progress_label, "300 / 500");
    assert_eq!(banner_default.bar_reward_points, 50);

    let banner_canon = build_challenge_progress_banner_with_scale(&row_t5, 10, 1, true);
    assert_eq!(banner_canon.bar_reward_points, 100);
    assert_eq!(banner_canon.bar_reward_label, "+100 BAR");
    let text = format_challenge_progress_banner_text(&banner_canon);
    assert!(text.contains("[T5]"));
    assert!(text.contains("300 / 500"));
    assert!(text.contains("+100 BAR"));
    assert!(text.contains("1 ready"));

    let html = format_challenge_progress_banner_html(&banner_canon);
    assert!(html.contains("&lt;Quarters&gt;"));
    assert!(html.contains("+100 BAR"));

    let completed_row = synthetic_challenge("All Done", "  ", 5, 5, 100, 100, 0, true);
    let banner_done = build_challenge_progress_banner_with_scale(&completed_row, 99, 0, true);
    assert_eq!(banner_done.category, "General");
    assert_eq!(banner_done.bar_reward_label, "MAX");
    assert_eq!(banner_done.ratio_01, 1.0);

    let rows = vec![
        row_t5,
        synthetic_challenge("Second Shotgun", "shotgun", 2, 5, 5, 10, 5, false),
        completed_row,
    ];
    let summaries = summarize_challenge_categories(&rows);
    assert_eq!(summaries.len(), 2);
    assert_eq!(summaries[0].category, "Shotgun");
    assert_eq!(summaries[0].total_challenges, 2);
    assert_eq!(summaries[0].total_tiers_completed, 6);
    assert_eq!(summaries[0].total_tiers_possible, 10);
    assert_eq!(summaries[0].percent_u32(), 60);
    assert_eq!(summaries[1].category, "General");
    assert_eq!(summaries[1].completed_challenges, 1);

    let cat_html = format_challenge_category_summary_html(&summaries);
    assert!(cat_html.contains("Shotgun: 0/2 (60%)"));
    assert!(cat_html.contains("General: 1/1 (100%)"));
    assert!(format_challenge_category_summary_html(&[]).contains("No challenges tracked"));
}

#[test]
fn overlay_challenge_progress_banner_clamps_non_finite_and_bounds_rects() {
    let view = ChallengeBannerOverlayView {
        title: "Pistol Kills".to_string(),
        tier_label: "T3".to_string(),
        progress_label: "25 / 50".to_string(),
        reward_label: "+10 BAR".to_string(),
        progress_frac: f32::NAN,
        next_token_frac: f32::INFINITY,
        next_token_label: "TOKEN 12 / 17".to_string(),
        completed: false,
    };
    let rects = rects_challenge_progress_banner(1280, 720, &view);
    assert!(!rects.is_empty());
    for r in &rects {
        assert!(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite());
        assert!(r.x0 >= 0.0 && r.y0 >= 0.0 && r.x1 <= 1280.0 && r.y1 <= 720.0);
    }

    assert!(rects_challenge_progress_banner(0, 720, &view).is_empty());
    assert!(rects_challenge_progress_banner(1280, 0, &view).is_empty());
    let blank = ChallengeBannerOverlayView {
        title: "   ".to_string(),
        ..view.clone()
    };
    assert!(rects_challenge_progress_banner(1280, 720, &blank).is_empty());

    let done_view = ChallengeBannerOverlayView {
        progress_frac: 99.0,
        next_token_frac: -5.0,
        completed: true,
        ..view
    };
    let done_rects = rects_challenge_progress_banner(640, 360, &done_view);
    assert!(!done_rects.is_empty());
    assert!(done_rects.iter().all(|r| r.x1 <= 640.0 && r.y1 <= 360.0));
}

// ------------------------------------------------------------------------------------------------ 4-map ECHO map, fast travel & missions

#[test]
fn first_hour_four_maps_show_mission_and_fast_travel_clarity() {
    assert_eq!(
        FIRST_HOUR_MAP_IDS,
        ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"]
    );
    assert!(is_mission_turn_in_marker(MapPoiKind::MissionTurnIn));
    assert!(!is_mission_turn_in_marker(MapPoiKind::MissionWaypoint));

    let markers = vec![
        MapPoiMarker::new("story_1", MapPoiKind::MissionWaypoint, "Main Goal", [0.0, 0.0, 0.0])
            .with_subtitle("Main Story"),
        MapPoiMarker::new("story_turnin", MapPoiKind::MissionTurnIn, "Report In", [100.0, 0.0, 0.0])
            .with_subtitle("Story Turn-In"),
        MapPoiMarker::new("side_1", MapPoiKind::MissionAvailable, "Side Bounty", [200.0, 0.0, 0.0])
            .with_subtitle("Optional"),
        MapPoiMarker::new("side_turnin", MapPoiKind::MissionTurnIn, "Bounty Done", [300.0, 0.0, 0.0])
            .with_subtitle("Optional side task"),
    ];
    let map_sum = summarize_map_mission_markers("Sanctuary_P", &markers);
    assert_eq!(map_sum.main_active, 1);
    assert_eq!(map_sum.main_turn_in, 1);
    assert_eq!(map_sum.optional_active, 1);
    assert_eq!(map_sum.optional_turn_in, 1);
    assert_eq!(map_sum.total_turn_in(), 2);
    assert_eq!(map_sum.total_active(), 2);
    let badge_txt = map_sum.format_badge_text();
    assert!(badge_txt.contains("MAIN TURN-IN 1"));
    assert!(badge_txt.contains("OPT TURN-IN 1"));
    let map_hdr = format_first_hour_map_header_html("Sanctuary_P", &markers);
    assert!(map_hdr.contains("Sanctuary"));
    assert!(map_hdr.contains("[MAIN TURN-IN 1]"));

    let stations = vec![
        synthetic_station(
            "windshearwaste",
            "Windshear Waste",
            "Glacial_P",
            false,
            true,
            false,
            false,
            Vec::new(),
        ),
        synthetic_station(
            "southernshelf",
            "Southern Shelf",
            "SouthernShelf_P",
            true,
            false,
            false,
            true,
            vec![FastTravelMissionEntry {
                title: "Reach Town".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            }],
        ),
        synthetic_station(
            "threehornsdivide",
            "Three Horns - Divide",
            "Ice_P",
            true,
            false,
            true,
            false,
            Vec::new(),
        ),
        synthetic_station(
            "sanctuary",
            "Sanctuary",
            "Sanctuary_P",
            true,
            false,
            false,
            true,
            vec![FastTravelMissionEntry {
                title: "Check In".to_string(),
                icon: FastTravelMissionIcon::TurnIn,
            }],
        ),
    ];
    let ft_sum = summarize_first_hour_fast_travel(&stations);
    assert_eq!(ft_sum.unlocked_count, 3);
    assert_eq!(ft_sum.total_count, 4);
    assert!((ft_sum.ratio_01() - 0.75).abs() < 1e-6);
    assert_eq!(ft_sum.current_region.as_deref(), Some("Three Horns - Divide"));
    assert_eq!(ft_sum.active_mission_destination.as_deref(), Some("Sanctuary"));
    assert!(ft_sum.active_mission_is_turn_in);
    assert!(ft_sum.format_header_badge().contains("STATIONS 3/4"));
    assert!(ft_sum.format_header_badge().contains("TURN IN: Sanctuary"));
    assert!(ft_sum.format_header_badge_html().contains("STATIONS 3/4"));

    let row_lbl = format_first_hour_station_row_badge(
        &stations[3].entry,
        FastTravelDestinationStatus::Discovered,
        true,
    );
    assert!(row_lbl.contains("[TRACKED - TURN IN]"));
    assert!(row_lbl.contains("[STORY]"));
    let locked_lbl = format_first_hour_station_row_badge(
        &stations[0].entry,
        FastTravelDestinationStatus::Locked,
        true,
    );
    assert!(!locked_lbl.contains("[STORY]"));

    let empty_ft = summarize_first_hour_fast_travel(&[]);
    assert_eq!(empty_ft.unlocked_count, 0);
    assert_eq!(empty_ft.ratio_01(), 0.0);

    // Missions chapter grouping + badges.
    let missions = vec![
        synthetic_mission("m1", "Story Turn-In", MissionStatus::TurnIn, true, true, 0),
        synthetic_mission("m2", "Story Active", MissionStatus::Active, true, false, 1),
        synthetic_mission("m3", "Side Quest", MissionStatus::Active, false, false, 2),
        synthetic_mission("m4", "Side Done", MissionStatus::TurnIn, false, false, 3),
    ];
    let groups = group_missions_by_chapter_or_map(&missions, None, false);
    assert_eq!(groups.len(), 1);
    let ch_sum = summarize_mission_chapter_group(&groups[0]);
    assert!(ch_sum.has_pinned);
    assert_eq!(ch_sum.main_turn_in, 1);
    assert_eq!(ch_sum.main_active, 1);
    assert_eq!(ch_sum.optional_turn_in, 1);
    assert_eq!(ch_sum.optional_active, 1);
    assert!(ch_sum.badge_text().starts_with("* ["));
    let ch_hdr = format_mission_chapter_header_html(&groups[0]);
    assert!(ch_hdr.contains("[MAIN TURN-IN 1]"));
    assert!(ch_hdr.contains("[OPT 1]"));

    let badge_main_ti = format_mission_tracking_badge_html(&missions[0]);
    assert!(badge_main_ti.contains("[MAIN STORY]"));
    assert!(badge_main_ti.contains("[TURN-IN READY]"));
    let badge_opt = format_mission_tracking_badge_html(&missions[2]);
    assert!(badge_opt.contains("[OPTIONAL]"));
    assert!(badge_opt.contains("[ACTIVE]"));
}

// ------------------------------------------------------------------------------------------------ sanctuary pillar audit

#[test]
fn sanctuary_pillar_bounds_and_choreography_reject_non_finite_inputs() {
    assert_eq!(Aabb::from_points(&[]), None);
    assert_eq!(Aabb::from_points(&[[f32::NAN, 0.0, 0.0]]), None);
    assert_eq!(Aabb::from_points(&[[f32::INFINITY, 0.0, 0.0]]), None);
    let valid = Aabb::from_points(&[[-1.0, 2.0, -3.0], [4.0, -5.0, 6.0]]).expect("valid aabb");
    assert_eq!(valid.min, [-1.0, -5.0, -3.0]);
    assert_eq!(valid.max, [4.0, 2.0, 6.0]);

    assert!(bake_spire_diffuse_rgba(0, 1, &[], 1, 1, &[0, 0, 0, 255], 0, [1.0, 1.0, 0.0, 0.0]).is_err());
    assert!(bake_spire_diffuse_rgba(1, 1, &[0, 0, 0, 255], 1, 1, &[0, 0, 0, 255], 3, [1.0, 1.0, 0.0, 0.0]).is_err());
    assert!(bake_spire_diffuse_rgba(1, 1, &[0, 0, 0, 255], 1, 1, &[0, 0, 0, 255], 0, [f32::NAN, 1.0, 0.0, 0.0]).is_err());

    let mut choreo = PillarChoreography::default();
    choreo.step(f32::NAN);
    choreo.step(f32::INFINITY);
    choreo.step(-10.0);
    assert!(choreo.stage_elapsed_sec().is_finite());
    assert_eq!(choreo.stage_elapsed_sec(), 0.0);
}
