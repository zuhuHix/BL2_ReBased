//! Wave 6B (`w6b-host-shell`): End-to-end host shell hardening tests covering CLI argument
//! validation, frame-hitch `dt` clamping, `0x0` minimize/resize safety, `frame` matrix NaN/Inf
//! rejection, `live_tune` bounds & UTF-8 safety, and `story_kismet` NaN/Inf/cycle safety.
//!
//! AI-assisted (Antigravity / Gemini Helium Medium).
//! Synthetic test inputs only (`AGENTS.md` rule 9).

use std::ffi::OsString;
use std::time::Duration;

use ow_core::units::Rotator;
use ow_host::app::{MAX_FRAME_DT, clamp_frame_dt};
use ow_host::args::{Command, MAX_WINDOW_DIMENSION_PX, parse, parse_full};
use ow_host::frame::{
    Mat4, perspective_reverse_z, perspective_reverse_z_infinite, rotator_from_engine, view_matrix,
};
use ow_host::live_tune::{
    LiveTuneParams, MAX_LIVE_TUNE_JSON_BYTES, parse_json, strip_json_line_comments,
    sun_direction_from_angles_deg, write_camera_telemetry_json,
};
use ow_host::sim::{HostCommand, Simulation, StubWorld};
use ow_host::story_kismet::{
    KismetNode, KismetNodeKind, KismetOutputEdge, MAX_KISMET_STEPS_PER_TICK, MapKismetGraph,
    MatineeKeyframe, StoryKismetCommand, StoryKismetRunner, StoryKismetSignal, lerp_yaw_deg,
    sample_matinee_keyframes,
};

fn parse_cli(args: &[&str]) -> Result<Command, String> {
    let os_args: Vec<OsString> = args.iter().map(OsString::from).collect();
    parse(&os_args)
}

#[test]
fn cli_rejects_invalid_fov_size_map_and_camera_values() {
    for bad_fov in ["NaN", "inf", "-inf", "-10", "0", "59.9", "120.1", "wide"] {
        assert!(
            parse_cli(&["--game", "G", "--map", "Test_P", "--play", "--fov", bad_fov]).is_err(),
            "expected --fov {bad_fov} to be rejected"
        );
    }

    for bad_size in [
        "0x720",
        "1280x0",
        "0x0",
        "-100x720",
        "1280x-720",
        "16385x720",
        "1280x16385",
        "99999999x99999999",
        "1280",
        "axb",
    ] {
        assert!(
            parse_cli(&["--game", "G", "--map", "Test_P", "--window", "--size", bad_size]).is_err(),
            "expected --size {bad_size} to be rejected"
        );
    }

    // Boundary maximum resolution is accepted cleanly.
    let max_size = format!("{MAX_WINDOW_DIMENSION_PX}x{MAX_WINDOW_DIMENSION_PX}");
    assert!(matches!(
        parse_cli(&["--game", "G", "--map", "Test_P", "--window", "--size", &max_size]),
        Ok(Command::Scene {
            size: Some((w, h)),
            ..
        }) if w == MAX_WINDOW_DIMENSION_PX && h == MAX_WINDOW_DIMENSION_PX
    ));

    // Empty or whitespace-only map names are rejected cleanly.
    for bad_map in ["", "   ", "\t\n"] {
        assert!(
            parse_cli(&["--game", "G", "--map", bad_map, "--window"]).is_err(),
            "expected --map {bad_map:?} to be rejected"
        );
    }

    // Invalid camera arguments fail cleanly without panicking.
    let os_bad_cam: Vec<OsString> = [
        "--game",
        "G",
        "--map",
        "Test_P",
        "--play",
        "--camera",
        "0,0,0,NaN,0,0",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    assert!(parse_full(&os_bad_cam).is_err());

    let os_bad_cam_u16: Vec<OsString> = [
        "--game",
        "G",
        "--map",
        "Test_P",
        "--play",
        "--camera-u16",
        "0,0,0,70000,0,0",
    ]
    .iter()
    .map(OsString::from)
    .collect();
    assert!(parse_full(&os_bad_cam_u16).is_err());

    // Zero frame count and zero time limit are rejected.
    assert!(parse_cli(&["--game", "G", "--frames", "0"]).is_err());
    assert!(parse_cli(&["--game", "G", "--frames", "10", "--time-limit", "0"]).is_err());
}

#[test]
fn frame_dt_clamp_caps_hitches_and_preserves_normal_steps() {
    assert_eq!(clamp_frame_dt(Duration::ZERO), Duration::ZERO);
    assert_eq!(
        clamp_frame_dt(Duration::from_millis(16)),
        Duration::from_millis(16)
    );
    assert_eq!(clamp_frame_dt(MAX_FRAME_DT), MAX_FRAME_DT);
    assert_eq!(clamp_frame_dt(Duration::from_secs(30)), MAX_FRAME_DT);
    assert_eq!(clamp_frame_dt(Duration::MAX), MAX_FRAME_DT);
}

#[test]
fn frame_matrices_reject_non_finite_and_degenerate_inputs() {
    assert!(view_matrix([f32::NAN, 0.0, 0.0], Rotator::new(0, 0, 0)).is_none());
    assert!(view_matrix([f32::INFINITY, 0.0, 0.0], Rotator::new(0, 0, 0)).is_none());
    assert!(view_matrix([0.0, 0.0, 0.0], Rotator::new(0, 0, 0)).is_some());

    assert!(perspective_reverse_z(f32::NAN, 16.0 / 9.0, 1.0, 1000.0).is_none());
    assert!(perspective_reverse_z(0.0, 16.0 / 9.0, 1.0, 1000.0).is_none());
    assert!(perspective_reverse_z(180.0, 16.0 / 9.0, 1.0, 1000.0).is_none());
    assert!(perspective_reverse_z(90.0, 0.0, 1.0, 1000.0).is_none());
    assert!(perspective_reverse_z(90.0, 16.0 / 9.0, 10.0, 5.0).is_none());
    assert!(perspective_reverse_z_infinite(90.0, f32::INFINITY, 1.0).is_none());
    assert!(perspective_reverse_z_infinite(90.0, 16.0 / 9.0, -1.0).is_none());
    assert!(perspective_reverse_z_infinite(90.0, 16.0 / 9.0, 1.0).is_some());

    let mut mirrored = Mat4::IDENTITY;
    mirrored.cols[0][0] = -1.0;
    assert!(rotator_from_engine(&mirrored).is_none());

    let mut zero_axis = Mat4::IDENTITY;
    zero_axis.cols[1] = [0.0; 4];
    assert!(rotator_from_engine(&zero_axis).is_none());
}

#[test]
fn sim_stub_handles_zero_size_minimize_and_restore() {
    let mut world = StubWorld::new();
    let snap_min = world
        .step(
            &[HostCommand::Resized {
                width: 0,
                height: 0,
            }],
            Duration::from_millis(16),
        )
        .expect("minimize step must succeed");
    assert_eq!(snap_min.viewport, (0, 0));

    let snap_restore = world
        .step(
            &[HostCommand::Resized {
                width: 1280,
                height: 720,
            }],
            clamp_frame_dt(Duration::from_secs(12)),
        )
        .expect("restore step must succeed");
    assert_eq!(snap_restore.viewport, (1280, 720));
    assert_eq!(
        snap_restore.sim_time,
        Duration::from_millis(16) + MAX_FRAME_DT
    );
}

#[test]
fn live_tune_enforces_bounds_utf8_comments_and_telemetry_safety() {
    // Multibyte UTF-8 inside comments and string values strips safely on char boundaries.
    let src = "\u{FEFF}// comment with utf-8: \u{00E9}\u{4E2D}\n{\"capture_path\": \"dir/shot_\u{00E9}.png\", \"sun_elevation_deg\": 999, \"ink_far_fade_start_uu\": 500, \"ink_far_fade_end_uu\": 100}\n";
    let stripped = strip_json_line_comments(src);
    assert!(stripped.contains("shot_\u{00E9}.png"));

    let parsed = LiveTuneParams::from_json_str(src).expect("valid commented utf-8 json");
    assert_eq!(parsed.sun_elevation_deg, Some(90.0));
    assert_eq!(parsed.ink_far_fade_start_uu, Some(500.0));
    assert_eq!(parsed.ink_far_fade_end_uu, Some(500.0));

    // Oversized JSON payload is rejected before parsing.
    let oversized = " ".repeat(MAX_LIVE_TUNE_JSON_BYTES as usize + 1);
    assert!(parse_json(&oversized).is_err());

    // Excessive nesting depth is rejected cleanly.
    let deep = format!("{}{}", "[".repeat(40), "]".repeat(40));
    assert!(parse_json(&deep).is_err());

    // Non-finite sun angles fall back cleanly to +Z up unit vector.
    assert_eq!(sun_direction_from_angles_deg(f32::NAN, 0.0), [0.0, 0.0, 1.0]);
    assert_eq!(
        sun_direction_from_angles_deg(45.0, f32::INFINITY),
        [0.0, 0.0, 1.0]
    );

    // Camera telemetry writer rejects non-finite coordinates without creating a corrupt file.
    let out_path = std::env::temp_dir().join(format!(
        "ow_w6b_host_shell_telemetry_{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&out_path);
    assert!(
        write_camera_telemetry_json(&out_path, "Test_P", [f32::NAN, 0.0, 0.0], [0, 0, 0], 90.0, None)
            .is_err()
    );
    assert!(!out_path.exists());
    assert!(
        write_camera_telemetry_json(&out_path, "Test_P", [1.0, 2.0, 3.0], [0, 16384, 0], f32::INFINITY, None)
            .is_err()
    );
    assert!(!out_path.exists());
}

#[test]
fn story_kismet_clamps_bad_dt_rejects_nan_pos_and_bounds_cycles() {
    // Yaw interpolation stays finite and wrapped in [0, 360).
    assert_eq!(lerp_yaw_deg(f32::NAN, 90.0, 0.5), 0.0);
    assert_eq!(lerp_yaw_deg(10.0, f32::INFINITY, 0.5), 0.0);
    assert_eq!(lerp_yaw_deg(350.0, 10.0, 0.5), 0.0);

    // Matinee keyframe sampling handles empty, non-finite, and unsorted slices safely.
    assert!(sample_matinee_keyframes(&[], 0.5).is_none());
    let unsorted = [
        MatineeKeyframe::new(2.0, [20.0, 0.0, 0.0], 90.0),
        MatineeKeyframe::new(f32::NAN, [999.0, 0.0, 0.0], 0.0),
        MatineeKeyframe::new(0.0, [0.0, 0.0, 0.0], 0.0),
    ];
    let (mid_pos, mid_yaw) =
        sample_matinee_keyframes(&unsorted, 1.0).expect("valid keyframes must interpolate");
    assert_eq!(mid_pos, [10.0, 0.0, 0.0]);
    assert!((mid_yaw - 45.0).abs() < 1.0e-3);
    assert!(sample_matinee_keyframes(&unsorted, f32::NAN).is_some());

    // Self-referential Kismet cycle terminates at MAX_KISMET_STEPS_PER_TICK even under bad dt/pos.
    let mut loop_node = KismetNode::new(
        1,
        "LoopA",
        "SeqAct_ActivateRemoteEvent",
        KismetNodeKind::EmitCommand(StoryKismetCommand::SetFlag {
            flag: "loop_flag".into(),
            value: true,
        }),
    )
    .with_outputs(vec![KismetOutputEdge::to(1)]);

    // Keep graph clean and minimal.
    loop_node.variable_links.clear();
    let mut graph = MapKismetGraph::default();
    graph.map_stem = "SyntheticLoop_P".into();
    graph.nodes.push(loop_node);

    let mut runner = StoryKismetRunner::new(graph);
    let signal = [StoryKismetSignal::PulseNode {
        node_id: 1,
        input_idx: 0,
    }];
    let _ = runner.step(f32::NAN, [f32::NAN, f32::INFINITY, 0.0], &signal);
    let _ = runner.step(f32::INFINITY, [0.0; 3], &[]);
    let _ = runner.step(-5.0, [0.0; 3], &[]);
    let _ = runner.step(9999.0, [0.0; 3], &[]);
    assert!(runner.step_budget_exceeded_count() >= 1);
    assert!(runner.total_steps_executed() <= MAX_KISMET_STEPS_PER_TICK as u64);
    assert_eq!(runner.flag_value("loop_flag"), Some(true));
}
