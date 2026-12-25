//! Wave 5 First-Hour HUD, Minimap/ECHO Map, Mission Log & Fast Travel Polish E2E Suite.
//! AI-assisted (Antigravity / Gemini Helium Medium).
//!
//! Covers (synthetic fixtures only, `AGENTS.md` rule 9):
//! 1. HUD 4-resolution viewport layout safety (`1280x720`, `1920x1080`, `2560x1440`, `3840x2160`)
//!    plus degenerate `0x0`, negative, `NaN`, and `Inf` zero-division guards.
//! 2. Low-health & shield-depleted warning pulses, directional damage arc decay/cap, and floating
//!    damage numbers (`CRITICAL!`, all 6 elemental hues, rise/fade, NaN/Inf safety).
//! 3. XP bar/toast `LEVEL UP!` & `BADASS RANK UP` priority queue, `[F] Phaselock` cooldown sweep
//!    (Lv 4 locked -> Lv 5 ready -> active -> cooldown), and Outrunner Vehicle HUD speed/boost/HP.
//! 4. Fast Travel hidden/send-only filtering (`Glacial_P` `FastTravelStation_2`,
//!    `FastTravelMachine_Hidden`, `bSendOnly`) ensuring they never shadow `GlacialIgloo` and never
//!    become selectable destinations while the 4 canonical first-hour hubs stay ordered.
//! 5. ECHO Map objective diamond, player arrow heading & facing cone, zoom/pan bounds (including
//!    `smooth_pan_clamped` fallback when `rect` is `None`), and Mission Log active-mission tracking
//!    + multi-objective progress across all 6 first-hour story missions.

use ow_assets::mission_log::{
    MissionDifficultyThresholds, MissionListConfig, MissionLogBundle, MissionLogMarkup,
    MissionLogStrings, MissionPresentationTable,
};
use ow_host::fast_travel_movie::{
    FastTravelDestinationStatus, FastTravelLocationEntry, FastTravelSliceSortMode,
    FastTravelStationMeta, FastTravelTravelRefusal, activate_station_guarded,
    build_vertical_slice_stations, fast_travel_menu_state_from_stations,
    filter_travelable_stations, is_hidden_or_send_only_station_hint, resolve_map_blob_name,
    sort_station_indices,
};
use ow_host::hud_movie::{
    DamageNumberElement, DirectionalDamageArcState, FloatingDamageNumberFeed,
    HUD_ACTION_SKILL_UNLOCK_LEVEL, HUD_STAGE_CX, HUD_STAGE_CY, HUD_STAGE_HEIGHT, HUD_STAGE_WIDTH,
    HudToastKind, HudToastQueue, HudVaultHunterIcon, MAX_DIRECTIONAL_DAMAGE_ARCS,
    MAX_FLOATING_DAMAGE_NUMBERS, VehicleHudState, VehicleSeatKind, action_skill_active_bar_frame,
    action_skill_cooldown_frame, action_skill_hud_cue, compute_hud_viewport_layout,
    low_health_warning_pulse, shield_depleted_warning_pulse,
};
use ow_host::map_movie::{
    DEFAULT_FACING_CONE_FOV_DEG, DEFAULT_FACING_CONE_RADIUS_PX, MAP_MAX_SCALE, MAP_MIN_SCALE,
    MAX_FALLBACK_MAP_PAN_PX, MapPoiKind, MapPoiMarker, clamp_movie_point_to_bounds,
    compute_player_facing_cone, landmark_frame_for_kind, movie_point, normalize_heading_deg,
    smooth_pan_clamped, step_zoom_scale,
};
use ow_host::missions_movie::{
    MissionListOptions, MissionObjectiveRecord, MissionRecord, MissionSortMode,
    MissionStageChecklist, MissionStatus, build_mission_rows_with_options,
    build_mission_turn_in_banner, mission_waypoint_badge,
};
use ow_host::ui::ClipBounds;

// ------------------------------------------------------------------------------------------------ 1. HUD 4-resolution layout safety

#[test]
fn hud_viewport_layout_is_exact_and_finite_across_all_four_standard_resolutions() {
    let resolutions = [
        (1280.0, 720.0, 1.0),
        (1920.0, 1080.0, 1.5),
        (2560.0, 1440.0, 2.0),
        (3840.0, 2160.0, 3.0),
    ];

    for (w, h, expected_scale) in resolutions {
        let layout = compute_hud_viewport_layout(w, h);
        assert!((layout.scale - expected_scale).abs() < 1e-9, "scale mismatch for {w}x{h}");
        assert!((layout.offset_x).abs() < 1e-9, "unexpected pillarbox for 16:9 {w}x{h}");
        assert!((layout.offset_y).abs() < 1e-9, "unexpected letterbox for 16:9 {w}x{h}");
        assert!((layout.scaled_width - w).abs() < 1e-9);
        assert!((layout.scaled_height - h).abs() < 1e-9);

        let centre = layout.project_stage_to_viewport(HUD_STAGE_CX, HUD_STAGE_CY);
        assert!((centre[0] - w * 0.5).abs() < 1e-9);
        assert!((centre[1] - h * 0.5).abs() < 1e-9);

        let bottom_right = layout.project_stage_to_viewport(HUD_STAGE_WIDTH, HUD_STAGE_HEIGHT);
        assert!((bottom_right[0] - w).abs() < 1e-9);
        assert!((bottom_right[1] - h).abs() < 1e-9);
    }

    // Degenerate dimensions (0, negative, NaN, Inf) must fall back safely without panic/NaN.
    for (w, h, expect_fallback_w, expect_fallback_h) in [
        (0.0, 0.0, true, true),
        (-1920.0, 1080.0, true, false),
        (f64::NAN, 720.0, true, false),
        (1280.0, f64::INFINITY, false, true),
        (f64::NEG_INFINITY, f64::NAN, true, true),
    ] {
        let layout = compute_hud_viewport_layout(w, h);
        assert!(layout.scale.is_finite() && layout.scale > 0.0);
        if expect_fallback_w {
            assert!((layout.viewport_width - HUD_STAGE_WIDTH).abs() < 1e-9);
        }
        if expect_fallback_h {
            assert!((layout.viewport_height - HUD_STAGE_HEIGHT).abs() < 1e-9);
        }
        let p = layout.project_stage_to_viewport(f64::NAN, f64::INFINITY);
        assert!(p[0].is_finite() && p[1].is_finite());
    }
}

// ------------------------------------------------------------------------------------------------ 2. Warnings, Damage Arcs & Floating Damage Numbers

#[test]
fn hud_warning_pulses_directional_damage_arcs_and_floating_damage_numbers() {
    // Low-health & shield-depleted pulses (`UNVERIFIED`).
    assert_eq!(low_health_warning_pulse(100.0, 100.0, 0.5), 0.0);
    assert_eq!(low_health_warning_pulse(0.0, 100.0, 0.5), 0.0);
    assert_eq!(low_health_warning_pulse(f32::NAN, 100.0, 0.5), 0.0);
    assert_eq!(low_health_warning_pulse(20.0, 0.0, 0.5), 0.0);
    let hp_pulse = low_health_warning_pulse(20.0, 100.0, 0.25);
    assert!(hp_pulse > 0.0 && hp_pulse <= 1.0);

    assert_eq!(shield_depleted_warning_pulse(10.0, 100.0, 0.5), 0.0);
    assert_eq!(shield_depleted_warning_pulse(0.0, 0.0, 0.5), 0.0);
    assert_eq!(shield_depleted_warning_pulse(f32::NAN, 100.0, 0.5), 0.0);
    let sh_pulse = shield_depleted_warning_pulse(0.0, 100.0, 0.5);
    assert!(sh_pulse > 0.0 && sh_pulse <= 1.0);

    // Directional damage arcs: normalization, NaN/Inf guards, decay, pruning, cap.
    let mut arcs = DirectionalDamageArcState::new();
    arcs.push_hit(450.0, 0.8, 1.0);
    assert_eq!(arcs.active().len(), 1);
    assert!((arcs.active()[0].angle_deg - 90.0).abs() < 1e-4);

    arcs.push_hit(f32::NAN, 0.0, 1.0); // zero intensity ignored
    assert_eq!(arcs.active().len(), 1);

    let alpha_start = arcs.active()[0].alpha();
    arcs.tick(0.5);
    let alpha_mid = arcs.active()[0].alpha();
    assert!(alpha_mid < alpha_start && alpha_mid > 0.0);
    arcs.tick(f32::NAN); // ignored safely
    assert_eq!(arcs.active().len(), 1);
    arcs.tick(0.6);
    assert!(arcs.active().is_empty(), "expired arc must be pruned");

    for i in 0..(MAX_DIRECTIONAL_DAMAGE_ARCS + 4) {
        arcs.push_hit((i as f32) * 30.0, 1.0, 1.0);
    }
    assert_eq!(arcs.active().len(), MAX_DIRECTIONAL_DAMAGE_ARCS);

    // Floating damage numbers: CRITICAL!, elemental colors, rise & fade, cap, NaN guards.
    let mut feed = FloatingDamageNumberFeed::new();
    feed.push(0, false, DamageNumberElement::Normal, 640.0, 360.0, 1.0); // zero dmg ignored
    assert!(feed.active().is_empty());

    let samples = [
        (42, true, DamageNumberElement::Normal, "#FFE033"),
        (88, false, DamageNumberElement::Incendiary, "#FF6A1A"),
        (55, true, DamageNumberElement::Shock, "#38B6FF"),
        (33, false, DamageNumberElement::Corrosive, "#5CFF47"),
        (19, false, DamageNumberElement::Slag, "#C05CFF"),
        (120, true, DamageNumberElement::Explosive, "#FFD84D"),
    ];
    for (dmg, crit, elem, expected_hex) in samples {
        feed.push(dmg, crit, elem, f64::NAN, f64::INFINITY, 1.0);
        let last = feed.active().last().unwrap();
        assert_eq!(last.color_hex(), expected_hex);
        if crit {
            assert!(last.label().contains("CRITICAL!"));
        } else {
            assert!(!last.label().contains("CRITICAL!"));
        }
        let pos0 = last.current_stage_pos();
        assert!(pos0[0].is_finite() && pos0[1].is_finite());
    }

    let y_before = feed.active()[0].current_stage_pos()[1];
    feed.tick(0.5);
    let y_after = feed.active()[0].current_stage_pos()[1];
    assert!(y_after < y_before, "floating damage number must rise over time");
    assert!(feed.active()[0].alpha() > 0.0 && feed.active()[0].alpha() < 1.0);
    feed.tick(0.6);
    assert!(feed.active().is_empty());

    for i in 1..=(MAX_FLOATING_DAMAGE_NUMBERS + 5) {
        feed.push(i as u32, false, DamageNumberElement::Normal, 640.0, 360.0, 1.0);
    }
    assert_eq!(feed.active().len(), MAX_FLOATING_DAMAGE_NUMBERS);
}

// ------------------------------------------------------------------------------------------------ 3. Toasts, Phaselock & Vehicle HUD

#[test]
fn hud_toasts_phaselock_cooldown_and_vehicle_outrunner_speed_alignment() {
    // Priority toast queue: LevelUp > BadassRank > AreaDiscovery > ChallengeCompleted > EridiumPickup.
    let mut toasts = HudToastQueue::new();
    assert!(toasts.push_level_up(5).is_some());
    assert!(toasts.push_eridium(4).is_some());
    assert!(toasts.push_badass_rank(12, 1).is_some());

    let first = toasts.active().unwrap();
    assert_eq!(first.kind, HudToastKind::LevelUp);
    assert!(first.format_plain_text().contains("LEVEL UP!"));
    assert!(first.format_plain_text().contains("LEVEL 5"));

    // Pending priority promotes BadassRank ahead of EridiumPickup.
    toasts.tick(first.duration_sec + 0.1);
    let second = toasts.active().unwrap();
    assert_eq!(second.kind, HudToastKind::BadassRank);
    assert!(second.format_plain_text().contains("BADASS RANK UP"));
    assert!(second.format_plain_text().contains("RANK 12"));
    assert!(second.format_plain_text().contains("+1 TOKEN"));

    // Action Skill `[F] Phaselock` cue transitions.
    let lv4 = action_skill_hud_cue(HudVaultHunterIcon::Siren, 4, 0.0, None);
    assert!(!lv4.unlocked);
    let lv5_ready = action_skill_hud_cue(
        HudVaultHunterIcon::Siren,
        HUD_ACTION_SKILL_UNLOCK_LEVEL,
        0.0,
        None,
    );
    assert!(lv5_ready.unlocked && lv5_ready.ready);
    assert_eq!(lv5_ready.prompt_label, "[F] Phaselock");
    assert_eq!(lv5_ready.cooldown_frame, action_skill_cooldown_frame(0.0));

    let active = action_skill_hud_cue(HudVaultHunterIcon::Siren, 5, 1.0, Some(0.5));
    assert!(active.active);
    assert_eq!(
        active.active_bar_frame,
        Some(action_skill_active_bar_frame(0.5))
    );

    // Vehicle HUD Outrunner alignment + NaN/Inf-safe speed readout.
    let outrunner = VehicleHudState::new_outrunner(200.0, 200.0, 0.75, true, VehicleSeatKind::Driver);
    assert_eq!(outrunner.boost_pct(), 75);
    assert!(!outrunner.is_critical_health());
    assert_eq!(VehicleHudState::speed_kph_clamped(0.0), 0);
    assert_eq!(VehicleHudState::speed_kph_clamped(2000.0), 72);
    assert_eq!(VehicleHudState::speed_kph_clamped(f32::NAN), 0);
    assert_eq!(VehicleHudState::speed_kph_clamped(f32::INFINITY), 0);
    assert_eq!(VehicleHudState::speed_kph_clamped(999_999.0), 400);
}

// ------------------------------------------------------------------------------------------------ 4. Fast Travel Hidden / Send-Only Filtering

#[test]
fn fast_travel_excludes_hidden_and_send_only_anchors_across_first_hour_hubs() {
    assert!(is_hidden_or_send_only_station_hint(
        "TheWorld.PersistentLevel.FastTravelStation_2",
        "Glacial Spawn"
    ));
    assert!(is_hidden_or_send_only_station_hint(
        "FastTravelMachine_Hidden",
        "Hidden Anchor"
    ));
    assert!(is_hidden_or_send_only_station_hint(
        "Outbound_OneWay",
        "Gate (bSendOnly)"
    ));
    assert!(!is_hidden_or_send_only_station_hint(
        "GlacialIgloo",
        "Claptrap's Place"
    ));

    let mut stations = build_vertical_slice_stations(
        "Sanctuary_P",
        &["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"],
        &[],
    );
    assert_eq!(resolve_map_blob_name("Glacial_P", "Claptrap's Place"), "GlacialIgloo");

    // Append a hidden/send-only spawn anchor and prove it is excluded everywhere selectable.
    stations.push(
        FastTravelStationMeta::new(FastTravelLocationEntry {
            id: "FastTravelStation_2".to_string(),
            display_name: "Glacial Hidden Anchor".to_string(),
            outpost_name: "Glacial_P".to_string(),
            category: "Arctic".to_string(),
            is_current: false,
            is_waypoint: false,
            missions: Vec::new(),
        })
        .with_discovered(true)
        .with_send_only(true),
    );
    let hidden_idx = stations.len() - 1;
    assert_eq!(
        activate_station_guarded(&stations, hidden_idx),
        Err(FastTravelTravelRefusal::SendOnly)
    );

    let travelable = filter_travelable_stations(&stations);
    assert_eq!(travelable.len(), 4);
    assert!(!travelable.contains(&hidden_idx));

    let ordered = sort_station_indices(&stations, FastTravelSliceSortMode::StoryOrder, false, false);
    assert_eq!(ordered, vec![0, 1, 2, 3]);

    let menu = fast_travel_menu_state_from_stations(
        &stations,
        FastTravelSliceSortMode::StoryOrder,
        true,
        None,
    );
    assert_eq!(menu.locations.len(), 4);
    assert_eq!(menu.locations[0].outpost_name, "Glacial_P");
    assert_eq!(menu.locations[1].outpost_name, "SouthernShelf_P");
    assert_eq!(menu.locations[2].outpost_name, "Ice_P");
    assert_eq!(menu.locations[3].outpost_name, "Sanctuary_P");
    assert_eq!(
        stations[3].destination_status(),
        FastTravelDestinationStatus::CurrentLocation
    );
}

// ------------------------------------------------------------------------------------------------ 5. ECHO Map & Mission Log Polish

#[test]
fn echo_map_zoom_pan_markers_and_six_first_hour_missions_track_cleanly() {
    // Zoom stays clamped in [MAP_MIN_SCALE, MAP_MAX_SCALE] and ignores NaN/Inf.
    assert_eq!(step_zoom_scale(MAP_MIN_SCALE, -10.0), MAP_MIN_SCALE);
    assert_eq!(step_zoom_scale(MAP_MAX_SCALE, 10.0), MAP_MAX_SCALE);
    assert_eq!(step_zoom_scale(f64::NAN, 0.0), MAP_MIN_SCALE);
    assert!(step_zoom_scale(f64::NAN, 1.0).is_finite());

    // `smooth_pan_clamped` enforces MAX_FALLBACK_MAP_PAN_PX even when rect is None.
    let bounded = smooth_pan_clamped([0.0, 0.0], [1.0e9, -1.0e9], 1.0, [0.0, 0.0], None, MAP_MIN_SCALE);
    assert_eq!(bounded, [MAX_FALLBACK_MAP_PAN_PX, -MAX_FALLBACK_MAP_PAN_PX]);

    // Heading normalization + facing cone + objective diamond clamping across bounds.
    assert!((normalize_heading_deg(-90.0) - 270.0).abs() < 1e-9);
    assert_eq!(normalize_heading_deg(f64::NAN), 0.0);
    let cone = compute_player_facing_cone(
        [0.0, 0.0],
        45.0,
        DEFAULT_FACING_CONE_FOV_DEG,
        DEFAULT_FACING_CONE_RADIUS_PX,
    );
    assert!(cone.arc_points.iter().all(|pt| pt[0].is_finite() && pt[1].is_finite()));

    let bounds = ClipBounds {
        x_min: -320.0,
        x_max: 320.0,
        y_min: -240.0,
        y_max: 240.0,
    };
    let marker = MapPoiMarker::new("obj_1", MapPoiKind::MissionWaypoint, "Objective", [90000.0, -90000.0, 0.0]);
    let mv = movie_point(marker.sanitized_world_xy()[0], marker.sanitized_world_xy()[1], [0.0, 0.0]);
    let (clamped, was_clamped) = clamp_movie_point_to_bounds(mv, Some(bounds));
    assert!(was_clamped);
    assert!(clamped[0] >= bounds.x_min && clamped[0] <= bounds.x_max);
    assert!(clamped[1] >= bounds.y_min && clamped[1] <= bounds.y_max);
    assert!(landmark_frame_for_kind(marker.kind.kind_key()).is_some());

    // All 6 first-hour story missions.
    let bundle = MissionLogBundle {
        presentation: MissionPresentationTable::default(),
        list: MissionListConfig::default(),
        difficulty: MissionDifficultyThresholds::default(),
        strings: MissionLogStrings::default(),
        markup: MissionLogMarkup::default(),
    };
    let missions = vec![
        MissionRecord {
            id: "m1".into(),
            source_index: 0,
            name: "My First Gun".into(),
            status: MissionStatus::Complete,
            plot: true,
            summary: "Grab a pistol.".into(),
            description: "Open the locker.".into(),
            turn_in_description: Some("Talk to Claptrap.".into()),
            teaser: None,
            turn_in: "Claptrap".into(),
            level: 1,
            xp: 50,
            credits: 0,
            tracked: false,
            has_sets: false,
            objectives: vec![MissionObjectiveRecord {
                text: "Open cabinet".into(),
                progress: 1,
                count: 1,
                done: true,
                optional: false,
            }],
        },
        MissionRecord {
            id: "m2".into(),
            source_index: 1,
            name: "Blindsided".into(),
            status: MissionStatus::Complete,
            plot: true,
            summary: "Reach Liar's Berg.".into(),
            description: "Follow Claptrap.".into(),
            turn_in_description: Some("Meet Hammerlock.".into()),
            teaser: None,
            turn_in: "Sir Hammerlock".into(),
            level: 2,
            xp: 120,
            credits: 25,
            tracked: false,
            has_sets: false,
            objectives: vec![],
        },
        MissionRecord {
            id: "m3".into(),
            source_index: 2,
            name: "Cleaning Up the Berg".into(),
            status: MissionStatus::TurnIn,
            plot: true,
            summary: "Clear bullies.".into(),
            description: "Defeat the raiders.".into(),
            turn_in_description: Some("Return to Hammerlock.".into()),
            teaser: None,
            turn_in: "Sir Hammerlock".into(),
            level: 3,
            xp: 240,
            credits: 95,
            tracked: true,
            has_sets: false,
            objectives: vec![MissionObjectiveRecord {
                text: "Clear bullies".into(),
                progress: 4,
                count: 4,
                done: true,
                optional: false,
            }],
        },
        MissionRecord {
            id: "m4".into(),
            source_index: 3,
            name: "Best Minion Ever".into(),
            status: MissionStatus::Active,
            plot: true,
            summary: "Reach Flynt's ship.".into(),
            description: "Fight past Boom and Bewm.".into(),
            turn_in_description: None,
            teaser: None,
            turn_in: "Claptrap".into(),
            level: 4,
            xp: 350,
            credits: 150,
            tracked: false,
            has_sets: false,
            objectives: vec![
                MissionObjectiveRecord {
                    text: "Find Boom and Bewm".into(),
                    progress: 1,
                    count: 1,
                    done: true,
                    optional: false,
                },
                MissionObjectiveRecord {
                    text: "Clear barricades".into(),
                    progress: 2,
                    count: 4,
                    done: false,
                    optional: false,
                },
            ],
        },
        MissionRecord {
            id: "m5".into(),
            source_index: 4,
            name: "The Road to Sanctuary".into(),
            status: MissionStatus::Active,
            plot: true,
            summary: "Drive to Sanctuary.".into(),
            description: "Use Catch-A-Ride.".into(),
            turn_in_description: None,
            teaser: None,
            turn_in: "Roland".into(),
            level: 6,
            xp: 600,
            credits: 220,
            tracked: false,
            has_sets: false,
            objectives: vec![],
        },
        MissionRecord {
            id: "m6".into(),
            source_index: 5,
            name: "Plan B".into(),
            status: MissionStatus::Active,
            plot: true,
            summary: "Power up Sanctuary.".into(),
            description: "Meet Scooter.".into(),
            turn_in_description: None,
            teaser: None,
            turn_in: "Scooter".into(),
            level: 8,
            xp: 950,
            credits: 400,
            tracked: false,
            has_sets: false,
            objectives: vec![],
        },
    ];

    let rows = build_mission_rows_with_options(
        &missions,
        &bundle,
        MissionListOptions {
            hide_completed: false,
            show_undiscovered: false,
            sort_mode: MissionSortMode::Status,
            regions: None,
        },
    );
    assert_eq!(rows.iter().filter(|r| r.is_mission()).count(), 6);

    let badge = mission_waypoint_badge(&missions[2]);
    assert!(badge.is_tracked && badge.is_turn_in);

    let checklist = MissionStageChecklist::from_objectives(&missions[3].objectives);
    assert_eq!(checklist.required_progress(), (1, 2));
    assert!(checklist.items[1].format_plain().contains("2/4"));

    let turn_in_banner = build_mission_turn_in_banner(
        &missions[2],
        &ow_host::missions_movie::MissionRewardPreview::from_mission(&missions[2]),
    )
    .unwrap();
    assert!(turn_in_banner.ready_to_turn_in);
}
