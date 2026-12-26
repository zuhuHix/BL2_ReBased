//! Wave 10 #4 — First-Hour Mission Log Regions/Badges & Native Minimap Objective
//! Elevation/Edge-Arrow + 4-Map POI Parity E2E Suite.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9);
//! elevation thresholds and host UI layout details remain `UNVERIFIED` against the running game.

use std::collections::BTreeMap;

use ow_assets::mission_log::{
    MissionDifficultyThresholds, MissionListConfig, MissionLogBundle, MissionLogMarkup,
    MissionLogStrings, MissionPresentationTable,
};
use ow_host::hud_movie::{
    Bl2HudDriver, Bl2HudState, HudMinimapExtraMarkers, HudMinimapIcon, HudMinimapIconKind,
    HudMinimapMetadata, HudMinimapState, MINIMAP_ELEVATION_THRESHOLD_UU, MinimapElevation,
    MinimapExtraMarker, WorldWaypointHudState, classify_minimap_elevation,
    compute_hud_minimap_extra_layout,
};
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};
use ow_host::map_movie::{
    CUSTOM_WAYPOINT_LANDMARK_FRAME, MapPoiKind, MapPoiMarker, clamp_movie_point_to_bounds,
    landmark_frame_for_kind, normalize_zone_title,
};
use ow_host::missions_movie::{
    MissionElementalTag, MissionListOptions, MissionLogController, MissionObjectiveRecord,
    MissionRecord, MissionRewardItemPreview, MissionRow, MissionSortMode, MissionStatus,
    MissionStatusBadge, build_mission_rows_filtered, build_mission_rows_with_options,
    infer_mission_region_from_key,
};
use ow_host::ui::{ClipBounds, RuffleMoviePlayer};

fn sample_bundle() -> MissionLogBundle {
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
    source_index: usize,
    name: &str,
    status: MissionStatus,
    plot: bool,
    tracked: bool,
    objectives: Vec<MissionObjectiveRecord>,
) -> MissionRecord {
    MissionRecord {
        id: id.to_string(),
        source_index,
        name: name.to_string(),
        status,
        plot,
        summary: String::new(),
        description: String::new(),
        turn_in_description: None,
        teaser: None,
        turn_in: String::new(),
        level: 5,
        xp: 250,
        credits: 50,
        tracked,
        has_sets: true,
        objectives,
    }
}

#[test]
fn first_hour_mission_region_dividers_infer_from_map_keys() {
    let bundle = sample_bundle();

    // Unit mapping checks for all 4 First-Hour zones + genuinely unknown key.
    assert_eq!(infer_mission_region_from_key("Glacial_P::Intro"), Some("Windshear Waste"));
    assert_eq!(infer_mission_region_from_key("GD_Glacial_M1"), Some("Windshear Waste"));
    assert_eq!(infer_mission_region_from_key("SouthernShelf_P::Flynt"), Some("Southern Shelf"));
    assert_eq!(infer_mission_region_from_key("southern_shelf_side"), Some("Southern Shelf"));
    assert_eq!(infer_mission_region_from_key("Ice_P::Power"), Some("Three Horns - Divide"));
    assert_eq!(infer_mission_region_from_key("ThreeHorns_Divide"), Some("Three Horns - Divide"));
    assert_eq!(infer_mission_region_from_key("Sanctuary_P::PlanB"), Some("Sanctuary"));
    assert_eq!(infer_mission_region_from_key("SynthUnknownZone_1"), None);

    // `build_mission_rows_filtered` (`regions: None`) must file each First-Hour mission under
    // its true region divider rather than collapsing everything into "Sanctuary".
    let missions = vec![
        make_mission("Glacial_P::M1", 0, "Cold Start", MissionStatus::Active, true, true, vec![]),
        make_mission("SouthernShelf_P::M2", 1, "Shelf Run", MissionStatus::TurnIn, true, false, vec![]),
        make_mission("Ice_P::M3", 2, "Divide Relay", MissionStatus::Active, false, false, vec![]),
        make_mission("Sanctuary_P::M4", 3, "Hub Check", MissionStatus::Active, true, false, vec![]),
        make_mission("SynthFallback_99", 4, "Mystery Job", MissionStatus::Active, false, false, vec![]),
    ];

    let rows = build_mission_rows_filtered(&missions, &bundle, true);
    let headers: Vec<&str> = rows
        .iter()
        .filter_map(|r| match r {
            MissionRow::Category { key: "region", text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();

    assert_eq!(headers.len(), 4, "expected 4 distinct region dividers: {headers:?}");
    assert!(headers[0].contains("Windshear Waste"), "got {:?}", headers[0]);
    assert!(headers[1].contains("Southern Shelf"), "got {:?}", headers[1]);
    assert!(headers[2].contains("Three Horns - Divide"), "got {:?}", headers[2]);
    assert!(headers[3].contains("Sanctuary"), "got {:?}", headers[3]);

    // Explicit regions map still takes priority over inferred names.
    let mut explicit = BTreeMap::new();
    explicit.insert("Glacial_P::M1".to_string(), "Custom Override Region".to_string());
    let override_rows = build_mission_rows_with_options(
        &missions[..1],
        &bundle,
        MissionListOptions {
            hide_completed: false,
            show_undiscovered: false,
            sort_mode: MissionSortMode::Region,
            regions: Some(&explicit),
        },
    );
    assert!(matches!(
        &override_rows[0],
        MissionRow::Category { key: "region", text, .. } if text.contains("Custom Override Region")
    ));
}

#[test]
fn rich_tab_view_preserves_status_badges_reward_item_and_elemental_tags() {
    let missions = vec![
        make_mission(
            "SouthernShelf_P::Burn",
            0,
            "Scorch the Dock",
            MissionStatus::TurnIn,
            true,
            true,
            vec![
                MissionObjectiveRecord {
                    text: "Ignite target with fire".to_string(),
                    progress: 3,
                    count: 3,
                    done: true,
                    optional: false,
                },
                MissionObjectiveRecord {
                    text: "Optional: shock the beacon".to_string(),
                    progress: 1,
                    count: 1,
                    done: true,
                    optional: true,
                },
                MissionObjectiveRecord {
                    text: "Second fire check".to_string(),
                    progress: 1,
                    count: 1,
                    done: true,
                    optional: false,
                },
            ],
        ),
        make_mission(
            "Ice_P::ReqDone",
            1,
            "Power Grid",
            MissionStatus::RequiredDone,
            false,
            false,
            vec![MissionObjectiveRecord {
                text: "Use corrosive rounds".to_string(),
                progress: 1,
                count: 1,
                done: true,
                optional: false,
            }],
        ),
        make_mission(
            "Glacial_P::Active",
            2,
            "First Steps",
            MissionStatus::Active,
            true,
            false,
            vec![],
        ),
        make_mission(
            "Sanctuary_P::Done",
            3,
            "Past Deed",
            MissionStatus::Complete,
            false,
            false,
            vec![],
        ),
    ];

    let mut ctrl = MissionLogController::new(missions, 6, 40);
    let reward = MissionRewardItemPreview {
        title: "Synth Repeater".to_string(),
        rarity_name: "Rare".to_string(),
        rarity_color_hex: "#0080FF".to_string(),
        item_type: "Pistol".to_string(),
        level: 6,
    };
    ctrl.set_reward_item("SouthernShelf_P::Burn", Some(reward.clone()));

    let rich = ctrl.to_rich_tab_view();
    // Backwards-compatible base view stays intact.
    assert_eq!(rich.base.tracked_missions.len(), 4);
    assert_eq!(rich.entries.len(), 4);

    // TurnIn row preserves badge, `?` glyph, region, reward item, and deduplicated elemental tags.
    let turn_in = &rich.entries[0];
    assert_eq!(turn_in.status, MissionStatus::TurnIn);
    assert_eq!(turn_in.status_badge, MissionStatusBadge::TurnIn);
    assert_eq!(turn_in.status_glyph, "?");
    assert_eq!(turn_in.region, "Southern Shelf");
    assert_eq!(turn_in.reward_item.as_ref(), Some(&reward));
    assert_eq!(
        turn_in.elemental_tags,
        vec![MissionElementalTag::Incendiary, MissionElementalTag::Shock]
    );
    assert!(!turn_in.base.completed);

    // RequiredDone row keeps explicit status instead of collapsing to Active.
    let req_done = &rich.entries[1];
    assert_eq!(req_done.status_badge, MissionStatusBadge::RequiredDone);
    assert_eq!(req_done.status_glyph, "?");
    assert_eq!(req_done.region, "Three Horns - Divide");
    assert_eq!(req_done.elemental_tags, vec![MissionElementalTag::Corrosive]);

    // Active row keeps Active badge and Glacial_P region.
    let active = &rich.entries[2];
    assert_eq!(active.status_badge, MissionStatusBadge::Active);
    assert_eq!(active.region, "Windshear Waste");

    // Completed row keeps Completed badge and Sanctuary region.
    let done = &rich.entries[3];
    assert_eq!(done.status_badge, MissionStatusBadge::Completed);
    assert!(done.base.completed);
    assert_eq!(done.region, "Sanctuary");

    // Available (`NotStarted`) badge mapping check.
    let avail = MissionStatusBadge::from_status(MissionStatus::NotStarted);
    assert_eq!(avail, MissionStatusBadge::Available);
    assert_eq!(avail.glyph(), "!");
    assert_eq!(avail.icon_frame(false), "new");
    assert_eq!(avail.icon_frame(true), "newMission");
}

fn build_synthetic_minimap_objective_swf() -> Vec<u8> {
    const OP_END: u8 = 0x00;
    const OP_GET_VAR: u8 = 0x1C;
    const OP_INIT_OBJECT: u8 = 0x43;
    const OP_GET_MEMBER: u8 = 0x4E;
    const OP_SET_MEMBER: u8 = 0x4F;
    const OP_PUSH: u8 = 0x96;
    const OP_DEFINE_FUNCTION: u8 = 0x9B;

    let push_str = |buf: &mut Vec<u8>, s: &str| {
        let mut p = Vec::with_capacity(s.len() + 2);
        p.push(0);
        p.extend_from_slice(s.as_bytes());
        p.push(0);
        buf.push(OP_PUSH);
        buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
        buf.extend_from_slice(&p);
    };
    let push_i32 = |buf: &mut Vec<u8>, v: i32| {
        let mut p = [0u8; 5];
        p[0] = 7;
        p[1..5].copy_from_slice(&v.to_le_bytes());
        buf.push(OP_PUSH);
        buf.extend_from_slice(&5u16.to_le_bytes());
        buf.extend_from_slice(&p);
    };
    let init_obj = |buf: &mut Vec<u8>, var_name: &str| {
        push_str(buf, var_name);
        push_i32(buf, 0);
        buf.push(OP_INIT_OBJECT);
        buf.push(0x1D); // SetVariable
    };
    let init_prop = |buf: &mut Vec<u8>, target: &str, prop: &str| {
        push_str(buf, target);
        buf.push(OP_GET_VAR);
        push_str(buf, prop);
        push_i32(buf, 0);
        buf.push(OP_INIT_OBJECT);
        buf.push(OP_SET_MEMBER);
    };
    let define_fn = |buf: &mut Vec<u8>, name: &str, params: &[&str], body: &[u8]| {
        let mut p = Vec::new();
        p.extend_from_slice(name.as_bytes());
        p.push(0);
        p.extend_from_slice(&(params.len() as u16).to_le_bytes());
        for param in params {
            p.extend_from_slice(param.as_bytes());
            p.push(0);
        }
        p.extend_from_slice(&(body.len() as u16).to_le_bytes());
        p.extend_from_slice(body);
        buf.push(OP_DEFINE_FUNCTION);
        buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
        buf.extend_from_slice(&p);
    };

    let mut actions = Vec::new();
    // Minimal p1 stub so Bl2HudDriver::try_boot succeeds cleanly and exposes minimapEcho.minimap.
    init_obj(&mut actions, "p1");
    push_str(&mut actions, "p1");
    actions.push(OP_GET_VAR);
    push_str(&mut actions, "_name");
    push_str(&mut actions, "p1");
    actions.push(OP_SET_MEMBER);
    init_prop(&mut actions, "p1", "minimapEcho");
    push_str(&mut actions, "p1");
    actions.push(OP_GET_VAR);
    push_str(&mut actions, "minimapEcho");
    actions.push(OP_GET_MEMBER);
    push_str(&mut actions, "minimap");
    push_i32(&mut actions, 0);
    actions.push(OP_INIT_OBJECT);
    actions.push(OP_SET_MEMBER);

    // Stub p1.init() and p1.gotoAndStop() as no-ops.
    let noop_body: Vec<u8> = Vec::new();
    push_str(&mut actions, "p1");
    actions.push(OP_GET_VAR);
    push_str(&mut actions, "init");
    define_fn(&mut actions, "", &[], &noop_body);
    actions.push(OP_SET_MEMBER);

    // Stub p1.minimapEcho.minimap.setMapMovie() as a no-op.
    push_str(&mut actions, "p1");
    actions.push(OP_GET_VAR);
    push_str(&mut actions, "minimapEcho");
    actions.push(OP_GET_MEMBER);
    push_str(&mut actions, "minimap");
    actions.push(OP_GET_MEMBER);
    push_str(&mut actions, "setMapMovie");
    define_fn(&mut actions, "", &["url"], &noop_body);
    actions.push(OP_SET_MEMBER);

    // Stub p1.minimapEcho.minimap.mapPlaceholder = {}
    push_str(&mut actions, "p1");
    actions.push(OP_GET_VAR);
    push_str(&mut actions, "minimapEcho");
    actions.push(OP_GET_MEMBER);
    push_str(&mut actions, "minimap");
    actions.push(OP_GET_MEMBER);
    push_str(&mut actions, "mapPlaceholder");
    push_i32(&mut actions, 0);
    actions.push(OP_INIT_OBJECT);
    actions.push(OP_SET_MEMBER);

    // Stub p1.minimapEcho.minimap.attachMovie(symbol, name, depth) to allocate sub-clips
    // `{ above: {}, below: {}, edgeArrow: {}, objective: { optional: {} } }` directly on minimap.
    let mut attach_body = Vec::new();
    // this[name] = { above: {}, below: {}, edgeArrow: {}, objective: { optional: {} } }
    push_str(&mut attach_body, "this");
    attach_body.push(OP_GET_VAR);
    push_str(&mut attach_body, "name");
    attach_body.push(OP_GET_VAR);
    push_str(&mut attach_body, "above");
    push_i32(&mut attach_body, 0);
    attach_body.push(OP_INIT_OBJECT);
    push_str(&mut attach_body, "below");
    push_i32(&mut attach_body, 0);
    attach_body.push(OP_INIT_OBJECT);
    push_str(&mut attach_body, "edgeArrow");
    push_i32(&mut attach_body, 0);
    attach_body.push(OP_INIT_OBJECT);
    push_str(&mut attach_body, "objective");
    push_str(&mut attach_body, "optional");
    push_i32(&mut attach_body, 0);
    attach_body.push(OP_INIT_OBJECT);
    push_i32(&mut attach_body, 1);
    attach_body.push(OP_INIT_OBJECT);
    push_i32(&mut attach_body, 4);
    attach_body.push(OP_INIT_OBJECT);
    attach_body.push(OP_SET_MEMBER);

    push_str(&mut actions, "p1");
    actions.push(OP_GET_VAR);
    push_str(&mut actions, "minimapEcho");
    actions.push(OP_GET_MEMBER);
    push_str(&mut actions, "minimap");
    actions.push(OP_GET_MEMBER);
    push_str(&mut actions, "attachMovie");
    define_fn(&mut actions, "", &["symbol", "name", "depth"], &attach_body);
    actions.push(OP_SET_MEMBER);

    actions.push(OP_END);

    let header = Header {
        compression: Compression::None,
        version: 8,
        stage_size: Rectangle {
            x_min: Twips::from_pixels(0.0),
            x_max: Twips::from_pixels(1280.0),
            y_min: Twips::from_pixels(0.0),
            y_max: Twips::from_pixels(720.0),
        },
        frame_rate: Fixed8::from_f32(30.0),
        num_frames: 1,
    };
    let tags = vec![
        Tag::FileAttributes(FileAttributes::empty()),
        Tag::DoAction(&actions),
        Tag::ShowFrame,
    ];
    let mut out = Vec::new();
    let _ = swf::write_swf(&header, &tags, &mut out);
    out
}

#[test]
fn minimap_objective_clip_elevation_optional_and_edge_arrow() {
    assert!((MINIMAP_ELEVATION_THRESHOLD_UU - 180.0).abs() < 1e-9);

    // Threshold classification check (±180.0 uu boundary).
    assert_eq!(classify_minimap_elevation(180.0), MinimapElevation::Level);
    assert_eq!(classify_minimap_elevation(180.01), MinimapElevation::Above);
    assert_eq!(classify_minimap_elevation(-180.0), MinimapElevation::Level);
    assert_eq!(classify_minimap_elevation(-180.01), MinimapElevation::Below);
    assert_eq!(classify_minimap_elevation(f64::NAN), MinimapElevation::Level);

    // Extra minimap layout checks for off-radar edge arrow clamping & outward rotation.
    let extra = compute_hud_minimap_extra_layout(
        0.0,
        0.0,
        0.0,
        0.0,
        &[
            MinimapExtraMarker::objective(0.0, 15_000.0, 250.0),   // right (+X)
            MinimapExtraMarker::objective(-15_000.0, 0.0, -250.0), // down (+Y)
        ],
    );
    assert_eq!(extra.edge_objectives.len(), 2);
    assert!((extra.edge_objectives[0].x - 58.0).abs() < 0.1);
    assert!((extra.edge_objectives[0].angle_deg - 0.0).abs() < 0.5);
    assert_eq!(extra.edge_objectives[0].elevation, MinimapElevation::Above);
    assert!((extra.edge_objectives[1].y - 48.0).abs() < 0.1);
    assert!((extra.edge_objectives[1].angle_deg - 90.0).abs() < 0.5);
    assert_eq!(extra.edge_objectives[1].elevation, MinimapElevation::Below);

    // Live headless Ruffle test through Bl2HudDriver verifying `"objective clip"` sub-clips
    // (`above`, `below`, `edgeArrow`, `edgeArrow._rotation`, `objective.optional`) update dynamically.
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "UI_HUD/HUD_ObjClip.swf",
            build_synthetic_minimap_objective_swf(),
        ))
        .expect("load synthetic minimap objective SWF");
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);
    driver.set_minimap_metadata(HudMinimapMetadata {
        movie_url: "../UI_TacticalMap_Synth/Synth_P.swf".to_string(),
        centre_xy: [0.0, 0.0],
        fog_blobs: Vec::new(),
        static_icons: Vec::new(),
    });

    // Case 1: On-radar objective strictly ABOVE (+250 uu > +180 uu) and optional.
    driver.set_minimap_extra_markers(Some(&HudMinimapExtraMarkers::new(
        0.0,
        vec![MinimapExtraMarker::objective(500.0, 500.0, 250.0)],
    )));
    let mut state = Bl2HudState::default();
    state.show_minimap = true;
    state.world_waypoint = Some(WorldWaypointHudState {
        screen_x: 640.0,
        screen_y: 360.0,
        scale: 1.0,
        on_screen: true,
        edge_angle_deg: 0.0,
        elevation_sign: 1,
        is_optional: true,
    });
    state.minimap = Some(HudMinimapState {
        player_x: 0.0,
        player_y: 0.0,
        yaw_deg: 0.0,
        icons: vec![HudMinimapIcon {
            kind: HudMinimapIconKind::Objective,
            x: 500.0,
            y: 500.0,
        }],
    });
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).expect("tick above"));
    assert_eq!(
        player
            .get_variable(handle, "p1.minimapEcho.minimap.objective0.above._visible")
            .ok(),
        Some(AsValue::Bool(true))
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.minimapEcho.minimap.objective0.below._visible")
            .ok(),
        Some(AsValue::Bool(false))
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.minimapEcho.minimap.objective0.edgeArrow._visible")
            .ok(),
        Some(AsValue::Bool(false))
    );
    assert_eq!(
        player
            .get_variable(
                handle,
                "p1.minimapEcho.minimap.objective0.objective.optional._visible"
            )
            .ok(),
        Some(AsValue::Bool(true))
    );

    // Case 2: Off-radar right (+X) and strictly BELOW (-250 uu < -180 uu), required.
    driver.set_minimap_extra_markers(Some(&HudMinimapExtraMarkers::new(
        0.0,
        vec![MinimapExtraMarker::objective(0.0, 15_000.0, -250.0)],
    )));
    state.world_waypoint = Some(WorldWaypointHudState {
        screen_x: 640.0,
        screen_y: 360.0,
        scale: 1.0,
        on_screen: true,
        edge_angle_deg: 0.0,
        elevation_sign: -1,
        is_optional: false,
    });
    state.minimap = Some(HudMinimapState {
        player_x: 0.0,
        player_y: 0.0,
        yaw_deg: 0.0,
        icons: vec![HudMinimapIcon {
            kind: HudMinimapIconKind::Objective,
            x: 0.0,
            y: 15_000.0,
        }],
    });
    assert!(driver.tick(&mut player, &state, 1.0 / 30.0).expect("tick off-radar below"));
    assert_eq!(
        player
            .get_variable(handle, "p1.minimapEcho.minimap.objective0.above._visible")
            .ok(),
        Some(AsValue::Bool(false))
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.minimapEcho.minimap.objective0.below._visible")
            .ok(),
        Some(AsValue::Bool(true))
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.minimapEcho.minimap.objective0.edgeArrow._visible")
            .ok(),
        Some(AsValue::Bool(true))
    );
    let rot = match player
        .get_variable(handle, "p1.minimapEcho.minimap.objective0.edgeArrow._rotation")
        .ok()
    {
        Some(AsValue::Number(n)) => n,
        other => panic!("expected numeric edgeArrow._rotation, got {other:?}"),
    };
    assert!((rot - 0.0).abs() < 0.5, "expected ~0° edgeArrow._rotation, got {rot}");
    assert_eq!(
        player
            .get_variable(
                handle,
                "p1.minimapEcho.minimap.objective0.objective.optional._visible"
            )
            .ok(),
        Some(AsValue::Bool(false))
    );
}

#[test]
fn map_movie_first_hour_titles_poi_aliases_and_clamping() {
    assert_eq!(normalize_zone_title("Glacial_P"), "Windshear Waste");
    assert_eq!(normalize_zone_title("SouthernShelf_P"), "Southern Shelf");
    assert_eq!(normalize_zone_title("Ice_P"), "Three Horns - Divide");
    assert_eq!(normalize_zone_title("Sanctuary_P"), "Sanctuary");

    // Verify all First-Hour POI alias families resolve consistently in both helpers.
    let cases = [
        ("catch_a_ride_station", MapPoiKind::CatchARide, "vss"),
        ("car", MapPoiKind::CatchARide, "vss"),
        ("vending_machine", MapPoiKind::GunVendor, "shop"),
        ("health_vendor", MapPoiKind::MedVendor, "health"),
        ("ammo_shop", MapPoiKind::AmmoVendor, "shop"),
        ("fast_travel_station", MapPoiKind::FastTravel, "rstation"),
        ("mission_board", MapPoiKind::BountyBoard, "bb"),
        ("quick_change_station", MapPoiKind::QuickChange, "customization"),
        ("area_transition", MapPoiKind::LevelTransition, "transition"),
        ("ready_to_turn_in", MapPoiKind::MissionTurnIn, "missionComplete"),
        ("new_mission", MapPoiKind::MissionAvailable, "missionNew"),
        ("custom_waypoint", MapPoiKind::CustomWaypoint, CUSTOM_WAYPOINT_LANDMARK_FRAME),
    ];
    for (alias, expected_kind, expected_frame) in cases {
        assert_eq!(
            MapPoiKind::from_kind_str(alias),
            Some(expected_kind),
            "alias {alias}"
        );
        assert_eq!(
            landmark_frame_for_kind(alias),
            Some(expected_frame),
            "frame for alias {alias}"
        );
        assert_eq!(expected_kind.landmark_frame(), expected_frame);
    }

    // Extreme and non-finite POI coordinates sanitize and clamp cleanly.
    let marker = MapPoiMarker::new(
        "poi_nan",
        MapPoiKind::FastTravel,
        "",
        [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
    );
    assert_eq!(marker.world_position, [0.0, 0.0, 0.0]);
    assert_eq!(marker.effective_label(), "Fast Travel");

    let bounds = ClipBounds {
        x_min: -100.0,
        y_min: -80.0,
        x_max: 100.0,
        y_max: 80.0,
    };
    let (clamped, was_clamped) = clamp_movie_point_to_bounds([250.0, -150.0], Some(bounds));
    assert!(was_clamped);
    assert_eq!(clamped, [100.0, -80.0]);
}
