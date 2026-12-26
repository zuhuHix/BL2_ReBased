//! Wave 27 pure-CPU end-to-end hardening tests for `ow-host` runtime infrastructure modules:
//! `args`, `executor`, `frame`, `gpu`, `live_tune`, `mod_sdk`, and `ui`.
//!
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! - Zero headless `wgpu` / WARP device creation (pure CPU only).
//! - Synthetic fixtures only (`AGENTS.md` Rule 9).
//! - All new host frame-pacing, live-tune, CLI, and mod-registry bounds remain **`UNVERIFIED`**
//!   against the running original game.

use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};
use std::thread;
use std::time::Duration;

use ow_host::args::{
    self, Command, ParsedArgs, MAX_TIME_LIMIT_SECS, MAX_WINDOW_DIMENSION_PX,
};
use ow_host::executor::{block_on, block_on_timeout, BoundedTaskQueue, TaskQueueError};
use ow_host::frame::{
    FramePacingConfig, FramePacingStats, DEFAULT_HITCH_THRESHOLD_MS, DEFAULT_MAX_FRAME_DT_SEC,
    DEFAULT_MIN_FRAME_DT_SEC, FRAME_PACING_WINDOW_FRAMES,
};
use ow_host::gpu::{
    load_pipeline_cache_blob, save_pipeline_cache_blob, GpuError,
};
use ow_host::live_tune::{
    write_camera_telemetry_json, LiveTuneParams, LiveTuneValidationError, MAX_EXPOSURE_SCALE,
    MAX_FPS_CAP, MAX_LIVE_TUNE_RESOLUTION_PX, MAX_TIME_OF_DAY, MIN_EXPOSURE_SCALE, MIN_FPS_CAP,
    MIN_TIME_OF_DAY, validate_exposure_scale, validate_fps_cap, validate_resolution_px,
    validate_time_of_day,
};
use ow_host::mod_sdk::{
    resolve_mod_asset_path, validate_wgsl_shader, EnemyBalanceOverlay, ModRegistry, ModSdkError,
    ModShaderStage, WeaponBalanceOverlay, MAX_MOD_ENTRIES_PER_MOD, MAX_MODS_PER_DIR,
    MAX_TOTAL_MOD_ENTRIES_REGISTRY, MAX_TOTAL_MODS_REGISTRY, MOD_MANIFEST_FILENAME,
};
use ow_host::ui::{
    evaluate_combat_callout, evaluate_combat_callout_batch, recommended_ui_render_size,
    ClipBounds, CombatCalloutKind, CombatCalloutSpec, Hud3dWarp, HudWarpRegion, Menu3dTilt,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(tag: &str) -> PathBuf {
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ow-w27-host-infra-{}-{tag}-{seq}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create scratch directory");
    dir
}

fn parse_os(raw: &[&str]) -> Result<ParsedArgs, String> {
    let owned: Vec<OsString> = raw.iter().map(OsString::from).collect();
    args::parse_full(&owned)
}

fn assert_send_sync<T: Send + Sync>() {}

// ---------------------------------------------------------------------------
// 1. Static Send + Sync bounds across hardened infrastructure types
// ---------------------------------------------------------------------------

#[test]
fn infra_types_are_send_and_sync() {
    assert_send_sync::<ParsedArgs>();
    assert_send_sync::<Command>();
    assert_send_sync::<FramePacingConfig>();
    assert_send_sync::<FramePacingStats>();
    assert_send_sync::<ow_host::frame::FramePacingSnapshot>();
    assert_send_sync::<TaskQueueError>();
    assert_send_sync::<BoundedTaskQueue<u32>>();
    assert_send_sync::<GpuError>();
    assert_send_sync::<LiveTuneParams>();
    assert_send_sync::<LiveTuneValidationError>();
    assert_send_sync::<ModRegistry>();
    assert_send_sync::<ModSdkError>();
    assert_send_sync::<Menu3dTilt>();
    assert_send_sync::<Hud3dWarp>();
    assert_send_sync::<CombatCalloutSpec>();
}

// ---------------------------------------------------------------------------
// 2. CLI `args.rs` edge validation (FOV, resolution, time-limit, camera, +/-)
// ---------------------------------------------------------------------------

#[test]
fn args_guards_invalid_fov_resolution_time_limit_and_non_finite_cameras() {
    // FOV helper guards NaN, Inf, negative, out-of-range, and accepts boundaries.
    assert!(args::validate_fov_deg(60.0).is_ok());
    assert!(args::validate_fov_deg(90.0).is_ok());
    assert!(args::validate_fov_deg(120.0).is_ok());
    for bad_fov in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -90.0, 0.0, 59.9, 120.1] {
        assert!(args::validate_fov_deg(bad_fov).is_err(), "bad_fov={bad_fov}");
    }

    // Resolution helper guards 0, overflow above MAX_WINDOW_DIMENSION_PX, accepts valid bounds.
    assert_eq!(args::validate_resolution_px(1280, 720), Ok((1280, 720)));
    assert_eq!(
        args::validate_resolution_px(MAX_WINDOW_DIMENSION_PX, MAX_WINDOW_DIMENSION_PX),
        Ok((MAX_WINDOW_DIMENSION_PX, MAX_WINDOW_DIMENSION_PX))
    );
    assert!(args::validate_resolution_px(0, 720).is_err());
    assert!(args::validate_resolution_px(1280, 0).is_err());
    assert!(args::validate_resolution_px(MAX_WINDOW_DIMENSION_PX + 1, 720).is_err());
    assert!(args::validate_resolution_px(1280, MAX_WINDOW_DIMENSION_PX + 1).is_err());

    // Strict decimal unsigned integer parsing rejects leading '+' and oversized time-limit.
    for bad_cli in [
        &["--game", "X", "--play", "--fov", "nan"][..],
        &["--game", "X", "--play", "--fov", "inf"],
        &["--game", "X", "--play", "--fov", "-90"],
        &["--game", "X", "--play", "--fov", "10"],
        &["--game", "X", "--play", "--fov", "180"],
        &["--game", "X", "--map", "Synth_P", "--window", "--size", "+1280x720"],
        &["--game", "X", "--map", "Synth_P", "--window", "--size", "1280x+720"],
        &["--game", "X", "--map", "Synth_P", "--window", "--size", "0x720"],
        &["--game", "X", "--map", "Synth_P", "--window", "--size", "20000x720"],
        &["--game", "X", "--frames", "+60"],
        &["--game", "X", "--frames", "60", "--time-limit", &(MAX_TIME_LIMIT_SECS + 1).to_string()],
        &["--game", "X", "--play", "--save-slot", "+1"],
        &["--game", "X", "--play", "--camera", "0,0,0,nan,0,0"],
        &["--game", "X", "--play", "--camera", "0,0,0,0,-inf,0"],
        &["--game", "X", "--play", "--camera-u16", "0,0,0,+100,0,0"],
        &["--game", "X", "--play", "--camera-u16", "nan,0,0,0,0,0"],
    ] {
        assert!(parse_os(bad_cli).is_err(), "expected Err for {bad_cli:?}");
    }

    // Valid maximum time-limit passes.
    let ok = parse_os(&[
        "--game",
        "X",
        "--frames",
        "60",
        "--time-limit",
        &MAX_TIME_LIMIT_SECS.to_string(),
    ])
    .expect("max time-limit should parse");
    assert!(matches!(ok.command, Command::Window { time_limit: Some(t), .. } if t == MAX_TIME_LIMIT_SECS));

    // Manually injected non-finite camera in ParsedArgs must return None from effective_camera_deg.
    let mut poisoned = parse_os(&["--game", "X", "--play", "--camera", "1,2,3,4,5,6"]).unwrap();
    poisoned.camera = Some([1.0, f32::NAN, 3.0, 4.0, 5.0, 6.0]);
    assert_eq!(poisoned.effective_camera_deg(), None);
}

// ---------------------------------------------------------------------------
// 3. `live_tune.rs` typed validation & clamping
// ---------------------------------------------------------------------------

#[test]
fn live_tune_validates_exposure_time_of_day_fps_cap_and_resolution() {
    // Exposure
    assert_eq!(validate_exposure_scale(1.0), Ok(1.0));
    assert!(matches!(
        validate_exposure_scale(f32::NAN),
        Err(LiveTuneValidationError::NonFinite { field: "exposure_scale" })
    ));
    assert!(matches!(
        validate_exposure_scale(f32::INFINITY),
        Err(LiveTuneValidationError::NonFinite { field: "exposure_scale" })
    ));
    assert!(matches!(
        validate_exposure_scale(-0.5),
        Err(LiveTuneValidationError::Negative { field: "exposure_scale", .. })
    ));
    assert!(matches!(
        validate_exposure_scale(MAX_EXPOSURE_SCALE + 1.0),
        Err(LiveTuneValidationError::OutOfRange { field: "exposure_scale", .. })
    ));
    assert!(matches!(
        validate_exposure_scale(0.01),
        Err(LiveTuneValidationError::OutOfRange { field: "exposure_scale", .. })
    ));

    // Time of day
    assert_eq!(validate_time_of_day(-0.0), Ok(0.0));
    assert_eq!(validate_time_of_day(12.5), Ok(12.5));
    assert!(matches!(
        validate_time_of_day(f32::NAN),
        Err(LiveTuneValidationError::NonFinite { field: "time_of_day" })
    ));
    assert!(matches!(
        validate_time_of_day(-1.0),
        Err(LiveTuneValidationError::Negative { field: "time_of_day", .. })
    ));
    assert!(matches!(
        validate_time_of_day(MAX_TIME_OF_DAY + 0.5),
        Err(LiveTuneValidationError::OutOfRange { field: "time_of_day", .. })
    ));

    // FPS cap (0.0 = uncapped)
    assert_eq!(validate_fps_cap(0.0), Ok(None));
    assert_eq!(validate_fps_cap(60.0), Ok(Some(60.0)));
    assert_eq!(validate_fps_cap(MIN_FPS_CAP), Ok(Some(MIN_FPS_CAP)));
    assert_eq!(validate_fps_cap(MAX_FPS_CAP), Ok(Some(MAX_FPS_CAP)));
    assert!(matches!(
        validate_fps_cap(f64::NAN),
        Err(LiveTuneValidationError::NonFinite { field: "fps_cap" })
    ));
    assert!(matches!(
        validate_fps_cap(f64::INFINITY),
        Err(LiveTuneValidationError::NonFinite { field: "fps_cap" })
    ));
    assert!(matches!(
        validate_fps_cap(-60.0),
        Err(LiveTuneValidationError::Negative { field: "fps_cap", .. })
    ));
    assert!(matches!(
        validate_fps_cap(0.5),
        Err(LiveTuneValidationError::OutOfRange { field: "fps_cap", .. })
    ));
    assert!(matches!(
        validate_fps_cap(MAX_FPS_CAP + 1.0),
        Err(LiveTuneValidationError::OutOfRange { field: "fps_cap", .. })
    ));

    // Resolution
    assert_eq!(validate_resolution_px(1920, 1080), Ok((1920, 1080)));
    assert!(matches!(
        validate_resolution_px(0, 1080),
        Err(LiveTuneValidationError::InvalidResolution { .. })
    ));
    assert!(matches!(
        validate_resolution_px(1920, MAX_LIVE_TUNE_RESOLUTION_PX + 1),
        Err(LiveTuneValidationError::InvalidResolution { .. })
    ));

    // LiveTuneParams::sanitized drops non-finite and clamps out-of-range.
    let raw = LiveTuneParams {
        exposure_scale: Some(999.0),
        time_of_day: Some(-50.0),
        sun_elevation_deg: Some(f32::NAN),
        ink_far_fade_start_uu: Some(5000.0),
        ink_far_fade_end_uu: Some(1000.0),
        viewmodel_hfov_deg: Some(f32::INFINITY),
        teleport_camera: Some([0.0, f32::NEG_INFINITY, 0.0, 0.0, 0.0, 0.0]),
        ..LiveTuneParams::default()
    };
    let clean = raw.sanitized();
    assert_eq!(clean.exposure_scale, Some(MAX_EXPOSURE_SCALE));
    assert_eq!(clean.time_of_day, Some(MIN_TIME_OF_DAY));
    assert_eq!(clean.sun_elevation_deg, None);
    assert_eq!(clean.ink_far_fade_end_uu, Some(5000.0));
    assert_eq!(clean.viewmodel_hfov_deg, None);
    assert_eq!(clean.teleport_camera, None);
    assert!(MIN_EXPOSURE_SCALE < MAX_EXPOSURE_SCALE);

    // Camera telemetry writer rejects invalid FOV and out-of-range/negative time-of-day.
    let dir = scratch_dir("telemetry-guard");
    let path = dir.join("cam.json");
    assert!(write_camera_telemetry_json(&path, "Synth_P", [0.0; 3], [0; 3], 0.0, None).is_err());
    assert!(write_camera_telemetry_json(&path, "Synth_P", [0.0; 3], [0; 3], 180.0, None).is_err());
    assert!(write_camera_telemetry_json(&path, "Synth_P", [0.0; 3], [0; 3], -90.0, None).is_err());
    assert!(write_camera_telemetry_json(&path, "Synth_P", [0.0; 3], [0; 3], 90.0, Some(-1.0)).is_err());
    assert!(write_camera_telemetry_json(&path, "Synth_P", [0.0; 3], [0; 3], 90.0, Some(300.0)).is_err());
    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 4. `frame.rs` 120-frame rolling pacing telemetry & dt clamping
// ---------------------------------------------------------------------------

#[test]
fn frame_pacing_stats_computes_p50_p95_p99_hitches_and_clamps_safely() {
    let mut stats = FramePacingStats::new();
    assert!(stats.is_empty());
    let empty = stats.snapshot();
    assert_eq!(empty.sample_count, 0);
    assert_eq!(empty.p50_ms, 0.0);
    assert_eq!(empty.p95_ms, 0.0);
    assert_eq!(empty.p99_ms, 0.0);

    // Invalid config sanitizes cleanly.
    let bad_cfg = FramePacingConfig {
        min_dt_sec: f64::NAN,
        max_dt_sec: -1.0,
        hitch_threshold_ms: 0.0,
    }
    .sanitized();
    assert_eq!(bad_cfg.min_dt_sec, DEFAULT_MIN_FRAME_DT_SEC);
    assert_eq!(bad_cfg.max_dt_sec, DEFAULT_MAX_FRAME_DT_SEC);
    assert_eq!(bad_cfg.hitch_threshold_ms, DEFAULT_HITCH_THRESHOLD_MS);

    let inverted_cfg = FramePacingConfig {
        min_dt_sec: 0.5,
        max_dt_sec: 0.1,
        hitch_threshold_ms: 40.0,
    }
    .sanitized();
    assert_eq!(inverted_cfg.min_dt_sec, 0.5);
    assert_eq!(inverted_cfg.max_dt_sec, 0.5);

    // Feed 1..=120 ms in reverse order to verify sorting + nearest-rank percentiles.
    for ms in (1..=FRAME_PACING_WINDOW_FRAMES).rev() {
        let clamped_ms = stats.record_frame_ms(ms as f64);
        assert!(clamped_ms <= DEFAULT_MAX_FRAME_DT_SEC * 1000.0);
        assert!(clamped_ms >= 0.0);
    }
    let snap = stats.snapshot();
    assert_eq!(snap.sample_count, 120);
    assert_eq!(snap.total_frames, 120);
    assert!((snap.min_ms - 1.0).abs() < 1e-9);
    assert!((snap.max_ms - 120.0).abs() < 1e-9);
    assert!((snap.p50_ms - 60.0).abs() < 1e-9);
    assert!((snap.p95_ms - 114.0).abs() < 1e-9);
    assert!((snap.p99_ms - 119.0).abs() < 1e-9);
    assert!((snap.mean_ms - 60.5).abs() < 1e-9);
    assert_eq!(snap.hitch_count, 70); // 51..=120 strictly > 50 ms

    // Non-finite inputs must be rejected without poisoning ring percentiles.
    assert_eq!(stats.record_dt_sec(f64::NAN), 0.0);
    assert_eq!(stats.record_dt_sec(f64::INFINITY), 0.0);
    assert_eq!(stats.record_dt_sec(f64::NEG_INFINITY), 0.0);
    assert_eq!(stats.record_frame_ms(f64::NAN), 0.0);
    assert_eq!(stats.rejected_non_finite_count(), 4);
    assert_eq!(stats.snapshot().total_frames, 120);
    assert!((stats.snapshot().p50_ms - 60.0).abs() < 1e-9);

    // Negative / zero / oversized dt clamping + ring wrap-around.
    assert_eq!(stats.record_dt_sec(-0.5), 0.0);
    assert_eq!(stats.record_dt_sec(0.0), 0.0);
    assert_eq!(stats.record_dt_sec(5.0), DEFAULT_MAX_FRAME_DT_SEC);
    assert_eq!(stats.clamped_dt_count(), 2);
    assert_eq!(stats.hitch_count(), 71); // 5000 ms > 50 ms hitch threshold

    // Overwrite entire 120-frame window with steady 16.0 ms frames; old hitches age out of p99.
    for _ in 0..FRAME_PACING_WINDOW_FRAMES {
        let clamped_dt = stats.record_dt_sec(0.016);
        assert!((clamped_dt - 0.016).abs() < 1e-12);
    }
    let steady = stats.snapshot();
    assert_eq!(steady.sample_count, FRAME_PACING_WINDOW_FRAMES);
    assert!((steady.p50_ms - 16.0).abs() < 1e-9);
    assert!((steady.p95_ms - 16.0).abs() < 1e-9);
    assert!((steady.p99_ms - 16.0).abs() < 1e-9);

    stats.reset();
    assert!(stats.is_empty());
    assert_eq!(stats.total_frames(), 0);
    assert_eq!(stats.hitch_count(), 0);
    assert_eq!(stats.rejected_non_finite_count(), 0);
    assert_eq!(stats.clamped_dt_count(), 0);
}

// ---------------------------------------------------------------------------
// 5. `executor.rs` timeout & shutdown-safe bounded task queue
// ---------------------------------------------------------------------------

struct NeverReady;

impl Future for NeverReady {
    type Output = u32;
    fn poll(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<Self::Output> {
        Poll::Pending
    }
}

#[test]
fn executor_timeout_and_bounded_task_queue_shutdown_cleanly() {
    assert_eq!(block_on(async { 19 }), 19);
    assert_eq!(block_on_timeout(async { 77 }, Duration::from_millis(50)), Some(77));
    assert_eq!(block_on_timeout(NeverReady, Duration::ZERO), None);
    assert_eq!(block_on_timeout(NeverReady, Duration::from_millis(15)), None);

    // Zero capacity clamps safely to 1.
    let q0: BoundedTaskQueue<u32> = BoundedTaskQueue::new(0);
    assert_eq!(q0.capacity(), 1);
    assert_eq!(q0.try_send(1), Ok(()));
    assert_eq!(q0.try_send(2), Err((TaskQueueError::Full, 2)));
    assert_eq!(q0.try_recv(), Ok(Some(1)));
    assert_eq!(q0.try_recv(), Ok(None));

    // Close drains queued items in FIFO order before returning Closed.
    let q: BoundedTaskQueue<u32> = BoundedTaskQueue::new(4);
    assert_eq!(q.try_send(10), Ok(()));
    assert_eq!(q.try_send(20), Ok(()));
    q.close();
    assert!(q.is_closed());
    assert_eq!(q.try_send(30), Err((TaskQueueError::Closed, 30)));
    assert_eq!(q.recv(), Ok(10));
    assert_eq!(q.recv_timeout(Duration::from_millis(50)), Ok(Some(20)));
    assert_eq!(q.recv(), Err(TaskQueueError::Closed));
    assert_eq!(q.try_recv(), Err(TaskQueueError::Closed));

    // Blocked receiver & sender wake immediately on close().
    let recv_q: BoundedTaskQueue<u32> = BoundedTaskQueue::new(1);
    let recv_clone = recv_q.clone();
    let recv_thread = thread::spawn(move || recv_clone.recv());
    thread::sleep(Duration::from_millis(15));
    recv_q.close();
    assert_eq!(recv_thread.join().expect("recv thread"), Err(TaskQueueError::Closed));

    let send_q: BoundedTaskQueue<u32> = BoundedTaskQueue::new(1);
    assert_eq!(send_q.try_send(100), Ok(()));
    let send_clone = send_q.clone();
    let send_thread = thread::spawn(move || send_clone.send(200));
    thread::sleep(Duration::from_millis(15));
    send_q.close();
    assert_eq!(
        send_thread.join().expect("send thread"),
        Err((TaskQueueError::Closed, 200))
    );
    assert_eq!(send_q.drain(), vec![100]);
}

// ---------------------------------------------------------------------------
// 6. `gpu.rs` pure-CPU pipeline cache envelope guards (NO GPU device)
// ---------------------------------------------------------------------------

#[test]
fn gpu_pipeline_cache_envelope_guards_empty_key_corruption_and_truncation() {
    let dir = scratch_dir("gpu-envelope");
    let path = dir.join("cache.owpc");

    assert!(save_pipeline_cache_blob(&path, "", b"payload").is_err());
    let long_key = "k".repeat(1025);
    assert!(save_pipeline_cache_blob(&path, &long_key, b"payload").is_err());

    let payload = [1u8, 2, 3, 4, 5, 6];
    save_pipeline_cache_blob(&path, "synth_vk_key", &payload).expect("save valid envelope");
    assert_eq!(load_pipeline_cache_blob(&path, "synth_vk_key"), Some(payload.to_vec()));
    assert_eq!(load_pipeline_cache_blob(&path, ""), None);
    assert_eq!(load_pipeline_cache_blob(&path, "other_key"), None);

    // Truncated header returns None without panic.
    let mut raw = fs::read(&path).expect("read envelope");
    fs::write(&path, &raw[..10]).expect("write truncated");
    assert_eq!(load_pipeline_cache_blob(&path, "synth_vk_key"), None);

    // Zero key_len header tampering returns None without panic.
    raw[8..12].copy_from_slice(&0u32.to_le_bytes());
    fs::write(&path, &raw).expect("write tampered key_len");
    assert_eq!(load_pipeline_cache_blob(&path, "synth_vk_key"), None);

    let _ = fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// 7. `mod_sdk.rs` caps, incremental parse rejection, and sandbox guards
// ---------------------------------------------------------------------------

fn write_simple_balance_mod(dir: &Path, mod_id: &str, enemies: usize) {
    write_simple_balance_mod_with_prefix(dir, mod_id, mod_id, enemies);
}

fn write_simple_balance_mod_with_prefix(
    dir: &Path,
    mod_id: &str,
    enemy_prefix: &str,
    enemies: usize,
) {
    fs::create_dir_all(dir).expect("create mod dir");
    let mut enemy_entries = Vec::with_capacity(enemies);
    for i in 0..enemies {
        enemy_entries.push(format!("\"{enemy_prefix}_enemy_{i}\": {{\"hp_multiplier\": 1.0}}"));
    }
    let manifest = format!(
        "{{\"schema_version\":1,\"id\":\"{mod_id}\",\"name\":\"{mod_id}\",\"version\":\"1.0.0\",\"balance\":{{\"enemies\":{{{}}}}}}}",
        enemy_entries.join(",")
    );
    fs::write(dir.join(MOD_MANIFEST_FILENAME), manifest).expect("write manifest");
}

#[test]
fn mod_sdk_enforces_total_registry_caps_and_incremental_per_mod_bounds() {
    let root = scratch_dir("mod-sdk-caps");

    // 1. Per-mod incremental cap (> MAX_MOD_ENTRIES_PER_MOD balance entries).
    let over_mod_dir = root.join("over_mod");
    write_simple_balance_mod(&over_mod_dir, "over_mod", MAX_MOD_ENTRIES_PER_MOD + 1);
    let err = ModRegistry::discover(&[over_mod_dir]).expect_err("must reject oversized mod");
    assert!(matches!(
        err,
        ModSdkError::TooManyEntriesInMod { limit, .. } if limit == MAX_MOD_ENTRIES_PER_MOD
    ));

    // 2. Registry-wide total entry cap across valid mods (each <= MAX_MOD_ENTRIES_PER_MOD).
    let entry_cap_dir = root.join("entry_cap");
    let mod_count_needed = (MAX_TOTAL_MOD_ENTRIES_REGISTRY / MAX_MOD_ENTRIES_PER_MOD) + 1;
    assert!(mod_count_needed <= MAX_MODS_PER_DIR);
    for i in 0..mod_count_needed {
        write_simple_balance_mod(
            &entry_cap_dir.join(format!("m{i:02}")),
            &format!("entry_mod_{i:02}"),
            MAX_MOD_ENTRIES_PER_MOD,
        );
    }
    let err = ModRegistry::discover(&[entry_cap_dir])
        .expect_err("must reject registry exceeding MAX_TOTAL_MOD_ENTRIES_REGISTRY");
    assert!(matches!(
        err,
        ModSdkError::TooManyEntriesInRegistry { limit, .. } if limit == MAX_TOTAL_MOD_ENTRIES_REGISTRY
    ));

    // 3. Registry-wide total mod count cap across multiple --mod-dir roots.
    let mut multi_dirs = Vec::new();
    let per_dir = MAX_MODS_PER_DIR;
    let dirs_needed = (MAX_TOTAL_MODS_REGISTRY / per_dir) + 1;
    for d in 0..dirs_needed {
        let dir_path = root.join(format!("root_{d}"));
        for m in 0..per_dir {
            write_simple_balance_mod(
                &dir_path.join(format!("m_{d}_{m}")),
                &format!("mod_{d}_{m}"),
                1,
            );
        }
        multi_dirs.push(dir_path);
    }
    let err = ModRegistry::discover(&multi_dirs)
        .expect_err("must reject registry exceeding MAX_TOTAL_MODS_REGISTRY");
    assert!(matches!(
        err,
        ModSdkError::TooManyModsInRegistry { limit, .. } if limit == MAX_TOTAL_MODS_REGISTRY
    ));

    // 4. Valid registry reports exact total_entry_count().
    let ok_dir = root.join("ok_reg");
    write_simple_balance_mod_with_prefix(&ok_dir.join("a"), "mod_a", "shared", 3);
    write_simple_balance_mod_with_prefix(&ok_dir.join("b"), "mod_b", "shared", 2);
    let reg = ModRegistry::discover(&[ok_dir]).expect("valid registry");
    assert_eq!(reg.mods().len(), 2);
    // Keys shared_enemy_0..shared_enemy_1 overlap, shared_enemy_2 is unique -> 3 distinct enemies in merged BTreeMap.
    assert_eq!(reg.total_entry_count(), 3);

    // 5. Balance & shader & traversal safety checks.
    let bad_enemy = EnemyBalanceOverlay {
        archetype_id: "synth".into(),
        display_name: None,
        hp_multiplier: Some(f32::NAN),
        max_speed_uu_s: None,
        cylinder_radius_uu: None,
        cylinder_half_height_uu: None,
        source_mod_id: "m".into(),
    };
    assert!(bad_enemy.validate().is_err());
    assert!(bad_enemy.sanitized_clamped().is_err());

    let bad_weapon = WeaponBalanceOverlay {
        weapon_id: "synth_smg".into(),
        display_name: None,
        damage: Some(f32::NEG_INFINITY),
        damage_multiplier: None,
        fire_rate_rps: None,
        magazine_size: Some(0),
        reload_seconds: None,
        source_mod_id: "m".into(),
    };
    assert!(bad_weapon.validate().is_err());
    assert!(bad_weapon.sanitized_clamped().is_err());

    let wgsl_ok = "@fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
    let eps = validate_wgsl_shader("m", "k", Path::new("ok.wgsl"), wgsl_ok).expect("valid wgsl");
    assert_eq!(eps, vec![("fs_main".to_string(), ModShaderStage::Fragment)]);
    assert!(validate_wgsl_shader("m", "k", Path::new("bad.wgsl"), "fn broken(").is_err());

    assert!(resolve_mod_asset_path("m", &root, "../escape.wgsl", &["wgsl"], None).is_err());
    let _ = fs::remove_dir_all(&root);
}

// ---------------------------------------------------------------------------
// 8. `ui.rs` coordinate sanitization & pure-CPU warp/callout checks
// ---------------------------------------------------------------------------

#[test]
fn ui_coordinates_tilt_warp_and_callouts_sanitize_non_finite_values() {
    let poisoned = Menu3dTilt {
        y_rotation_deg: f32::NAN,
        x_rotation_deg: f32::INFINITY,
        origin_x: f32::NEG_INFINITY,
        origin_y: f32::NAN,
        focal_length: 0.0,
        scale: -2.0,
        alpha: f32::NAN,
    };
    let clean = poisoned.sanitized();
    assert_eq!(clean, Menu3dTilt::identity());

    let swayed = poisoned.with_sway_and_transition(f32::NAN, f32::INFINITY, f32::NEG_INFINITY);
    assert!(swayed.y_rotation_deg.is_finite());
    assert!(swayed.x_rotation_deg.is_finite());
    assert!(swayed.origin_x.is_finite());
    assert!(swayed.origin_y.is_finite());
    assert!(swayed.focal_length.is_finite());
    assert!(swayed.scale.is_finite());
    assert!(swayed.alpha.is_finite());

    let active = Menu3dTilt::from_movie_pose(11.0, 640.0, 360.0);
    assert!(active.project_stage_to_clip(f32::NAN, 100.0).iter().all(|v| v.is_finite()));
    assert!(active.project_stage_to_clip(100.0, f32::INFINITY).iter().all(|v| v.is_finite()));
    let (sx, sy) = active.to_screen(f64::NAN, f64::INFINITY);
    assert!(sx.is_finite() && sy.is_finite());
    let (mx, my) = active.to_movie(f64::NEG_INFINITY, f64::NAN);
    assert!(mx.is_finite() && my.is_finite());
    let b = active.project_bounds(ClipBounds {
        x_min: f64::NAN,
        y_min: 0.0,
        x_max: 100.0,
        y_max: f64::INFINITY,
    });
    assert!(b.x_min.is_finite() && b.y_min.is_finite() && b.x_max.is_finite() && b.y_max.is_finite());

    // Identity tilt also guards non-finite inputs.
    assert!(Menu3dTilt::identity().project_stage_to_clip(f32::NAN, 0.0).iter().all(|v| v.is_finite()));
    assert!(Menu3dTilt::identity().to_screen(f64::INFINITY, 0.0).0.is_finite());
    assert!(Menu3dTilt::identity().to_movie(0.0, f64::NAN).1.is_finite());

    // Hud3dWarp rejects non-finite regions and parameters cleanly.
    let warp_bad = Hud3dWarp::with_params(
        &[HudWarpRegion {
            angle_deg: f32::NAN,
            origin_x_stage: 120.0,
            stage_rect: [0.0, 0.0, 200.0, 200.0],
        }],
        f64::INFINITY,
        f64::NAN,
    );
    assert!(!warp_bad.is_active());

    // Zero viewport clamps safely to 1x1.
    assert_eq!(recommended_ui_render_size(0, 0, true), (1, 1));
    assert_eq!(recommended_ui_render_size(0, 0, false), (2, 2));

    // Combat callouts reject non-finite/negative/expired specs and cap visible batches.
    assert!(evaluate_combat_callout(&CombatCalloutSpec::new(
        CombatCalloutKind::Normal,
        f32::NAN,
        [100.0, 100.0],
        0.1,
    ))
    .is_none());
    assert!(evaluate_combat_callout(&CombatCalloutSpec::new(
        CombatCalloutKind::Critical,
        500.0,
        [f32::INFINITY, 100.0],
        0.1,
    ))
    .is_none());
    assert!(evaluate_combat_callout(&CombatCalloutSpec::new(
        CombatCalloutKind::Normal,
        100.0,
        [100.0, 100.0],
        -0.01,
    ))
    .is_none());
    let batch = evaluate_combat_callout_batch(
        &[
            CombatCalloutSpec::new(CombatCalloutKind::Normal, 10.0, [100.0, 100.0], 0.1),
            CombatCalloutSpec::new(CombatCalloutKind::Critical, 99.0, [100.0, 100.0], 0.2),
            CombatCalloutSpec::new(CombatCalloutKind::Normal, 20.0, [f32::NAN, 100.0], 0.1),
            CombatCalloutSpec::new(CombatCalloutKind::Fire, 30.0, [100.0, 100.0], 0.05),
        ],
        2,
    );
    assert_eq!(batch.len(), 2);
    assert_eq!(batch[0].kind, CombatCalloutKind::Critical);
}
