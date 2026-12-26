//! Wave 37 pure-CPU synthetic CI E2E tests for live `#1500` ECHO Map exploration,
//! custom waypoint toggle/clear & map-travel reset, Mission difficulty badges &
//! Main/Optional split, Maya `0..=11/5` Class Mod skill/respec/Phaselock previews,
//! and ECHO `StatusMenu` open/tab-switch-dedup/close audio cue transitions.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room synthetic fixtures only
//! (`AGENTS.md` rules 1 & 9); zero `wgpu`, zero raw trig, zero forbidden literals.

use std::cell::RefCell;
use std::rc::Rc;

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioCue;
use ow_host::inventory::{GearItem, GearSlotKind, GearStatRow, InventoryState};
use ow_host::inventory_movie::{MissionEntryView, MissionLogTabView, MissionObjectiveView, StatusMenuTab};
use ow_host::map_movie::{
    DEFAULT_WAYPOINT_CLEAR_RADIUS_UU, MAX_MAP_POIS, MapPoiKind, MapPoiMarker,
};
use ow_host::missions_movie::{MissionDifficultyTier, MissionRecord, MissionStatus};
use ow_host::movement::collide::{Brush, CollisionWorld};
use ow_host::movement::mover::{MovementParams, Mover};
use ow_host::play::ui_layer::{EchoMenuAudioTracker, WindowedUiLayer};
use ow_host::play::{PlayStats, PlayWorld, sync_status_menu_views};

fn synthetic_floor_world() -> CollisionWorld {
    let lo = [-2000.0, -2000.0, -100.0];
    let hi = [2000.0, 2000.0, 0.0];
    let mut pts = Vec::with_capacity(8);
    for i in 0..8 {
        pts.push([
            if i & 4 == 0 { lo[0] } else { hi[0] },
            if i & 2 == 0 { lo[1] } else { hi[1] },
            if i & 1 == 0 { lo[2] } else { hi[2] },
        ]);
    }
    match Brush::from_hull(&pts, &[], 0) {
        Ok(b) => CollisionWorld::new(vec![b]),
        Err(_) => CollisionWorld::new(Vec::new()),
    }
}

fn synthetic_play_world(map_id: &str) -> PlayWorld {
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 100.0],
        Rotator::new(0, 0, 0),
    );
    PlayWorld::new(
        synthetic_floor_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name(map_id)
}

fn first_hour_sample_pois() -> Vec<MapPoiMarker> {
    vec![
        MapPoiMarker::new("ft_1", MapPoiKind::FastTravel, "Fast Travel", [200.0, 100.0, 0.0]),
        MapPoiMarker::new("v_gun", MapPoiKind::GunVendor, "Weapons Vendor", [450.0, -120.0, 0.0]),
        MapPoiMarker::new("v_med", MapPoiKind::MedVendor, "Med Vendor", [-300.0, 220.0, 0.0]),
        MapPoiMarker::new("car_1", MapPoiKind::CatchARide, "Catch-A-Ride", [900.0, 600.0, 0.0]),
        MapPoiMarker::new("bb_1", MapPoiKind::BountyBoard, "Bounty Board", [120.0, -400.0, 0.0]),
        MapPoiMarker::new("qc_1", MapPoiKind::QuickChange, "Quick-Change", [-200.0, -150.0, 0.0]),
        MapPoiMarker::new("m_obj", MapPoiKind::MissionWaypoint, "Main Objective", [1400.0, 300.0, 0.0])
            .with_subtitle("Main"),
        MapPoiMarker::new("m_turnin", MapPoiKind::MissionTurnIn, "Side Turn-In", [-600.0, 500.0, 0.0])
            .with_subtitle("Optional"),
    ]
}

#[test]
fn live_echo_map_fog_of_war_reveal_facing_cone_and_first_hour_pois() {
    let mut ui = WindowedUiLayer::new();
    let world = synthetic_play_world("SouthernShelf_P");
    let pois = first_hour_sample_pois();

    let s1 = world.sync_live_echo_map(&mut ui, &pois, None, false);
    assert_eq!(s1.map_id, "SouthernShelf_P");
    assert_eq!(s1.header_title, "Southern Shelf");
    assert!(s1.newly_revealed_cells > 0);
    let revealed_after_1 = s1.revealed_cell_count;
    assert!(s1.explored_fraction > 0.0 && s1.explored_fraction <= 1.0);
    assert!(s1.facing_cone.is_finite());
    assert!(s1.projected_pois.len() >= pois.len());
    assert!(!s1.pois_truncated);
    assert_eq!(s1.mission_summary.main_active, 1);
    assert_eq!(s1.mission_summary.optional_turn_in, 1);

    // Walking to a new sector continuously reveals additional fog-of-war cells and updates cone heading.
    let s2 = ui.sync_echo_map_exploration_frame(
        "SouthernShelf_P",
        [3200.0, -2400.0, 100.0],
        135.0,
        [0.0, 0.0],
        None,
        &pois,
        None,
        false,
    );
    assert!(!s2.map_changed);
    assert!(s2.newly_revealed_cells > 0);
    assert!(s2.revealed_cell_count > revealed_after_1);
    assert!((s2.facing_cone.heading_deg - 135.0).abs() < 1e-6);
    assert!(s2.facing_cone.is_finite());

    // Non-finite coordinates sanitize safely without panicking or poisoning fog/cone.
    let s_nan = ui.sync_echo_map_exploration_frame(
        "SouthernShelf_P",
        [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
        f64::NAN,
        [0.0, 0.0],
        None,
        &pois,
        None,
        false,
    );
    assert_eq!(s_nan.newly_revealed_cells, 0);
    assert!(s_nan.facing_cone.is_finite());

    // Bounded POI cap (`MAX_MAP_POIS = 512`) truncates cleanly when over-supplied.
    let oversized: Vec<MapPoiMarker> = (0..(MAX_MAP_POIS + 88))
        .map(|i| {
            MapPoiMarker::new(
                format!("poi_{i}"),
                MapPoiKind::GunVendor,
                format!("Vendor {i}"),
                [(i as f32) * 10.0, 0.0, 0.0],
            )
        })
        .collect();
    let s_cap = ui.sync_echo_map_exploration_frame(
        "SouthernShelf_P",
        [3200.0, -2400.0, 100.0],
        90.0,
        [0.0, 0.0],
        None,
        &oversized,
        None,
        false,
    );
    assert_eq!(s_cap.projected_pois.len(), MAX_MAP_POIS);
    assert_eq!(ui.echo_map_projected_pois().len(), MAX_MAP_POIS);
}

#[test]
fn live_echo_map_custom_waypoint_toggle_clear_and_map_travel_reset() {
    let mut ui = WindowedUiLayer::new();
    let pois = first_hour_sample_pois();

    let _ = ui.sync_echo_map_exploration_frame(
        "SouthernShelf_P",
        [0.0, 0.0, 100.0],
        45.0,
        [0.0, 0.0],
        None,
        &pois,
        None,
        false,
    );
    assert!(ui.echo_map_custom_waypoint().is_none());

    // 1. Toggle places a custom waypoint pin.
    let pin = ui.toggle_echo_map_custom_waypoint([1500.0, -750.0, 0.0]);
    assert!(pin.is_some());
    assert!(ui.echo_map_custom_waypoint().is_some());

    // 2. Toggling again within `DEFAULT_WAYPOINT_CLEAR_RADIUS_UU` clears the pin.
    let near_offset = (DEFAULT_WAYPOINT_CLEAR_RADIUS_UU * 0.25) as f32;
    let cleared = ui.toggle_echo_map_custom_waypoint([1500.0 + near_offset, -750.0, 0.0]);
    assert!(cleared.is_none());
    assert!(ui.echo_map_custom_waypoint().is_none());

    // 3. Placing a pin again, then explicit clear returns true once, false when already clear.
    let placed_again = ui.toggle_echo_map_custom_waypoint([2400.0, 1200.0, 0.0]);
    assert!(placed_again.is_some());
    assert!(ui.clear_echo_map_custom_waypoint());
    assert!(!ui.clear_echo_map_custom_waypoint());

    // 4. Travelling to another map automatically clears custom waypoint and resets fog-of-war!
    let _ = ui.toggle_echo_map_custom_waypoint([2400.0, 1200.0, 0.0]);
    assert!(ui.echo_map_custom_waypoint().is_some());
    assert!(ui.echo_map_fog_grid().revealed_cell_count() > 0);

    let after_travel = ui.sync_echo_map_exploration_frame(
        "Ice_P",
        [0.0, 0.0, 100.0],
        0.0,
        [0.0, 0.0],
        None,
        &[],
        None,
        false,
    );
    assert!(after_travel.map_changed);
    assert!(after_travel.waypoint_changed);
    assert!(after_travel.custom_waypoint.is_none());
    assert!(ui.echo_map_custom_waypoint().is_none());
    assert_eq!(after_travel.header_title, "Three Horns - Divide");

    // 5. Explicit `reset_echo_map_for_travel` also wipes fog and custom waypoint cleanly.
    let _ = ui.toggle_echo_map_custom_waypoint([500.0, 500.0, 0.0]);
    assert!(ui.reset_echo_map_for_travel("Sanctuary_P"));
    assert!(ui.echo_map_custom_waypoint().is_none());
    assert_eq!(ui.echo_map_fog_grid().revealed_cell_count(), 0);
    assert_eq!(ui.echo_map_fog_grid().map_id(), "Sanctuary_P");
}

fn synthetic_mission(
    id: &str,
    name: &str,
    level: u32,
    status: MissionStatus,
    plot: bool,
    tracked: bool,
) -> MissionRecord {
    MissionRecord {
        id: id.to_string(),
        source_index: 0,
        name: name.to_string(),
        status,
        plot,
        summary: String::new(),
        description: String::new(),
        turn_in_description: None,
        teaser: None,
        turn_in: String::new(),
        level,
        xp: 100,
        credits: 50,
        tracked,
        has_sets: false,
        objectives: Vec::new(),
    }
}

#[test]
fn live_echo_missions_difficulty_badges_and_main_optional_split() {
    let mut ui = WindowedUiLayer::new();
    let records = vec![
        synthetic_mission("m_main_norm", "Story Beat", 8, MissionStatus::Active, true, true),
        synthetic_mission("m_main_turnin", "Story Turn-In", 8, MissionStatus::TurnIn, true, false),
        synthetic_mission("m_opt_triv", "Side Trivial", 3, MissionStatus::Active, false, false),
        synthetic_mission("m_opt_tough", "Side Tough", 10, MissionStatus::Active, false, false),
        synthetic_mission("m_opt_hard", "Side Hard", 12, MissionStatus::Active, false, false),
        synthetic_mission("m_opt_imp", "Side Impossible", 16, MissionStatus::Active, false, false),
        synthetic_mission("m_hidden", "Undiscovered Quest", 8, MissionStatus::NotStarted, false, false),
    ];

    let summary = ui.sync_echo_missions_from_records(&records, 8);
    assert_eq!(summary.player_level, 8);
    assert_eq!(summary.main_quests.len(), 2);
    assert_eq!(summary.optional_quests.len(), 4);
    assert_eq!(summary.total_visible(), 6);

    // Main Story turn-in carries `[TURN-IN]` badge and Normal tier.
    let turn_in = &summary.main_quests[1];
    assert!(turn_in.is_plot);
    assert!(turn_in.is_turn_in);
    assert_eq!(turn_in.difficulty_tier, MissionDifficultyTier::Normal);
    assert!(turn_in.badge_html.contains("[TURN-IN]"));
    assert!(turn_in.tracking_badge_html.contains("MAIN STORY"));
    assert!(turn_in.tracking_badge_html.contains("TURN-IN READY"));

    // Verify difficulty tiers across Optional side quests.
    assert_eq!(summary.optional_quests[0].difficulty_tier, MissionDifficultyTier::Trivial);
    assert_eq!(summary.optional_quests[0].difficulty_tag, "Trivial");
    assert_eq!(summary.optional_quests[1].difficulty_tier, MissionDifficultyTier::Tough);
    assert_eq!(summary.optional_quests[2].difficulty_tier, MissionDifficultyTier::Hard);
    assert_eq!(summary.optional_quests[3].difficulty_tier, MissionDifficultyTier::Impossible);

    // Also verify `set_mission_log_view` live-syncs `echo_missions_live_summary()`.
    let _ = ui.set_mission_log_view(MissionLogTabView {
        active_mission_title: "Story Escape".to_string(),
        active_mission_summary: "Reach the gate".to_string(),
        active_mission_level: 8,
        objectives: vec![MissionObjectiveView {
            label: "Reach gate".to_string(),
            completed: true,
            optional: false,
            progress: None,
        }],
        tracked_missions: vec![
            MissionEntryView {
                title: "Story Escape".to_string(),
                level: 8,
                completed: false,
                tracked: true,
            },
            MissionEntryView {
                title: "Optional Side Bounty".to_string(),
                level: 12,
                completed: false,
                tracked: false,
            },
        ],
        player_level: 8,
        xp_percent: 40,
        ..MissionLogTabView::default()
    });
    let live = ui.echo_missions_live_summary();
    assert_eq!(live.main_quests.len(), 1);
    assert_eq!(live.optional_quests.len(), 1);
    assert!(live.main_quests[0].is_turn_in);
    assert_eq!(live.optional_quests[0].difficulty_tier, MissionDifficultyTier::Hard);
}

#[test]
fn live_echo_skills_maya_11_of_5_com_boost_phaselock_and_respec_previews() {
    let mut ui = WindowedUiLayer::new();
    let mut inv = InventoryState::new();
    let com = GearItem::new(
        1,
        GearSlotKind::ClassMod,
        "Legendary Binder",
        "SynthMaliwan",
        "Legendary",
        30,
        2_500,
        vec![
            GearStatRow::new("SkillBonusWard", "Motion I-A Skill", 6.0, "+6", 0, Some(true)),
            GearStatRow::new("SkillBonusSusp", "Motion II-A Skill", 5.0, "+5", 0, Some(true)),
        ],
        None,
    );
    inv.equipped_gear[GearSlotKind::ClassMod.index()] = Some(com);
    let _ = inv.open(None);

    let Some(inv_view) = inv.build_overlay_view(None, 5_000, 30, 12, &[100; 6], &[200; 6]) else {
        assert!(false, "expected open InventoryOverlayView");
        return;
    };

    let mut seeded_level = None;

    // 1. Sync with 0 points invested: `#1368` rule keeps Motion I-A at `0/5` (inactive `+6` hint).
    sync_status_menu_views(&mut ui, &mut seeded_level, "Sanctuary_P", None, None, &inv_view);
    {
        let skills_summary = ui.echo_skills_live_summary();
        let Some(node0) = skills_summary.find_skill("Motion I-A") else {
            assert!(false, "expected Motion I-A skill node in synthetic Maya tree");
            return;
        };
        assert_eq!(node0.base_rank, 0);
        assert_eq!(node0.com_bonus, 6);
        assert_eq!(node0.effective_rank, 0);
        assert!(!node0.is_boosted);
        assert_eq!(node0.badge_text, "0/5");
        assert!(node0.com_plain_text.contains("inactive"));
        assert!(!skills_summary.respec.can_respec());
    }

    // 2. Invest Phaselock (1) + Motion I-A (5/5) + Motion II-A / Suspension slot (1/5) -> `11/5` (`5 + 6 = 11/5`)!
    {
        let tree = ui.skill_tree_mut();
        assert!(tree.allocate_action_skill().is_ok());
        // Select Motion I-A (branch 0, node 0) and invest 5 points to unlock Tier 1.
        let _ = tree.select_node(0, 0);
        for _ in 0..5 {
            assert!(tree.allocate_selected().is_ok());
        }
        // Select Motion II-A (branch 0, tier 1, col 0 = Suspension) and invest 1 point.
        let susp_idx = tree.branches()[0]
            .nodes
            .iter()
            .position(|n| n.name.eq_ignore_ascii_case("Motion II-A"));
        if let Some(idx) = susp_idx {
            let _ = tree.select_node(0, idx);
            assert!(tree.allocate_selected().is_ok());
        }
    }

    sync_status_menu_views(&mut ui, &mut seeded_level, "Sanctuary_P", None, None, &inv_view);
    let skills_summary = ui.echo_skills_live_summary();
    let Some(node0) = skills_summary.find_skill("Motion I-A") else {
        assert!(false, "expected Motion I-A skill node");
        return;
    };
    assert_eq!(node0.base_rank, 5);
    assert_eq!(node0.com_bonus, 6);
    assert_eq!(node0.effective_rank, 11);
    assert!(node0.is_boosted);
    assert_eq!(node0.badge_text, "11/5");
    assert_eq!(node0.com_plain_text, "5 + 6 = 11/5");
    assert!(node0.com_tooltip_html.contains("#33FFFF"));

    // Phaselock preview reflects Suspension duration boost (> base duration).
    assert!(
        skills_summary.phaselock.effective_duration_sec
            > skills_summary.phaselock.base_duration_sec
    );
    assert!(skills_summary.phaselock.is_modified());
    assert!(skills_summary.phaselock_card.plain_summary.contains("Phaselock"));

    // Respec preview reflects invested points and player cash ($5,000 >= level-30 fee).
    assert_eq!(skills_summary.respec.invested_points, 7);
    assert_eq!(skills_summary.respec.refunded_points, 7);
    assert!(skills_summary.respec.can_respec());
    assert!(skills_summary.respec_panel_html.contains("Respec 7 points"));

    // Unaffordable respec ($0 cash) cleanly reports `can_respec() == false`.
    let broke_summary = ui.sync_echo_skills_live_summary(0);
    assert!(!broke_summary.respec.can_respec());
    assert!(broke_summary.respec_panel_html.contains("requires"));
}

#[test]
fn live_echo_menu_open_tab_switch_dedup_close_and_travel_reset_audio_cues() {
    // 1. Pure state machine verification across all 5 ECHO tabs (`Tab`/`I`/`K`/`M`/`L`/`B`).
    let mut tracker = EchoMenuAudioTracker::new();
    assert!(!tracker.is_open());
    assert_eq!(tracker.update(false, StatusMenuTab::Inventory), None);

    // Closed -> Open emits `EchoOpen` once.
    assert_eq!(
        tracker.update(true, StatusMenuTab::Inventory),
        Some(PlayAudioCue::EchoOpen)
    );
    // Switching tabs while open NEVER re-fires `EchoOpen`.
    for tab in [
        StatusMenuTab::Map,
        StatusMenuTab::MissionLog,
        StatusMenuTab::Skills,
        StatusMenuTab::BadassRank,
        StatusMenuTab::Inventory,
    ] {
        assert_eq!(tracker.update(true, tab), None);
    }
    // Open -> Closed emits `EchoClose` once.
    assert_eq!(
        tracker.update(false, StatusMenuTab::Inventory),
        Some(PlayAudioCue::EchoClose)
    );
    assert_eq!(tracker.update(false, StatusMenuTab::Inventory), None);

    // 2. End-to-end PlayWorld audio cue queue verification + map-travel silent reset.
    let mut world = synthetic_play_world("Sanctuary_P");
    let _ = world.drain_pending_extra_audio_cues();

    assert_eq!(
        world.sync_echo_menu_audio_transition(true, StatusMenuTab::Map),
        Some(PlayAudioCue::EchoOpen)
    );
    assert_eq!(
        world.sync_echo_menu_audio_transition(true, StatusMenuTab::Skills),
        None
    );
    assert_eq!(
        world.sync_echo_menu_audio_transition(true, StatusMenuTab::MissionLog),
        None
    );
    assert_eq!(
        world.sync_echo_menu_audio_transition(false, StatusMenuTab::MissionLog),
        Some(PlayAudioCue::EchoClose)
    );
    assert_eq!(
        world.drain_pending_extra_audio_cues(),
        vec![PlayAudioCue::EchoOpen, PlayAudioCue::EchoClose]
    );

    // Open ECHO, then simulate map travel reset -> NO stale `EchoClose` queued!
    assert_eq!(
        world.sync_echo_menu_audio_transition(true, StatusMenuTab::Map),
        Some(PlayAudioCue::EchoOpen)
    );
    let _ = world.drain_pending_extra_audio_cues();
    world.reset_echo_menu_audio_for_travel();
    assert!(world.pending_extra_audio_cues().is_empty());

    // Opening ECHO on the new map fires `EchoOpen` cleanly again.
    assert_eq!(
        world.sync_echo_menu_audio_transition(true, StatusMenuTab::Inventory),
        Some(PlayAudioCue::EchoOpen)
    );
    assert_eq!(
        world.drain_pending_extra_audio_cues(),
        vec![PlayAudioCue::EchoOpen]
    );
}
