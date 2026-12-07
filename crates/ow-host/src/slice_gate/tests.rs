//! Owner: lane SLICE-GATE-HOST. Synthetic unit tests for `ow-host --slice-gate` (AGENTS.md rule 9:
//! invented fixtures only, zero installed game packages required).

use std::cell::RefCell;
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use ow_assets::movement::{MovementParams, Mover, Physics};
use ow_core::units::Rotator;
use ow_core::{NotYet, ParityMode};
use ow_object::heap::{ObjectSpace, Origin};
use ow_ui::movie::AsValue;
use ow_vm::error::VmError;

use crate::anim::arms::ArmsAction;
use crate::anim::pawns::{PawnLayer, PawnPoseState, PawnRole, WorldPawnSnapshot, loot_marker_pawn};
use crate::args::{self, Command};
use crate::down::{
    DownConfig, DownConstraints, DownPhase, FFYL_CRAWL_SPEED_SCALE, FFYL_EYE_HEIGHT, RespawnHandoff,
    StationSelectionSource,
};
use crate::play::ui_layer::HeadlessUiHost;
use crate::sim::{HostCommand, HudSnapshot, PhaselockHudState, ShotView, Simulation, ViewPose};
use crate::world::PawnActor;

use super::drivers::HostFrameUpdate;
use super::windowed::SliceGateSimulation;
use super::*;

fn all_ok_ran() -> (Vec<Option<Ran>>, Vec<u8>) {
    let mut ran = Vec::with_capacity(LINKS.len());
    let mut status = vec![0u8; LINKS.len()];
    for (i, l) in LINKS.iter().enumerate() {
        let mut r = Ran {
            steps: l.steps.iter().map(|s| (*s).to_string()).collect(),
            evident: true,
            harness: vec!["harness input: synthetic test fixture (UNVERIFIED)".to_string()],
            ..Ran::default()
        };
        match l.evidence {
            Evidence::Row(prefix) => r.new_rows.push(format!("{prefix}test")),
            Evidence::Status(s) => status[i] = s,
            Evidence::Steps | Evidence::Driver(_) => {}
        }
        ran.push(Some(r));
    }
    (ran, status)
}

#[test]
fn links_match_exact_14_names_and_strict_steps() {
    let expected = [
        "spawn_maya",
        "reach_fight_area",
        "kill_enemy",
        "enemy_attacks_maya",
        "loot_drop_on_kill",
        "pick_up_gun",
        "pick_up_aimed_not_nearest",
        "equip_gun",
        "phaselock_enemy",
        "mission_accept",
        "mission_objective",
        "mission_turn_in",
        "go_down",
        "bleed_out_respawn",
    ];
    let names: Vec<&str> = LINKS.iter().map(|l| l.name).collect();
    assert_eq!(names, expected);
    assert_eq!(LINKS[1].steps, &["load", "spawn", "walk", "fight_area"]);
    assert_eq!(LINKS[8].steps, &["spawn", "cast"]);
}

#[test]
fn grade_rows_14_of_14_ok_strict_exits_zero() {
    let (ran, status) = all_ok_ran();
    let rows = grade_rows(&ran, Grading::Strict, |i| evident(i, &ran, &status));
    assert_eq!(rows.len(), 14);
    for (idx, row) in rows.iter().enumerate() {
        assert_eq!(row.n, idx + 1);
        assert_eq!(row.driver, HOST_DRIVER);
        assert_eq!(row.result, Outcome::Ok);
        assert!(row.stop.is_none());
        assert!(row.blocked_by.is_none());
        let json = row.json();
        assert!(json.starts_with('{') && json.ends_with('}'));
        assert!(json.contains("\"driver\":\"host-play\""));
        assert!(json.contains("\"grading\":\"strict\""));
        assert!(json.contains("\"result\":\"ok\""));
        assert!(json.contains("\"harness\":["));
    }
    assert_eq!(exit_code(&rows), 0);
}

#[test]
fn grade_rows_propagates_blocked_by_and_notyet_exit_code() {
    let (mut ran, status) = all_ok_ran();
    // Make link 4 (enemy_attacks_maya, index 3) stop on NotYet -> should block link 13 (index 12) & link 14 (index 13).
    if let Some(r) = ran[3].as_mut() {
        r.stop = Some((
            Outcome::NotYet,
            stop_of_not_yet("swing:0:melee", &NotYet::not_read("synthetic rule", RECORD)),
        ));
    }
    let rows = grade_rows(&ran, Grading::Strict, |i| evident(i, &ran, &status));
    assert_eq!(rows[3].result, Outcome::NotYet);
    assert_eq!(rows[12].result, Outcome::NotYet);
    assert_eq!(rows[12].blocked_by, Some("enemy_attacks_maya"));
    assert_eq!(rows[13].result, Outcome::NotYet);
    assert_eq!(rows[13].blocked_by, Some("go_down"));
    assert_eq!(exit_code(&rows), EXIT_NOT_YET);
}

#[test]
fn grade_rows_past_errors_sets_after_errors_in_and_exits_one() {
    let (mut ran, status) = all_ok_ran();
    if let Some(r) = ran[9].as_mut() {
        r.error_lines
            .push(("accept".to_string(), "synthetic non-fatal script error".to_string()));
    }
    let rows = grade_rows(&ran, Grading::PastErrors, |i| evident(i, &ran, &status));
    assert_eq!(rows[9].result, Outcome::Error);
    assert_eq!(rows[10].result, Outcome::Ok);
    assert_eq!(rows[10].after_errors_in, Some("mission_accept"));
    assert_eq!(exit_code(&rows), 1);

    // Even 14/14 ok under PastErrors never exits 0 (strict-only gate).
    let (ran_ok, status_ok) = all_ok_ran();
    let past_ok = grade_rows(&ran_ok, Grading::PastErrors, |i| evident(i, &ran_ok, &status_ok));
    assert!(past_ok.iter().all(|r| r.result == Outcome::Ok));
    assert_eq!(exit_code(&past_ok), 1);
}

#[test]
fn grade_rows_missing_evidence_is_error() {
    let (mut ran, status) = all_ok_ran();
    if let Some(r) = ran[2].as_mut() {
        r.new_rows.clear();
    }
    let rows = grade_rows(&ran, Grading::Strict, |i| evident(i, &ran, &status));
    assert_eq!(rows[2].result, Outcome::Error);
    assert!(
        rows[2]
            .stop
            .as_ref()
            .is_some_and(|s| s.text.contains("no stop, but no evidence"))
    );
    // Link 5 depends on link 3.
    assert_eq!(rows[4].blocked_by, Some("kill_enemy"));
    assert_eq!(exit_code(&rows), 1);
}

#[test]
fn typed_stop_and_classify_distinguish_notyet_vs_error() {
    let ny = VmError::NotYet(NotYet::not_read("synthetic native", RECORD));
    let (out, stop) = typed_stop("cast", &ny);
    assert_eq!(out, Outcome::NotYet);
    assert_eq!(stop.native, "synthetic native");
    assert_eq!(stop.record, RECORD);

    // A script error quoting a NotYet phrase stays Outcome::Error under typed_stop.
    let quoted = VmError::Script {
        function: "test".into(),
        message: "foo: not read from the game yet (see R)".into(),
    };
    let (out2, _) = typed_stop("cast", &quoted);
    assert_eq!(out2, Outcome::Error);

    let unbound = VmError::UnboundNative("Engine.Foo.Bar".into());
    let (out3, stop3) = classify_error("key", &unbound);
    assert_eq!(out3, Outcome::Error);
    assert_eq!(stop3.native, "Engine.Foo.Bar");
}

#[test]
fn step_report_includes_totals_ui_and_windowed_lines() {
    let (ran, status) = all_ok_ran();
    let rows = grade_rows(&ran, Grading::Strict, |i| evident(i, &ran, &status));
    let ui = UiRunStats {
        movies_loaded: 1,
        headless_frames_stepped: 14,
        hud_sync_updates: 14,
        synthetic_hud_used: true,
    };
    let win = WindowedStats {
        presented_frames: 20,
        skipped_frames: 1,
        ui_wgpu_active: true,
        ui_compositor_frames: 20,
        adapter_name: Some("Synthetic GPU".to_string()),
        draw_calls: 42,
        window_error: None,
    };
    let lines = step_report(&rows, &ui, Some(&win));
    assert!(lines.iter().any(|l| l.contains("links ok 14/14 (notyet 0, error 0)")));
    assert!(lines.iter().any(|l| l.contains("step share X = 14.000/14 = 100.0%")));
    assert!(lines.iter().any(|l| l.contains("host ui: 1 movie(s) (synthetic=true)")));
    assert!(lines.iter().any(|l| l.contains("host windowed gpu: presented 20 frame(s)")));
}

#[test]
fn parity_mode_reference_refused_write_free() {
    let err = check_parity_mode(ParityMode::Reference).expect_err("Reference mode must be refused");
    assert!(err.contains("ParityMode::Off"));
    assert!(check_parity_mode(ParityMode::Off).is_ok());
    assert_eq!(run(&Config::default(), ParityMode::Reference), ExitCode::from(1));
}

#[test]
fn cli_args_parse_slice_gate_variants_and_reject_invalid_combos() {
    let parse = |xs: &[&str]| args::parse(&xs.iter().map(OsString::from).collect::<Vec<_>>());

    assert_eq!(
        parse(&["--slice-gate"]),
        Ok(Command::SliceGate {
            game: None,
            cooked: None,
            windowed: false,
            past_errors: false,
            ui_swfs: Vec::new(),
            vsync: true,
            size: None,
        })
    );

    assert_eq!(
        parse(&[
            "--slice-gate",
            "--cooked",
            "C:\\Cooked",
            "--windowed",
            "--past-errors",
            "--ui-swf",
            "hud.swf",
            "--size",
            "1024x768",
            "--no-vsync",
        ]),
        Ok(Command::SliceGate {
            game: None,
            cooked: Some(PathBuf::from("C:\\Cooked")),
            windowed: true,
            past_errors: true,
            ui_swfs: vec![PathBuf::from("hud.swf")],
            vsync: false,
            size: Some((1024, 768)),
        })
    );

    assert_eq!(
        parse(&["--slice-gate", "--game", "C:\\BL2"]),
        Ok(Command::SliceGate {
            game: Some(PathBuf::from("C:\\BL2")),
            cooked: None,
            windowed: false,
            past_errors: false,
            ui_swfs: Vec::new(),
            vsync: true,
            size: None,
        })
    );

    // Invalid combinations.
    assert!(parse(&["--slice-gate", "--cooked", "a", "--game", "b"]).is_err());
    assert!(parse(&["--slice-gate", "--size", "800x600"]).is_err());
    assert!(parse(&["--slice-gate", "--no-vsync"]).is_err());
    assert!(parse(&["--slice-gate", "--play", "--map", "Sanctuary"]).is_err());
    assert!(parse(&["--slice-gate", "--walk"]).is_err());
    assert!(parse(&["--slice-gate", "--frames", "10"]).is_err());
    assert!(parse(&["--cooked", "a", "--walk"]).is_err());
    assert!(parse(&["--windowed", "--game", "a"]).is_err());
    assert!(parse(&["--past-errors", "--game", "a"]).is_err());
}

#[test]
fn validate_and_discover_cooked_dir_synthetic() {
    let base = std::env::temp_dir().join(format!(
        "ow_host_slice_gate_test_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&base).unwrap();

    // Missing required packages must fail.
    assert!(validate_cooked_dir(&base).is_err());

    for pkg in crate::REQUIRED_PACKAGES {
        std::fs::write(base.join(pkg), b"synthetic").unwrap();
    }
    assert_eq!(validate_cooked_dir(&base).unwrap(), base);
    assert_eq!(discover_cooked(None, Some(&base)).unwrap(), base);

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn synthetic_hud_swf_drives_headless_ruffle_ui_variables() {
    let (movies, synthetic) = resolve_ui_movies(&[]).expect("default synthetic SWF");
    assert!(synthetic);
    assert_eq!(movies.len(), 1);
    assert!(movies[0].validate().is_ok());

    let mut host = HeadlessUiHost::new();
    let handle = host.load_movie(&movies[0]).expect("load synthetic SWF into Ruffle");
    host.watch_variable(handle, "ow_hud.health");
    host.watch_variable(handle, "ow_hud.down_phase");
    host.watch_variable(handle, "ow_hud.mission_status");
    host.watch_variable(handle, "ow_hud.phaselock_active");

    let mut hud = HudSnapshot {
        health: Some(100.0),
        max_health: Some(100.0),
        down_phase: DownPhase::Alive,
        mission_status: Some("Active".to_string()),
        phaselock: Some(PhaselockHudState {
            lifted: true,
            ..PhaselockHudState::default()
        }),
        ..HudSnapshot::default()
    };
    let snap1 = host.step(1.0 / 30.0, Some(&hud));
    assert_eq!(snap1.movies.len(), 1);
    assert!(snap1.movies[0].frames_stepped >= 1);
    assert_eq!(snap1.variables.get("ow_hud.down_phase"), Some(&AsValue::String("Alive".into())));
    assert_eq!(snap1.variables.get("ow_hud.mission_status"), Some(&AsValue::String("Active".into())));
    assert_eq!(snap1.variables.get("ow_hud.phaselock_active"), Some(&AsValue::Bool(true)));
    assert_eq!(snap1.variables.get("ow_hud.health"), Some(&AsValue::Number(100.0)));

    hud.down_phase = DownPhase::Downed;
    hud.health = Some(0.0);
    hud.mission_status = Some("Complete".to_string());
    let snap2 = host.step(1.0 / 30.0, Some(&hud));
    assert_eq!(snap2.variables.get("ow_hud.down_phase"), Some(&AsValue::String("Downed".into())));
    assert_eq!(snap2.variables.get("ow_hud.mission_status"), Some(&AsValue::String("Complete".into())));
}

#[test]
fn slice_gate_simulation_streams_frames_and_finishes_cleanly() {
    let (tx, rx) = mpsc::channel();
    let shared = Rc::new(RefCell::new(None));
    let initial_view = ViewPose {
        eye: [10.0, 20.0, 70.0],
        rotation: Rotator::new(0, 0, 0),
        fly: false,
    };
    let mut sim = SliceGateSimulation::new(rx, initial_view, Rc::clone(&shared));

    // Before any updates arrive, simulation stays running.
    let s0 = sim
        .step(
            &[HostCommand::Resized { width: 1280, height: 720 }],
            Duration::from_millis(16),
        )
        .unwrap();
    assert!(!s0.finished);
    assert_eq!(s0.viewport, (1280, 720));

    // Queue two milestone frames + final Done output.
    let (ran, status) = all_ok_ran();
    let rows = grade_rows(&ran, Grading::Strict, |i| evident(i, &ran, &status));
    let expected_out = GateOutput {
        rows,
        ui: UiRunStats {
            movies_loaded: 1,
            headless_frames_stepped: 2,
            hud_sync_updates: 2,
            synthetic_hud_used: true,
        },
        windowed: None,
    };
    tx.send(HostFrameUpdate::Frame {
        link: 3,
        view: ViewPose {
            eye: [100.0, 0.0, 70.0],
            rotation: Rotator::new(0, 4096, 0),
            fly: false,
        },
        pawns: vec![WorldPawnSnapshot::from_actor(PawnActor {
            path: "CombatRun.LootDrop_0".into(),
            class: "WillowGame.WillowPickup".into(),
            archetype: None,
            location: [200.0, 0.0, 10.0],
            rotation: Rotator::new(0, 0, 0),
        })
        .with_role(PawnRole::LootMarker)],
        hud: HudSnapshot {
            health: Some(85.0),
            ..HudSnapshot::default()
        },
        arms_action: Some(ArmsAction::Fire),
        shot: Some(ShotView {
            impact: Some([200.0, 0.0, 70.0]),
            age_steps: 0,
            this_frame: true,
            damage_known: true,
        }),
    })
    .unwrap();
    tx.send(HostFrameUpdate::Frame {
        link: 14,
        view: initial_view,
        pawns: Vec::new(),
        hud: HudSnapshot {
            health: Some(100.0),
            down_phase: DownPhase::Alive,
            ..HudSnapshot::default()
        },
        arms_action: None,
        shot: None,
    })
    .unwrap();
    tx.send(HostFrameUpdate::Done(expected_out)).unwrap();

    // First step consumes frame 1; frame 2 still queued so finished == false.
    let s1 = sim.step(&[], Duration::from_millis(16)).unwrap();
    assert!(!s1.finished);
    assert_eq!(s1.arms_action, Some(ArmsAction::Fire));
    assert!(s1.shot.is_some());
    assert_eq!(s1.hud.as_ref().and_then(|h| h.health), Some(85.0));

    // Second step consumes frame 2; queue is now empty and Done arrived -> finished == true.
    let s2 = sim.step(&[], Duration::from_millis(16)).unwrap();
    assert!(s2.finished);
    assert_eq!(sim.frames_applied(), 2);
    assert_eq!(shared.borrow().as_ref().map(|o| o.rows.len()), Some(14));
}

#[test]
fn slice_gate_simulation_closes_cleanly_on_close_request_or_disconnect() {
    let (_tx, rx) = mpsc::channel();
    let shared = Rc::new(RefCell::new(None));
    let mut sim = SliceGateSimulation::new(
        rx,
        ViewPose {
            eye: [0.0, 0.0, 70.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        },
        shared,
    );
    let snap = sim
        .step(&[HostCommand::CloseRequested], Duration::from_millis(16))
        .unwrap();
    assert!(snap.finished);
    assert!(sim.closed_early());

    // Disconnected channel finishes cleanly without hanging.
    let (tx2, rx2) = mpsc::channel::<HostFrameUpdate>();
    drop(tx2);
    let mut sim2 = SliceGateSimulation::new(
        rx2,
        ViewPose {
            eye: [0.0, 0.0, 70.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        },
        Rc::new(RefCell::new(None)),
    );
    assert!(sim2.step(&[], Duration::from_millis(16)).unwrap().finished);
}

#[test]
fn host_down_respawn_and_loot_marker_checks_pass_synthetically() {
    let ffyl = DownConstraints::for_phase(DownPhase::Downed, &DownConfig::default(), false);
    assert!((ffyl.eye_height - FFYL_EYE_HEIGHT).abs() < 1e-6);
    assert!((ffyl.speed_scale - FFYL_CRAWL_SPEED_SCALE).abs() < 1e-6);
    assert!(ffyl.allow_fire && !ffyl.allow_jump && !ffyl.allow_sprint);

    let mut space = ObjectSpace::new();
    let cls = space
        .classes
        .define("Synthetic.Station", None, Vec::new())
        .unwrap();
    let anchor_ref = space.alloc(cls, "Station_0", None, Origin::Runtime).unwrap();

    let handoff = RespawnHandoff {
        source: StationSelectionSource::ActiveCheckpoint,
        station_actor: None,
        teleport_dest: anchor_ref,
        exit_point: anchor_ref,
        exit_point_index: 0,
        location: [500.0, -100.0, 200.0],
        rotation: Rotator::new(0, 16384, 0),
        restored_health: Some(100.0),
        max_health: Some(100.0),
        restored_shield: Some(100.0),
        max_shield: Some(100.0),
        respawn_fee: None,
    };
    let mut mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 0.0], Rotator::new(0, 0, 0));
    handoff.apply_to_mover(&mut mover, MovementParams::maya()).unwrap();
    assert_eq!(mover.location, [500.0, -100.0, 200.0]);
    assert_eq!(mover.physics, Physics::Falling);

    let mut layer = PawnLayer::new(Vec::new());
    let loot_snap = WorldPawnSnapshot::from_actor(PawnActor {
        path: "Synthetic.LootDrop_0".into(),
        class: "WillowGame.WillowPickup".into(),
        archetype: None,
        location: [100.0, 20.0, 0.0],
        rotation: Rotator::new(0, 0, 0),
    })
    .with_role(PawnRole::LootMarker)
    .with_pose_state(PawnPoseState::Alive);
    let rep = layer.sync_snapshots(std::slice::from_ref(&loot_snap), |s, pl| {
        loot_marker_pawn(&s.actor.path, pl)
    });
    assert_eq!(rep.spawned.len(), 1);
    assert!(rep.spawn_failed.is_empty());
}
