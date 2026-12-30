//! Wave 38 pure-CPU synthetic end-to-end tests for Tactical Map and Fast Travel Scaleform boot
//! diagnostics, timeout & missing-clip fallback telemetry, 4-map First-Hour fallback navigation,
//! clean reset on reopen/travel, and NaN/Inf bounds resilience.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9).

use std::collections::BTreeSet;

use ow_host::fast_travel_movie::{
    Bl2FastTravelMovieDriver, FAST_TRAVEL_PREWARM_FRAMES, FAST_TRAVEL_STAGE_HEIGHT,
    FAST_TRAVEL_STAGE_WIDTH, FastTravelAction, FastTravelBootState, FastTravelClickTarget,
    FastTravelLocationEntry, FastTravelMenuState, FastTravelMissionEntry, FastTravelMissionIcon,
    FastTravelSortMode, FastTravelStationMeta, FastTravelTravelRefusal, activate_station_guarded,
    build_fast_travel_display_rows, move_selection_skipping_locked,
};
use ow_host::map_movie::{
    Bl2MapDriver, FIRST_HOUR_MAP_IDS, FogOfWarGrid, MAP_MAX_SCALE, MAP_MIN_SCALE,
    MAP_PREWARM_FRAMES, MapMovieMetadata, MapPoiKind, MapPoiMarker, MapScaleformBootState,
    MAX_FALLBACK_MAP_PAN_PX, MAX_MAP_WORLD_COORD, clamp_pan_bounded, first_hour_map_bounds,
    movie_point, normalize_heading_deg, sanitize_world_xy, smooth_pan_clamped, smooth_zoom_scale,
    step_zoom_scale, world_point_from_movie,
};
use ow_host::inventory_movie::status_tabs::StatusMenuTabState;
use ow_host::ui::{ClipBounds, RuffleMoviePlayer};
use ow_ui::movie::{MovieDescriptor, MovieHandle, MoviePlayer};

fn build_minimal_empty_swf(frame_count: u16) -> Vec<u8> {
    let mut body = Vec::new();
    body.push(0x00);
    body.extend_from_slice(&[0x00, 30]);
    body.extend_from_slice(&frame_count.to_le_bytes());
    if frame_count > 0 {
        body.extend_from_slice(&((1u16 << 6)).to_le_bytes());
    }
    body.extend_from_slice(&0u16.to_le_bytes());
    let total_len = (8 + body.len()) as u32;
    let mut swf = Vec::with_capacity(total_len as usize);
    swf.extend_from_slice(b"FWS");
    swf.push(8);
    swf.extend_from_slice(&total_len.to_le_bytes());
    swf.extend_from_slice(&body);
    swf
}

fn push_str(buf: &mut Vec<u8>, s: &str) {
    let mut p = Vec::with_capacity(s.len() + 2);
    p.push(0);
    p.extend_from_slice(s.as_bytes());
    p.push(0);
    buf.push(0x96); // ActionPush
    buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
    buf.extend_from_slice(&p);
}

fn push_i32(buf: &mut Vec<u8>, v: i32) {
    let mut p = [0u8; 5];
    p[0] = 7;
    p[1..5].copy_from_slice(&v.to_le_bytes());
    buf.push(0x96); // ActionPush
    buf.extend_from_slice(&5u16.to_le_bytes());
    buf.extend_from_slice(&p);
}

fn init_child(buf: &mut Vec<u8>, parent: &[&str], name: &str) {
    push_str(buf, "_root");
    buf.push(0x1C); // ActionGetVariable
    for seg in parent {
        push_str(buf, seg);
        buf.push(0x4E); // ActionGetMember
    }
    push_str(buf, name);
    push_i32(buf, 0);
    buf.push(0x43); // ActionInitObject
    buf.push(0x4F); // ActionSetMember
}

fn set_str_member(buf: &mut Vec<u8>, parent: &[&str], field: &str, value: &str) {
    push_str(buf, "_root");
    buf.push(0x1C);
    for seg in parent {
        push_str(buf, seg);
        buf.push(0x4E);
    }
    push_str(buf, field);
    push_str(buf, value);
    buf.push(0x4F);
}

fn set_num_member(buf: &mut Vec<u8>, parent: &[&str], field: &str, value: i32) {
    push_str(buf, "_root");
    buf.push(0x1C);
    for seg in parent {
        push_str(buf, seg);
        buf.push(0x4E);
    }
    push_str(buf, field);
    push_i32(buf, value);
    buf.push(0x4F);
}

fn define_noop_method(buf: &mut Vec<u8>, parent: &[&str], method_name: &str) {
    let body = [0x00u8]; // ActionEnd
    let mut hdr = Vec::new();
    hdr.push(0); // anonymous
    hdr.extend_from_slice(&0u16.to_le_bytes()); // 0 params
    hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

    push_str(buf, "_root");
    buf.push(0x1C);
    for seg in parent {
        push_str(buf, seg);
        buf.push(0x4E);
    }
    push_str(buf, method_name);
    buf.push(0x9B); // ActionDefineFunction
    buf.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
    buf.extend_from_slice(&hdr);
    buf.extend_from_slice(&body);
    buf.push(0x4F);
}

fn write_swf_tags(width_px: i32, height_px: i32, frame_rate: u8, tags: Vec<ruffle_core::swf::Tag<'_>>) -> Vec<u8> {
    use ruffle_core::swf::{self, Compression, FileAttributes, Header, Rectangle, Tag, Twips, Fixed8};

    let mut all_tags = Vec::with_capacity(tags.len() + 2);
    all_tags.push(Tag::FileAttributes(FileAttributes::empty()));
    all_tags.extend(tags);
    all_tags.push(Tag::End);

    let header = Header {
        compression: Compression::None,
        version: 8,
        stage_size: Rectangle {
            x_min: Twips::from_pixels(0.0),
            x_max: Twips::from_pixels(width_px as f64),
            y_min: Twips::from_pixels(0.0),
            y_max: Twips::from_pixels(height_px as f64),
        },
        frame_rate: Fixed8::from_f32(f32::from(frame_rate)),
        num_frames: 3,
    };
    let mut out = Vec::new();
    if let Err(err) = swf::write_swf(&header, &all_tags, &mut out) {
        panic!("synthetic SWF serialization failed: {err}");
    }
    out
}

fn build_status_map_swf(with_placeholder: bool, placeholder_width: i32) -> Vec<u8> {
    use ruffle_core::swf::{FrameLabel, Tag};

    let mut f1 = Vec::new();
    f1.push(0x07); // ActionStop
    f1.push(0x00);

    let mut f2 = Vec::new();
    init_child(&mut f2, &[], "ring");
    init_child(&mut f2, &[], "header");
    init_child(&mut f2, &[], "map");
    if with_placeholder {
        init_child(&mut f2, &["map"], "mapPlaceholder");
        set_str_member(&mut f2, &["map", "mapPlaceholder"], "_name", "mapPlaceholder");
        set_num_member(&mut f2, &["map", "mapPlaceholder"], "_width", placeholder_width);
        set_num_member(&mut f2, &["map", "mapPlaceholder"], "_height", placeholder_width);
        define_noop_method(&mut f2, &["map"], "setMapMovie");
        define_noop_method(&mut f2, &["map"], "setMapScale");
        define_noop_method(&mut f2, &["map"], "toggleFogOfWarBlob");
    }
    f2.push(0x07);
    f2.push(0x00);

    let tags = vec![
        Tag::DoAction(&f1),
        Tag::ShowFrame,
        Tag::FrameLabel(FrameLabel {
            label: "map".into(),
            is_anchor: false,
        }),
        Tag::DoAction(&f2),
        Tag::ShowFrame,
        Tag::ShowFrame,
    ];
    write_swf_tags(1280, 720, 30, tags)
}

fn build_fast_travel_swf(
    with_teleport: bool,
    with_optional_maps_and_sort: bool,
    tab_text: &str,
    mission_header_text: &str,
) -> Vec<u8> {
    use ruffle_core::swf::{FrameLabel, Tag};

    let mut f1 = Vec::new();
    f1.push(0x07);
    f1.push(0x00);

    let mut f3 = Vec::new();
    init_child(&mut f3, &[], "ring");
    if with_teleport {
        init_child(&mut f3, &[], "teleport");
        set_str_member(&mut f3, &["teleport"], "_name", "teleport");
        set_num_member(&mut f3, &["teleport"], "_x", 0);
        set_num_member(&mut f3, &["teleport"], "_y", 0);
        init_child(&mut f3, &["teleport"], "fastTravelTab");
        set_str_member(&mut f3, &["teleport", "fastTravelTab"], "_name", "fastTravelTab");
        set_str_member(&mut f3, &["teleport", "fastTravelTab"], "text", tab_text);
        init_child(&mut f3, &["teleport"], "listPanel");
        set_str_member(&mut f3, &["teleport", "listPanel"], "_name", "listPanel");
        init_child(&mut f3, &["teleport"], "locationMissions");
        set_str_member(&mut f3, &["teleport", "locationMissions"], "_name", "locationMissions");
        init_child(&mut f3, &["teleport", "locationMissions"], "headerText");
        set_str_member(
            &mut f3,
            &["teleport", "locationMissions", "headerText"],
            "_name",
            "headerText",
        );
        set_str_member(
            &mut f3,
            &["teleport", "locationMissions", "headerText"],
            "text",
            mission_header_text,
        );
        if with_optional_maps_and_sort {
            init_child(&mut f3, &["teleport"], "maps");
            set_str_member(&mut f3, &["teleport", "maps"], "_name", "maps");
            init_child(&mut f3, &["teleport", "listPanel"], "pcSortButton");
            set_str_member(
                &mut f3,
                &["teleport", "listPanel", "pcSortButton"],
                "_name",
                "pcSortButton",
            );
        }
    }
    f3.push(0x07);
    f3.push(0x00);

    let tags = vec![
        Tag::DoAction(&f1),
        Tag::ShowFrame,
        Tag::ShowFrame,
        Tag::FrameLabel(FrameLabel {
            label: "teleport".into(),
            is_anchor: false,
        }),
        Tag::DoAction(&f3),
        Tag::ShowFrame,
    ];
    write_swf_tags(FAST_TRAVEL_STAGE_WIDTH as i32, FAST_TRAVEL_STAGE_HEIGHT as i32, 24, tags)
}

fn first_hour_menu_state() -> FastTravelMenuState {
    FastTravelMenuState {
        open: true,
        selected: 0,
        sort_mode: FastTravelSortMode::GameOrder,
        category_header: "LOCATIONS".to_string(),
        status_note: None,
        locations: vec![
            FastTravelLocationEntry {
                id: "WindshearWaste".to_string(),
                display_name: "Windshear Waste".to_string(),
                outpost_name: "Glacial_P".to_string(),
                category: "Borderlands 2".to_string(),
                is_current: false,
                is_waypoint: false,
                missions: Vec::new(),
            },
            FastTravelLocationEntry {
                id: "SouthernShelf".to_string(),
                display_name: "Liar's Berg".to_string(),
                outpost_name: "SouthernShelf_P".to_string(),
                category: "Borderlands 2".to_string(),
                is_current: false,
                is_waypoint: false,
                missions: vec![FastTravelMissionEntry {
                    title: "Cleaning Up the Berg".to_string(),
                    icon: FastTravelMissionIcon::InProgressPlot,
                }],
            },
            FastTravelLocationEntry {
                id: "ThreeHornsDivide".to_string(),
                display_name: "Three Horns - Divide".to_string(),
                outpost_name: "Ice_P".to_string(),
                category: "Borderlands 2".to_string(),
                is_current: false,
                is_waypoint: true,
                missions: Vec::new(),
            },
            FastTravelLocationEntry {
                id: "Sanctuary".to_string(),
                display_name: "Sanctuary".to_string(),
                outpost_name: "Sanctuary_P".to_string(),
                category: "Borderlands 2".to_string(),
                is_current: true,
                is_waypoint: false,
                missions: Vec::new(),
            },
        ],
    }
}

fn load_movie(player: &mut RuffleMoviePlayer, name: &str, bytes: Vec<u8>) -> MovieHandle {
    match player.load(&MovieDescriptor::new(name, bytes)) {
        Ok(h) => h,
        Err(err) => panic!("failed to load synthetic movie {name}: {err}"),
    }
}

#[test]
fn map_boot_timeout_populates_diagnostics_preserves_state_and_resets_cleanly() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = load_movie(&mut player, "UI_StatusMenu/Empty.swf", build_minimal_empty_swf(0));
    let meta = MapMovieMetadata {
        display_name: "Sanctuary".to_string(),
        movie_url: "/ package/UI_TacticalMap/Sanctuary_P".to_string(),
        centre: [0.0, 0.0],
        fog_blobs: Vec::new(),
        landmarks: Vec::new(),
    };
    let mut driver = Bl2MapDriver::from_metadata(handle, meta);
    assert_eq!(driver.boot_diagnostics().state, MapScaleformBootState::Pending);
    assert!(driver.boot_diagnostics().is_pending());
    assert!(!driver.is_fallback_active());

    // Populate POIs, fog-of-war, and custom waypoint before fallback triggers.
    assert!(driver.set_typed_pois(vec![MapPoiMarker {
        id: "ft_sanctuary".to_string(),
        kind: MapPoiKind::FastTravel,
        label: "Sanctuary Fast Travel".to_string(),
        subtitle: "Hub".to_string(),
        world_position: [128.0, 256.0, 0.0],
        yaw_deg: 90.0,
    }]));
    assert!(driver.reveal_fog_at_world(128.0, 256.0) > 0);
    assert!(driver.set_custom_waypoint([512.0, -256.0, 0.0]));

    let mut ready = false;
    for _ in 0..=MAP_PREWARM_FRAMES {
        if driver.try_boot_or_fallback(&mut player) {
            ready = true;
            break;
        }
    }
    assert!(ready);
    assert!(!driver.is_booted());
    assert!(driver.is_fallback_active());

    let diag = driver.boot_diagnostics();
    assert_eq!(diag.state, MapScaleformBootState::FallbackTimeout);
    assert_eq!(diag.ticks_elapsed, MAP_PREWARM_FRAMES);
    assert_eq!(diag.budget_frames, MAP_PREWARM_FRAMES);
    assert!(!diag.frames_loaded_ok);
    assert!(diag.is_fallback());
    assert!(diag.fallback_reason.is_some());
    assert!(diag.summary().contains("fallback_timeout"));

    // Fallback UI keeps First-Hour bounds, POIs, fog-of-war, waypoint, and zoom/pan alive.
    assert_eq!(driver.map_rect(), first_hour_map_bounds("Sanctuary_P"));
    assert_eq!(driver.typed_pois().len(), 1);
    assert!(driver.fog_of_war().revealed_cell_count() > 0);
    assert!(driver.custom_waypoint().is_some());
    assert!(driver.zoom_step(1.0));
    assert!(driver.pan_by(32.0, -24.0));
    assert!(driver.view_scale() > MAP_MIN_SCALE);

    // Map travel resets fallback diagnostics and per-map state cleanly.
    driver.reset_for_map_change(MapMovieMetadata {
        display_name: "SouthernShelf_P".to_string(),
        movie_url: "/ package/UI_TacticalMap/SouthernShelf_P".to_string(),
        centre: [0.0, 0.0],
        fog_blobs: Vec::new(),
        landmarks: Vec::new(),
    });
    assert_eq!(driver.boot_diagnostics().state, MapScaleformBootState::Pending);
    assert_eq!(driver.boot_diagnostics().ticks_elapsed, 0);
    assert!(!driver.is_fallback_active());
    assert!(driver.boot_diagnostics().fallback_reason.is_none());
    assert_eq!(driver.fog_of_war().revealed_cell_count(), 0);
    assert!(driver.typed_pois().is_empty());
    assert!(driver.custom_waypoint().is_none());
    assert_eq!(driver.view_scale(), MAP_MIN_SCALE);
}

#[test]
fn map_missing_placeholder_and_stalled_submovie_report_explicit_diagnostics() {
    // Case A: `"map"` frame exists but `map.mapPlaceholder` clip is missing.
    let mut player = RuffleMoviePlayer::new_headless();
    let missing_handle = load_movie(
        &mut player,
        "UI_StatusMenu/NoPlaceholder.swf",
        build_status_map_swf(false, 0),
    );
    let mut driver = Bl2MapDriver::from_metadata(
        missing_handle,
        MapMovieMetadata {
            display_name: "Ice_P".to_string(),
            movie_url: String::new(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
        },
    );
    let mut saw_err = false;
    for _ in 0..=MAP_PREWARM_FRAMES + 1 {
        let _ = player.advance(missing_handle, 1.0 / 30.0);
        if driver.try_boot(&mut player).is_err() {
            saw_err = true;
            break;
        }
    }
    assert!(saw_err);
    let diag = driver.boot_diagnostics();
    assert_eq!(diag.state, MapScaleformBootState::FallbackMissingClip);
    assert!(diag.frames_loaded_ok);
    assert!(diag.entered_map_frame);
    assert!(!diag.placeholder_found);
    assert_eq!(diag.missing_clip.as_deref(), Some("map.mapPlaceholder"));
    assert!(diag.fallback_active);
    driver.reset_boot_state();
    assert_eq!(driver.boot_diagnostics().state, MapScaleformBootState::Pending);
    assert_eq!(driver.boot_diagnostics().ticks_elapsed, 0);
    assert!(!driver.is_fallback_active());

    // Case B: `map.mapPlaceholder` exists but sub-movie never settles (width stays 0).
    let stalled_handle = load_movie(
        &mut player,
        "UI_StatusMenu/StalledSubmovie.swf",
        build_status_map_swf(true, 0),
    );
    let mut stalled_driver = Bl2MapDriver::from_metadata(
        stalled_handle,
        MapMovieMetadata {
            display_name: "Glacial_P".to_string(),
            movie_url: "/ package/UI_TacticalMap/Glacial_P".to_string(),
            centre: [0.0, 0.0],
            fog_blobs: Vec::new(),
            landmarks: Vec::new(),
        },
    );
    let mut saw_timeout = false;
    for _ in 0..=MAP_PREWARM_FRAMES + 1 {
        let _ = player.advance(stalled_handle, 1.0 / 30.0);
        if stalled_driver.try_boot(&mut player).is_err() {
            saw_timeout = true;
            break;
        }
    }
    assert!(saw_timeout);
    let sdiag = stalled_driver.boot_diagnostics();
    assert_eq!(sdiag.state, MapScaleformBootState::FallbackTimeout);
    assert!(sdiag.frames_loaded_ok);
    assert!(sdiag.entered_map_frame);
    assert!(sdiag.placeholder_found);
    assert!(!sdiag.map_movie_loaded);
    assert_eq!(sdiag.missing_clip.as_deref(), Some("map.mapPlaceholder"));
    assert!(sdiag.fallback_active);
}

#[test]
fn map_nan_inf_coordinate_projection_and_bounds_resilience() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = load_movie(&mut player, "UI_StatusMenu/Bounds.swf", build_minimal_empty_swf(1));

    assert_eq!(sanitize_world_xy(f64::NAN, f64::INFINITY), [0.0, 0.0]);
    assert_eq!(
        sanitize_world_xy(MAX_MAP_WORLD_COORD * 4.0, -MAX_MAP_WORLD_COORD * 4.0),
        [MAX_MAP_WORLD_COORD, -MAX_MAP_WORLD_COORD]
    );
    assert_eq!(movie_point(f64::NAN, f64::NEG_INFINITY, [f64::NAN, 128.0]), [-1.0, 0.0]);
    assert_eq!(world_point_from_movie([f64::INFINITY, f64::NAN], [100.0, -200.0]), [100.0, -200.0]);
    assert_eq!(normalize_heading_deg(f64::NAN), 0.0);
    assert_eq!(normalize_heading_deg(f64::INFINITY), 0.0);
    assert_eq!(step_zoom_scale(f64::NAN, f64::INFINITY), MAP_MIN_SCALE);
    assert_eq!(smooth_zoom_scale(f64::NAN, MAP_MAX_SCALE + 500.0, f64::NAN), MAP_MAX_SCALE);

    let clamped_pan = smooth_pan_clamped(
        [f64::NAN, f64::INFINITY],
        [1.0e9, -1.0e9],
        f64::NAN,
        [f64::NAN, 0.0],
        None,
        f64::INFINITY,
    );
    assert!(clamped_pan[0].is_finite() && clamped_pan[1].is_finite());
    assert_eq!(clamped_pan, [MAX_FALLBACK_MAP_PAN_PX, -MAX_FALLBACK_MAP_PAN_PX]);

    let mut fog = FogOfWarGrid::new("Sanctuary_P", f64::NAN);
    assert_eq!(fog.world_to_cell(f64::NAN, 0.0), None);
    assert_eq!(fog.reveal_at_world(f64::INFINITY, f64::NEG_INFINITY, 3), 0);

    for map_id in FIRST_HOUR_MAP_IDS {
        let mut driver = Bl2MapDriver::from_metadata(
            handle,
            MapMovieMetadata {
                display_name: map_id.to_string(),
                movie_url: String::new(),
                centre: [0.0, 0.0],
                fog_blobs: Vec::new(),
                landmarks: Vec::new(),
            },
        );
        driver.enter_fallback_mode(
            MapScaleformBootState::FallbackTimeout,
            None,
            "synthetic test fallback",
        );
        assert!(driver.map_rect().is_some());
        assert!(!driver.zoom_step(f64::NAN));
        assert!(!driver.pan_by(f64::INFINITY, f64::NEG_INFINITY));
        driver.apply_smooth_zoom_pan(f64::NAN, [f64::INFINITY, f64::NAN], f64::NAN, [f64::NAN, 0.0]);
        assert!(driver.view_scale().is_finite());
        assert!(driver.view_pan()[0].is_finite() && driver.view_pan()[1].is_finite());
        driver.set_map_rect(Some(ClipBounds {
            x_min: f64::NAN,
            x_max: 100.0,
            y_min: 0.0,
            y_max: f64::INFINITY,
        }));
        assert!(driver.map_rect().is_none());
        assert!(driver.hit_test(f32::NAN, f32::INFINITY).is_none());
        assert!(driver.hover_poi_at_clip(f64::NAN, f64::INFINITY, f64::NAN).is_none());
        assert!(driver.select_poi_at_clip(f64::NEG_INFINITY, f64::NAN, 10.0).is_none());
        let p = clamp_pan_bounded([f64::NAN, f64::INFINITY], [0.0, 0.0], first_hour_map_bounds(map_id), MAP_MIN_SCALE);
        assert!(p[0].is_finite() && p[1].is_finite());
    }

    let tabs = StatusMenuTabState::default();
    assert!(tabs.map().player_position[0].is_finite());
}

#[test]
fn fast_travel_timeout_diagnostics_4map_fallback_navigation_and_reset() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = load_movie(&mut player, "UI_FastTravelStation/Empty.swf", build_minimal_empty_swf(0));
    let mut driver = Bl2FastTravelMovieDriver::new(handle);
    let mut state = first_hour_menu_state();

    assert_eq!(driver.boot_diagnostics().state, FastTravelBootState::Pending);
    assert!(!driver.is_fallback_active());

    let boot_res = driver.boot(&mut player);
    assert!(boot_res.is_err());
    let diag = driver.boot_diagnostics();
    assert_eq!(diag.state, FastTravelBootState::FallbackTimeout);
    assert_eq!(diag.ticks_elapsed, FAST_TRAVEL_PREWARM_FRAMES);
    assert_eq!(diag.budget_frames, FAST_TRAVEL_PREWARM_FRAMES);
    assert!(!diag.frames_loaded_ok);
    assert!(diag.fallback_active);
    assert!(diag.fallback_reason.is_some());
    assert!(diag.summary().contains("fallback_timeout"));

    // Reset and enter fallback via boot_or_fallback -> all 4 First-Hour stations remain navigable.
    driver.reset_for_reopen();
    assert_eq!(driver.boot_diagnostics().state, FastTravelBootState::Pending);
    assert_eq!(driver.boot_diagnostics().ticks_elapsed, 0);
    assert!(!driver.is_fallback_active());

    let _report = driver.boot_or_fallback(&mut player, &state);
    assert!(driver.is_fallback_active());
    assert_eq!(driver.boot_diagnostics().state, FastTravelBootState::FallbackTimeout);
    assert!(!driver.hit_rects().is_empty());

    // Subsequent sync_state must not re-run a stalled boot loop.
    let calls_before = driver.avm_calls_total();
    assert_eq!(driver.sync_state(&mut player, &state).ok(), Some(false));
    assert_eq!(driver.avm_calls_total(), calls_before);

    // Navigate across all 4 First-Hour stations in fallback mode.
    let mut visited_ids = BTreeSet::new();
    visited_ids.insert(state.locations[state.selected].id.clone());
    for _ in 0..3 {
        assert!(driver.scroll_by(1, &mut state));
        visited_ids.insert(state.locations[state.selected].id.clone());
    }
    assert_eq!(visited_ids.len(), 4);

    // Verify sort toggle and close buttons are hit-testable from fallback hit rects.
    let mut clicked_sort = false;
    let mut clicked_close = false;
    for rect in driver.hit_rects() {
        let cx = 0.5 * (rect.screen_rect[0] + rect.screen_rect[2]) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let cy = 0.5 * (rect.screen_rect[1] + rect.screen_rect[3]) / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        match rect.target {
            FastTravelClickTarget::SortButton => {
                clicked_sort = matches!(driver.hit_test(cx, cy, &state), Some(FastTravelClickTarget::SortButton));
            }
            FastTravelClickTarget::CloseButton => {
                clicked_close = matches!(driver.hit_test(cx, cy, &state), Some(FastTravelClickTarget::CloseButton));
            }
            _ => {}
        }
    }
    assert!(clicked_sort);
    assert!(clicked_close);

    // Reset cleanly on reopen.
    driver.reset_for_reopen();
    assert!(!driver.is_booted());
    assert!(!driver.is_fallback_active());
    assert!(driver.hit_rects().is_empty());
    assert_eq!(driver.boot_diagnostics().state, FastTravelBootState::Pending);
}

#[test]
fn fast_travel_missing_teleport_clip_and_placeholder_fallback_telemetry() {
    // Case A: SWF loads frames cleanly but lacks root `teleport` clip -> FallbackMissingClip.
    let mut player = RuffleMoviePlayer::new_headless();
    let missing_handle = load_movie(
        &mut player,
        "UI_FastTravelStation/NoTeleport.swf",
        build_fast_travel_swf(false, false, "", ""),
    );
    let mut missing_driver = Bl2FastTravelMovieDriver::new(missing_handle);
    let state = first_hour_menu_state();
    let report = missing_driver.boot_or_fallback(&mut player, &state);
    assert!(!report.has_teleport);
    assert!(missing_driver.is_fallback_active());
    let mdiag = missing_driver.boot_diagnostics();
    assert_eq!(mdiag.state, FastTravelBootState::FallbackMissingClip);
    assert!(mdiag.frames_loaded_ok);
    assert!(mdiag.missing_clips.iter().any(|c| c == "teleport"));
    assert!(!missing_driver.hit_rects().is_empty());
    assert!(matches!(
        missing_driver.pointer_click(
            (60.0 + 150.0) / (FAST_TRAVEL_STAGE_WIDTH as f32),
            (135.0 + 24.0 + 10.0) / (FAST_TRAVEL_STAGE_HEIGHT as f32),
            &mut first_hour_menu_state(),
        ),
        Some(FastTravelAction::Travel { .. })
    ));

    // Case B: `teleport` present, unresolved `$<...>` + empty label trigger `needs_placeholder_fallback`,
    // and missing optional clips (`maps`, `pcSortButton`) are reported accurately.
    let partial_handle = load_movie(
        &mut player,
        "UI_FastTravelStation/Partial.swf",
        build_fast_travel_swf(true, false, "$<StringAliasMap:FT_TAB>", ""),
    );
    let mut partial_driver = Bl2FastTravelMovieDriver::new(partial_handle);
    let preport = partial_driver.boot_or_fallback(&mut player, &state);
    assert!(preport.has_teleport);
    assert!(!preport.has_maps);
    assert!(!preport.has_sort_button);
    assert!(!partial_driver.is_fallback_active());

    let pdiag = partial_driver.boot_diagnostics();
    assert_eq!(pdiag.state, FastTravelBootState::SwfReady);
    assert!(pdiag.is_ready());
    assert_eq!(pdiag.placeholder_fallback_count, 2);
    assert!(
        pdiag
            .placeholder_fallback_fields
            .iter()
            .any(|f| f == "teleport.fastTravelTab.text")
    );
    assert!(
        pdiag
            .placeholder_fallback_fields
            .iter()
            .any(|f| f == "teleport.locationMissions.headerText.text")
    );
    assert!(pdiag.missing_clips.iter().any(|c| c == "teleport.maps"));
    assert!(
        pdiag
            .missing_clips
            .iter()
            .any(|c| c == "teleport.listPanel.pcSortButton")
    );
}

#[test]
fn fast_travel_nan_inf_pointer_and_station_bounds_resilience() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = load_movie(&mut player, "UI_FastTravelStation/Resilience.swf", build_minimal_empty_swf(1));
    let mut driver = Bl2FastTravelMovieDriver::new(handle);

    let mut empty_state = FastTravelMenuState {
        open: true,
        selected: usize::MAX,
        sort_mode: FastTravelSortMode::Alphabetical,
        category_header: String::new(),
        status_note: None,
        locations: Vec::new(),
    };
    assert!(driver.hit_test(f32::NAN, f32::INFINITY, &empty_state).is_none());
    assert!(driver.pointer_move(f32::NEG_INFINITY, f32::NAN, &mut empty_state).is_none());
    assert!(driver.pointer_click(f32::NAN, 0.5, &mut empty_state).is_none());
    assert!(!driver.scroll_by(1, &mut empty_state));
    assert!(!driver.tick_warp_banner(f32::NAN));
    assert!(!driver.tick_warp_banner(f32::INFINITY));
    assert_eq!(
        driver.request_confirm_selected(&empty_state),
        Err(FastTravelTravelRefusal::Locked)
    );
    assert!(driver.confirm_pending_travel(&empty_state).is_none());

    let slice = driver.scroll_viewport_slice(&empty_state);
    assert!(slice.thumb_start_frac.is_finite());
    assert!(slice.thumb_size_frac.is_finite());
    assert!(build_fast_travel_display_rows(&empty_state, true).is_empty());

    let empty_stations: Vec<FastTravelStationMeta> = Vec::new();
    assert_eq!(activate_station_guarded(&empty_stations, 99), Err(FastTravelTravelRefusal::Locked));
    assert_eq!(move_selection_skipping_locked(&empty_stations, 0, 1), None);
}
