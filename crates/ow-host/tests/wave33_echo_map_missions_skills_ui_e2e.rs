//! Pure-CPU synthetic end-to-end tests for Wave 33 ECHO UI hardening:
//! - `ow_host::map_movie`: exploration fog-of-war, facing cone, custom waypoint pins, bounded
//!   `MAX_MAP_POIS` projection, `NaN`/`Inf`/extreme coordinates, and `sync_live_exploration_frame`
//!   across `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`.
//! - `ow_host::missions_movie`: Chapters 1-4 mission log tracking, optional side-quest grouping,
//!   turn-in-ready & level-difficulty color badge formatting, UTF-8 safe truncation/wrapping, and
//!   turn-in modal state machine.
//! - `ow_host::skills_movie`: Maya 30-skill tree, `0..=11/5` Class Mod boosted rank rendering
//!   (cyan badge only when `base >= 1 && com_bonus > 0`), `RespecSummary` & `RespecConfirmState`,
//!   and `PhaselockPreviewSummary` single-call builders.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use std::collections::BTreeMap;

use ow_assets::mission_log::{
    MissionDifficultyThresholds, MissionListConfig, MissionLogBundle, MissionLogMarkup,
    MissionLogStrings, MissionPresentationTable,
};
use ow_host::map_movie::{
    CustomWaypointPin, DEFAULT_FACING_CONE_FOV_DEG, DEFAULT_FACING_CONE_RADIUS_PX,
    DEFAULT_FOG_CELL_WORLD_SIZE, DEFAULT_FOG_REVEAL_RADIUS_CELLS, FIRST_HOUR_MAP_IDS,
    FogOfWarGrid, LiveExplorationFrameInput, MAX_FOG_GRID_CELLS, MAX_FOG_REVEAL_RADIUS_CELLS,
    MAX_MAP_POIS, MAX_MAP_WORLD_COORD, MapPoiKind, MapPoiMarker, compute_player_facing_cone,
    find_nearest_poi_within, first_hour_map_bounds, first_hour_zone_portals, movie_point,
    normalize_heading_deg, normalize_zone_title, project_pois_for_map, sanitize_world_xy,
    sanitize_world_xyz, sync_live_exploration_frame, world_point_from_movie,
};
use ow_host::missions_movie::{
    MissionDifficultyTier, MissionLogController, MissionObjectiveRecord, MissionRecord,
    MissionRewardPreview, MissionSortMode, MissionStatus, MissionTextBounds, MissionTurnInAction,
    MissionTurnInPhase, MissionTurnInState, MissionTurnInView, build_mission_rows_with_options,
    build_mission_turn_in_banner, format_mission_chapter_header_html,
    format_mission_level_difficulty_badge_html, format_mission_tracking_badge_html,
    group_missions_by_chapter_or_map, mission_difficulty_color_hex,
    partition_main_and_optional_quests, pin_active_mission, summarize_mission_chapter_group,
    truncate_mission_text_word_safe, wrap_and_clamp_mission_text,
};
use ow_host::skills_movie::{
    LoadedSkillsRuntime, PhaselockPreviewSummary, RespecConfirmState, RespecSummary,
    SKILL_COLOR_CLASS_MOD, compute_phaselock_preview_summary, compute_respec_refund,
    evaluate_rank_badge, format_com_boosted_rank_plain, format_com_boosted_rank_tooltip,
    format_phaselock_preview_html, format_rank_badge, format_rank_badge_html,
    format_tier_lock_progress, hash_class_mod_context, selected_tier_lock_preview,
};
use ow_host::ui::ClipBounds;

fn synthetic_mission_bundle() -> MissionLogBundle {
    MissionLogBundle {
        presentation: MissionPresentationTable::default(),
        list: MissionListConfig::default(),
        difficulty: MissionDifficultyThresholds::default(),
        strings: MissionLogStrings::default(),
        markup: MissionLogMarkup::default(),
    }
}

fn make_mission(
    id: &str,
    idx: usize,
    name: &str,
    status: MissionStatus,
    plot: bool,
    level: u32,
    tracked: bool,
) -> MissionRecord {
    MissionRecord {
        id: id.to_string(),
        source_index: idx,
        name: name.to_string(),
        status,
        plot,
        summary: format!("Synthetic summary for {name}"),
        description: format!("Synthetic body for {name}"),
        turn_in_description: Some("Return to beacon".to_string()),
        teaser: Some("Undiscovered synthetic lead".to_string()),
        turn_in: "Synthetic Guide".to_string(),
        level,
        xp: 250,
        credits: 120,
        tracked,
        has_sets: true,
        objectives: vec![
            MissionObjectiveRecord {
                text: "Reach test marker".to_string(),
                progress: 1,
                count: 1,
                done: status == MissionStatus::TurnIn || status == MissionStatus::Complete,
                optional: false,
            },
            MissionObjectiveRecord {
                text: "Collect optional sample".to_string(),
                progress: 0,
                count: 2,
                done: false,
                optional: true,
            },
        ],
    }
}

// ================================================================================================
// 1. ECHO Map Exploration, Waypoints, Fog-of-War & 4-Map POI Projection
// ================================================================================================

#[test]
fn map_extreme_nan_inf_safety_for_cone_waypoint_and_fog() {
    // PlayerFacingCone safety across non-finite and extreme inputs.
    for (origin, heading, fov, radius) in [
        ([f64::NAN, f64::INFINITY], f64::NAN, f64::NEG_INFINITY, f64::NAN),
        ([1e30, -1e30], -720.0, 500.0, 9999.0),
        ([f64::NEG_INFINITY, 10.0], 1080.25, -50.0, -10.0),
    ] {
        let cone = compute_player_facing_cone(origin, heading, fov, radius);
        assert!(cone.is_finite());
        assert!((0.0..360.0).contains(&cone.heading_deg));
        assert!((5.0..=170.0).contains(&cone.fov_deg));
        assert!((4.0..=160.0).contains(&cone.radius_px));
    }
    assert_eq!(normalize_heading_deg(f64::NAN), 0.0);
    assert_eq!(normalize_heading_deg(f64::INFINITY), 0.0);
    assert!((normalize_heading_deg(-90.0) - 270.0).abs() < 1e-9);

    // sanitize_world_xy / sanitize_world_xyz
    assert_eq!(sanitize_world_xy(f64::NAN, f64::NEG_INFINITY), [0.0, 0.0]);
    let s3 = sanitize_world_xyz([f32::MAX, f32::NEG_INFINITY, f32::NAN]);
    assert!(s3.iter().all(|v| v.is_finite()));
    assert!((f64::from(s3[0]) - MAX_MAP_WORLD_COORD).abs() < 1.0);
    assert_eq!(s3[1], 0.0);
    assert_eq!(s3[2], 0.0);

    // Inverse projection round-trip on sanitized finite points.
    let centre = [512.0, -256.0];
    let mv = movie_point(1024.0, 256.0, centre);
    let back = world_point_from_movie(mv, centre);
    assert!((back[0] - 1024.0).abs() < 1e-6);
    assert!((back[1] - 256.0).abs() < 1e-6);

    // CustomWaypointPin bounds clamping & clear radius safety.
    let bounds = ClipBounds {
        x_min: -100.0,
        x_max: 100.0,
        y_min: -80.0,
        y_max: 80.0,
    };
    let pin = CustomWaypointPin::from_world_clamped(
        [1.0e9, f32::NAN, f32::INFINITY],
        [0.0, 0.0],
        Some(bounds),
        "   ",
    );
    assert!(pin.movie_pos[0].is_finite() && pin.movie_pos[1].is_finite());
    assert!(pin.clamped_to_bounds);
    assert!(!pin.label.is_empty());
    assert!(pin.is_within_clear_radius(pin.world_position, f64::NAN));
    assert!(!pin.is_within_clear_radius([0.0, 0.0, 0.0], 100.0));

    // FogOfWarGrid resilience & hard cell cap.
    let mut bad_cell_grid = FogOfWarGrid::new("Sanctuary_P", f64::NAN);
    assert_eq!(bad_cell_grid.cell_size(), DEFAULT_FOG_CELL_WORLD_SIZE);
    let mut zero_cell_grid = FogOfWarGrid::new("Sanctuary_P", -12.0);
    assert_eq!(zero_cell_grid.cell_size(), DEFAULT_FOG_CELL_WORLD_SIZE);

    assert_eq!(bad_cell_grid.reveal_at_world(f64::NAN, 0.0, 4), 0);
    assert_eq!(bad_cell_grid.reveal_around([f64::INFINITY, 0.0], 2048.0), 0);
    assert_eq!(bad_cell_grid.reveal_around([0.0, 0.0], -500.0), 0);
    assert_eq!(bad_cell_grid.reveal_around([0.0, 0.0], f64::NAN), 0);
    assert!(!bad_cell_grid.is_world_revealed(f64::NAN, 0.0));

    // Flood reveal across many disjoint regions and confirm strict MAX_FOG_GRID_CELLS cap.
    for row in 0..16 {
        let x = (row as f64) * 32.0 * DEFAULT_FOG_CELL_WORLD_SIZE;
        let _ = zero_cell_grid.reveal_at_world(x, 0.0, MAX_FOG_REVEAL_RADIUS_CELLS + 100);
        if zero_cell_grid.revealed_cell_count() >= MAX_FOG_GRID_CELLS {
            break;
        }
    }
    assert_eq!(zero_cell_grid.revealed_cell_count(), MAX_FOG_GRID_CELLS);
    assert!((0.0..=1.0).contains(&zero_cell_grid.explored_fraction()));
    assert!((zero_cell_grid.explored_fraction() - 1.0).abs() < 1e-9);
}

#[test]
fn map_sync_live_exploration_frame_all_four_maps_and_poi_cap() {
    let mut fog = FogOfWarGrid::default();
    let mut waypoint: Option<CustomWaypointPin> = None;

    for map_id in FIRST_HOUR_MAP_IDS {
        let portals = first_hour_zone_portals(map_id);
        assert!(!portals.is_empty(), "expected portals for {map_id}");
        let mut pois: Vec<MapPoiMarker> = portals
            .iter()
            .map(|p| p.to_poi_marker([0.0, 0.0]))
            .collect();
        pois.push(MapPoiMarker::new(
            format!("{map_id}_main_turnin"),
            MapPoiKind::MissionTurnIn,
            "Main Turn-In",
            [128.0, 256.0, 0.0],
        ));
        pois.push(MapPoiMarker::new(
            format!("{map_id}_optional_side"),
            MapPoiKind::MissionAvailable,
            "Optional Side",
            [f32::NAN, 512.0, 0.0],
        ));

        let input = LiveExplorationFrameInput {
            map_id,
            map_centre: [0.0, 0.0],
            map_bounds: None, // must fall back to first_hour_map_bounds(map_id)
            player_world_pos: [64.0, -64.0, 0.0],
            player_heading_deg: 45.0,
            scale_percent: 160.0,
            pan_clip: [12.0, -8.0],
            fog_reveal_radius_cells: DEFAULT_FOG_REVEAL_RADIUS_CELLS,
            facing_cone_fov_deg: DEFAULT_FACING_CONE_FOV_DEG,
            facing_cone_radius_px: DEFAULT_FACING_CONE_RADIUS_PX,
            pois: &pois,
            toggle_waypoint_at_world: None,
            clear_waypoint: false,
        };
        let state = sync_live_exploration_frame(&mut fog, &mut waypoint, &input);
        assert!(state.map_changed);
        assert_eq!(state.header_title, normalize_zone_title(map_id));
        assert!(state.newly_revealed_cells > 0);
        assert!(state.facing_cone.is_finite());
        assert!(!state.pois_truncated);
        assert_eq!(state.projected_pois.len(), pois.len());
        assert_eq!(state.mission_summary.main_turn_in, 1);
        assert_eq!(state.mission_summary.optional_active, 1);
        assert!(first_hour_map_bounds(map_id).is_some());
        assert!(
            state
                .projected_pois
                .iter()
                .all(|p| p.clip_pos[0].is_finite() && p.clip_pos[1].is_finite())
        );

        // Place waypoint, verify active, then toggle near same spot to clear.
        let place_input = LiveExplorationFrameInput {
            toggle_waypoint_at_world: Some([2000.0, 2000.0, 0.0]),
            ..input
        };
        let placed = sync_live_exploration_frame(&mut fog, &mut waypoint, &place_input);
        assert!(!placed.map_changed);
        assert_eq!(placed.newly_revealed_cells, 0);
        assert!(placed.waypoint_changed);
        assert!(placed.custom_waypoint.is_some());

        let clear_input = LiveExplorationFrameInput {
            toggle_waypoint_at_world: Some([2100.0, 2050.0, 0.0]),
            ..input
        };
        let cleared = sync_live_exploration_frame(&mut fog, &mut waypoint, &clear_input);
        assert!(cleared.waypoint_changed);
        assert!(cleared.custom_waypoint.is_none());

        // Re-place waypoint so next map transition proves automatic clear-on-map-change.
        let _ = sync_live_exploration_frame(&mut fog, &mut waypoint, &place_input);
        assert!(waypoint.is_some());
    }

    // Overflowing POI list truncates cleanly at MAX_MAP_POIS.
    let overflow_pois: Vec<MapPoiMarker> = (0..(MAX_MAP_POIS + 64))
        .map(|i| {
            MapPoiMarker::new(
                format!("poi_{i}"),
                MapPoiKind::GunVendor,
                "Vendor",
                [i as f32 * 10.0, 0.0, 0.0],
            )
        })
        .collect();
    let overflow_state = sync_live_exploration_frame(
        &mut fog,
        &mut waypoint,
        &LiveExplorationFrameInput {
            map_id: "Sanctuary_P",
            map_centre: [0.0, 0.0],
            map_bounds: None,
            player_world_pos: [0.0, 0.0, 0.0],
            player_heading_deg: 0.0,
            scale_percent: 135.0,
            pan_clip: [0.0, 0.0],
            fog_reveal_radius_cells: 1,
            facing_cone_fov_deg: DEFAULT_FACING_CONE_FOV_DEG,
            facing_cone_radius_px: DEFAULT_FACING_CONE_RADIUS_PX,
            pois: &overflow_pois,
            toggle_waypoint_at_world: None,
            clear_waypoint: true,
        },
    );
    assert!(overflow_state.pois_truncated);
    assert_eq!(overflow_state.projected_pois.len(), MAX_MAP_POIS);
    assert!(overflow_state.custom_waypoint.is_none());
    assert!(
        project_pois_for_map(&overflow_pois, [0.0, 0.0], None, f64::NAN, [f64::NAN, 0.0]).len()
            == MAX_MAP_POIS
    );
    assert!(find_nearest_poi_within(&overflow_state.projected_pois, [f64::NAN, 0.0], 50.0).is_none());
    assert!(find_nearest_poi_within(&overflow_state.projected_pois, [0.0, 0.0], -1.0).is_none());

    // normalize_zone_title handles tiny suffixes and UTF-8 cleanly.
    assert_eq!(normalize_zone_title("_P"), "P");
    assert_eq!(normalize_zone_title("a_P"), "A");
    assert_eq!(normalize_zone_title("Glacial_P"), "Windshear Waste");
    assert_eq!(normalize_zone_title("SouthernShelf_P"), "Southern Shelf");
    assert_eq!(normalize_zone_title("Ice_P"), "Three Horns - Divide");
    assert_eq!(normalize_zone_title("Sanctuary_P"), "Sanctuary");
    assert!(!normalize_zone_title("Café_Zone_p").is_empty());
}

// ================================================================================================
// 2. Missions Log Chapters 1-4, Side-Quest Grouping, Turn-In Badges & UTF-8 Safety
// ================================================================================================

#[test]
fn missions_chapters_1_to_4_tracking_grouping_and_badges() {
    let bundle = synthetic_mission_bundle();
    let mut missions = vec![
        make_mission("glacial.ch1.start", 0, "Ch1 Glacial Lead", MissionStatus::Complete, true, 1, false),
        make_mission("southernshelf.ch2.main", 1, "Ch2 Shelf Push", MissionStatus::Active, true, 4, true),
        make_mission("southernshelf.side.opt", 2, "Ch2 Optional Run", MissionStatus::Active, false, 3, false),
        make_mission("ice.ch3.turnin", 3, "Ch3 Divide TurnIn", MissionStatus::TurnIn, true, 7, false),
        make_mission("sanctuary.ch4.side", 4, "Ch4 Sanctuary Side", MissionStatus::TurnIn, false, 9, false),
        make_mission("sanctuary.hidden", 5, "Hidden Lead", MissionStatus::NotStarted, false, 8, false),
    ];

    // Optional side-quest partition excludes NotStarted.
    let (main, optional) = partition_main_and_optional_quests(&missions);
    assert_eq!(main.len(), 3);
    assert_eq!(optional.len(), 2);

    // Pin active mission switches tracking cleanly.
    assert_eq!(
        pin_active_mission(&mut missions, "ice.ch3.turnin").as_deref(),
        Some("ice.ch3.turnin")
    );
    assert_eq!(missions.iter().filter(|m| m.tracked).count(), 1);
    assert!(pin_active_mission(&mut missions, "sanctuary.hidden").is_none());

    // Chapter grouping prioritizes the pinned group first.
    let groups = group_missions_by_chapter_or_map(&missions, None, false);
    assert_eq!(groups[0].group_label, "Three Horns - Divide");
    assert_eq!(groups[0].pinned_count, 1);
    let summary = summarize_mission_chapter_group(&groups[0]);
    assert_eq!(summary.main_turn_in, 1);
    assert!(summary.badge_text().contains("MAIN TURN-IN 1"));
    assert!(format_mission_chapter_header_html(&groups[0]).contains("Three Horns - Divide"));

    // Turn-in & level-difficulty color badge formatting (including u32::MAX safety).
    let badge_html = format_mission_level_difficulty_badge_html(
        9,
        5,
        MissionStatus::TurnIn,
        &bundle.difficulty,
    );
    assert!(badge_html.contains("[LV 9 - HARD]"));
    assert!(badge_html.contains("[TURN-IN]"));
    assert!(badge_html.contains(mission_difficulty_color_hex("hard")));
    let extreme_badge = format_mission_level_difficulty_badge_html(
        u32::MAX,
        1,
        MissionStatus::Active,
        &bundle.difficulty,
    );
    assert!(extreme_badge.contains("IMPOSSIBLE"));
    assert_eq!(
        MissionDifficultyTier::for_levels(1, u32::MAX, &bundle.difficulty),
        MissionDifficultyTier::Trivial
    );

    let turnin_banner = build_mission_turn_in_banner(
        &missions[3],
        &MissionRewardPreview::from_mission(&missions[3]),
    )
    .expect("turn-in mission must produce banner");
    assert!(turnin_banner.ready_to_turn_in);
    assert_eq!(turnin_banner.status_label, "READY TO TURN IN");
    assert!(format_mission_tracking_badge_html(&missions[3]).contains("TURN-IN READY"));

    // MissionLogController navigation, filtering, and sort modes.
    let mut ctrl = MissionLogController::new(missions.clone(), 5, 40);
    assert_eq!(
        ctrl.tracked_mission().map(|m| m.id.as_str()),
        Some("ice.ch3.turnin")
    );
    let _ = ctrl.toggle_filter_completed();
    assert!(!ctrl.visible_missions().iter().any(|m| m.status == MissionStatus::Complete));
    assert!(ctrl.selected_detail_preview(&bundle).is_some());

    let mut mode = MissionSortMode::Region;
    let mut regions = BTreeMap::new();
    regions.insert("sanctuary.ch4.side".to_string(), "Sanctuary".to_string());
    for _ in 0..3 {
        let rows = build_mission_rows_with_options(
            &missions,
            &bundle,
            ow_host::missions_movie::MissionListOptions {
                hide_completed: false,
                show_undiscovered: true,
                sort_mode: mode,
                regions: Some(&regions),
            },
        );
        assert!(!rows.is_empty());
        mode = mode.next();
    }
    assert_eq!(mode, MissionSortMode::Region);
}

#[test]
fn missions_utf8_truncation_wrapping_and_turnin_modal() {
    // Multi-byte accented, CJK, and emoji strings must never panic on slicing.
    let utf8_samples = [
        "Café résumé naïve — 日本語ミッション目標 🎯🚀",
        "🔥Incendiary★Trail★NoSpaces★VeryLongTokenWithUnicode🔥",
        "Short",
        "",
    ];
    for sample in utf8_samples {
        for max_chars in [0, 1, 2, 3, 4, 8, 12, 24] {
            let truncated = truncate_mission_text_word_safe(sample, max_chars);
            assert!(truncated.chars().count() <= max_chars);
        }
        for bounds in [
            MissionTextBounds {
                panel_width_px: f32::NAN,
                char_width_px: f32::INFINITY,
                max_lines: 3,
            },
            MissionTextBounds {
                panel_width_px: 0.0,
                char_width_px: -5.0,
                max_lines: 2,
            },
            MissionTextBounds {
                panel_width_px: 120.0,
                char_width_px: 8.0,
                max_lines: 2,
            },
            MissionTextBounds {
                panel_width_px: 120.0,
                char_width_px: 8.0,
                max_lines: 0,
            },
        ] {
            let wrapped = wrap_and_clamp_mission_text(sample, bounds);
            assert!(wrapped.len() <= bounds.max_lines);
        }
    }

    // Turn-in state machine: ReviewTurnIn -> RewardsConfirm -> Escape no-op -> Confirm close.
    let mut modal = MissionTurnInState::new();
    let view = MissionTurnInView {
        title: "Synthetic Turn-In".to_string(),
        is_story: true,
        level: 5,
        difficulty: "normal".to_string(),
        summary: "Summary".to_string(),
        description: "Body".to_string(),
        turn_in_giver: "Guide".to_string(),
        xp_reward: 200,
        cash_reward: 75,
        gear_reward: None,
        is_accept_vs_turnin: false,
    };
    modal.open_turn_in(view);
    assert_eq!(modal.phase(), MissionTurnInPhase::ReviewTurnIn);
    assert_eq!(modal.on_confirm(), MissionTurnInAction::AdvanceToRewards);
    assert_eq!(modal.phase(), MissionTurnInPhase::RewardsConfirm);
    assert_eq!(modal.on_cancel(), MissionTurnInAction::None);
    assert_eq!(modal.on_confirm(), MissionTurnInAction::AcceptAndComplete);
    assert_eq!(modal.phase(), MissionTurnInPhase::Closed);
}

// ================================================================================================
// 3. Maya 30-Skill Tree, 0..=11/5 Class Mod Boosts & Respec / Phaselock Preview
// ================================================================================================

#[test]
fn skills_class_mod_0_to_11_badges_respec_and_phaselock_preview() {
    let mut runtime = LoadedSkillsRuntime::synthetic_fallback(12);
    let total_tree_nodes: usize = runtime.tree.branches().iter().map(|b| b.nodes.len()).sum();
    assert_eq!(runtime.tree.branches().len(), 3);
    assert!(total_tree_nodes >= 30);
    assert_eq!(total_tree_nodes, 33);

    // Base == 0 with COM bonus must stay 0/5 and never trigger cyan boosted state.
    for bonus in [1u8, 3, 6, 10] {
        assert_eq!(format_rank_badge(0, bonus, 5), ("0/5".to_string(), false));
        let badge = evaluate_rank_badge(0, bonus, 5);
        assert_eq!(badge.text, "0/5");
        assert!(!badge.is_boosted);
        assert_eq!(badge.active_bonus, 0);
        assert!(format_com_boosted_rank_plain(0, bonus, 5).contains("inactive"));
        assert!(format_com_boosted_rank_tooltip(0, bonus, 5).contains("inactive"));
    }

    // Full 1..=5 base + COM bonus matrix clamped strictly to 11/5.
    for base in 1u8..=5 {
        for bonus in 0u8..=10 {
            let expected_eff = base.saturating_add(bonus).min(11);
            let expected_boosted = expected_eff > base;
            let (text, boosted) = format_rank_badge(base, bonus, 5);
            assert_eq!(text, format!("{expected_eff}/5"));
            assert_eq!(boosted, expected_boosted);
            let eval = evaluate_rank_badge(base, bonus, 5);
            assert_eq!(eval.text, text);
            assert_eq!(eval.is_boosted, expected_boosted);
            assert_eq!(eval.effective_rank, expected_eff);
            let html = format_rank_badge_html(base, bonus, 5);
            let tip = format_com_boosted_rank_tooltip(base, bonus, 5);
            if expected_boosted {
                assert!(html.contains("33FFFF"));
                assert!(tip.contains(SKILL_COLOR_CLASS_MOD));
            } else {
                assert!(!html.contains("33FFFF"));
            }
        }
    }
    // Over-cap base 11 + bonus 5 stays clamped to 11/5 and is not marked newly boosted.
    assert_eq!(format_rank_badge(11, 5, 5), ("11/5".to_string(), false));
    assert_eq!(format_rank_badge(0, 0, 0).0, "0/1");

    // Tier-lock preview before allocating Action Skill.
    let _ = runtime.tree.select_node(0, 2);
    assert!(selected_tier_lock_preview(&runtime.tree).is_some());
    assert!(format_tier_lock_progress("Motion", 2, 5).is_some());
    assert!(format_tier_lock_progress("Motion", 5, 5).is_none());

    // RespecSummary single-call builder & extreme level clamping.
    let empty_respec = RespecSummary::from_invested(0, 12, 500);
    assert!(!empty_respec.can_respec());
    assert_eq!(empty_respec.cash_cost, 0);
    assert!(empty_respec.format_panel_html().contains("No skill points"));

    let (refund_hi, cost_hi) = compute_respec_refund(20, u32::MAX);
    assert_eq!(refund_hi, 20);
    assert!(cost_hi > 0);
    assert_eq!(compute_respec_refund(5, 0).1, compute_respec_refund(5, 1).1);

    // Spend points, test RespecConfirmState cancel + confirm flow.
    assert!(runtime.tree.allocate_action_skill().is_ok());
    assert!(runtime.tree.allocate_node(0, 0).is_ok());
    let spent_before = runtime.tree.total_points_spent();
    assert_eq!(spent_before, 2);

    let poor = RespecSummary::for_tree(&runtime.tree, 0);
    assert!(!poor.can_respec());
    assert!(poor.format_panel_html().contains("requires $"));

    let mut confirm = RespecConfirmState::default();
    let req = confirm.request(&runtime.tree, 10_000);
    assert!(req.can_respec());
    assert!(confirm.is_awaiting_confirm());
    assert!(confirm.cancel());
    assert!(!confirm.is_awaiting_confirm());

    let _ = confirm.request(&runtime.tree, 10_000);
    let mut cash = 10_000u32;
    let done = confirm
        .confirm(&mut runtime.tree, &mut cash)
        .expect("respec confirm must succeed");
    assert_eq!(done.refunded_points, spent_before);
    assert!(cash < 10_000);
    assert_eq!(runtime.tree.total_points_spent(), 0);

    // PhaselockPreviewSummary single-call builder & card rendering.
    let preview = PhaselockPreviewSummary::for_tree(&runtime.tree);
    assert_eq!(preview, compute_phaselock_preview_summary(&runtime.tree));
    let card = preview.build_card();
    assert_eq!(card.flash_html, format_phaselock_preview_html(&runtime.tree));
    assert!(card.duration_sec.is_finite() && card.cooldown_sec.is_finite());
    assert!(!preview.is_modified());

    // Deterministic Class Mod context hashing.
    let mut bonuses = BTreeMap::new();
    bonuses.insert("Ward".to_string(), 4);
    let h0 = hash_class_mod_context(&runtime.tree);
    assert!(runtime.tree.set_class_mod_context("Synthetic Siren COM", bonuses.clone()));
    let h1 = hash_class_mod_context(&runtime.tree);
    assert_ne!(h0, h1);
    assert!(!runtime.tree.set_class_mod_context("Synthetic Siren COM", bonuses));
}
