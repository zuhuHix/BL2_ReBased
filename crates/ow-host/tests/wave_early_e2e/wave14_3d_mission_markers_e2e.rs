//! Wave 14 #5 — Floating 3D World-Space Mission Giver (`!`), Turn-In (`?`) & Objective Markers
//! + Scaleform `_root.__ow_mission_markers` Bridge E2E Suite.
//!
//! AI-assisted (Antigravity / Gemini Helium). Synthetic fixtures only (`AGENTS.md` rule 9);
//! all host marker geometry, colors, bob curves, and distance fade ranges remain `UNVERIFIED`.

use ow_host::frame::Mat4;
use ow_host::hud_movie::Bl2HudDriver;
use ow_host::overlay::{
    MAX_WORLD_MISSION_MARKERS, OverlayRenderer, WORLD_MISSION_MARKER_FADE_END_UU,
    WORLD_MISSION_MARKER_FADE_START_UU, WORLD_MISSION_MARKER_MAX_SCALE,
    WORLD_MISSION_MARKER_MIN_SCALE, WorldMissionMarker, WorldMissionMarkerKind,
    project_world_mission_marker, project_world_mission_markers, rects_world_mission_markers,
};
use ow_host::ui::RuffleMoviePlayer;
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

/// Simple perspective-like synthetic view-projection matrix where `+X` is right, `+Y` is up,
/// `+Z` is forward in front of the camera (`w = z`), and `-Z` is behind the camera (`w < 0`).
fn synthetic_vp() -> Mat4 {
    // Column-major (`cols[c][r]`): maps `(x, y, z, 1)` -> `(x, y, z, z)`.
    Mat4 {
        cols: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
        ],
    }
}

/// Minimal empty SWF 8 movie for headless Ruffle bridge tests (`AGENTS.md` rule 9).
fn build_minimal_swf() -> Vec<u8> {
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
    let tags = [Tag::FileAttributes(FileAttributes::empty()), Tag::ShowFrame];
    let mut bytes = Vec::new();
    swf::write_swf(&header, &tags, &mut bytes).expect("synthetic SWF write");
    bytes
}

#[test]
fn all_four_marker_kinds_render_distinct_in_bounds_rects() {
    let vp = synthetic_vp();
    let (w, h) = (1280u32, 720u32);

    let cases = [
        (WorldMissionMarkerKind::AvailableGiver, "CLAPTRAP", [0.0, 0.0, 100.0], 800.0),
        (WorldMissionMarkerKind::ReadyTurnIn, "ROLAND", [20.0, 5.0, 100.0], 1000.0),
        (WorldMissionMarkerKind::ActiveObjective, "BOUNTY", [-20.0, -5.0, 100.0], 1500.0),
        (WorldMissionMarkerKind::OptionalObjective, "ECHO", [10.0, -10.0, 100.0], 2000.0),
    ];

    for (kind, label, pos, dist) in cases {
        let marker = WorldMissionMarker::new(pos, kind, dist, Some(label.to_string()), 0.25);
        let rects = rects_world_mission_markers(w, h, &vp, &[marker]);
        assert!(!rects.is_empty(), "expected non-empty rects for {kind:?}");
        for r in &rects {
            assert!(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite());
            assert!(r.x0 >= 0.0 && r.x1 <= w as f32 && r.x1 > r.x0);
            assert!(r.y0 >= 0.0 && r.y1 <= h as f32 && r.y1 > r.y0);
        }
    }

    // Giver (`!`) uses bright Borderlands yellow; Turn-In (`?`) uses bright gold.
    let giver_rects = rects_world_mission_markers(
        w,
        h,
        &vp,
        &[WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            600.0,
            Some("ZED".to_string()),
            0.0,
        )],
    );
    let turnin_rects = rects_world_mission_markers(
        w,
        h,
        &vp,
        &[WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::ReadyTurnIn,
            600.0,
            Some("MARCUS".to_string()),
            0.0,
        )],
    );
    assert!(
        giver_rects.iter().any(|r| r.srgb[0] == 255 && r.srgb[1] == 224 && r.srgb[2] == 32),
        "expected bright Borderlands yellow exclamation mark fill"
    );
    assert!(
        turnin_rects.iter().any(|r| r.srgb[0] == 255 && r.srgb[1] == 184 && r.srgb[2] == 24),
        "expected bright gold question mark fill"
    );
}

#[test]
fn distance_fade_and_scale_attenuate_monotonically() {
    let vp = synthetic_vp();
    let near = project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            200.0,
            None,
            0.0,
        ),
    )
    .expect("near projection");
    let mid = project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            (WORLD_MISSION_MARKER_FADE_START_UU + WORLD_MISSION_MARKER_FADE_END_UU) * 0.5,
            None,
            0.0,
        ),
    )
    .expect("mid projection");
    let far = project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            WORLD_MISSION_MARKER_FADE_END_UU + 5000.0,
            None,
            0.0,
        ),
    )
    .expect("far projection");

    assert!(near.scale > mid.scale && mid.scale > far.scale);
    assert!(near.scale <= WORLD_MISSION_MARKER_MAX_SCALE);
    assert!((far.scale - WORLD_MISSION_MARKER_MIN_SCALE).abs() < 1e-4);
    assert!(near.alpha >= mid.alpha && mid.alpha > far.alpha);
    assert!(far.alpha > 0.0);
}

#[test]
fn vertical_bob_applies_only_to_givers_and_turn_ins() {
    let vp = synthetic_vp();
    let g0 = project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            500.0,
            None,
            0.0,
        ),
    )
    .expect("g0");
    let g1 = project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            500.0,
            None,
            0.22,
        ),
    )
    .expect("g1");
    assert!((g1.bob_offset_px - g0.bob_offset_px).abs() > 1.0);
    assert!((g1.screen_y - g0.screen_y).abs() > 1.0);

    let obj = project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new(
            [0.0, 0.0, 100.0],
            WorldMissionMarkerKind::ActiveObjective,
            500.0,
            None,
            0.22,
        ),
    )
    .expect("obj");
    assert_eq!(obj.bob_offset_px, 0.0);
}

#[test]
fn behind_camera_and_frustum_edge_clamping_stay_in_bounds() {
    let vp = synthetic_vp();
    let (w, h) = (1280u32, 720u32);

    // Behind-camera marker to the RIGHT must clamp to the right edge (not flip left).
    let behind_right = project_world_mission_marker(
        w,
        h,
        &vp,
        &WorldMissionMarker::new(
            [50.0, 0.0, -100.0],
            WorldMissionMarkerKind::ReadyTurnIn,
            1200.0,
            Some("SCOOTER".to_string()),
            0.0,
        ),
    )
    .expect("behind right");
    assert!(behind_right.behind_camera);
    assert!(!behind_right.on_screen);
    assert!(behind_right.clamped_to_edge);
    assert!(behind_right.screen_x > (w as f32) * 0.5);
    assert!(behind_right.edge_dir.is_some());

    // Directly behind camera center must dock safely to bottom edge without NaN.
    let behind_center = project_world_mission_marker(
        w,
        h,
        &vp,
        &WorldMissionMarker::new(
            [0.0, 0.0, -100.0],
            WorldMissionMarkerKind::ActiveObjective,
            2500.0,
            None,
            0.0,
        ),
    )
    .expect("behind center");
    assert!(behind_center.behind_camera);
    assert!(behind_center.clamped_to_edge);
    assert!(behind_center.screen_x.is_finite() && behind_center.screen_y.is_finite());
    assert!(behind_center.screen_y > (h as f32) * 0.5);

    // Far off-screen in front to the left clamps to left edge.
    let off_left = project_world_mission_marker(
        w,
        h,
        &vp,
        &WorldMissionMarker::new(
            [-300.0, 0.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            1800.0,
            Some("HAMMERLOCK".to_string()),
            0.0,
        ),
    )
    .expect("off left");
    assert!(!off_left.behind_camera);
    assert!(!off_left.on_screen);
    assert!(off_left.clamped_to_edge);
    assert!(off_left.screen_x < (w as f32) * 0.25);

    // Rendering all three via OverlayRenderer yields strictly bounded finite rects.
    let mut batch = OverlayRenderer::new();
    batch.push_world_mission_markers(
        (w, h),
        &vp,
        &[
            WorldMissionMarker::new([50.0, 0.0, -100.0], WorldMissionMarkerKind::ReadyTurnIn, 1200.0, Some("SCOOTER".into()), 0.0),
            WorldMissionMarker::new([0.0, 0.0, -100.0], WorldMissionMarkerKind::ActiveObjective, 2500.0, None, 0.0),
            WorldMissionMarker::new([-300.0, 0.0, 100.0], WorldMissionMarkerKind::AvailableGiver, 1800.0, Some("HAMMERLOCK".into()), 0.0),
        ],
    );
    assert!(!batch.is_empty());
    for r in batch.rects() {
        assert!(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite());
        assert!(r.x0 >= 0.0 && r.x1 <= w as f32 && r.y0 >= 0.0 && r.y1 <= h as f32);
    }
}

#[test]
fn guards_cap_and_serialization_sanitize_inputs() {
    let vp = synthetic_vp();
    assert!(project_world_mission_marker(
        0,
        720,
        &vp,
        &WorldMissionMarker::new([0.0, 0.0, 100.0], WorldMissionMarkerKind::AvailableGiver, 100.0, None, 0.0)
    )
    .is_none());
    assert!(project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new([f32::NAN, 0.0, 100.0], WorldMissionMarkerKind::AvailableGiver, 100.0, None, 0.0)
    )
    .is_none());
    assert!(project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new([0.0, 0.0, 100.0], WorldMissionMarkerKind::AvailableGiver, -5.0, None, 0.0)
    )
    .is_none());
    assert!(project_world_mission_marker(
        1280,
        720,
        &vp,
        &WorldMissionMarker::new([0.0, 0.0, 100.0], WorldMissionMarkerKind::AvailableGiver, f32::INFINITY, None, 0.0)
    )
    .is_none());

    // Cap enforcement at MAX_WORLD_MISSION_MARKERS (24).
    let many: Vec<WorldMissionMarker> = (0..40)
        .map(|i| {
            WorldMissionMarker::new(
                [(i as f32) * 2.0, 0.0, 100.0],
                WorldMissionMarkerKind::AvailableGiver,
                500.0 + (i as f32) * 10.0,
                Some("CLAP;TRAP,1\n".to_string()),
                0.1,
            )
        })
        .collect();
    let sync = project_world_mission_markers(1280, 720, &vp, &many);
    assert_eq!(sync.markers.len(), MAX_WORLD_MISSION_MARKERS);
    let ser = sync.to_serialized_string();
    assert_eq!(ser.split(';').count(), MAX_WORLD_MISSION_MARKERS);
    assert!(!ser.contains('\n'));
    for entry in ser.split(';') {
        assert_eq!(entry.split(',').count(), 10, "expected 10 CSV fields per marker: {entry}");
    }
}

#[test]
fn scaleform_hud_bridge_syncs_and_clears_world_mission_markers() {
    let vp = synthetic_vp();
    let swf_bytes = build_minimal_swf();
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new("ow_test_markers", swf_bytes))
        .expect("load minimal SWF");
    let mut driver = Bl2HudDriver::new(handle);

    let markers = vec![
        WorldMissionMarker::new(
            [0.0, 10.0, 100.0],
            WorldMissionMarkerKind::AvailableGiver,
            750.0,
            Some("CLAPTRAP".to_string()),
            0.2,
        ),
        WorldMissionMarker::new(
            [30.0, 0.0, 100.0],
            WorldMissionMarkerKind::ReadyTurnIn,
            1500.0,
            Some("ROLAND".to_string()),
            0.4,
        ),
    ];

    let expected = Bl2HudDriver::build_world_mission_marker_sync(1280, 720, &vp, &markers);
    let synced = driver
        .sync_world_mission_markers(&mut player, 1280, 720, &vp, &markers)
        .expect("sync world mission markers");
    assert_eq!(synced, expected);
    assert_eq!(synced.markers.len(), 2);

    let count = player
        .get_variable(handle, "__ow_mission_markers.count")
        .expect("read count");
    assert_eq!(count, AsValue::Number(2.0));
    assert_eq!(
        player
            .get_variable(handle, "__ow_mission_markers.s0_glyph")
            .expect("read s0_glyph"),
        AsValue::String("!".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "__ow_mission_markers.s1_glyph")
            .expect("read s1_glyph"),
        AsValue::String("?".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "__ow_mission_markers.s1_label")
            .expect("read s1_label"),
        AsValue::String("ROLAND".to_string())
    );

    driver
        .clear_world_mission_markers(&mut player)
        .expect("clear world mission markers");
    assert_eq!(
        player
            .get_variable(handle, "__ow_mission_markers.count")
            .expect("read cleared count"),
        AsValue::Number(0.0)
    );
}
