//! Wave 9B #5 — End-to-End Verification for Non-Blocking Bink Intro-to-Glacial Fallback
//! Transition & Live Dirty-Tracked Pause/Options Persistence Flush.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! All fixtures are 100% synthetic (`AGENTS.md` Rule 9). Host flow timings and defaults are
//! `UNVERIFIED` against live `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::cell::RefCell;
use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ow_core::units::Rotator;
use ow_host::audio::cues::PlayAudioBridge;
use ow_host::bink_video::{
    DEFAULT_INTRO_FALLBACK_MAP, DEFAULT_INTRO_MAX_DURATION_SEC, IntroVideoSkipKey,
    IntroVideoTransitionState, MAX_INTRO_MAX_DURATION_SEC, MIN_INTRO_MAX_DURATION_SEC,
};
use ow_host::movement::{Brush, CollisionWorld, MovementParams, Mover};
use ow_host::pause_movie::{
    HostUserOptions, OptionsCategory, OptionsMenuAction, OptionsRow, PauseMenuKey,
    PauseMovieState,
};
use ow_host::play::{
    ActionBridge, InputCollector, NEW_GAME_OPENING_MAP_NAME, PlayStats, PlayWorld,
    push_front_end_options_action,
};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation};

const FRAME_60: Duration = Duration::from_micros(16_667);

static TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(tag: &str) -> PathBuf {
    let seq = TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow-w9b-{tag}-{}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create synthetic scratch dir");
    dir
}

fn box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let mut points = Vec::with_capacity(8);
    for i in 0..8 {
        points.push([
            if (i & 4) == 0 { lo[0] } else { hi[0] },
            if (i & 2) == 0 { lo[1] } else { hi[1] },
            if (i & 1) == 0 { lo[2] } else { hi[2] },
        ]);
    }
    Brush::from_hull(&points, &[], source).expect("synthetic floor box brush")
}

fn synth_collision_world() -> CollisionWorld {
    CollisionWorld::new(vec![box_brush(
        [-4000.0, -4000.0, -64.0],
        [4000.0, 4000.0, 0.0],
        1,
    )])
}

fn synth_play_world(map_name: &str) -> PlayWorld {
    let mover = Mover::spawn(
        MovementParams::maya(),
        [0.0, 0.0, 96.0],
        Rotator::new(0, 0, 0),
    );
    PlayWorld::new(
        synth_collision_world(),
        mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name(map_name)
}

fn synthetic_bink_header(
    magic: [u8; 4],
    frames: u32,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
) -> [u8; 44] {
    let mut buf = [0u8; 44];
    buf[0..4].copy_from_slice(&magic);
    buf[8..12].copy_from_slice(&frames.to_le_bytes());
    buf[20..24].copy_from_slice(&width.to_le_bytes());
    buf[24..28].copy_from_slice(&height.to_le_bytes());
    buf[28..32].copy_from_slice(&fps_num.to_le_bytes());
    buf[32..36].copy_from_slice(&fps_den.to_le_bytes());
    buf
}

// =================================================================================================
// 1. Missing `.bik` & Unavailable Bink 2 (`KB2*`) Instant Non-Blocking Fallback to `Glacial_P`
// =================================================================================================

#[test]
fn missing_bik_and_unavailable_bink2_instant_non_blocking_fallback_to_glacial_p() {
    let root = scratch_dir("bink2-fallback");
    let movies_dir = root.join("WillowGame").join("Movies");
    fs::create_dir_all(&movies_dir).expect("create Movies dir");

    // A. Missing movie under synthetic install falls back immediately with zero blocking.
    let mut st = IntroVideoTransitionState::Idle;
    assert!(st.is_idle());
    let t0 = Instant::now();
    let started_missing =
        st.begin_from_install(&root, "MegaIntro", DEFAULT_INTRO_FALLBACK_MAP, None);
    let elapsed_missing = t0.elapsed();
    assert!(!started_missing, "missing .bik must fall back immediately");
    assert!(st.is_fallback_unavailable());
    assert!(st.is_ready_for_gameplay());
    assert_eq!(st.ready_target_map(), Some(NEW_GAME_OPENING_MAP_NAME));
    assert!(st.fallback_reason().is_some_and(|r| !r.is_empty()));
    assert!(
        elapsed_missing < Duration::from_millis(500),
        "missing .bik fallback must never block main thread (took {:?})",
        elapsed_missing
    );

    // B. Synthetic Bink 2 (`KB2j`) file with `bink2_bridge` unavailable falls back cleanly to
    //    `Glacial_P` inside a live `Menumap_P` `PlayWorld` and publishes the map transition.
    let kb2_path = movies_dir.join("MegaIntro_4K.bik");
    let kb2_hdr = synthetic_bink_header(*b"KB2j", 300, 3840, 2160, 30, 1);
    fs::write(&kb2_path, kb2_hdr).expect("write synthetic KB2 header");

    let bridge = ActionBridge::default();
    let mut menu_world = synth_play_world("Menumap_P")
        .with_action_bridge(bridge.clone())
        .with_front_end_open(true, false, 1, None);

    let t1 = Instant::now();
    let playable = menu_world.begin_new_game_intro_video_from_path_with_overrides(
        &kb2_path,
        None,
        None,
        Some(OsStr::new("none")),
    );
    let elapsed_kb2 = t1.elapsed();
    assert!(
        !playable,
        "unavailable Bink 2 bridge must trigger immediate fallback"
    );
    assert!(
        elapsed_kb2 < Duration::from_millis(500),
        "Bink 2 fallback must be non-blocking (took {:?})",
        elapsed_kb2
    );
    assert!(menu_world.intro_video_transition().is_fallback_unavailable());
    assert_eq!(
        menu_world.intro_video_transition().ready_target_map(),
        Some(NEW_GAME_OPENING_MAP_NAME)
    );

    let snap = menu_world.step(&[], FRAME_60).expect("step after fallback");
    assert!(
        snap.finished,
        "Menumap fallback handoff must signal transition into Glacial_P"
    );
    let req = bridge
        .take_map_transition()
        .expect("fallback handoff must emit MapTransitionRequest");
    assert_eq!(req.target_map_name, NEW_GAME_OPENING_MAP_NAME);
    let carryover = bridge
        .take_session_save()
        .expect("fallback handoff must export opening carryover save");
    assert_eq!(carryover.world.last_map_name, NEW_GAME_OPENING_MAP_NAME);
    assert_eq!(carryover.campaign.current_map, NEW_GAME_OPENING_MAP_NAME);

    // C. Bink 1 (`BIKi`) file when `ffmpeg` is unavailable also falls back immediately on
    //    `Glacial_P` without blocking and resumes gameplay cleanly.
    let bik1_path = movies_dir.join("MegaIntro.bik");
    let bik1_hdr = synthetic_bink_header(*b"BIKi", 180, 1280, 720, 30, 1);
    fs::write(&bik1_path, bik1_hdr).expect("write synthetic BIK1 header");

    let mut glacial_world = synth_play_world(NEW_GAME_OPENING_MAP_NAME);
    let playable_no_ffmpeg = glacial_world.begin_new_game_intro_video_from_path_with_overrides(
        &bik1_path,
        None,
        Some(false),
        None,
    );
    assert!(!playable_no_ffmpeg);
    assert!(glacial_world.intro_video_transition().is_fallback_unavailable());
    assert_eq!(
        glacial_world.intro_video_transition().ready_target_map(),
        Some(NEW_GAME_OPENING_MAP_NAME)
    );
    let snap_glacial = glacial_world
        .step(&[], FRAME_60)
        .expect("step Glacial_P after fallback");
    assert!(
        !snap_glacial.finished,
        "already-loaded Glacial_P world must continue live gameplay after fallback"
    );

    // D. When `ffmpeg` IS available for Bink 1, non-blocking probe enters `Playing` cleanly
    //    with the header's finite duration clamped without spawning any subprocess!
    let mut probe_state = IntroVideoTransitionState::Idle;
    let playable_ok = probe_state.begin_from_path_with_overrides(
        &bik1_path,
        NEW_GAME_OPENING_MAP_NAME,
        None,
        Some(true),
        None,
    );
    assert!(playable_ok);
    assert!(probe_state.is_playing());
    assert_eq!(probe_state.target_map(), Some(NEW_GAME_OPENING_MAP_NAME));
    assert_eq!(probe_state.ready_target_map(), None);
    let dur = probe_state
        .max_duration_sec()
        .expect("Playing state must expose finite max duration");
    assert!((dur - 6.0).abs() < 1e-3, "180 frames @ 30 fps = 6.0 s, got {dur:?}");

    let _ = fs::remove_dir_all(&root);
}

// =================================================================================================
// 2. Active Intro Video Instant Skip Keys (`[Esc]` / `[Space]` / `[Enter]`), Natural End & NaN/Inf Guard
// =================================================================================================

#[test]
fn active_intro_video_skip_keys_natural_end_and_nan_inf_dt_guard() {
    // A. Finite timeout clamps sanitize NaN / ±Inf / negative / out-of-range durations.
    let mut state = IntroVideoTransitionState::Idle;
    state.begin_playing("MegaIntro", "", f32::NAN);
    assert_eq!(state.target_map(), Some(DEFAULT_INTRO_FALLBACK_MAP));
    assert_eq!(state.max_duration_sec(), Some(DEFAULT_INTRO_MAX_DURATION_SEC));

    state.begin_playing("MegaIntro", "Glacial_P", f32::INFINITY);
    assert_eq!(state.max_duration_sec(), Some(DEFAULT_INTRO_MAX_DURATION_SEC));

    state.begin_playing("MegaIntro", "Glacial_P", -5.0);
    assert_eq!(state.max_duration_sec(), Some(DEFAULT_INTRO_MAX_DURATION_SEC));

    state.begin_playing("MegaIntro", "Glacial_P", 0.01);
    assert_eq!(state.max_duration_sec(), Some(MIN_INTRO_MAX_DURATION_SEC));

    state.begin_playing("MegaIntro", "Glacial_P", 99_999.0);
    assert_eq!(state.max_duration_sec(), Some(MAX_INTRO_MAX_DURATION_SEC));

    // B. NaN / ±Inf / negative / zero `dt` guard never corrupts `Playing` state or elapsed time.
    state.begin_playing("MegaIntro", NEW_GAME_OPENING_MAP_NAME, 1.0);
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0] {
        assert!(!state.advance(bad_dt), "bad dt {bad_dt:?} must be ignored");
        assert!(state.is_playing());
        assert_eq!(state.elapsed_sec(), 0.0);
    }
    assert!(!state.advance(0.4));
    assert!(state.is_playing());
    assert!((state.elapsed_sec() - 0.4).abs() < 1e-3);
    assert!(!state.advance(f32::NAN));
    assert!(!state.advance(f32::INFINITY));
    assert!((state.elapsed_sec() - 0.4).abs() < 1e-3);
    assert!(state.advance(0.65), "crossing 1.0 s must complete cleanly");
    assert!(state.is_completed());
    assert!(state.is_ready_for_gameplay());
    assert_eq!(state.ready_target_map(), Some(NEW_GAME_OPENING_MAP_NAME));
    assert!(state.elapsed_sec().is_finite() && (state.elapsed_sec() - 1.0).abs() < 1e-3);

    // C. All three instant skip keys (`[Esc]`, `[Space]`, `[Enter]`) transition immediately inside
    //    `PlayWorld::step` on `Menumap_P` into `Glacial_P`!
    for key in [
        IntroVideoSkipKey::Escape,
        IntroVideoSkipKey::Space,
        IntroVideoSkipKey::Enter,
    ] {
        let bridge = ActionBridge::default();
        let mut world = synth_play_world("Menumap_P")
            .with_action_bridge(bridge.clone())
            .with_front_end_open(true, false, 1, None);
        world.begin_new_game_intro_video_playing("MegaIntro", 30.0);
        assert!(world.intro_video_transition().is_playing());

        // Advance one frame without skip -> stays Playing and does not finish yet.
        let s_play = world.step(&[], FRAME_60).expect("playing tick");
        assert!(world.intro_video_transition().is_playing());
        assert!(!s_play.finished);
        assert!(bridge.take_map_transition().is_none());

        // Deliver the live skip key command!
        let cmd = match key {
            IntroVideoSkipKey::Escape => {
                let mut a = PlayActions::default();
                a.ui_cancel = true;
                HostCommand::PlayActions(a)
            }
            IntroVideoSkipKey::Enter => {
                let mut a = PlayActions::default();
                a.ui_confirm = true;
                HostCommand::PlayActions(a)
            }
            IntroVideoSkipKey::Space => {
                let mut pi = PlayInput::default();
                pi.jump = true;
                HostCommand::Play(pi)
            }
        };
        let s_skip = world.step(&[cmd], FRAME_60).expect("skip key tick");
        assert!(
            world.intro_video_transition().is_skipped(),
            "key {key:?} must skip intro immediately"
        );
        assert_eq!(
            world.intro_video_transition().ready_target_map(),
            Some(NEW_GAME_OPENING_MAP_NAME)
        );
        assert!(
            s_skip.finished,
            "skip key {key:?} must complete handoff from Menumap_P into Glacial_P"
        );
        let req = bridge
            .take_map_transition()
            .expect("skip key must publish MapTransitionRequest");
        assert_eq!(req.target_map_name, NEW_GAME_OPENING_MAP_NAME);
    }

    // D. Natural end transition inside `PlayWorld::step` (and direct `advance_intro_video_transition`
    //    NaN/Inf guard on `PlayWorld`).
    let bridge = ActionBridge::default();
    let mut world = synth_play_world("Menumap_P")
        .with_action_bridge(bridge.clone())
        .with_front_end_open(true, false, 1, None);
    world.begin_new_game_intro_video_playing("MegaIntro", 0.30);

    // Non-finite direct advances must not break or prematurely finish `PlayWorld`'s intro.
    assert!(!world.advance_intro_video_transition(f32::NAN));
    assert!(!world.advance_intro_video_transition(f32::INFINITY));
    assert!(!world.advance_intro_video_transition(f32::NEG_INFINITY));
    assert!(world.intro_video_transition().is_playing());

    // Step 60 Hz frames until natural completion (0.30 s = 18 frames @ 60 Hz).
    let mut finished_on_frame = None;
    for frame in 1..=25 {
        let snap = world.step(&[], FRAME_60).expect("natural end step");
        if snap.finished {
            finished_on_frame = Some(frame);
            break;
        }
    }
    assert!(
        finished_on_frame.is_some(),
        "active 0.30 s intro must complete naturally within 25 frames @ 60 Hz"
    );
    assert!(world.intro_video_transition().is_completed());
    assert_eq!(
        world.intro_video_transition().ready_target_map(),
        Some(NEW_GAME_OPENING_MAP_NAME)
    );
    let req = bridge
        .take_map_transition()
        .expect("natural end must publish MapTransitionRequest");
    assert_eq!(req.target_map_name, NEW_GAME_OPENING_MAP_NAME);
}

// =================================================================================================
// 3. Pause/Options Dirty-Tracked Persistence Flush, Round-Trip Reload, Zero Idle Writes & Unwritable Path
// =================================================================================================

#[test]
fn pause_options_edit_flush_roundtrip_zero_idle_writes_and_unwritable_no_panic() {
    let root = scratch_dir("options-persist");
    let cfg_path = root.join("config").join("options.cfg");

    let mut world = synth_play_world(NEW_GAME_OPENING_MAP_NAME);
    world.set_options_persist_path(Some(cfg_path.clone()));
    assert_eq!(world.options_persist_path(), Some(cfg_path.as_path()));
    assert!(!world.is_options_persist_dirty());
    assert!(!cfg_path.exists(), "configuring path must not write to disk");

    // 1. Idle gameplay frames + opening/closing Pause & Options without editing -> ZERO disk write!
    for _ in 0..30 {
        let _ = world.step(&[], FRAME_60).expect("idle gameplay step");
    }
    assert!(!cfg_path.exists(), "idle frames must never write options file");
    assert_eq!(
        world.flush_options_if_dirty().expect("clean flush"),
        false,
        "flush_options_if_dirty must return Ok(false) when clean"
    );
    assert!(!cfg_path.exists());

    world.open_pause_options();
    let _ = world.step(&[], FRAME_60).expect("options open idle tick");
    let mut esc = PlayActions::default();
    esc.ui_cancel = true;
    let _ = world
        .step(&[HostCommand::PlayActions(esc)], FRAME_60)
        .expect("close options without edits");
    let _ = world
        .step(&[HostCommand::PlayActions(esc)], FRAME_60)
        .expect("close pause without edits");
    assert!(
        !cfg_path.exists(),
        "leaving Pause/Options without any edits must perform zero disk writes"
    );

    // 2. Edit FOV, Mouse Sensitivity, Master/SFX/Music/Voice volumes, and VSync inside Pause -> Options!
    world.open_pause_options();

    // Video: FOV (90 -> 104: +7 steps of 2 deg), VSync (true -> false).
    world.pause_options_menu_mut().set_category(OptionsCategory::Video);
    assert!(world.pause_options_menu_mut().select_row(OptionsRow::Fov));
    for _ in 0..7 {
        let mut right = PlayActions::default();
        right.ui_nav_x = 1;
        let _ = world
            .step(&[HostCommand::PlayActions(right)], FRAME_60)
            .expect("step FOV right");
    }
    assert!(world.pause_options_menu_mut().select_row(OptionsRow::Vsync));
    let mut confirm = PlayActions::default();
    confirm.ui_confirm = true;
    let _ = world
        .step(&[HostCommand::PlayActions(confirm)], FRAME_60)
        .expect("toggle VSync");

    // Keyboard/Mouse: Mouse Sensitivity (1.0 -> 1.7: +7 steps of 0.1).
    world
        .pause_options_menu_mut()
        .set_category(OptionsCategory::KeyboardMouse);
    assert!(
        world
            .pause_options_menu_mut()
            .select_row(OptionsRow::MouseSensitivity)
    );
    for _ in 0..7 {
        let mut right = PlayActions::default();
        right.ui_nav_x = 1;
        let _ = world
            .step(&[HostCommand::PlayActions(right)], FRAME_60)
            .expect("step sensitivity right");
    }

    // Audio: Master (0.85 -> 0.65: -4), SFX (0.85 -> 0.55: -6), Music (0.70 -> 0.35: -7), Voice (0.90 -> 0.95: +1).
    world.pause_options_menu_mut().set_category(OptionsCategory::Audio);
    assert!(world.pause_options_menu_mut().select_row(OptionsRow::MasterVolume));
    for _ in 0..4 {
        let mut left = PlayActions::default();
        left.ui_nav_x = -1;
        let _ = world.step(&[HostCommand::PlayActions(left)], FRAME_60).expect("master -");
    }
    assert!(world.pause_options_menu_mut().select_row(OptionsRow::SfxVolume));
    for _ in 0..6 {
        let mut left = PlayActions::default();
        left.ui_nav_x = -1;
        let _ = world.step(&[HostCommand::PlayActions(left)], FRAME_60).expect("sfx -");
    }
    assert!(world.pause_options_menu_mut().select_row(OptionsRow::MusicVolume));
    for _ in 0..7 {
        let mut left = PlayActions::default();
        left.ui_nav_x = -1;
        let _ = world.step(&[HostCommand::PlayActions(left)], FRAME_60).expect("music -");
    }
    assert!(world.pause_options_menu_mut().select_row(OptionsRow::VoiceVolume));
    let mut right = PlayActions::default();
    right.ui_nav_x = 1;
    let _ = world.step(&[HostCommand::PlayActions(right)], FRAME_60).expect("voice +");

    // Still inside Pause -> Options: dirty flag is set, and disk was NOT spammed during slider ticks!
    assert!(world.is_options_persist_dirty());
    assert!(
        !cfg_path.exists(),
        "deferred flush must not spam disk on every intermediate slider step"
    );

    // Leave Options via [Esc] -> automatically flushes atomically to `cfg_path`!
    let _ = world
        .step(&[HostCommand::PlayActions(esc)], FRAME_60)
        .expect("leave Options via Esc");
    assert!(!world.is_pause_options_open());
    assert!(!world.is_options_persist_dirty());
    assert!(
        cfg_path.is_file(),
        "leaving Options after edits must flush options.cfg to disk"
    );

    // Confirm atomic write left zero stray temp files.
    let dir_entries: Vec<String> = fs::read_dir(cfg_path.parent().expect("parent"))
        .expect("read config dir")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(dir_entries, vec!["options.cfg".to_string()]);

    // Close Pause and run 60 idle frames -> zero further writes!
    let _ = world
        .step(&[HostCommand::PlayActions(esc)], FRAME_60)
        .expect("resume from Pause");
    let raw_before_idle = fs::read_to_string(&cfg_path).expect("read persisted config");
    for _ in 0..60 {
        let _ = world.step(&[], FRAME_60).expect("post-flush idle step");
    }
    assert_eq!(
        world.flush_options_if_dirty().expect("idle flush"),
        false,
        "clean state must not rewrite disk"
    );
    assert_eq!(
        fs::read_to_string(&cfg_path).expect("re-read config"),
        raw_before_idle
    );

    // 3. Reload into a brand-new `PlayWorld` and verify FOV, sensitivity, all 4 volumes, and VSync!
    let fresh_bridge = ActionBridge::default();
    let mut fresh_input = InputCollector::new(true).with_action_bridge(fresh_bridge.clone());
    let mut fresh_audio = PlayAudioBridge::new_headless(None, 48_000, NEW_GAME_OPENING_MAP_NAME);
    let mut fresh =
        synth_play_world(NEW_GAME_OPENING_MAP_NAME).with_action_bridge(fresh_bridge.clone());

    let loaded = fresh.load_user_options_from_path(&cfg_path);
    fresh_audio.apply_user_options(&loaded);
    let _ = fresh_input.take();

    assert!(!fresh.is_options_persist_dirty());
    assert!((loaded.fov_deg - 104.0).abs() < 1e-4, "fov={:?}", loaded.fov_deg);
    assert!((fresh.fov_deg() - 104.0).abs() < 1e-4);
    assert!(
        (loaded.mouse_sensitivity - 1.7).abs() < 1e-4,
        "sens={:?}",
        loaded.mouse_sensitivity
    );
    assert!((fresh_input.mouse_sensitivity() - 1.7).abs() < 1e-4);
    assert!(!loaded.vsync, "VSync false must round-trip cleanly");
    assert!((loaded.master_volume - 0.65).abs() < 1e-4);
    assert!((loaded.sfx_volume - 0.55).abs() < 1e-4);
    assert!((loaded.music_volume - 0.35).abs() < 1e-4);
    assert!((loaded.voice_volume - 0.95).abs() < 1e-4);

    let bus = fresh_audio.bus_volumes();
    assert!((bus.master - 0.65).abs() < 1e-4);
    assert!((bus.sfx - 0.55).abs() < 1e-4);
    assert!((bus.music - 0.35).abs() < 1e-4);
    assert!((bus.dialogue - 0.95).abs() < 1e-4);

    // 4. Reset Defaults in Pause -> Options automatically flushes defaults to `cfg_path`.
    world.open_pause_options();
    world
        .pause_options_menu_mut()
        .set_category(OptionsCategory::Gameplay);
    assert!(
        world
            .pause_options_menu_mut()
            .select_row(OptionsRow::ResetDefaults)
    );
    let _ = world
        .step(&[HostCommand::PlayActions(confirm)], FRAME_60)
        .expect("ResetDefaults");
    assert!(!world.is_options_persist_dirty());
    assert_eq!(
        HostUserOptions::load_from_path(&cfg_path),
        HostUserOptions::default(),
        "ResetDefaults must flush restored defaults to disk"
    );

    // 5. Unwritable target path (directory) + unset path (`None`): graceful Err/Ok(false) with
    //    ZERO panics both on explicit flush and when closing Pause/Options!
    let unwritable_dir = root.join("cannot_write_here_dir");
    fs::create_dir_all(&unwritable_dir).expect("create unwritable target dir");

    world.set_options_persist_path(Some(unwritable_dir.clone()));
    world.pause_options_menu_mut().set_category(OptionsCategory::Video);
    assert!(world.pause_options_menu_mut().select_row(OptionsRow::Fov));
    let _ = world
        .step(&[HostCommand::PlayActions(right)], FRAME_60)
        .expect("edit FOV with unwritable persist path");
    assert!(world.is_options_persist_dirty());

    // Closing Options & Pause with unwritable path must never panic.
    let _ = world
        .step(&[HostCommand::PlayActions(esc)], FRAME_60)
        .expect("close Options with unwritable path");
    let _ = world
        .step(&[HostCommand::PlayActions(esc)], FRAME_60)
        .expect("close Pause with unwritable path");
    assert!(
        world.flush_options_if_dirty().is_err(),
        "explicit flush to directory path must return Err without panicking"
    );

    // Unset path (`None`) gracefully returns Ok(false) and never panics.
    world.set_options_persist_path(None);
    assert_eq!(
        world.flush_options_if_dirty().expect("unset path flush"),
        false
    );

    let _ = fs::remove_dir_all(&root);
}

// =================================================================================================
// 4. Front-End Options Bridge Edits & Standalone `PauseMovieState` Dirty Flush Parity
// =================================================================================================

#[test]
fn front_end_bridge_options_and_pause_movie_state_dirty_flush_parity() {
    let root = scratch_dir("fe-options-persist");
    let fe_cfg = root.join("fe_options.cfg");
    let pm_cfg = root.join("pm_options.cfg");

    // A. Front-End Options via ActionBridge mouse actions flush cleanly on Back.
    let bridge = ActionBridge::default();
    let mut fe_world = synth_play_world("Menumap_P")
        .with_action_bridge(bridge.clone())
        .with_front_end_open(true, false, 1, None);
    fe_world.set_options_persist_path(Some(fe_cfg.clone()));

    // Enter Front-End Options page via direct bridge push after opening Options.
    fe_world.push_front_end_action(ow_host::pause_movie::FrontEndMenuAction::OpenOptions);
    let _ = fe_world.step(&[], FRAME_60).expect("open FE Options");
    assert!(!fe_cfg.exists());

    let custom = HostUserOptions {
        fov_deg: 98.0,
        mouse_sensitivity: 1.4,
        vsync: false,
        master_volume: 0.75,
        sfx_volume: 0.60,
        music_volume: 0.45,
        voice_volume: 0.80,
        ..HostUserOptions::default()
    };
    push_front_end_options_action(&bridge, OptionsMenuAction::OptionsChanged(custom));
    push_front_end_options_action(&bridge, OptionsMenuAction::Back);
    let _ = fe_world.step(&[], FRAME_60).expect("apply + close FE Options");
    assert!(fe_cfg.is_file(), "FE Options Back must flush dirty edits");
    assert!(!fe_world.is_options_persist_dirty());
    assert_eq!(HostUserOptions::load_from_path(&fe_cfg), custom);

    // B. Standalone `PauseMovieState::set_options_persist_path` flushes on `close_pause()` ONLY
    //    when dirty.
    let mut pm = PauseMovieState::bl2_default();
    pm.set_options_persist_path(Some(pm_cfg.clone()));
    pm.open_pause();
    pm.close_pause();
    assert!(!pm_cfg.exists(), "clean close_pause must not touch disk");

    pm.open_options();
    pm.set_options_category(OptionsCategory::Video);
    assert!(pm.select_options_row(OptionsRow::Fov));
    assert!(pm.handle_key_input(PauseMenuKey::Right).is_some());
    assert!(pm.is_persist_dirty());
    assert!(!pm_cfg.exists(), "deferred mode holds write until flush/close");
    pm.close_pause();
    assert!(!pm.is_persist_dirty());
    assert!(pm_cfg.is_file());
    assert!((HostUserOptions::load_from_path(&pm_cfg).fov_deg - 92.0).abs() < 1e-4);

    let _ = fs::remove_dir_all(&root);
}
