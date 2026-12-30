//! Wave 22B #3 E2E parity tests covering ECHO Map, Mission Log, Maya Skill Tree, and Badass Rank
//! & Challenges helpers. All fixtures are synthetic clean-room values (`AGENTS.md` rule 9).
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::collections::BTreeMap;

use ow_host::challenges_movie::{
    CHALLENGE_TIER_COUNT, ChallengeTierProgress, DEFAULT_TIER_REWARD_POINTS, TrackedChallenge,
    badass_rank_threshold_for_token, badass_tokens_earned_for_rank, next_badass_token_threshold,
    rank_points_to_next_token,
};
use ow_host::inventory_movie::status_tabs::{
    ChallengeRowView, MayaSkillTreeState, SkillBranchDesc, SkillNodeDesc,
};
use ow_host::map_movie::{
    DEFAULT_WAYPOINT_CLEAR_RADIUS_UU, FIRST_HOUR_MAP_IDS, MAP_VIEWPORT_DEFAULT_ZOOM,
    MAP_VIEWPORT_MAX_ZOOM, MAP_VIEWPORT_MIN_ZOOM, MapCustomWaypoint, MapPoiKind, MapViewportState,
    MapZonePortalMarker, all_first_hour_zone_portals, first_hour_map_bounds,
    first_hour_portal_destination, first_hour_zone_portals,
};
use ow_host::missions_movie::{
    MissionChapterGroup, MissionLogController, MissionObjectiveRecord, MissionRecord,
    MissionRewardItemPreview, MissionRewardPreview, MissionStatus, format_objective_entry,
    format_objectives_block_html, format_objectives_block_text, group_missions_by_chapter_or_map,
    pin_active_mission,
};
use ow_host::skill_effects::MayaSkillId;
use ow_host::skills_movie::{
    PhaselockSummaryCard, SKILL_COLOR_CLASS_MOD, SKILL_COLOR_CURRENT, SKILL_COLOR_MAXED,
    apply_maya_ranks_to_tree, build_phaselock_summary_card, format_com_boosted_rank_plain,
    format_com_boosted_rank_tooltip, points_needed_for_tier,
};
use ow_host::ui::ClipBounds;

fn assert_send_sync<T: Send + Sync>() {}

fn synth_mission(
    id: &str,
    source_index: usize,
    name: &str,
    status: MissionStatus,
    tracked: bool,
    plot: bool,
) -> MissionRecord {
    MissionRecord {
        id: id.to_string(),
        source_index,
        name: name.to_string(),
        status,
        plot,
        summary: "Synthetic clean-room mission summary.".to_string(),
        description: "Synthetic clean-room mission description.".to_string(),
        turn_in_description: None,
        teaser: None,
        turn_in: "Synth Contact".to_string(),
        level: 5,
        xp: 250,
        credits: 100,
        tracked,
        has_sets: false,
        objectives: vec![],
    }
}

fn synth_maya_tree_with_points(level: u32, available: u32) -> MayaSkillTreeState {
    let mut tree = MayaSkillTreeState::new_maya_fallback(level);
    tree.set_available_points(available);
    tree
}

#[test]
fn all_wave22_echo_types_are_send_and_sync() {
    assert_send_sync::<MapViewportState>();
    assert_send_sync::<MapCustomWaypoint>();
    assert_send_sync::<MapZonePortalMarker>();
    assert_send_sync::<MissionRewardPreview>();
    assert_send_sync::<MissionChapterGroup>();
    assert_send_sync::<PhaselockSummaryCard>();
    assert_send_sync::<ChallengeTierProgress>();
}

#[test]
fn map_viewport_pan_zoom_clamping_smoothing_and_nan_guards() {
    let glacial_bounds = first_hour_map_bounds("Glacial_P").expect("Glacial_P bounds");
    let mut vp = MapViewportState::for_first_hour_map("Glacial_P");
    assert_eq!(vp.zoom(), MAP_VIEWPORT_DEFAULT_ZOOM);
    assert_eq!(vp.pan_xy(), [0.0, 0.0]);
    assert_eq!(vp.bounds(), Some(glacial_bounds));

    // Zoom clamps strictly to 0.5..=4.0 and ignores NaN / Inf.
    assert_eq!(vp.set_zoom(0.1), MAP_VIEWPORT_MIN_ZOOM);
    assert_eq!(vp.set_zoom(9.5), MAP_VIEWPORT_MAX_ZOOM);
    assert_eq!(vp.set_zoom(f64::NAN), MAP_VIEWPORT_MAX_ZOOM);
    assert_eq!(vp.set_zoom(f64::INFINITY), MAP_VIEWPORT_MAX_ZOOM);
    assert_eq!(vp.set_zoom(f64::NEG_INFINITY), MAP_VIEWPORT_MAX_ZOOM);
    assert_eq!(vp.zoom_by(-2.0), MAP_VIEWPORT_MAX_ZOOM);
    assert_eq!(vp.zoom_by(0.0), MAP_VIEWPORT_MAX_ZOOM);
    assert_eq!(vp.zoom_by(f64::NAN), MAP_VIEWPORT_MAX_ZOOM);
    assert_eq!(vp.zoom_by(0.25), 1.0);

    // At minimum zoom (0.5x) pan locks cleanly to center.
    vp.set_zoom(0.5);
    assert_eq!(vp.pan_half_extents(), [0.0, 0.0]);
    assert_eq!(vp.pan_by(500.0, -500.0), [0.0, 0.0]);

    // Zooming in opens symmetric pan bounds strictly monotonically.
    vp.set_zoom(1.0);
    let ext_1x = vp.pan_half_extents();
    vp.set_zoom(4.0);
    let ext_4x = vp.pan_half_extents();
    assert!(ext_4x[0] > ext_1x[0] && ext_1x[0] > 0.0);
    assert!(ext_4x[1] > ext_1x[1] && ext_1x[1] > 0.0);

    // Panning clamps against map bounds and ignores non-finite deltas.
    let clamped = vp.pan_by(99_999.0, -99_999.0);
    assert!((clamped[0] - ext_4x[0]).abs() < 1.0e-9);
    assert!((clamped[1] + ext_4x[1]).abs() < 1.0e-9);
    assert_eq!(vp.pan_by(f64::NAN, f64::INFINITY), clamped);

    // Direct set_pan sanitizes NaN/Inf to 0.0.
    assert_eq!(vp.set_pan([f64::NAN, f64::NEG_INFINITY]), [0.0, 0.0]);

    // Smooth interpolation converges cleanly toward clamped targets.
    vp.reset();
    assert_eq!(vp.set_target_zoom(10.0), MAP_VIEWPORT_MAX_ZOOM);
    vp.set_target_pan([1000.0, -1000.0]);
    vp.step_smooth(0.5);
    assert!(vp.zoom() > 1.0 && vp.zoom() < MAP_VIEWPORT_MAX_ZOOM);
    assert!(vp.pan_xy()[0].is_finite() && vp.pan_xy()[1].is_finite());
    assert!(vp.pan_xy()[0] > 0.0 && vp.pan_xy()[1] < 0.0);
    vp.step_smooth(f64::NAN); // non-finite alpha snaps cleanly to clamped targets
    assert_eq!(vp.zoom(), MAP_VIEWPORT_MAX_ZOOM);
    assert!((vp.pan_xy()[0] - ext_4x[0]).abs() < 1.0e-9);

    // Invalid bounds fall back safely without panicking.
    vp.set_bounds(Some(ClipBounds {
        x_min: 10.0,
        x_max: 5.0,
        y_min: f64::NAN,
        y_max: 1.0,
    }));
    assert_eq!(vp.bounds(), None);
    vp.set_pan([100_000.0, -100_000.0]);
    assert!(vp.pan_xy()[0].abs() <= 4096.0);
    assert!(vp.pan_xy()[1].abs() <= 4096.0);
}

#[test]
fn map_custom_waypoint_toggle_clamp_and_finite_guard() {
    let bounds = first_hour_map_bounds("Sanctuary_P");
    let centre = [0.0, 0.0];
    let mut wp = MapCustomWaypoint::default();
    assert!(!wp.active);
    assert!(wp.to_pin().is_none());
    assert!(wp.to_poi_marker().is_none());

    // Rejects non-finite placement cleanly when inactive.
    assert!(!wp.place([f64::NAN, 128.0], 0.0, centre, bounds, "Bad"));
    assert!(!wp.place([128.0, f64::INFINITY], 0.0, centre, bounds, "Bad"));
    assert!(!wp.place([128.0, 128.0], f64::NEG_INFINITY, centre, bounds, "Bad"));
    assert!(!wp.active);

    // Places and clamps movie coordinate against bounds.
    assert!(wp.toggle_at(
        [200_000.0, 200_000.0],
        12.0,
        centre,
        bounds,
        DEFAULT_WAYPOINT_CLEAR_RADIUS_UU,
        "   ",
    ));
    assert!(wp.active);
    assert!(wp.clamped_to_bounds);
    assert_eq!(wp.label, MapPoiKind::CustomWaypoint.fallback_label());
    let pin = wp.to_pin().expect("active pin");
    assert_eq!(MapCustomWaypoint::from_pin(&pin).active, true);
    let poi = wp.to_poi_marker().expect("active poi");
    assert_eq!(poi.kind, MapPoiKind::CustomWaypoint);

    // Non-finite toggle preserves existing active waypoint state.
    let saved_xy = wp.world_xy;
    assert!(wp.toggle_at(
        [f64::NAN, 0.0],
        0.0,
        centre,
        bounds,
        DEFAULT_WAYPOINT_CLEAR_RADIUS_UU,
        "Keep",
    ));
    assert_eq!(wp.world_xy, saved_xy);

    // Move outside clear radius replaces; toggle within clear radius clears.
    assert!(wp.toggle_at(
        [1024.0, 2048.0],
        64.0,
        centre,
        bounds,
        DEFAULT_WAYPOINT_CLEAR_RADIUS_UU,
        "North Gate",
    ));
    assert_eq!(wp.label, "North Gate");
    assert!(!wp.toggle_at(
        [1100.0, 2100.0],
        64.0,
        centre,
        bounds,
        DEFAULT_WAYPOINT_CLEAR_RADIUS_UU,
        "Clear Me",
    ));
    assert!(!wp.active);
    assert!(!wp.clear());
}

#[test]
fn map_first_hour_zone_portals_cover_bidirectional_chain() {
    let expected_edges = [
        ("Glacial_P", "SouthernShelf_P"),
        ("SouthernShelf_P", "Glacial_P"),
        ("SouthernShelf_P", "Ice_P"),
        ("Ice_P", "SouthernShelf_P"),
        ("Ice_P", "Sanctuary_P"),
        ("Sanctuary_P", "Ice_P"),
    ];
    let all = all_first_hour_zone_portals();
    assert_eq!(all.len(), expected_edges.len());

    for (from, to) in expected_edges {
        let portal = first_hour_portal_destination(from, to)
            .unwrap_or_else(|| panic!("missing portal {from} -> {to}"));
        assert!(portal.bidirectional);
        assert_eq!(portal.landmark_frame, "transition");
        assert!(portal.movie_xy[0].is_finite() && portal.movie_xy[1].is_finite());
        let b = first_hour_map_bounds(from).expect("bounds");
        assert!(portal.movie_xy[0] >= b.x_min && portal.movie_xy[0] <= b.x_max);
        assert!(portal.movie_xy[1] >= b.y_min && portal.movie_xy[1] <= b.y_max);
        let poi = portal.to_poi_marker([0.0, 0.0]);
        assert_eq!(poi.kind, MapPoiKind::LevelTransition);
        assert_eq!(poi.kind.landmark_frame(), "transition");
    }

    assert_eq!(FIRST_HOUR_MAP_IDS.len(), 4);
    assert!(first_hour_zone_portals("Unknown_P").is_empty());
    assert!(first_hour_portal_destination("Glacial_P", "Sanctuary_P").is_none());
    assert_eq!(first_hour_zone_portals("southernshelf_p").len(), 2);
}

#[test]
fn missions_reward_preview_pinning_grouping_and_objective_formatting() {
    let reward = MissionRewardPreview::new(500, 225, 8)
        .with_item_summary_tag("  Rare Sidearm <Test>  ");
    assert_eq!(reward.xp, 500);
    assert_eq!(reward.cash(), 225);
    assert_eq!(reward.credits, 225);
    assert_eq!(reward.eridium, 8);
    assert_eq!(reward.item_summary_tag(), Some("Rare Sidearm <Test>"));
    assert!(reward.has_any_reward());
    let summary = reward.format_summary_line(120);
    assert!(summary.contains("XP: 500"));
    assert!(summary.contains("Cash: $225"));
    assert!(summary.contains("Eridium: ER 8"));
    assert!(summary.contains("Rare Sidearm <Test>"));
    let html = reward.format_flash_html(64);
    assert!(html.contains("&lt;Test&gt;"));
    assert!(!html.contains("<Test>"));

    // Blank summary tag normalizes to None; attached item synthesizes fallback tag.
    let reward_item = MissionRewardPreview::new(100, 50, 0)
        .with_item_summary_tag("   ")
        .with_item(MissionRewardItemPreview {
            title: "Synth Carbine".to_string(),
            rarity_name: "Uncommon".to_string(),
            rarity_color_hex: "#00FF00".to_string(),
            item_type: "Rifle".to_string(),
            level: 6,
        });
    assert_eq!(reward_item.item_summary_tag(), None);
    assert_eq!(
        reward_item.resolved_item_summary_tag().as_deref(),
        Some("Uncommon Rifle")
    );
    assert!(!MissionRewardPreview::default().has_any_reward());

    // Pinning and chapter/map grouping.
    let mut missions = vec![
        synth_mission("glacial_01", 0, "Synth Intro", MissionStatus::Active, true, true),
        synth_mission("sanct_01", 1, "Synth Hub Errand", MissionStatus::TurnIn, false, false),
        synth_mission("sanct_02", 2, "Synth Hub Side", MissionStatus::Active, false, false),
        synth_mission("shelf_01", 3, "Synth Done", MissionStatus::Complete, false, false),
        synth_mission("ice_01", 4, "Synth Hidden", MissionStatus::NotStarted, false, false),
    ];
    // Cannot pin Complete or NotStarted missions; existing pin stays intact.
    assert_eq!(pin_active_mission(&mut missions, "shelf_01"), None);
    assert_eq!(pin_active_mission(&mut missions, "ice_01"), None);
    assert!(missions[0].tracked);

    // Pinning Sanctuary mission switches tracking cleanly.
    assert_eq!(
        pin_active_mission(&mut missions, "sanct_02"),
        Some("sanct_02".to_string())
    );
    assert!(!missions[0].tracked && missions[2].tracked);

    let mut overrides = BTreeMap::new();
    overrides.insert("sanct_01".to_string(), "Chapter 2 - Hub".to_string());
    overrides.insert("sanct_02".to_string(), "Chapter 2 - Hub".to_string());
    let groups = group_missions_by_chapter_or_map(&missions, Some(&overrides), true);
    assert_eq!(groups.len(), 2);
    // Group containing pinned mission appears first, and pinned mission leads inside its group.
    assert_eq!(groups[0].group_label, "Chapter 2 - Hub");
    assert_eq!(groups[0].pinned_count, 1);
    assert_eq!(groups[0].missions[0].id, "sanct_02");
    assert_eq!(groups[0].missions[1].id, "sanct_01");
    assert_eq!(groups[1].group_label, "Windshear Waste");

    // Controller pinning & revision tracking.
    let mut ctrl = MissionLogController::new(missions, 5, 40);
    let rev_before = ctrl.revision();
    assert_eq!(ctrl.pin_mission_by_id("sanct_02"), Some("sanct_02".to_string()));
    assert_eq!(ctrl.revision(), rev_before); // no churn when already pinned
    assert_eq!(ctrl.pin_mission_by_id("glacial_01"), Some("glacial_01".to_string()));
    assert!(ctrl.revision() > rev_before);
    assert_eq!(ctrl.grouped_by_map(Some(&overrides))[0].group_label, "Windshear Waste");

    // Objective formatting: completed vs optional vs progress clamp.
    let objectives = vec![
        MissionObjectiveRecord {
            text: "Activate beacon".to_string(),
            progress: 1,
            count: 1,
            done: true,
            optional: false,
        },
        MissionObjectiveRecord {
            text: "Collect cells".to_string(),
            progress: 9,
            count: 3,
            done: false,
            optional: true,
        },
        MissionObjectiveRecord {
            text: "Bonus cache".to_string(),
            progress: 1,
            count: 1,
            done: true,
            optional: true,
        },
    ];
    let done_req = format_objective_entry(&objectives[0]);
    assert!(done_req.is_done && !done_req.is_optional);
    assert_eq!(done_req.text, "[DONE] Activate beacon");
    assert!(done_req.html.contains("<s>") && done_req.html.contains("#8A929A"));

    let active_opt = format_objective_entry(&objectives[1]);
    assert!(!active_opt.is_done && active_opt.is_optional);
    assert_eq!(active_opt.progress_label.as_deref(), Some("3/3"));
    assert!(active_opt.text.contains("[OPTIONAL]") && active_opt.text.contains("3/3"));
    assert!(active_opt.html.contains("#A4E8F3"));

    let block_text = format_objectives_block_text(&objectives);
    let block_html = format_objectives_block_html(&objectives);
    assert_eq!(block_text.lines().count(), 3);
    assert_eq!(block_html.lines().count(), 3);
}

#[test]
fn skills_tier_gates_com_tooltip_and_phaselock_summary_card() {
    let mut tree = synth_maya_tree_with_points(10, 5);
    assert_eq!(points_needed_for_tier(&tree.branches()[0], 0), 0);
    assert_eq!(points_needed_for_tier(&tree.branches()[0], 1), 5);
    assert_eq!(points_needed_for_tier(&tree.branches()[0], 2), 10);
    assert_eq!(points_needed_for_tier(&tree.branches()[0], 5), 25);

    // Spend Action Skill + 3 points into tier 0 of Motion -> tier 1 needs 2 more points.
    tree.allocate_action_skill().expect("unlock phaselock");
    let _ = tree.select_tree(0);
    let _ = tree.select_cursor(0);
    for _ in 0..3 {
        tree.allocate_selected().expect("spend motion tier 0");
    }
    assert_eq!(points_needed_for_tier(&tree.branches()[0], 1), 2);
    assert_eq!(points_needed_for_tier(&tree.branches()[0], 2), 7);

    // Custom unlock steps (overflow-safe).
    let custom_branch = SkillBranchDesc {
        name: "Custom".to_string(),
        accent_rgb: 0x33FFFF,
        tier_unlock_steps: vec![4, 6],
        nodes: vec![SkillNodeDesc {
            id: "c0".to_string(),
            name: "Node Zero".to_string(),
            summary: String::new(),
            description_html: String::new(),
            icon_url: String::new(),
            tier: 0,
            column: 0,
            rank: 4,
            max_rank: 5,
            is_kill_skill: false,
            is_action_skill: false,
            stats_by_grade: vec![],
        }],
    };
    assert_eq!(points_needed_for_tier(&custom_branch, 0), 0);
    assert_eq!(points_needed_for_tier(&custom_branch, 1), 0);
    assert_eq!(points_needed_for_tier(&custom_branch, 2), 6);

    // +COM boosted-rank tooltip formatter (11/5 with #33FFFF cyan accent).
    assert_eq!(format_com_boosted_rank_plain(5, 6, 5), "5 + 6 = 11/5");
    assert_eq!(format_com_boosted_rank_plain(5, 10, 5), "5 + 6 = 11/5"); // clamped to 11
    assert_eq!(format_com_boosted_rank_plain(3, 4, 5), "3 + 4 = 7/5");
    assert_eq!(format_com_boosted_rank_plain(5, 0, 5), "5/5");
    assert_eq!(
        format_com_boosted_rank_plain(0, 6, 5),
        "0/5 (+6 inactive; invest 1 point)"
    );

    let boosted_html = format_com_boosted_rank_tooltip(5, 6, 5);
    assert!(boosted_html.contains(SKILL_COLOR_CLASS_MOD));
    assert!(boosted_html.contains("5 + 6 = 11/5"));

    let maxed_html = format_com_boosted_rank_tooltip(5, 0, 5);
    assert!(maxed_html.contains(SKILL_COLOR_MAXED) && maxed_html.contains("5/5"));

    let partial_html = format_com_boosted_rank_tooltip(3, 0, 5);
    assert!(partial_html.contains(SKILL_COLOR_CURRENT) && partial_html.contains("3/5"));

    let untrained_com = format_com_boosted_rank_tooltip(0, 5, 5);
    assert!(untrained_com.contains(SKILL_COLOR_CLASS_MOD) && untrained_com.contains("inactive"));

    // Live Phaselock summary card reflects Suspension/Quicken/Converge changes.
    let base_card = build_phaselock_summary_card(&tree);
    assert_eq!(base_card.title, "Phaselock");
    assert!(base_card.duration_sec.is_finite() && base_card.cooldown_sec.is_finite());
    assert!(base_card.plain_summary.contains("Phaselock:"));
    assert!(base_card.flash_html.contains("duration"));

    // Invest into Motion up to Suspension + Converge + Sub-Sequence + Thoughtlock.
    let mut maya = synth_maya_tree_with_points(40, 27);
    apply_maya_ranks_to_tree(
        &mut maya,
        true,
        &[
            (MayaSkillId::Ward, 5),
            (MayaSkillId::Suspension, 5),
            (MayaSkillId::Fleet, 5),
            (MayaSkillId::Converge, 1),
            (MayaSkillId::Inertia, 4),
            (MayaSkillId::SubSequence, 5),
            (MayaSkillId::Thoughtlock, 1),
        ],
    )
    .expect("apply maya motion ranks");
    let upgraded_card = build_phaselock_summary_card(&maya);
    assert_eq!(upgraded_card.title, "Thoughtlock");
    assert!(upgraded_card.thoughtlock_active);
    assert!(upgraded_card.duration_sec > base_card.duration_sec);
    assert!(upgraded_card.cooldown_sec != base_card.cooldown_sec);
    assert!(upgraded_card.active_augments.contains(&"Converge"));
    assert!(upgraded_card.active_augments.contains(&"Sub-Sequence"));
    assert!(upgraded_card.plain_summary.contains("Converge"));
}

#[test]
fn challenges_tier_progress_bars_and_token_countdown_overflow_safe() {
    let mut challenge = TrackedChallenge::new(
        "synth_ch",
        "Synth Marksman",
        "Weapons",
        "Synthetic test challenge.",
        [10, 25, 50, 100, 250],
        DEFAULT_TIER_REWARD_POINTS,
    );
    let t1_start = challenge.tier_progress();
    assert_eq!(t1_start.tier, 1);
    assert_eq!(t1_start.current, 0);
    assert_eq!(t1_start.target, 10);
    assert_eq!(t1_start.ratio_01, 0.0);
    assert_eq!(t1_start.next_bar_reward, DEFAULT_TIER_REWARD_POINTS[0]);
    assert_eq!(t1_start.format_bar_ascii(10), "[----------]");

    let _ = challenge.add_progress(5);
    let t1_half = challenge.tier_progress();
    assert_eq!(t1_half.tier, 1);
    assert!((t1_half.ratio_01 - 0.5).abs() < 1.0e-9);
    assert_eq!(t1_half.percent_u32(), 50);
    assert_eq!(t1_half.format_bar_ascii(10), "[#####-----]");

    // Jump into tier 3 (crosses tier 1 and tier 2).
    let update = challenge.add_progress(25);
    assert_eq!(update.tiers_unlocked, 2);
    let t3 = challenge.tier_progress();
    assert_eq!(t3.tier, 3);
    assert_eq!(t3.current, 30);
    assert_eq!(t3.target, 50);
    assert_eq!(t3.next_bar_reward, DEFAULT_TIER_REWARD_POINTS[2]);

    let all_bars = challenge.all_tiers_progress();
    assert_eq!(all_bars.len(), CHALLENGE_TIER_COUNT);
    assert_eq!(all_bars[0].ratio_01, 1.0);
    assert_eq!(all_bars[1].ratio_01, 1.0);
    assert!((all_bars[2].ratio_01 - 0.6).abs() < 1.0e-9);
    assert_eq!(all_bars[4].next_bar_reward, DEFAULT_TIER_REWARD_POINTS[4]);

    // Completing past u32::MAX saturates safely.
    let _ = challenge.add_progress(u32::MAX);
    let done = challenge.tier_progress();
    assert_eq!(done.tier, 5);
    assert_eq!(done.current, 250);
    assert_eq!(done.target, 250);
    assert_eq!(done.ratio_01, 1.0);
    assert_eq!(done.next_bar_reward, 0);
    assert_eq!(done.format_bar_ascii(8), "[########]");

    // Row view conversion handles zero goal safely.
    let zero_row = ChallengeRowView {
        title: "Zero".to_string(),
        category: "Misc".to_string(),
        description: String::new(),
        current_tier: 0,
        max_tiers: 0,
        progress: 5,
        goal: 0,
        reward_points: 1,
        completed: false,
    };
    let zero_bar = ChallengeTierProgress::from_row_view(&zero_row);
    assert_eq!(zero_bar.tier, 1);
    assert_eq!(zero_bar.target, 1);
    assert!(zero_bar.ratio_01.is_finite() && zero_bar.ratio_01 == 1.0);

    // Badass Token countdown invariants & overflow safety.
    assert_eq!(badass_rank_threshold_for_token(1), 5);
    assert_eq!(badass_rank_threshold_for_token(2), 17);
    assert_eq!(rank_points_to_next_token(0), 5);
    assert_eq!(rank_points_to_next_token(4), 1);
    assert_eq!(rank_points_to_next_token(5), 12);
    assert_eq!(rank_points_to_next_token(16), 1);
    assert_eq!(next_badass_token_threshold(5), 17);
    for rank in 0..=150u32 {
        let earned = badass_tokens_earned_for_rank(rank);
        let next_thr = next_badass_token_threshold(rank);
        assert!(next_thr > rank);
        assert_eq!(next_thr, badass_rank_threshold_for_token(earned + 1));
        assert_eq!(rank_points_to_next_token(rank), next_thr - rank);
    }
    assert_eq!(rank_points_to_next_token(u32::MAX), 0);
    assert_eq!(rank_points_to_next_token(u32::MAX - 1), 1);
}
