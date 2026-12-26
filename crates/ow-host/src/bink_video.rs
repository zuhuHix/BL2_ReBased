//! Owner: lane NEXT-1 (`lane/next-1-real-bik-movies-and-loading-screens`).
//! Streaming Bink 1 (`.bik`) video & optional audio player backed by an external local `ffmpeg`
//! subprocess (Option B, maintainer approval 2026-12-20; `THIRD_PARTY.md`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room, Process-Safety & Verification Notes (`AGENTS.md` rules 1, 7, 10, 11):**
//! - Zero Gearbox files, video frames, or third-party binaries are committed or linked. All `.bik`
//!   movies are read strictly at runtime from the player's own installed Borderlands 2 folder.
//! - Zero new Cargo dependencies: invokes the user's installed `ffmpeg` executable as a separate
//!   subprocess (discovered via `OPENWILLOW_FFMPEG` or `PATH`) and plays optional decoded stereo
//!   `f32le` PCM through `ow-host`'s existing `cpal` dependency.
//! - **Process safety (Rule 10):** stores the exact `std::process::Child` handle(s) it spawned and
//!   explicitly calls `child.kill()` + `child.wait()` ONLY on its own child handle(s) in `stop()`
//!   and `Drop` — never kills by image name and never leaks orphaned `ffmpeg` subprocesses.
//! - **Bink 1 vs Bink 2:** Bink 1 (`BIK*`, e.g. `2K_logo.bik`, `Gearbox_logo.bik`, `NVidia.bik`,
//!   `Loading.bik`, `Attract.bik`, `MegaIntro.bik`, `TC_*.bik`, `Ep10_AngelEvent.bik`) is decoded
//!   natively by `ffmpeg`. Bink 2 (`KB2*`, e.g. `Loading_4K.bik`, `Attract_4K.bik`, UHD-pack
//!   `VO_*_echo_Angel.bik`) is decoded at runtime via our clean-room 32-bit helper
//!   (`ow-bink2-bridge.exe`, dynamically loading the player's own installed
//!   `<BL2>/Binaries/Win32/bink2w32.dll`, maintainer approval 2026-12-21; `THIRD_PARTY.md`) when
//!   both the helper and installed DLL are available (plus `wine` on non-Windows). When absent or
//!   disabled via `OPENWILLOW_BINK2_BRIDGE=none`, `KB2*` files return
//!   [`BinkOpenError::UnsupportedBink2`] cleanly so callers degrade gracefully.

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{SampleFormat, Stream, StreamConfig};
use ow_assets::localization::{
    IntFile, decode_int_text, find_localization_int_dir, strip_bl2_text_markup, unquote_int_value,
};
use ow_core::install;

use crate::loading_screen::{resolve_all_movies_dirs, resolve_movies_dir};

/// Environment variable allowing explicit override of the `ffmpeg` executable path
/// (set to `"none"` or `"0"` to disable external decoding cleanly).
pub const FFMPEG_ENV_VAR: &str = "OPENWILLOW_FFMPEG";

/// Environment variable allowing explicit override of the 32-bit Bink 2 bridge executable
/// (`ow-bink2-bridge.exe`; set to `"none"`, `"0"`, or `"off"` to disable Bink 2 bridging cleanly).
pub const BINK2_BRIDGE_ENV_VAR: &str = "OPENWILLOW_BINK2_BRIDGE";

/// Environment variable allowing explicit override of the `wine` executable on non-Windows hosts
/// (`"none"`, `"0"`, or `"off"` disables `wine` cleanly).
pub const WINE_ENV_VAR: &str = "OPENWILLOW_WINE";

/// 4-byte binary wire magic emitted by `ow-bink2-bridge.exe` on stdout.
pub const OWB2_HEADER_MAGIC: [u8; 4] = *b"OWB2";

/// Supported `OWB2` wire protocol version (`u32`, little-endian).
pub const OWB2_PROTOCOL_VERSION: u32 = 1;

/// Exact byte length of the little-endian `OWB2` stream header (`7 * u32` = 28 bytes).
pub const OWB2_HEADER_BYTES: usize = 28;

/// Bounded startup timeout waiting for the 28-byte `OWB2` header from `ow-bink2-bridge.exe`
/// (generous enough for Wine cold start while guaranteeing a stalled subprocess never deadlocks
/// `BinkVideoPlayer::open`).
pub const BINK2_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);

/// Maximum allowed per-axis mismatch (pixels) between the on-disk `KB2*` header and the decoded
/// `OWB2` stream header (covers minor coded/display macroblock padding while rejecting corrupt
/// dimension mismatches).
const MAX_BINK2_HEADER_DIM_DELTA: u32 = 64;

/// Minimum header size (bytes) required to parse a Bink 1 (`BIK*`) video header.
pub const BINK1_HEADER_MIN_BYTES: usize = 36;

/// Hard upper dimension cap (`4096x4096`) enforced on parsed Bink 1 headers before allocating
/// frame buffers or spawning `ffmpeg`.
pub const MAX_BINK_DIM: u32 = 4096;

/// Minimum and maximum playback FPS accepted/clamped for Bink 1 streams.
pub const MIN_BINK_FPS: f64 = 1.0;
pub const MAX_BINK_FPS: f64 = 120.0;

/// Bounded video frame ring buffer capacity so memory stays compact (~22 MiB max at 720p RGBA).
pub const MAX_RING_FRAMES: usize = 6;

/// Soft byte budget (`64 MiB`) used by [`effective_ring_capacity`] to cap frame-ring depth for
/// high-resolution (e.g. 4K) streams while keeping full 6-frame buffering at 720p/1080p.
pub const MAX_RING_BUFFER_BYTES: usize = 64 * 1024 * 1024;

/// Maximum seek timestamp (seconds, 24 hours) forwarded to external decoders.
const MAX_SEEK_SEC: f64 = 86_400.0;

/// Computes the effective bounded frame-ring capacity (`2..=MAX_RING_FRAMES`) for one RGBA8 frame's
/// byte length so 4K streams stay compact in RAM while 540p/720p/1080p retain full 6-frame depth.
pub const fn effective_ring_capacity(frame_bytes: usize) -> usize {
    if frame_bytes == 0 {
        return MAX_RING_FRAMES;
    }
    let by_budget = MAX_RING_BUFFER_BYTES / frame_bytes;
    if by_budget < 2 {
        2
    } else if by_budget > MAX_RING_FRAMES {
        MAX_RING_FRAMES
    } else {
        by_budget
    }
}

/// Maximum allowed per-frame step (`0.25 s`) for deterministic video pacing (`UNVERIFIED` host
/// tuning preventing large hitches from skipping an entire cutscene).
pub const MAX_FRAME_PACE_DT_SEC: f64 = 0.25;

/// Symmetric clamp bound (`[-0.25, +0.25] s`) for audio-video clock drift correction
/// (`UNVERIFIED` host synchronization tuning).
pub const MAX_AV_DRIFT_CLAMP_SEC: f64 = 0.25;

/// Target sample rate (Hz) requested from `ffmpeg` for stereo `f32le` audio playback.
const AUDIO_DECODE_SAMPLE_RATE: u32 = 48_000;

/// Maximum buffered interleaved stereo audio samples (~0.6 s at 48 kHz stereo = ~230 KiB).
const MAX_AUDIO_RING_SAMPLES: usize = (AUDIO_DECODE_SAMPLE_RATE as usize) * 2 * 6 / 10;

/// Windows `CREATE_NO_WINDOW` creation flag preventing console window flashes when spawning
/// `ffmpeg` from a windowed GUI host.
#[cfg(windows)]
const WIN_CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Errors returned when opening or seeking a Bink 1 movie stream.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BinkOpenError {
    /// `ffmpeg` was not found on `PATH` (or was disabled via `OPENWILLOW_FFMPEG`).
    Unavailable(String),
    /// The target `.bik` file does not exist or could not be opened.
    Io(String),
    /// The file is Bink 2 (`KB2*`), which external `ffmpeg` cannot decode.
    UnsupportedBink2 { fourcc: [u8; 4], path: PathBuf },
    /// The file header is truncated, malformed, or outside strict safety bounds.
    InvalidHeader(String),
    /// Failed to spawn the `ffmpeg` child process.
    SpawnFailed(String),
}

impl fmt::Display for BinkOpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable(msg) => write!(f, "ffmpeg unavailable: {msg}"),
            Self::Io(msg) => write!(f, "bink I/O error: {msg}"),
            Self::UnsupportedBink2 { fourcc, path } => write!(
                f,
                "unsupported Bink 2 codec ({}) in {}",
                String::from_utf8_lossy(fourcc),
                path.display()
            ),
            Self::InvalidHeader(msg) => write!(f, "invalid Bink 1 header: {msg}"),
            Self::SpawnFailed(msg) => write!(f, "failed to spawn ffmpeg: {msg}"),
        }
    }
}

impl std::error::Error for BinkOpenError {}

/// Parsed 36-byte Bink 1 (`BIK*`) header metadata with strict safety bounds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bink1Header {
    pub fourcc: [u8; 4],
    pub width: u32,
    pub height: u32,
    pub frame_count: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    /// Clamped playback frame rate in `[1.0, 120.0]`.
    pub fps: f64,
    /// Optional Bink 1 audio track count (offset 40..44 when >= 44 header bytes are available).
    pub audio_tracks: Option<u32>,
}

impl Bink1Header {
    /// Exact byte size of one decoded RGBA8 frame (`width * height * 4`).
    pub fn frame_byte_len(&self) -> Option<usize> {
        (self.width as usize)
            .checked_mul(self.height as usize)?
            .checked_mul(4)
    }

    /// Playback frame rate as `f32`, clamped to `1.0..=120.0`.
    pub fn fps_f32(&self) -> f32 {
        self.fps as f32
    }

    /// Approximate total movie duration in seconds (returns `0.0` for non-positive or non-finite
    /// frame rates).
    pub fn duration_sec(&self) -> f64 {
        if !self.fps.is_finite() || self.fps <= 0.0 {
            return 0.0;
        }
        let d = f64::from(self.frame_count) / self.fps;
        if d.is_finite() { d.max(0.0) } else { 0.0 }
    }
}

/// Clamps raw audio-minus-video drift strictly into `[-0.25, +0.25] s`, returning `0.0` for
/// non-finite (`NaN`, `±Inf`) inputs (`UNVERIFIED` host synchronization guard).
pub fn clamp_av_drift_sec(raw_drift_sec: f64) -> f64 {
    if !raw_drift_sec.is_finite() {
        return 0.0;
    }
    raw_drift_sec.clamp(-MAX_AV_DRIFT_CLAMP_SEC, MAX_AV_DRIFT_CLAMP_SEC)
}

/// Pure finite-guarded frame pacing evaluation snapshot (`UNVERIFIED` host timing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BinkFramePacingSnapshot {
    pub media_elapsed_sec: f64,
    pub audio_clock_sec: f64,
    pub raw_drift_sec: f64,
    pub clamped_drift_sec: f64,
    pub target_frame_index: u64,
    pub frames_to_advance: u64,
    pub is_at_eof: bool,
}

/// Evaluates frame pacing with `dt_sec` capped to `[0.0, MAX_FRAME_PACE_DT_SEC]` and optional
/// audio-video drift clamped strictly to `[-MAX_AV_DRIFT_CLAMP_SEC, +MAX_AV_DRIFT_CLAMP_SEC]`
/// (`UNVERIFIED` host synchronization math).
pub fn compute_frame_pacing(
    media_elapsed_sec: f64,
    dt_sec: f32,
    audio_clock_sec: Option<f64>,
    header: &Bink1Header,
    presented_frames: u64,
    looping: bool,
) -> BinkFramePacingSnapshot {
    let base_elapsed = if media_elapsed_sec.is_finite() && media_elapsed_sec >= 0.0 {
        media_elapsed_sec
    } else {
        0.0
    };
    let safe_dt = if dt_sec.is_finite() && dt_sec > 0.0 {
        f64::from(dt_sec).min(MAX_FRAME_PACE_DT_SEC)
    } else {
        0.0
    };
    let next_video_elapsed = base_elapsed + safe_dt;
    let (audio_clock, raw_drift, clamped_drift) = match audio_clock_sec {
        Some(a) if a.is_finite() && a >= 0.0 => {
            let raw = a - next_video_elapsed;
            (a, raw, clamp_av_drift_sec(raw))
        }
        _ => (next_video_elapsed, 0.0, 0.0),
    };
    let effective_elapsed = (next_video_elapsed + clamped_drift).max(0.0);
    let safe_fps = if header.fps.is_finite() && header.fps > 0.0 {
        header.fps.clamp(MIN_BINK_FPS, MAX_BINK_FPS)
    } else {
        30.0
    };
    let max_frame_count = u64::from(header.frame_count);
    let raw_target = ((effective_elapsed * safe_fps).floor().max(0.0) as u64).saturating_add(1);
    let target_frame_index = if !looping && max_frame_count > 0 {
        raw_target.min(max_frame_count)
    } else {
        raw_target
    };
    let frames_to_advance = target_frame_index.saturating_sub(presented_frames);
    let is_at_eof = !looping && (max_frame_count == 0 || raw_target > max_frame_count);

    BinkFramePacingSnapshot {
        media_elapsed_sec: effective_elapsed,
        audio_clock_sec: audio_clock,
        raw_drift_sec: raw_drift,
        clamped_drift_sec: clamped_drift,
        target_frame_index,
        frames_to_advance,
        is_at_eof,
    }
}

/// Structured fallback classification emitted when `.bik` media, `ffmpeg`, or `bink2_bridge`
/// cannot decode a stream (`UNVERIFIED` host telemetry).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BinkFallbackReason {
    MediaMissing,
    InvalidHeader,
    FfmpegUnavailable,
    Bink2BridgeUnavailable,
    Bink2DllMissing,
    WineUnavailable,
    UnsupportedCodec,
    IoError,
}

impl BinkFallbackReason {
    pub const fn tag(self) -> &'static str {
        match self {
            BinkFallbackReason::MediaMissing => "media_missing",
            BinkFallbackReason::InvalidHeader => "invalid_header",
            BinkFallbackReason::FfmpegUnavailable => "ffmpeg_unavailable",
            BinkFallbackReason::Bink2BridgeUnavailable => "bink2_bridge_unavailable",
            BinkFallbackReason::Bink2DllMissing => "bink2_dll_missing",
            BinkFallbackReason::WineUnavailable => "wine_unavailable",
            BinkFallbackReason::UnsupportedCodec => "unsupported_codec",
            BinkFallbackReason::IoError => "io_error",
        }
    }
}

/// Clean diagnostic telemetry record describing why Bink playback degraded gracefully to a
/// non-blocking fallback (`UNVERIFIED` host telemetry).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinkFallbackTelemetry {
    pub movie_label: String,
    pub reason: BinkFallbackReason,
    pub detail: String,
    pub is_bink2: bool,
    pub skipped_cleanly: bool,
    pub fallback_count: u64,
}

impl fmt::Display for BinkFallbackTelemetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "bink_fallback[{}] movie={} bink2={} count={} detail={}",
            self.reason.tag(),
            self.movie_label,
            self.is_bink2,
            self.fallback_count,
            self.detail
        )
    }
}

/// Classifies a [`BinkOpenError`] into structured [`BinkFallbackTelemetry`] (`UNVERIFIED`).
pub fn classify_open_error_telemetry(
    movie_label: &str,
    err: &BinkOpenError,
    fallback_count: u64,
) -> BinkFallbackTelemetry {
    let label = if movie_label.trim().is_empty() {
        "unknown.bik".to_string()
    } else {
        movie_label.trim().to_string()
    };
    let (reason, is_bink2) = match err {
        BinkOpenError::Unavailable(_) => (BinkFallbackReason::FfmpegUnavailable, false),
        BinkOpenError::UnsupportedBink2 { .. } => {
            (BinkFallbackReason::Bink2BridgeUnavailable, true)
        }
        BinkOpenError::InvalidHeader(_) => (BinkFallbackReason::InvalidHeader, false),
        BinkOpenError::Io(msg) if msg.to_ascii_lowercase().contains("no such file") => {
            (BinkFallbackReason::MediaMissing, false)
        }
        BinkOpenError::Io(msg) if msg.to_ascii_lowercase().contains("not found") => {
            (BinkFallbackReason::MediaMissing, false)
        }
        BinkOpenError::Io(_) => (BinkFallbackReason::IoError, false),
        BinkOpenError::SpawnFailed(_) => (BinkFallbackReason::UnsupportedCodec, false),
    };
    BinkFallbackTelemetry {
        movie_label: label,
        reason,
        detail: err.to_string(),
        is_bink2,
        skipped_cleanly: true,
        fallback_count,
    }
}

/// Non-blocking fallback telemetry probe checking `.bik` media existence, header integrity, and
/// decoder availability (`ffmpeg` / `bink2_bridge` + `bink2w32.dll` + `wine`) without spawning
/// any subprocesses. Returns `None` when playable, or `Some(telemetry)` when playback should
/// degrade cleanly (`UNVERIFIED`).
pub fn probe_bink_fallback_telemetry(
    movie_path: &Path,
    ffmpeg_available: Option<bool>,
    bink2_bridge_override: Option<&std::ffi::OsStr>,
    wine_available: Option<bool>,
) -> Option<BinkFallbackTelemetry> {
    let label = movie_path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown.bik".to_string());

    if !movie_path.is_file() {
        return Some(BinkFallbackTelemetry {
            movie_label: label,
            reason: BinkFallbackReason::MediaMissing,
            detail: format!("movie file unavailable: {}", movie_path.display()),
            is_bink2: false,
            skipped_cleanly: true,
            fallback_count: 1,
        });
    }
    let mut file = match File::open(movie_path) {
        Ok(f) => f,
        Err(e) => {
            return Some(BinkFallbackTelemetry {
                movie_label: label,
                reason: BinkFallbackReason::IoError,
                detail: format!("{}: {e}", movie_path.display()),
                is_bink2: false,
                skipped_cleanly: true,
                fallback_count: 1,
            });
        }
    };
    let mut buf = [0u8; 44];
    let n = match file.read(&mut buf) {
        Ok(n) => n,
        Err(e) => {
            return Some(BinkFallbackTelemetry {
                movie_label: label,
                reason: BinkFallbackReason::IoError,
                detail: format!("{}: {e}", movie_path.display()),
                is_bink2: false,
                skipped_cleanly: true,
                fallback_count: 1,
            });
        }
    };
    let is_bink2 = n >= 4 && &buf[0..3] == b"KB2";
    if is_bink2 {
        if let Err(err) = parse_bink2_header(&buf[..n]) {
            return Some(BinkFallbackTelemetry {
                movie_label: label,
                reason: BinkFallbackReason::InvalidHeader,
                detail: err.to_string(),
                is_bink2: true,
                skipped_cleanly: true,
                fallback_count: 1,
            });
        }
        let has_bridge = match bink2_bridge_override {
            Some(ov) => resolve_bink2_bridge_exe_with_override(Some(ov)).is_some(),
            None => resolve_bink2_bridge_exe().is_some(),
        };
        if !has_bridge {
            return Some(BinkFallbackTelemetry {
                movie_label: label,
                reason: BinkFallbackReason::Bink2BridgeUnavailable,
                detail: "ow-bink2-bridge.exe unavailable".to_string(),
                is_bink2: true,
                skipped_cleanly: true,
                fallback_count: 1,
            });
        }
        if resolve_installed_bink2_dll(movie_path).is_none() {
            return Some(BinkFallbackTelemetry {
                movie_label: label,
                reason: BinkFallbackReason::Bink2DllMissing,
                detail: "installed bink2w32.dll unavailable".to_string(),
                is_bink2: true,
                skipped_cleanly: true,
                fallback_count: 1,
            });
        }
        #[cfg(not(windows))]
        {
            let has_wine = wine_available.unwrap_or_else(|| resolve_wine_executable().is_some());
            if !has_wine {
                return Some(BinkFallbackTelemetry {
                    movie_label: label,
                    reason: BinkFallbackReason::WineUnavailable,
                    detail: "wine unavailable for 32-bit bink2_bridge".to_string(),
                    is_bink2: true,
                    skipped_cleanly: true,
                    fallback_count: 1,
                });
            }
        }
        #[cfg(windows)]
        let _ = wine_available;
        return None;
    }

    if let Err(err) = parse_bink1_header(&buf[..n]) {
        return Some(BinkFallbackTelemetry {
            movie_label: label,
            reason: BinkFallbackReason::InvalidHeader,
            detail: err.to_string(),
            is_bink2: false,
            skipped_cleanly: true,
            fallback_count: 1,
        });
    }
    let has_ffmpeg = ffmpeg_available.unwrap_or_else(|| find_ffmpeg_executable().is_some());
    if !has_ffmpeg {
        return Some(BinkFallbackTelemetry {
            movie_label: label,
            reason: BinkFallbackReason::FfmpegUnavailable,
            detail: "ffmpeg decoder unavailable for Bink 1 movie".to_string(),
            is_bink2: false,
            skipped_cleanly: true,
            fallback_count: 1,
        });
    }
    None
}

/// Parses a 36-byte (or 44-byte) Bink 1 (`BIK*`) header in pure Rust with strict bounds
/// (`1..=4096` width/height, `frame_count >= 1`, `fps` clamped `1..=120`).
pub fn parse_bink1_header(bytes: &[u8]) -> Result<Bink1Header, BinkOpenError> {
    if bytes.len() < BINK1_HEADER_MIN_BYTES {
        return Err(BinkOpenError::InvalidHeader(format!(
            "header too short ({} < {} bytes)",
            bytes.len(),
            BINK1_HEADER_MIN_BYTES
        )));
    }
    let fourcc = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if &fourcc[0..3] == b"KB2" {
        return Err(BinkOpenError::UnsupportedBink2 {
            fourcc,
            path: PathBuf::new(),
        });
    }
    if &fourcc[0..3] != b"BIK" || !fourcc[3].is_ascii_alphanumeric() {
        return Err(BinkOpenError::InvalidHeader(format!(
            "unrecognized magic {:?}",
            fourcc
        )));
    }

    let frame_count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let width = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let height = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let fps_num = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]);
    let fps_den = u32::from_le_bytes([bytes[32], bytes[33], bytes[34], bytes[35]]);
    let audio_tracks = if bytes.len() >= 44 {
        Some(u32::from_le_bytes([
            bytes[40], bytes[41], bytes[42], bytes[43],
        ]))
    } else {
        None
    };

    validate_bink_dims_and_fps(fourcc, width, height, frame_count, fps_num, fps_den, audio_tracks)
}

/// Reads and parses the Bink 1 (`BIK*`) header from the first 44 bytes of `path`.
pub fn read_bink1_header(path: &Path) -> Result<Bink1Header, BinkOpenError> {
    let mut file = File::open(path)
        .map_err(|e| BinkOpenError::Io(format!("{}: {e}", path.display())))?;
    let mut buf = [0u8; 44];
    let n = file
        .read(&mut buf)
        .map_err(|e| BinkOpenError::Io(format!("{}: {e}", path.display())))?;
    match parse_bink1_header(&buf[..n]) {
        Err(BinkOpenError::UnsupportedBink2 { fourcc, .. }) => {
            Err(BinkOpenError::UnsupportedBink2 {
                fourcc,
                path: path.to_path_buf(),
            })
        }
        other => other,
    }
}

/// Parses a 36-byte (or 44-byte) Bink 2 (`KB2*`) header in pure Rust with strict safety bounds
/// (`1..=4096` width/height, `frame_count >= 1`, finite FPS clamped to `[1.0, 120.0]`).
pub fn parse_bink2_header(bytes: &[u8]) -> Result<Bink1Header, BinkOpenError> {
    if bytes.len() < BINK1_HEADER_MIN_BYTES {
        return Err(BinkOpenError::InvalidHeader(format!(
            "Bink 2 header too short ({} < {} bytes)",
            bytes.len(),
            BINK1_HEADER_MIN_BYTES
        )));
    }
    let fourcc = [bytes[0], bytes[1], bytes[2], bytes[3]];
    if &fourcc[0..3] != b"KB2" || !fourcc[3].is_ascii_alphanumeric() {
        return Err(BinkOpenError::InvalidHeader(format!(
            "unrecognized Bink 2 magic {:?}",
            fourcc
        )));
    }

    let frame_count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let width = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let height = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let fps_num = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]);
    let fps_den = u32::from_le_bytes([bytes[32], bytes[33], bytes[34], bytes[35]]);

    validate_bink_dims_and_fps(fourcc, width, height, frame_count, fps_num, fps_den, {
        if bytes.len() >= 44 {
            Some(u32::from_le_bytes([
                bytes[40], bytes[41], bytes[42], bytes[43],
            ]))
        } else {
            None
        }
    })
}

/// Reads and parses a Bink 2 (`KB2*`) header from the first 44 bytes of `path`.
pub fn read_bink2_header(path: &Path) -> Result<Bink1Header, BinkOpenError> {
    let mut file = File::open(path)
        .map_err(|e| BinkOpenError::Io(format!("{}: {e}", path.display())))?;
    let mut buf = [0u8; 44];
    let n = file
        .read(&mut buf)
        .map_err(|e| BinkOpenError::Io(format!("{}: {e}", path.display())))?;
    parse_bink2_header(&buf[..n])
}

/// Returns `true` when `path` exists and begins with a valid Bink 2 (`KB2*`) header.
pub fn is_bink2_file(path: &Path) -> bool {
    read_bink2_header(path).is_ok()
}

/// Strictly parses and validates the 28-byte little-endian `OWB2` wire header emitted by
/// `ow-bink2-bridge.exe` (`magic = "OWB2"`, `version = 1`, `width`, `height`, `frame_count`,
/// `fps_num`, `fps_den`).
pub fn parse_owb2_stream_header(bytes: &[u8]) -> Result<Bink1Header, BinkOpenError> {
    if bytes.len() != OWB2_HEADER_BYTES {
        return Err(BinkOpenError::InvalidHeader(format!(
            "OWB2 header length {} != {}",
            bytes.len(),
            OWB2_HEADER_BYTES
        )));
    }
    if bytes[0..4] != OWB2_HEADER_MAGIC {
        return Err(BinkOpenError::InvalidHeader(format!(
            "unexpected OWB2 magic {:?}",
            &bytes[0..4]
        )));
    }
    let version = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    if version != OWB2_PROTOCOL_VERSION {
        return Err(BinkOpenError::InvalidHeader(format!(
            "unsupported OWB2 protocol version {version} (expected {OWB2_PROTOCOL_VERSION})"
        )));
    }
    let width = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let height = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
    let frame_count = u32::from_le_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let fps_num = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let fps_den = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);

    validate_bink_dims_and_fps(OWB2_HEADER_MAGIC, width, height, frame_count, fps_num, fps_den, None)
}

fn validate_bink_dims_and_fps(
    fourcc: [u8; 4],
    width: u32,
    height: u32,
    frame_count: u32,
    fps_num: u32,
    fps_den: u32,
    audio_tracks: Option<u32>,
) -> Result<Bink1Header, BinkOpenError> {
    if width == 0 || height == 0 || width > MAX_BINK_DIM || height > MAX_BINK_DIM {
        return Err(BinkOpenError::InvalidHeader(format!(
            "dimensions {width}x{height} out of bounds (1..={MAX_BINK_DIM})"
        )));
    }
    if (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
        .is_none()
    {
        return Err(BinkOpenError::InvalidHeader(format!(
            "dimensions {width}x{height} overflow RGBA frame buffer"
        )));
    }
    if frame_count == 0 {
        return Err(BinkOpenError::InvalidHeader("frame_count is 0".into()));
    }
    if fps_num == 0 || fps_den == 0 {
        return Err(BinkOpenError::InvalidHeader(format!(
            "invalid fps ratio {fps_num}/{fps_den}"
        )));
    }
    let raw_fps = f64::from(fps_num) / f64::from(fps_den);
    if !raw_fps.is_finite() || raw_fps <= 0.0 {
        return Err(BinkOpenError::InvalidHeader(format!(
            "non-finite fps {fps_num}/{fps_den}"
        )));
    }
    let fps = raw_fps.clamp(MIN_BINK_FPS, MAX_BINK_FPS);
    Ok(Bink1Header {
        fourcc,
        width,
        height,
        frame_count,
        fps_num,
        fps_den,
        fps,
        audio_tracks,
    })
}

/// Returns `true` when `path` exists and begins with a valid Bink 1 (`BIK*`) header.
pub fn is_bink1_file(path: &Path) -> bool {
    read_bink1_header(path).is_ok()
}

fn is_disabled_env_value(trimmed: &str) -> bool {
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("none")
        || trimmed == "0"
        || trimmed.eq_ignore_ascii_case("off")
}

/// Discovers the standalone 32-bit Bink 2 runtime bridge (`ow-bink2-bridge.exe`).
///
/// Search order:
/// 1. `OPENWILLOW_BINK2_BRIDGE` (`"none"`, `"0"`, or `"off"` disables cleanly).
/// 2. Sibling `ow-bink2-bridge.exe` next to `std::env::current_exe()`.
/// 3. `<workspace/cwd>/local/bin/ow-bink2-bridge.exe` (walking up parent ancestors so `cargo test`
///    running inside `crates/ow-host` finds `<repo>/local/bin/ow-bink2-bridge.exe`).
/// 4. `tools/bink2_bridge/target/i686-pc-windows-msvc/release/ow-bink2-bridge.exe`.
pub fn resolve_bink2_bridge_exe() -> Option<PathBuf> {
    let env_val = std::env::var_os(BINK2_BRIDGE_ENV_VAR);
    resolve_bink2_bridge_exe_with_override(env_val.as_deref())
}

/// Pure testable variant of [`resolve_bink2_bridge_exe`] accepting an explicit override value
/// (without mutating process-global environment variables).
pub fn resolve_bink2_bridge_exe_with_override(
    env_override: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    if let Some(override_val) = env_override {
        let s = override_val.to_string_lossy();
        let trimmed = s.trim();
        if is_disabled_env_value(trimmed) {
            return None;
        }
        let path = PathBuf::from(trimmed);
        if path.is_file() {
            return Some(path);
        }
        return find_on_path(trimmed);
    }

    const BRIDGE_NAME: &str = "ow-bink2-bridge.exe";
    const LOCAL_REL: &str = "local/bin/ow-bink2-bridge.exe";
    const TARGET_REL: &str =
        "tools/bink2_bridge/target/i686-pc-windows-msvc/release/ow-bink2-bridge.exe";

    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(BRIDGE_NAME);
        if sibling.is_file() {
            return Some(sibling);
        }
    }

    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(cwd) = std::env::current_dir() {
        for ancestor in cwd.ancestors().take(5) {
            roots.push(ancestor.to_path_buf());
        }
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for ancestor in dir.ancestors().take(6) {
            let p = ancestor.to_path_buf();
            if !roots.contains(&p) {
                roots.push(p);
            }
        }
    }

    for rel in [LOCAL_REL, TARGET_REL] {
        for root in &roots {
            let candidate = rel.split('/').fold(root.clone(), |acc, seg| acc.join(seg));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Discovers `wine` for running the 32-bit Windows bridge on non-Windows hosts
/// (`OPENWILLOW_WINE` override or `PATH`; `"none"` / `"0"` / `"off"` disables cleanly).
pub fn resolve_wine_executable() -> Option<PathBuf> {
    if let Some(override_val) = std::env::var_os(WINE_ENV_VAR) {
        let s = override_val.to_string_lossy();
        let trimmed = s.trim();
        if is_disabled_env_value(trimmed) {
            return None;
        }
        let path = PathBuf::from(trimmed);
        if path.is_file() {
            return Some(path);
        }
        return find_on_path(trimmed);
    }
    find_on_path("wine")
}

/// Locates the player's own installed `<BL2>/Binaries/Win32/bink2w32.dll` relative to `movie_path`
/// by walking up from `movie_path`'s directory (e.g. `<BL2>/WillowGame/Movies/<movie>.bik` or
/// `<BL2>/DLC/<dlc>/.../Movies/<movie>.bik`) using case-insensitive `ow_core::install::resolve`.
///
/// Never searches outside `movie_path`'s own install tree so synthetic temp directories without an
/// installed `bink2w32.dll` cleanly return `None`.
pub fn resolve_installed_bink2_dll(movie_path: &Path) -> Option<PathBuf> {
    let start = if movie_path.is_dir() {
        movie_path
    } else {
        movie_path.parent()?
    };
    for ancestor in start.ancestors().take(7) {
        for rel in [
            "Binaries/Win32/bink2w32.dll",
            "steamassets/Binaries/Win32/bink2w32.dll",
        ] {
            if let Ok(Some(dll)) = install::resolve(ancestor, rel)
                && dll.is_file()
            {
                return Some(dll);
            }
        }
    }
    None
}

/// Discovers an external `ffmpeg` executable via `OPENWILLOW_FFMPEG` (override) or `PATH`.
///
/// Setting `OPENWILLOW_FFMPEG` to `"none"`, `"0"`, `"off"`, or a nonexistent path cleanly reports
/// `None` so callers degrade gracefully without launching a subprocess.
pub fn find_ffmpeg_executable() -> Option<PathBuf> {
    if let Some(override_val) = std::env::var_os(FFMPEG_ENV_VAR) {
        let s = override_val.to_string_lossy();
        let trimmed = s.trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case("none")
            || trimmed == "0"
            || trimmed.eq_ignore_ascii_case("off")
        {
            return None;
        }
        let path = PathBuf::from(trimmed);
        if path.is_file() {
            return Some(path);
        }
        return find_on_path(trimmed);
    }

    #[cfg(windows)]
    const NAMES: [&str; 2] = ["ffmpeg.exe", "ffmpeg"];
    #[cfg(not(windows))]
    const NAMES: [&str; 1] = ["ffmpeg"];

    for name in NAMES {
        if let Some(found) = find_on_path(name) {
            return Some(found);
        }
    }
    None
}

fn find_on_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn strip_ascii_suffix_ignore_case<'a>(s: &'a str, suffix: &[u8]) -> Option<&'a str> {
    let bytes = s.as_bytes();
    if bytes.len() > suffix.len()
        && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
    {
        Some(&s[..bytes.len() - suffix.len()])
    } else {
        None
    }
}

fn sanitize_movie_leaf(stem_or_name: &str) -> Option<&str> {
    let trimmed = stem_or_name.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.contains(':')
        || trimmed.chars().any(char::is_control)
    {
        return None;
    }
    let mut leaf = "";
    for seg in trimmed.split(['/', '\\']) {
        let s = seg.trim();
        if s.is_empty() || s == "." || s == ".." {
            return None;
        }
        leaf = s;
    }
    if leaf.is_empty() || leaf.starts_with('.') || leaf.contains("..") {
        return None;
    }
    Some(leaf)
}

/// Resolves a Borderlands 2 movie stem (e.g. `"2K_logo"`, `"Gearbox_logo"`, `"NVidia"`,
/// `"Loading"`, `"Attract"`, `"MegaIntro"`, `"Ep10_AngelEvent"`, or `"VO_*_echo_Angel"`) inside
/// `<install_root>/WillowGame/Movies/`, **strictly preferring Bink 1 (`BIK*`) `.bik` over
/// `*_4K.bik`**.
///
/// If `<stem>.bik` is absent, falls back to `<stem>_4K.bik` ONLY if that file is also Bink 1
/// (`BIK*`); Bink 2 (`KB2*`) files are never returned. Rejects path traversal (`..`, `.`, leading
/// slashes, drive colons, and control characters) cleanly.
pub fn resolve_bink1_movie(install_root_or_movies: &Path, stem_or_name: &str) -> Option<PathBuf> {
    let movies_dir = resolve_movies_dir(install_root_or_movies)?;
    let leaf = sanitize_movie_leaf(stem_or_name)?;
    let no_ext = strip_ascii_suffix_ignore_case(leaf, b".bik").unwrap_or(leaf);
    let base_stem = strip_ascii_suffix_ignore_case(no_ext, b"_4k").unwrap_or(no_ext);
    if base_stem.is_empty() || base_stem.starts_with('.') || base_stem.contains("..") {
        return None;
    }

    let candidates = [
        format!("{base_stem}.bik"),
        format!("{no_ext}.bik"),
        format!("{base_stem}_4K.bik"),
    ];
    for candidate in candidates {
        if let Ok(Some(path)) = install::resolve_child(&movies_dir, &candidate)
            && path.is_file()
            && is_bink1_file(&path)
        {
            return Some(path);
        }
    }
    None
}

/// Resolves a Borderlands 2 movie stem inside `<install_root>/WillowGame/Movies/` (or DLC movie
/// directories), accepting either Bink 1 (`BIK*`) or Bink 2 (`KB2*`, e.g. `VO_*_echo_Angel.bik`
/// or `*_4K.bik`). Prefers exact/base stem over `_4K` fallback unless `_4K` was explicitly named.
/// Rejects path traversal (`..`, `.`, leading slashes, drive colons, and control characters) cleanly.
pub fn resolve_bink_movie(install_root_or_movies: &Path, stem_or_name: &str) -> Option<PathBuf> {
    let leaf = sanitize_movie_leaf(stem_or_name)?;
    let no_ext = strip_ascii_suffix_ignore_case(leaf, b".bik").unwrap_or(leaf);
    let base_stem = strip_ascii_suffix_ignore_case(no_ext, b"_4k").unwrap_or(no_ext);
    if base_stem.is_empty() || base_stem.starts_with('.') || base_stem.contains("..") {
        return None;
    }
    let explicit_4k = no_ext.len() != base_stem.len();
    let candidates = if explicit_4k {
        [
            format!("{no_ext}.bik"),
            format!("{base_stem}.bik"),
            format!("{base_stem}_4K.bik"),
        ]
    } else {
        [
            format!("{base_stem}.bik"),
            format!("{no_ext}.bik"),
            format!("{base_stem}_4K.bik"),
        ]
    };

    let mut dirs = Vec::new();
    if let Some(primary) = resolve_movies_dir(install_root_or_movies) {
        dirs.push(primary);
    }
    for dir in resolve_all_movies_dirs(install_root_or_movies) {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    for movies_dir in dirs {
        for candidate in &candidates {
            if let Ok(Some(path)) = install::resolve_child(&movies_dir, candidate)
                && path.is_file()
                && (is_bink1_file(&path) || is_bink2_file(&path))
            {
                return Some(path);
            }
        }
    }
    None
}

/// Playback configuration for [`BinkVideoPlayer`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BinkVideoOptions {
    /// Loop continuously (`-stream_loop -1`, e.g. for `Loading.bik`).
    pub looping: bool,
    /// Enable parallel stereo audio decoding through `cpal` when an output device is present.
    pub enable_audio: bool,
    /// Linear audio playback volume (`0.0..=1.0`, default `1.0`).
    pub volume: f32,
    /// Initial seek offset in seconds (`>= 0.0`).
    pub start_sec: f64,
}

impl Default for BinkVideoOptions {
    fn default() -> Self {
        Self {
            looping: false,
            enable_audio: true,
            volume: 1.0,
            start_sec: 0.0,
        }
    }
}

impl BinkVideoOptions {
    /// One-shot playback with audio enabled (default for startup logos and cutscenes).
    pub const fn oneshot_with_audio() -> Self {
        Self {
            looping: false,
            enable_audio: true,
            volume: 1.0,
            start_sec: 0.0,
        }
    }

    /// Silent looping playback (default for `Loading.bik` and screen-space holograms).
    pub const fn looping_silent() -> Self {
        Self {
            looping: true,
            enable_audio: false,
            volume: 0.0,
            start_sec: 0.0,
        }
    }

    /// One-shot silent playback (useful for headless tests and muted streams).
    pub const fn oneshot_silent() -> Self {
        Self {
            looping: false,
            enable_audio: false,
            volume: 0.0,
            start_sec: 0.0,
        }
    }
}

/// One decoded RGBA8 video frame (`width * height * 4` bytes, top-to-bottom sRGB).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BinkFrame {
    pub width: u32,
    pub height: u32,
    pub frame_index: u64,
    pub rgba: Vec<u8>,
}

struct VideoRing {
    frames: VecDeque<BinkFrame>,
    free_buffers: Vec<Vec<u8>>,
    capacity: usize,
    eof: bool,
    stop: bool,
    failed: bool,
}

impl VideoRing {
    fn new(capacity: usize) -> Self {
        let cap = capacity.clamp(1, MAX_RING_FRAMES);
        Self {
            frames: VecDeque::with_capacity(cap),
            free_buffers: Vec::with_capacity(cap),
            capacity: cap,
            eof: false,
            stop: false,
            failed: false,
        }
    }
}

struct AudioRing {
    samples: VecDeque<f32>,
    stop: bool,
    eof: bool,
}

impl AudioRing {
    fn new() -> Self {
        Self {
            samples: VecDeque::with_capacity(MAX_AUDIO_RING_SAMPLES),
            stop: false,
            eof: false,
        }
    }
}

struct BinkAudioHandle {
    ring: Arc<(Mutex<AudioRing>, Condvar)>,
    child: Arc<Mutex<Option<Child>>>,
    reader: Option<JoinHandle<()>>,
    stream: Option<Stream>,
    stopped: Arc<AtomicBool>,
}

impl BinkAudioHandle {
    fn start(
        ffmpeg: &Path,
        bik_path: &Path,
        looping: bool,
        start_sec: f64,
        volume: f32,
    ) -> Option<Self> {
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let default_cfg = device.default_output_config().ok()?;
        let out_rate = default_cfg.sample_rate();
        let out_channels = usize::from(default_cfg.channels());
        if out_rate == 0 || out_channels == 0 {
            return None;
        }
        let sample_format = default_cfg.sample_format();
        let stream_config: StreamConfig = default_cfg.into();

        let mut cmd = Command::new(ffmpeg);
        configure_child_command(&mut cmd);
        cmd.arg("-hide_banner").arg("-loglevel").arg("error");
        if looping {
            cmd.arg("-stream_loop").arg("-1");
        }
        cmd.arg("-i").arg(bik_path);
        if start_sec.is_finite() && start_sec > 0.001 {
            cmd.arg("-ss")
                .arg(ow_core::fmt::fmt_f(start_sec.min(MAX_SEEK_SEC), 3));
        }
        cmd.args([
            "-vn",
            "-f",
            "f32le",
            "-ac",
            "2",
            "-ar",
            &AUDIO_DECODE_SAMPLE_RATE.to_string(),
            "-",
        ]);
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        let mut child = cmd.spawn().ok()?;
        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        };

        let ring = Arc::new((Mutex::new(AudioRing::new()), Condvar::new()));
        let child_slot = Arc::new(Mutex::new(Some(child)));
        let stopped = Arc::new(AtomicBool::new(false));
        let vol = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            1.0
        };

        let reader_ring = Arc::clone(&ring);
        let reader_child = Arc::clone(&child_slot);
        let reader_stopped = Arc::clone(&stopped);
        let Ok(reader) = thread::Builder::new()
            .name("ow-bink-audio".to_string())
            .spawn(move || {
                audio_reader_loop(stdout, reader_ring, reader_child, reader_stopped);
            })
        else {
            stopped.store(true, Ordering::Release);
            kill_and_reap_child(&child_slot);
            return None;
        };

        let cb_ring = Arc::clone(&ring);
        let cb_stopped = Arc::clone(&stopped);
        let Some(stream) = build_cpal_audio_stream(
            &device,
            stream_config,
            sample_format,
            out_rate,
            out_channels,
            vol,
            cb_ring,
            cb_stopped,
        ) else {
            let mut handle = Self {
                ring,
                child: child_slot,
                reader: Some(reader),
                stream: None,
                stopped,
            };
            handle.stop();
            return None;
        };
        if stream.play().is_err() {
            let mut handle = Self {
                ring,
                child: child_slot,
                reader: Some(reader),
                stream: Some(stream),
                stopped,
            };
            handle.stop();
            return None;
        }

        Some(Self {
            ring,
            child: child_slot,
            reader: Some(reader),
            stream: Some(stream),
            stopped,
        })
    }

    fn stop(&mut self) {
        self.stopped.store(true, Ordering::Release);
        // Drop the cpal output stream first so audio silences immediately.
        self.stream = None;
        {
            let (lock, cvar) = &*self.ring;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.stop = true;
            guard.samples.clear();
            cvar.notify_all();
        }
        kill_and_reap_child(&self.child);
        if let Some(handle) = self.reader.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BinkAudioHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn audio_reader_loop(
    mut stdout: std::process::ChildStdout,
    ring: Arc<(Mutex<AudioRing>, Condvar)>,
    child_slot: Arc<Mutex<Option<Child>>>,
    stopped: Arc<AtomicBool>,
) {
    let mut byte_buf = [0u8; 4096];
    let mut leftover = [0u8; 4];
    let mut leftover_len = 0usize;

    loop {
        if stopped.load(Ordering::Acquire) {
            break;
        }
        let n = match stdout.read(&mut byte_buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        if stopped.load(Ordering::Acquire) {
            break;
        }

        let mut samples_chunk = Vec::with_capacity((leftover_len + n) / 4);
        let mut idx = 0usize;
        if leftover_len > 0 {
            let need = 4 - leftover_len;
            if n < need {
                leftover[leftover_len..leftover_len + n].copy_from_slice(&byte_buf[..n]);
                leftover_len += n;
                continue;
            }
            leftover[leftover_len..4].copy_from_slice(&byte_buf[..need]);
            let s = f32::from_le_bytes(leftover);
            samples_chunk.push(if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 });
            leftover_len = 0;
            idx = need;
        }
        while idx + 4 <= n {
            let s = f32::from_le_bytes([
                byte_buf[idx],
                byte_buf[idx + 1],
                byte_buf[idx + 2],
                byte_buf[idx + 3],
            ]);
            samples_chunk.push(if s.is_finite() { s.clamp(-1.0, 1.0) } else { 0.0 });
            idx += 4;
        }
        if idx < n {
            leftover_len = n - idx;
            leftover[..leftover_len].copy_from_slice(&byte_buf[idx..n]);
        }

        let (lock, cvar) = &*ring;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        while !guard.stop && guard.samples.len() >= MAX_AUDIO_RING_SAMPLES {
            guard = match cvar.wait(guard) {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
        }
        if guard.stop {
            break;
        }
        guard.samples.extend(samples_chunk);
    }

    drop(stdout);
    {
        let (lock, cvar) = &*ring;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.eof = true;
        cvar.notify_all();
    }
    if stopped.load(Ordering::Acquire) {
        kill_and_reap_child(&child_slot);
    } else {
        reap_child_if_present(&child_slot);
    }
}

#[allow(clippy::too_many_arguments)]
fn build_cpal_audio_stream(
    device: &cpal::Device,
    config: StreamConfig,
    sample_format: SampleFormat,
    out_rate: u32,
    out_channels: usize,
    volume: f32,
    ring: Arc<(Mutex<AudioRing>, Condvar)>,
    stopped: Arc<AtomicBool>,
) -> Option<Stream> {
    let step = f64::from(AUDIO_DECODE_SAMPLE_RATE) / f64::from(out_rate.max(1));
    let mut frac_pos = 0.0_f64;
    let mut prev_l = 0.0_f32;
    let mut prev_r = 0.0_f32;
    let mut cur_l = 0.0_f32;
    let mut cur_r = 0.0_f32;
    let mut primed = false;

    let mut next_stereo_frame = move || -> (f32, f32) {
        if stopped.load(Ordering::Acquire) {
            return (0.0, 0.0);
        }
        let (lock, cvar) = &*ring;
        let Ok(mut guard) = lock.try_lock() else {
            return (0.0, 0.0);
        };
        if !primed {
            if guard.samples.len() >= 4 {
                prev_l = guard.samples.pop_front().unwrap_or(0.0);
                prev_r = guard.samples.pop_front().unwrap_or(0.0);
                cur_l = guard.samples.pop_front().unwrap_or(0.0);
                cur_r = guard.samples.pop_front().unwrap_or(0.0);
                primed = true;
            } else {
                return (0.0, 0.0);
            }
        }
        while frac_pos >= 1.0 {
            prev_l = cur_l;
            prev_r = cur_r;
            if guard.samples.len() >= 2 {
                cur_l = guard.samples.pop_front().unwrap_or(0.0);
                cur_r = guard.samples.pop_front().unwrap_or(0.0);
            } else {
                cur_l = 0.0;
                cur_r = 0.0;
            }
            frac_pos -= 1.0;
        }
        let t = frac_pos as f32;
        let l = (prev_l + (cur_l - prev_l) * t) * volume;
        let r = (prev_r + (cur_r - prev_r) * t) * volume;
        frac_pos += step;
        if guard.samples.len() < MAX_AUDIO_RING_SAMPLES / 2 {
            cvar.notify_one();
        }
        (l.clamp(-1.0, 1.0), r.clamp(-1.0, 1.0))
    };

    let err_fn = |_err| {};
    match sample_format {
        SampleFormat::F32 => device
            .build_output_stream(
                config,
                move |data: &mut [f32], _| {
                    for frame in data.chunks_exact_mut(out_channels) {
                        let (l, r) = next_stereo_frame();
                        if out_channels == 1 {
                            frame[0] = (l + r) * 0.5;
                        } else {
                            frame[0] = l;
                            frame[1] = r;
                            for extra in &mut frame[2..] {
                                *extra = 0.0;
                            }
                        }
                    }
                },
                err_fn,
                None,
            )
            .ok(),
        SampleFormat::I16 => device
            .build_output_stream(
                config,
                move |data: &mut [i16], _| {
                    for frame in data.chunks_exact_mut(out_channels) {
                        let (l, r) = next_stereo_frame();
                        if out_channels == 1 {
                            frame[0] = (((l + r) * 0.5) * 32767.0) as i16;
                        } else {
                            frame[0] = (l * 32767.0) as i16;
                            frame[1] = (r * 32767.0) as i16;
                            for extra in &mut frame[2..] {
                                *extra = 0;
                            }
                        }
                    }
                },
                err_fn,
                None,
            )
            .ok(),
        SampleFormat::U16 => device
            .build_output_stream(
                config,
                move |data: &mut [u16], _| {
                    for frame in data.chunks_exact_mut(out_channels) {
                        let (l, r) = next_stereo_frame();
                        let to_u16 = |v: f32| -> u16 {
                            (((v.clamp(-1.0, 1.0) * 0.5) + 0.5) * 65535.0) as u16
                        };
                        if out_channels == 1 {
                            frame[0] = to_u16((l + r) * 0.5);
                        } else {
                            frame[0] = to_u16(l);
                            frame[1] = to_u16(r);
                            for extra in &mut frame[2..] {
                                *extra = 32768;
                            }
                        }
                    }
                },
                err_fn,
                None,
            )
            .ok(),
        _ => None,
    }
}

fn configure_child_command(cmd: &mut Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(WIN_CREATE_NO_WINDOW);
    }
    #[cfg(not(windows))]
    {
        let _ = cmd;
    }
}

/// Strictly kills and reaps ONLY the exact `Child` process stored in `slot` (`AGENTS.md` Rule 10).
fn kill_and_reap_child(slot: &Arc<Mutex<Option<Child>>>) {
    let mut guard = match slot.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(mut child) = guard.take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn reap_child_if_present(slot: &Arc<Mutex<Option<Child>>>) {
    let mut guard = match slot.lock() {
        Ok(g) => g,
        Err(poisoned) => poisoned.into_inner(),
    };
    if let Some(mut child) = guard.take() {
        let _ = child.wait();
    }
}

fn video_reader_loop(
    mut stdout: std::process::ChildStdout,
    header: Bink1Header,
    frame_bytes: usize,
    ring: Arc<(Mutex<VideoRing>, Condvar)>,
    child_slot: Arc<Mutex<Option<Child>>>,
    stopped: Arc<AtomicBool>,
) {
    let mut frame_index: u64 = 0;

    loop {
        if stopped.load(Ordering::Acquire) {
            break;
        }

        // Wait for space in the bounded ring buffer (backpressure keeps RAM tiny) and recycle an
        // existing frame buffer when available.
        let mut buf = {
            let (lock, cvar) = &*ring;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            while !guard.stop && guard.frames.len() >= guard.capacity {
                guard = match cvar.wait(guard) {
                    Ok(g) => g,
                    Err(poisoned) => poisoned.into_inner(),
                };
            }
            if guard.stop {
                break;
            }
            match guard.free_buffers.pop() {
                Some(mut recycled) if recycled.len() == frame_bytes => {
                    recycled.resize(frame_bytes, 0);
                    recycled
                }
                _ => vec![0u8; frame_bytes],
            }
        };

        if let Err(err) = stdout.read_exact(&mut buf) {
            let (lock, cvar) = &*ring;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.eof = true;
            if err.kind() != std::io::ErrorKind::UnexpectedEof && frame_index == 0 {
                guard.failed = true;
            }
            cvar.notify_all();
            break;
        }

        let frame = BinkFrame {
            width: header.width,
            height: header.height,
            frame_index,
            rgba: buf,
        };
        frame_index = frame_index.saturating_add(1);

        let (lock, cvar) = &*ring;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if guard.stop {
            break;
        }
        guard.frames.push_back(frame);
        cvar.notify_all();
    }

    drop(stdout);
    {
        let (lock, cvar) = &*ring;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        guard.eof = true;
        cvar.notify_all();
    }
    if stopped.load(Ordering::Acquire) {
        kill_and_reap_child(&child_slot);
    } else {
        reap_child_if_present(&child_slot);
    }
}

#[derive(Debug, Clone)]
enum BinkBackend {
    Ffmpeg {
        ffmpeg_path: PathBuf,
    },
    Bink2Bridge {
        bridge_exe: PathBuf,
        dll_path: PathBuf,
        #[cfg_attr(windows, allow(dead_code))]
        wine_exe: Option<PathBuf>,
    },
    /// Synthetic / custom `OWB2` subprocess emitter (used by integration tests to validate the
    /// exact binary wire protocol, ring buffer, startup timeout, and process-safety `Child`
    /// cleanup without requiring a local Borderlands 2 installation).
    Owb2Subprocess {
        program: PathBuf,
        args: Vec<OsString>,
        header_timeout: Duration,
    },
}

/// Alias matching the streaming Bink video contract (`BinkStream::open` / `open_with_options`).
pub type BinkStream = BinkVideoPlayer;

/// Streaming Bink 1 (`BIK*` via `ffmpeg`) and Bink 2 (`KB2*` via `ow-bink2-bridge.exe` + installed
/// `bink2w32.dll`) video player powered by a bounded native-FPS ring buffer, with optional stereo
/// audio playback via `cpal` for Bink 1 streams.
pub struct BinkVideoPlayer {
    backend: BinkBackend,
    bik_path: PathBuf,
    header: Bink1Header,
    options: BinkVideoOptions,
    ring: Arc<(Mutex<VideoRing>, Condvar)>,
    video_child: Arc<Mutex<Option<Child>>>,
    video_reader: Option<JoinHandle<()>>,
    video_stopped: Arc<AtomicBool>,
    audio: Option<BinkAudioHandle>,
    current_frame: Option<BinkFrame>,
    clock_start: Option<Instant>,
    elapsed_sec: f64,
    frames_presented: u64,
    finished: bool,
    stopped_by_user: bool,
}

impl BinkVideoPlayer {
    /// Opens a Bink 1 (`BIK*`) or Bink 2 (`KB2*`) `.bik` file at `bik_path`.
    ///
    /// - For Bink 1 (`BIK*`): uses `ffmpeg` discovered on `PATH` or `OPENWILLOW_FFMPEG`, returning
    ///   `Err(BinkOpenError::Unavailable(_))` cleanly when `ffmpeg` is absent.
    /// - For Bink 2 (`KB2*`): if both `ow-bink2-bridge.exe` (`OPENWILLOW_BINK2_BRIDGE` or local
    ///   search paths) and the player's installed `<BL2>/Binaries/Win32/bink2w32.dll` exist (plus
    ///   `wine` on non-Windows), spawns the 32-bit bridge, strictly validates the 28-byte `OWB2`
    ///   wire header, and streams RGBA8 frames into the bounded ring buffer. Otherwise returns
    ///   `Err(BinkOpenError::UnsupportedBink2 { .. })` cleanly so callers degrade gracefully.
    pub fn open(bik_path: &Path, options: BinkVideoOptions) -> Result<Self, BinkOpenError> {
        let mut file = File::open(bik_path)
            .map_err(|e| BinkOpenError::Io(format!("{}: {e}", bik_path.display())))?;
        let mut buf = [0u8; 44];
        let n = file
            .read(&mut buf)
            .map_err(|e| BinkOpenError::Io(format!("{}: {e}", bik_path.display())))?;

        if n >= 4 && &buf[0..3] == b"KB2" {
            let fourcc = [buf[0], buf[1], buf[2], buf[3]];
            let header = parse_bink2_header(&buf[..n])?;
            let Some(bridge_exe) = resolve_bink2_bridge_exe() else {
                return Err(BinkOpenError::UnsupportedBink2 {
                    fourcc,
                    path: bik_path.to_path_buf(),
                });
            };
            let Some(dll_path) = resolve_installed_bink2_dll(bik_path) else {
                return Err(BinkOpenError::UnsupportedBink2 {
                    fourcc,
                    path: bik_path.to_path_buf(),
                });
            };
            #[cfg(windows)]
            let wine_exe: Option<PathBuf> = None;
            #[cfg(not(windows))]
            let wine_exe: Option<PathBuf> = match resolve_wine_executable() {
                Some(w) => Some(w),
                None => {
                    return Err(BinkOpenError::UnsupportedBink2 {
                        fourcc,
                        path: bik_path.to_path_buf(),
                    });
                }
            };
            return Self::open_with_backend(
                BinkBackend::Bink2Bridge {
                    bridge_exe,
                    dll_path,
                    wine_exe,
                },
                bik_path.to_path_buf(),
                header,
                options,
            );
        }

        let header = match parse_bink1_header(&buf[..n]) {
            Err(BinkOpenError::UnsupportedBink2 { fourcc, .. }) => {
                return Err(BinkOpenError::UnsupportedBink2 {
                    fourcc,
                    path: bik_path.to_path_buf(),
                });
            }
            other => other?,
        };
        let Some(ffmpeg_path) = find_ffmpeg_executable() else {
            return Err(BinkOpenError::Unavailable(
                "ffmpeg executable not found on PATH or OPENWILLOW_FFMPEG".into(),
            ));
        };
        Self::open_with_backend(
            BinkBackend::Ffmpeg { ffmpeg_path },
            bik_path.to_path_buf(),
            header,
            options,
        )
    }

    /// Alias for [`Self::open`] with explicit [`BinkVideoOptions`].
    pub fn open_with_options(
        bik_path: &Path,
        options: BinkVideoOptions,
    ) -> Result<Self, BinkOpenError> {
        Self::open(bik_path, options)
    }

    /// Opens a Bink 2 (`KB2*`) `.bik` file with explicit `ow-bink2-bridge.exe` and `bink2w32.dll`
    /// paths (bypassing auto-discovery; returns `Err(BinkOpenError::UnsupportedBink2 { .. })` on
    /// non-Windows when `wine` is unavailable).
    pub fn open_with_bink2_bridge(
        bik_path: &Path,
        bridge_exe: &Path,
        dll_path: &Path,
        options: BinkVideoOptions,
    ) -> Result<Self, BinkOpenError> {
        let header = read_bink2_header(bik_path)?;
        if !bridge_exe.is_file() || !dll_path.is_file() {
            return Err(BinkOpenError::UnsupportedBink2 {
                fourcc: header.fourcc,
                path: bik_path.to_path_buf(),
            });
        }
        #[cfg(windows)]
        let wine_exe: Option<PathBuf> = None;
        #[cfg(not(windows))]
        let wine_exe: Option<PathBuf> = match resolve_wine_executable() {
            Some(w) => Some(w),
            None => {
                return Err(BinkOpenError::UnsupportedBink2 {
                    fourcc: header.fourcc,
                    path: bik_path.to_path_buf(),
                });
            }
        };
        Self::open_with_backend(
            BinkBackend::Bink2Bridge {
                bridge_exe: bridge_exe.to_path_buf(),
                dll_path: dll_path.to_path_buf(),
                wine_exe,
            },
            bik_path.to_path_buf(),
            header,
            options,
        )
    }

    /// Spawns a custom subprocess speaking the 28-byte `OWB2` binary wire protocol + raw RGBA8
    /// frames on stdout. Intended for synthetic integration testing of the wire header validation,
    /// bounded ring buffer, and process-safety `Child` cleanup.
    pub fn open_owb2_subprocess(
        program: &Path,
        args: &[OsString],
        label_path: &Path,
        options: BinkVideoOptions,
    ) -> Result<Self, BinkOpenError> {
        Self::open_owb2_subprocess_with_timeout(
            program,
            args,
            label_path,
            options,
            BINK2_HEADER_READ_TIMEOUT,
        )
    }

    /// Variant of [`Self::open_owb2_subprocess`] with an explicit startup header read timeout
    /// (for deterministic timeout-and-reap testing without waiting 10 seconds).
    pub fn open_owb2_subprocess_with_timeout(
        program: &Path,
        args: &[OsString],
        label_path: &Path,
        options: BinkVideoOptions,
        header_timeout: Duration,
    ) -> Result<Self, BinkOpenError> {
        let placeholder_header = Bink1Header {
            fourcc: OWB2_HEADER_MAGIC,
            width: 1,
            height: 1,
            frame_count: 1,
            fps_num: 30,
            fps_den: 1,
            fps: 30.0,
            audio_tracks: None,
        };
        Self::open_with_backend(
            BinkBackend::Owb2Subprocess {
                program: program.to_path_buf(),
                args: args.to_vec(),
                header_timeout,
            },
            label_path.to_path_buf(),
            placeholder_header,
            options,
        )
    }

    /// Resolves `stem` inside `<install_root>/WillowGame/Movies/` (preferring Bink 1 `.bik` over
    /// `*_4K.bik`) and opens a [`BinkVideoPlayer`] if available.
    pub fn open_from_install(
        install_root_or_movies: &Path,
        stem: &str,
        options: BinkVideoOptions,
    ) -> Result<Self, BinkOpenError> {
        let Some(bik_path) = resolve_bink1_movie(install_root_or_movies, stem) else {
            return Err(BinkOpenError::Io(format!(
                "no Bink 1 (.bik) movie found for stem {:?} under {}",
                stem,
                install_root_or_movies.display()
            )));
        };
        Self::open(&bik_path, options)
    }

    /// Returns `true` when this player is streaming frames through the 32-bit Bink 2 bridge (or
    /// an `OWB2` subprocess) rather than `ffmpeg`.
    pub const fn is_bink2_bridge(&self) -> bool {
        matches!(
            self.backend,
            BinkBackend::Bink2Bridge { .. } | BinkBackend::Owb2Subprocess { .. }
        )
    }

    fn open_with_backend(
        backend: BinkBackend,
        bik_path: PathBuf,
        header: Bink1Header,
        options: BinkVideoOptions,
    ) -> Result<Self, BinkOpenError> {
        let initial_cap = header
            .frame_byte_len()
            .map(effective_ring_capacity)
            .unwrap_or(MAX_RING_FRAMES);
        let mut player = Self {
            backend,
            bik_path,
            header,
            options,
            ring: Arc::new((Mutex::new(VideoRing::new(initial_cap)), Condvar::new())),
            video_child: Arc::new(Mutex::new(None)),
            video_reader: None,
            video_stopped: Arc::new(AtomicBool::new(false)),
            audio: None,
            current_frame: None,
            clock_start: None,
            elapsed_sec: 0.0,
            frames_presented: 0,
            finished: false,
            stopped_by_user: false,
        };
        player.start_subprocesses(options.start_sec)?;
        Ok(player)
    }

    fn start_subprocesses(&mut self, start_sec: f64) -> Result<(), BinkOpenError> {
        let (mut child, mut stdout, ffmpeg_for_audio) = match &self.backend {
            BinkBackend::Ffmpeg { ffmpeg_path } => {
                let mut cmd = Command::new(ffmpeg_path);
                configure_child_command(&mut cmd);
                cmd.arg("-hide_banner").arg("-loglevel").arg("error");
                if self.options.looping {
                    cmd.arg("-stream_loop").arg("-1");
                }
                cmd.arg("-i").arg(&self.bik_path);
                if start_sec.is_finite() && start_sec > 0.001 {
                    cmd.arg("-ss")
                        .arg(ow_core::fmt::fmt_f(start_sec.min(MAX_SEEK_SEC), 3));
                }
                cmd.args(["-an", "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());

                let mut child = cmd.spawn().map_err(|e| {
                    BinkOpenError::SpawnFailed(format!("{}: {e}", ffmpeg_path.display()))
                })?;
                let Some(stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(BinkOpenError::SpawnFailed(
                        "ffmpeg stdout pipe unavailable".into(),
                    ));
                };
                (child, stdout, Some(ffmpeg_path.clone()))
            }
            BinkBackend::Bink2Bridge {
                bridge_exe,
                dll_path,
                wine_exe,
            } => {
                let mut cmd = match wine_exe {
                    Some(wine) => {
                        let mut c = Command::new(wine);
                        c.arg(bridge_exe);
                        c
                    }
                    None => Command::new(bridge_exe),
                };
                configure_child_command(&mut cmd);
                cmd.arg("--dll")
                    .arg(dll_path)
                    .arg("--movie")
                    .arg(&self.bik_path);
                if self.options.looping {
                    cmd.arg("--loop");
                }
                if start_sec.is_finite() && start_sec > 0.001 {
                    let clamped_start = start_sec.min(MAX_SEEK_SEC);
                    let start_frame = ((clamped_start * self.header.fps).floor().max(0.0) as u32)
                        .saturating_add(1)
                        .clamp(1, self.header.frame_count.max(1));
                    if start_frame > 1 {
                        cmd.arg("--start-frame").arg(start_frame.to_string());
                    }
                }
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());

                let mut child = cmd.spawn().map_err(|e| {
                    BinkOpenError::SpawnFailed(format!("{}: {e}", bridge_exe.display()))
                })?;
                let Some(stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(BinkOpenError::SpawnFailed(
                        "bink2 bridge stdout pipe unavailable".into(),
                    ));
                };
                (child, stdout, None)
            }
            BinkBackend::Owb2Subprocess { program, args, .. } => {
                let mut cmd = Command::new(program);
                configure_child_command(&mut cmd);
                cmd.args(args);
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null());

                let mut child = cmd.spawn().map_err(|e| {
                    BinkOpenError::SpawnFailed(format!("{}: {e}", program.display()))
                })?;
                let Some(stdout) = child.stdout.take() else {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(BinkOpenError::SpawnFailed(
                        "OWB2 subprocess stdout pipe unavailable".into(),
                    ));
                };
                (child, stdout, None)
            }
        };

        if self.is_bink2_bridge() {
            let header_timeout = match &self.backend {
                BinkBackend::Owb2Subprocess { header_timeout, .. } => *header_timeout,
                _ => BINK2_HEADER_READ_TIMEOUT,
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let hdr_thread = thread::Builder::new()
                .name("ow-bink2-hdr".to_string())
                .spawn(move || {
                    let mut hdr_buf = [0u8; OWB2_HEADER_BYTES];
                    let res = stdout.read_exact(&mut hdr_buf).map(|()| (hdr_buf, stdout));
                    let _ = tx.send(res);
                })
                .map_err(|e| {
                    let _ = child.kill();
                    let _ = child.wait();
                    BinkOpenError::SpawnFailed(format!(
                        "failed to spawn OWB2 header reader thread: {e}"
                    ))
                })?;

            let (hdr_buf, next_stdout) = match rx.recv_timeout(header_timeout) {
                Ok(Ok(pair)) => {
                    let _ = hdr_thread.join();
                    pair
                }
                Ok(Err(e)) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = hdr_thread.join();
                    return Err(BinkOpenError::InvalidHeader(format!(
                        "failed to read {OWB2_HEADER_BYTES}-byte OWB2 stream header: {e}"
                    )));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    // Kill & reap our exact tracked Child first so its stdout pipe closes and
                    // unblocks the helper thread promptly; avoid hanging indefinitely if an
                    // external grandchild inherited stdout.
                    let _ = child.kill();
                    let _ = child.wait();
                    if rx.recv_timeout(Duration::from_millis(500)).is_ok() {
                        let _ = hdr_thread.join();
                    }
                    return Err(BinkOpenError::SpawnFailed(format!(
                        "timed out after {} ms waiting for {OWB2_HEADER_BYTES}-byte OWB2 stream header",
                        header_timeout.as_millis()
                    )));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = hdr_thread.join();
                    return Err(BinkOpenError::SpawnFailed(
                        "OWB2 header reader thread disconnected".into(),
                    ));
                }
            };
            stdout = next_stdout;

            let wire_header = match parse_owb2_stream_header(&hdr_buf) {
                Ok(h) => h,
                Err(err) => {
                    drop(stdout);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(err);
                }
            };
            if matches!(self.backend, BinkBackend::Bink2Bridge { .. })
                && (wire_header.width.abs_diff(self.header.width) > MAX_BINK2_HEADER_DIM_DELTA
                    || wire_header.height.abs_diff(self.header.height) > MAX_BINK2_HEADER_DIM_DELTA)
            {
                drop(stdout);
                let _ = child.kill();
                let _ = child.wait();
                return Err(BinkOpenError::InvalidHeader(format!(
                    "OWB2 wire dimensions {}x{} disagree with KB2 container header {}x{}",
                    wire_header.width,
                    wire_header.height,
                    self.header.width,
                    self.header.height
                )));
            }
            self.header = Bink1Header {
                fourcc: self.header.fourcc,
                width: wire_header.width,
                height: wire_header.height,
                frame_count: wire_header.frame_count,
                fps_num: wire_header.fps_num,
                fps_den: wire_header.fps_den,
                fps: wire_header.fps,
                audio_tracks: self.header.audio_tracks,
            };
        }

        let Some(frame_bytes) = self.header.frame_byte_len() else {
            drop(stdout);
            let _ = child.kill();
            let _ = child.wait();
            return Err(BinkOpenError::InvalidHeader(
                "frame buffer size overflow".into(),
            ));
        };

        let ring_cap = effective_ring_capacity(frame_bytes);
        self.ring = Arc::new((Mutex::new(VideoRing::new(ring_cap)), Condvar::new()));
        self.video_child = Arc::new(Mutex::new(Some(child)));
        self.video_stopped = Arc::new(AtomicBool::new(false));
        self.current_frame = None;
        self.clock_start = None;
        self.elapsed_sec = 0.0;
        self.frames_presented = 0;
        self.finished = false;
        self.stopped_by_user = false;

        let ring = Arc::clone(&self.ring);
        let child_slot = Arc::clone(&self.video_child);
        let stopped = Arc::clone(&self.video_stopped);
        let header = self.header;
        let reader = thread::Builder::new()
            .name("ow-bink-video".to_string())
            .spawn(move || {
                video_reader_loop(stdout, header, frame_bytes, ring, child_slot, stopped);
            })
            .map_err(|e| {
                kill_and_reap_child(&self.video_child);
                BinkOpenError::SpawnFailed(format!("failed to spawn video reader thread: {e}"))
            })?;
        self.video_reader = Some(reader);

        // Start optional stereo audio stream for Bink 1 when enabled and file does not explicitly
        // declare 0 audio tracks.
        if let Some(ffmpeg_path) = ffmpeg_for_audio {
            let want_audio = self.options.enable_audio
                && self.options.volume > 0.001
                && self.header.audio_tracks != Some(0);
            if want_audio {
                self.audio = BinkAudioHandle::start(
                    &ffmpeg_path,
                    &self.bik_path,
                    self.options.looping,
                    start_sec,
                    self.options.volume,
                );
            }
        }

        Ok(())
    }

    /// Parsed Bink 1 container header.
    pub const fn header(&self) -> Bink1Header {
        self.header
    }

    /// Path of the active `.bik` file.
    pub fn path(&self) -> &Path {
        &self.bik_path
    }

    /// Whether this player was configured to loop continuously.
    pub const fn is_looping(&self) -> bool {
        self.options.looping
    }

    /// Returns `true` when playback has finished (EOF reached and ring buffer drained for
    /// non-looping playback, or explicitly stopped).
    pub const fn is_finished(&self) -> bool {
        self.finished || self.stopped_by_user
    }

    /// Most recently presented frame, if at least one frame has been decoded.
    pub fn current_frame(&self) -> Option<&BinkFrame> {
        self.current_frame.as_ref()
    }

    /// Total number of video frames presented since start/restart.
    pub const fn frames_presented(&self) -> u64 {
        self.frames_presented
    }

    /// Elapsed playback time in seconds since the first decoded frame arrived.
    pub const fn elapsed_sec(&self) -> f64 {
        self.elapsed_sec
    }

    /// Polls for the latest frame paced to exact native Bink FPS using wall-clock time since the
    /// first decoded frame arrived. Never blocks the render thread.
    pub fn poll_frame(&mut self) -> Option<&BinkFrame> {
        if self.stopped_by_user {
            return None;
        }
        let now = Instant::now();
        let elapsed = match self.clock_start {
            Some(start) => now.duration_since(start).as_secs_f64(),
            None => 0.0,
        };
        self.poll_at_elapsed(elapsed, now)
    }

    /// Polls for the latest frame paced by explicit frame delta `dt_sec` (useful for deterministic
    /// host stepping or offscreen captures). Never blocks the render thread.
    pub fn poll_frame_dt(&mut self, dt_sec: f32) -> Option<&BinkFrame> {
        if self.stopped_by_user {
            return None;
        }
        let now = Instant::now();
        if self.clock_start.is_some() && dt_sec.is_finite() && dt_sec > 0.0 {
            self.elapsed_sec += f64::from(dt_sec).min(MAX_FRAME_PACE_DT_SEC);
        }
        self.poll_at_elapsed(self.elapsed_sec, now)
    }

    fn poll_at_elapsed(&mut self, elapsed: f64, now: Instant) -> Option<&BinkFrame> {
        let fps = if self.header.fps.is_finite() && self.header.fps > 0.0 {
            self.header.fps.clamp(MIN_BINK_FPS, MAX_BINK_FPS)
        } else {
            return self.current_frame.as_ref();
        };
        let safe_elapsed = if elapsed.is_finite() && elapsed >= 0.0 {
            elapsed
        } else {
            0.0
        };
        let (lock, cvar) = &*self.ring;
        let mut guard = match lock.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };

        if self.clock_start.is_none() {
            if let Some(first) = guard.frames.pop_front() {
                self.clock_start = Some(now);
                self.elapsed_sec = 0.0;
                self.frames_presented = 1;
                if let Some(old) = self.current_frame.replace(first)
                    && guard.free_buffers.len() < guard.capacity
                {
                    guard.free_buffers.push(old.rgba);
                }
                cvar.notify_one();
            } else if guard.eof {
                self.finished = true;
            }
            return self.current_frame.as_ref();
        }

        self.elapsed_sec = safe_elapsed;
        let target_frame_num = ((safe_elapsed * fps).floor().max(0.0) as u64).saturating_add(1);
        let mut popped_any = false;
        while self.frames_presented < target_frame_num {
            let Some(next) = guard.frames.pop_front() else {
                break;
            };
            self.frames_presented = self.frames_presented.saturating_add(1);
            if let Some(old) = self.current_frame.replace(next)
                && guard.free_buffers.len() < guard.capacity
            {
                guard.free_buffers.push(old.rgba);
            }
            popped_any = true;
        }
        if popped_any {
            cvar.notify_one();
        }

        if !self.options.looping
            && guard.eof
            && guard.frames.is_empty()
            && self.frames_presented < target_frame_num
        {
            self.finished = true;
        }

        self.current_frame.as_ref()
    }

    /// Waits up to `timeout` for at least one decoded frame to become available (helpful for
    /// synchronous GPU tests and frame-0 startup readiness).
    pub fn wait_for_frame(&mut self, timeout: Duration) -> Option<&BinkFrame> {
        if self.stopped_by_user {
            return None;
        }
        if self.current_frame.is_some() {
            return self.current_frame.as_ref();
        }
        let deadline = Instant::now() + timeout;
        {
            let (lock, cvar) = &*self.ring;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            while guard.frames.is_empty() && !guard.eof && !guard.stop {
                let now = Instant::now();
                if now >= deadline {
                    break;
                }
                let rem = deadline.saturating_duration_since(now);
                let (next_guard, wait_res) = match cvar.wait_timeout(guard, rem) {
                    Ok(v) => v,
                    Err(poisoned) => poisoned.into_inner(),
                };
                guard = next_guard;
                if wait_res.timed_out() {
                    break;
                }
            }
        }
        self.poll_frame()
    }

    /// Seeks playback to `seconds` (`>= 0.0`) by cleanly restarting our tracked `ffmpeg`
    /// subprocess(es) at that timestamp.
    pub fn seek(&mut self, seconds: f64) -> Result<(), BinkOpenError> {
        let clamped = if seconds.is_finite() && seconds > 0.0 {
            seconds
        } else {
            0.0
        };
        self.stop();
        self.options.start_sec = clamped;
        self.start_subprocesses(clamped)
    }

    /// Restarts playback cleanly from frame 0.
    pub fn restart(&mut self) -> Result<(), BinkOpenError> {
        self.seek(0.0)
    }

    /// Immediately stops playback, silences audio, releases buffered video frames, kills & reaps
    /// ONLY the exact child PID(s) spawned by this player, and joins its background reader thread(s).
    pub fn stop(&mut self) {
        self.stopped_by_user = true;
        self.current_frame = None;
        self.video_stopped.store(true, Ordering::Release);
        if let Some(mut audio) = self.audio.take() {
            audio.stop();
        }
        {
            let (lock, cvar) = &*self.ring;
            let mut guard = match lock.lock() {
                Ok(g) => g,
                Err(poisoned) => poisoned.into_inner(),
            };
            guard.stop = true;
            guard.frames.clear();
            guard.free_buffers.clear();
            cvar.notify_all();
        }
        kill_and_reap_child(&self.video_child);
        if let Some(handle) = self.video_reader.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for BinkVideoPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One resolved timed subtitle cue (`start_sec <= t <= end_sec`) parsed from a Borderlands 2
/// `WillowGame/Movies/<MovieStem>.txt` file (e.g. `MegaIntro.txt`, `Attract.txt`) and resolved
/// through `WillowGame/Localization/INT/Subtitles.int`.
#[derive(Debug, Clone, PartialEq)]
pub struct TimedMovieSubtitleCue {
    pub start_sec: f32,
    pub end_sec: f32,
    pub key: String,
    pub text: String,
}

/// Timed subtitle track for a Borderlands 2 `.bik` movie (`Movies/<Stem>.txt` -> `Subtitles.int`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TimedMovieSubtitles {
    cues: Vec<TimedMovieSubtitleCue>,
}

impl TimedMovieSubtitles {
    /// Parses a `Movies/<Stem>.txt` script (`format_ver` line followed by `start,end,Key` rows)
    /// and resolves every key against `subtitles_int`'s `[Subtitles]` section.
    pub fn parse(txt_content: &str, subtitles_int: Option<&IntFile>) -> Self {
        let mut cues = Vec::new();
        let mut saw_first = false;
        for raw_line in txt_content.lines().take(2048) {
            let line = raw_line.trim().trim_start_matches('\u{feff}').trim();
            if line.is_empty()
                || line.starts_with(';')
                || line.starts_with('#')
                || line.starts_with("//")
            {
                continue;
            }
            if !saw_first {
                saw_first = true;
                if line.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
            }
            let mut parts = line.splitn(3, ',');
            let (Some(p0), Some(p1), Some(p2)) = (parts.next(), parts.next(), parts.next()) else {
                continue;
            };
            let (Ok(start_sec), Ok(end_sec)) =
                (p0.trim().parse::<f32>(), p1.trim().parse::<f32>())
            else {
                continue;
            };
            if !start_sec.is_finite()
                || !end_sec.is_finite()
                || start_sec < 0.0
                || end_sec < 0.0
                || (start_sec == 0.0 && end_sec == 0.0)
            {
                continue;
            }
            let key = p2.trim();
            if key.is_empty() {
                continue;
            }
            let resolved = subtitles_int
                .and_then(|int_file| {
                    int_file.get("Subtitles", key).or_else(|| {
                        let k_lower = key.to_ascii_lowercase();
                        int_file
                            .sections()
                            .find_map(|(_, kv)| kv.get(&k_lower).map(String::as_str))
                    })
                })
                .map(|raw| {
                    let clean = strip_bl2_text_markup(&unquote_int_value(raw));
                    clean.split_whitespace().collect::<Vec<_>>().join(" ")
                })
                .filter(|s| !s.is_empty());
            if let Some(text) = resolved {
                cues.push(TimedMovieSubtitleCue {
                    start_sec,
                    end_sec: end_sec.max(start_sec),
                    key: key.to_string(),
                    text,
                });
            }
        }
        Self { cues }
    }

    /// Loads `Movies/<movie_stem>.txt` (base or DLC) and resolves its timed cues through
    /// `WillowGame/Localization/INT/Subtitles.int`. Rejects path traversal inputs cleanly.
    pub fn load_for_movie(install_root: &Path, movie_stem: &str) -> Option<Self> {
        let leaf = sanitize_movie_leaf(movie_stem)?;
        let stem = strip_ascii_suffix_ignore_case(leaf, b".bik").unwrap_or(leaf);
        if stem.is_empty() || stem.starts_with('.') || stem.contains("..") {
            return None;
        }
        let txt_name = format!("{stem}.txt");

        let txt_path = resolve_all_movies_dirs(install_root)
            .into_iter()
            .find_map(|dir| {
                install::resolve_child(&dir, &txt_name)
                    .ok()
                    .flatten()
                    .filter(|p| p.is_file())
            })?;
        const MAX_MOVIE_SUBTITLE_TXT_BYTES: u64 = 512 * 1024;
        let txt_bytes = read_file_bounded(&txt_path, MAX_MOVIE_SUBTITLE_TXT_BYTES)?;
        let txt_content = decode_int_text(&txt_bytes);

        let sub_int = load_subtitles_int_for_bink(install_root);
        let parsed = Self::parse(&txt_content, sub_int.as_ref());
        if parsed.cues.is_empty() {
            None
        } else {
            Some(parsed)
        }
    }

    /// Returns all resolved timed subtitle cues in script order.
    pub fn cues(&self) -> &[TimedMovieSubtitleCue] {
        &self.cues
    }

    /// Returns `true` if no timed subtitle cues were resolved.
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    /// Returns the subtitle string active at `elapsed_sec` (`start_sec <= elapsed_sec <= end_sec`).
    pub fn active_text(&self, elapsed_sec: f32) -> Option<&str> {
        if !elapsed_sec.is_finite() || elapsed_sec < 0.0 {
            return None;
        }
        self.cues
            .iter()
            .find(|c| elapsed_sec >= c.start_sec && elapsed_sec <= c.end_sec)
            .map(|c| c.text.as_str())
    }
}

/// Localized Bink skip prompt strings resolved at runtime from `WillowGame/Localization/INT/Subtitles.int`
/// (`SkipMovie` and `SkipDisabledLoading`; zero verbatim game strings hardcoded in Rust).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BinkSkipLocalizedText {
    pub skip_movie: String,
    pub skip_disabled_loading: String,
}

impl BinkSkipLocalizedText {
    /// Extracts `[Subtitles] SkipMovie` and `SkipDisabledLoading` from a parsed `Subtitles.int`.
    pub fn from_int_file(int_file: &IntFile) -> Self {
        let clean = |key: &str| -> String {
            int_file
                .get("Subtitles", key)
                .map(|raw| {
                    strip_bl2_text_markup(&unquote_int_value(raw))
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .unwrap_or_default()
        };
        Self {
            skip_movie: clean("SkipMovie"),
            skip_disabled_loading: clean("SkipDisabledLoading"),
        }
    }

    /// Loads `SkipMovie` and `SkipDisabledLoading` from the installed `Subtitles.int`.
    pub fn load_from_install(install_root: &Path) -> Self {
        load_subtitles_int_for_bink(install_root)
            .as_ref()
            .map(Self::from_int_file)
            .unwrap_or_default()
    }
}

fn read_file_bounded(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes {
        return None;
    }
    let cap = usize::try_from(meta.len().min(max_bytes)).ok()?;
    let mut buf = Vec::with_capacity(cap);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    if buf.is_empty() || (buf.len() as u64) > max_bytes {
        return None;
    }
    Some(buf)
}

fn load_subtitles_int_for_bink(install_root: &Path) -> Option<IntFile> {
    let int_dir = find_localization_int_dir(install_root).or_else(|| {
        install::content_root(install_root)
            .ok()
            .and_then(|c| find_localization_int_dir(&c))
    })?;
    let sub_path = install::resolve_child(&int_dir, "Subtitles.int").ok()??;
    let bytes = read_file_bounded(&sub_path, 4 * 1024 * 1024)?;
    Some(IntFile::parse_bytes(&bytes))
}

/// Decodes a single RGBA8 frame at `seek_sec` seconds from a Bink 1 `.bik` file via a bounded
/// one-shot `ffmpeg` subprocess (strictly reaped on completion or error).
pub fn decode_bink1_single_frame(
    bik_path: &Path,
    seek_sec: f64,
) -> Result<BinkFrame, BinkOpenError> {
    let mut player = BinkVideoPlayer::open(
        bik_path,
        BinkVideoOptions {
            looping: false,
            enable_audio: false,
            volume: 0.0,
            start_sec: if seek_sec.is_finite() && seek_sec > 0.0 {
                seek_sec
            } else {
                0.0
            },
        },
    )?;
    let frame = player
        .wait_for_frame(Duration::from_secs(10))
        .cloned()
        .ok_or_else(|| {
            BinkOpenError::Io(format!(
                "timed out or reached EOF before decoding a frame from {}",
                bik_path.display()
            ))
        });
    player.stop();
    frame
}

// ------------------------------------------------------------------------------- non-blocking intro transition

/// Default opening gameplay map handed off to once a New Game intro video finishes, is skipped,
/// or falls back cleanly (**UNVERIFIED** host flow default; AI-assisted (Antigravity / remote zuhuPC worker)).
pub const DEFAULT_INTRO_FALLBACK_MAP: &str = "Glacial_P";

/// Default finite safety timeout (seconds) when starting an intro video transition without a
/// shorter finite movie duration (**UNVERIFIED** host tuning).
pub const DEFAULT_INTRO_MAX_DURATION_SEC: f32 = 180.0;

/// Lower clamp bound (seconds) for [`IntroVideoTransitionState`] finite timeouts (**UNVERIFIED**).
pub const MIN_INTRO_MAX_DURATION_SEC: f32 = 0.25;

/// Upper clamp bound (seconds) for [`IntroVideoTransitionState`] finite timeouts (**UNVERIFIED**).
pub const MAX_INTRO_MAX_DURATION_SEC: f32 = 600.0;

/// Instant skip keys accepted during an active New Game intro-video handoff (`[Esc]`, `[Space]`,
/// `[Enter]`; **UNVERIFIED** host input mapping).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntroVideoSkipKey {
    Escape,
    Space,
    Enter,
}

/// Non-blocking New Game intro-video transition state machine bridging `.bik` playback,
/// instant `[Esc]` / `[Space]` / `[Enter]` skip keys, finite timeout clamping, and immediate
/// fallback into `Glacial_P` gameplay when the `.bik` file, `ffmpeg`, or `bink2_bridge` is
/// unavailable (zero blocking on the main thread; **UNVERIFIED** host flow helper;
/// AI-assisted (Antigravity / remote zuhuPC worker)).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum IntroVideoTransitionState {
    /// No intro video handoff is active.
    #[default]
    Idle,
    /// Intro video is actively playing with finite clamped timeout and microsecond elapsed clock.
    Playing {
        movie_stem: String,
        target_map: String,
        elapsed_us: u64,
        max_duration_us: u64,
    },
    /// Player pressed `[Esc]`, `[Space]`, or `[Enter]` for instant transition to `target_map`.
    Skipped {
        target_map: String,
        elapsed_us: u64,
    },
    /// Intro video finished naturally (stream EOF or finite timeout clamp reached).
    Completed {
        target_map: String,
        elapsed_us: u64,
    },
    /// `.bik` file or required decoder (`ffmpeg` / `bink2_bridge` + `bink2w32.dll`) was
    /// unavailable; immediately hands off to `target_map` (`Glacial_P`) without blocking.
    FallbackUnavailable {
        target_map: String,
        reason: String,
    },
}

fn sanitize_intro_target_map(target_map: &str) -> String {
    let trimmed = target_map.trim();
    if trimmed.is_empty() {
        DEFAULT_INTRO_FALLBACK_MAP.to_string()
    } else {
        trimmed.to_string()
    }
}

fn sanitize_intro_duration_us(max_duration_sec: f32) -> u64 {
    let clamped_sec = if max_duration_sec.is_finite() && max_duration_sec > 0.0 {
        max_duration_sec.clamp(MIN_INTRO_MAX_DURATION_SEC, MAX_INTRO_MAX_DURATION_SEC)
    } else {
        DEFAULT_INTRO_MAX_DURATION_SEC
    };
    (f64::from(clamped_sec) * 1_000_000.0).round() as u64
}

fn probe_intro_movie_non_blocking(
    movie_path: &Path,
    ffmpeg_available: Option<bool>,
    bink2_bridge_override: Option<&std::ffi::OsStr>,
) -> Result<Bink1Header, String> {
    let mut file = File::open(movie_path)
        .map_err(|e| format!("intro movie unavailable ({}): {e}", movie_path.display()))?;
    let mut buf = [0u8; 44];
    let n = file.read(&mut buf).map_err(|e| {
        format!(
            "intro movie header read failed ({}): {e}",
            movie_path.display()
        )
    })?;

    if n >= 4 && &buf[0..3] == b"KB2" {
        let header = parse_bink2_header(&buf[..n]).map_err(|e| e.to_string())?;
        let bridge_exe = match bink2_bridge_override {
            Some(ov) => resolve_bink2_bridge_exe_with_override(Some(ov)),
            None => resolve_bink2_bridge_exe(),
        };
        if bridge_exe.is_none() {
            return Err("bink2_bridge executable unavailable".to_string());
        }
        if resolve_installed_bink2_dll(movie_path).is_none() {
            return Err("installed bink2w32.dll unavailable".to_string());
        }
        #[cfg(not(windows))]
        if resolve_wine_executable().is_none() {
            return Err("wine executable unavailable for bink2_bridge".to_string());
        }
        return Ok(header);
    }

    let header = parse_bink1_header(&buf[..n]).map_err(|e| e.to_string())?;
    let has_ffmpeg = ffmpeg_available.unwrap_or_else(|| find_ffmpeg_executable().is_some());
    if !has_ffmpeg {
        return Err("ffmpeg decoder unavailable for Bink 1 movie".to_string());
    }
    Ok(header)
}

impl IntroVideoTransitionState {
    /// Starts an active `Playing` transition for `movie_stem` handing off into `target_map`
    /// (`Glacial_P` if empty) with `max_duration_sec` clamped strictly into
    /// `[MIN_INTRO_MAX_DURATION_SEC, MAX_INTRO_MAX_DURATION_SEC]`.
    pub fn begin_playing(
        &mut self,
        movie_stem: impl Into<String>,
        target_map: &str,
        max_duration_sec: f32,
    ) {
        let stem = movie_stem.into();
        let clean_stem = if stem.trim().is_empty() {
            "MegaIntro".to_string()
        } else {
            stem
        };
        *self = Self::Playing {
            movie_stem: clean_stem,
            target_map: sanitize_intro_target_map(target_map),
            elapsed_us: 0,
            max_duration_us: sanitize_intro_duration_us(max_duration_sec),
        };
    }

    /// Immediately transitions into [`Self::FallbackUnavailable`] targeting `target_map`
    /// (`Glacial_P` if empty) with a diagnostic `reason`.
    pub fn begin_fallback_unavailable(&mut self, target_map: &str, reason: impl Into<String>) {
        *self = Self::FallbackUnavailable {
            target_map: sanitize_intro_target_map(target_map),
            reason: reason.into(),
        };
    }

    /// Performs a fast, non-blocking header + decoder availability probe on `movie_path` (zero
    /// subprocess spawns on the main thread). Transitions into [`Self::Playing`] and returns
    /// `true` when playable; otherwise transitions immediately into [`Self::FallbackUnavailable`]
    /// targeting `target_map` (`Glacial_P`) and returns `false`.
    pub fn begin_from_path(
        &mut self,
        movie_path: &Path,
        target_map: &str,
        max_duration_sec: Option<f32>,
    ) -> bool {
        self.begin_from_path_with_overrides(movie_path, target_map, max_duration_sec, None, None)
    }

    /// Pure testable variant of [`Self::begin_from_path`] allowing explicit `ffmpeg` /
    /// `bink2_bridge` availability overrides without mutating process-global environment variables.
    pub fn begin_from_path_with_overrides(
        &mut self,
        movie_path: &Path,
        target_map: &str,
        max_duration_sec: Option<f32>,
        ffmpeg_available: Option<bool>,
        bink2_bridge_override: Option<&std::ffi::OsStr>,
    ) -> bool {
        match probe_intro_movie_non_blocking(movie_path, ffmpeg_available, bink2_bridge_override) {
            Ok(header) => {
                let stem = movie_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or("MegaIntro");
                let dur = match max_duration_sec {
                    Some(explicit) if explicit.is_finite() && explicit > 0.0 => explicit,
                    _ => {
                        let hdr_dur = header.duration_sec();
                        if hdr_dur.is_finite() && hdr_dur > 0.0 {
                            hdr_dur as f32
                        } else {
                            DEFAULT_INTRO_MAX_DURATION_SEC
                        }
                    }
                };
                self.begin_playing(stem, target_map, dur);
                true
            }
            Err(reason) => {
                self.begin_fallback_unavailable(target_map, reason);
                false
            }
        }
    }

    /// Resolves `movie_stem` under `install_root` (base or DLC movies folders) without spawning
    /// any subprocesses. Enters [`Self::Playing`] (`true`) when playable, or falls back
    /// immediately to [`Self::FallbackUnavailable`] targeting `target_map` (`false`).
    pub fn begin_from_install(
        &mut self,
        install_root: &Path,
        movie_stem: &str,
        target_map: &str,
        max_duration_sec: Option<f32>,
    ) -> bool {
        self.begin_from_install_with_overrides(
            install_root,
            movie_stem,
            target_map,
            max_duration_sec,
            None,
            None,
        )
    }

    /// Pure testable variant of [`Self::begin_from_install`] with explicit decoder overrides.
    pub fn begin_from_install_with_overrides(
        &mut self,
        install_root: &Path,
        movie_stem: &str,
        target_map: &str,
        max_duration_sec: Option<f32>,
        ffmpeg_available: Option<bool>,
        bink2_bridge_override: Option<&std::ffi::OsStr>,
    ) -> bool {
        let Some(movie_path) = resolve_bink_movie(install_root, movie_stem) else {
            self.begin_fallback_unavailable(
                target_map,
                format!("intro movie {movie_stem:?} not found under install"),
            );
            return false;
        };
        self.begin_from_path_with_overrides(
            &movie_path,
            target_map,
            max_duration_sec,
            ffmpeg_available,
            bink2_bridge_override,
        )
    }

    /// Advances an active [`Self::Playing`] intro transition by `dt_sec` seconds, ignoring
    /// non-finite (`NaN`, `±Inf`) or non-positive (`<= 0.0`) deltas cleanly. Returns `true` on the
    /// exact tick that transitions from `Playing` into `Completed`.
    pub fn advance(&mut self, dt_sec: f32) -> bool {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return false;
        }
        let Self::Playing {
            target_map,
            elapsed_us,
            max_duration_us,
            ..
        } = self
        else {
            return false;
        };
        let max_sec = (*max_duration_us as f64) / 1_000_000.0;
        let clamped_dt = f64::from(dt_sec).min(max_sec);
        let delta_us = (clamped_dt * 1_000_000.0).round() as u64;
        *elapsed_us = elapsed_us.saturating_add(delta_us).min(*max_duration_us);
        if *elapsed_us >= *max_duration_us {
            let next_map = target_map.clone();
            let final_us = *elapsed_us;
            *self = Self::Completed {
                target_map: next_map,
                elapsed_us: final_us,
            };
            true
        } else {
            false
        }
    }

    /// Polls an optional live [`BinkVideoPlayer`] without blocking and advances the finite timeout
    /// clock. Transitions to [`Self::Completed`] immediately upon either stream EOF or timeout.
    pub fn advance_with_player(
        &mut self,
        dt_sec: f32,
        player: Option<&mut BinkVideoPlayer>,
    ) -> bool {
        if !self.is_playing() {
            return false;
        }
        if let Some(p) = player {
            let safe_dt = if dt_sec.is_finite() && dt_sec > 0.0 {
                dt_sec
            } else {
                0.0
            };
            let _ = p.poll_frame_dt(safe_dt);
            if p.is_finished() {
                return self.mark_stream_finished();
            }
        }
        self.advance(dt_sec)
    }

    /// Transitions an active [`Self::Playing`] intro cleanly into [`Self::Completed`] upon stream
    /// EOF. Returns `true` only if this call performed the transition.
    pub fn mark_stream_finished(&mut self) -> bool {
        let Self::Playing {
            target_map,
            elapsed_us,
            ..
        } = self
        else {
            return false;
        };
        let next_map = target_map.clone();
        let final_us = *elapsed_us;
        *self = Self::Completed {
            target_map: next_map,
            elapsed_us: final_us,
        };
        true
    }

    /// Handles an instant skip key (`[Esc]`, `[Space]`, or `[Enter]`) during [`Self::Playing`],
    /// transitioning immediately to [`Self::Skipped`] and returning `true`.
    pub fn handle_skip_key(&mut self, key: IntroVideoSkipKey) -> bool {
        match key {
            IntroVideoSkipKey::Escape | IntroVideoSkipKey::Space | IntroVideoSkipKey::Enter => {
                self.request_skip()
            }
        }
    }

    /// Immediately skips an active [`Self::Playing`] intro into [`Self::Skipped`], returning
    /// `true` iff a transition occurred.
    pub fn request_skip(&mut self) -> bool {
        let Self::Playing {
            target_map,
            elapsed_us,
            ..
        } = self
        else {
            return false;
        };
        let next_map = target_map.clone();
        let final_us = *elapsed_us;
        *self = Self::Skipped {
            target_map: next_map,
            elapsed_us: final_us,
        };
        true
    }

    /// Resets back to [`Self::Idle`].
    pub fn reset(&mut self) {
        *self = Self::Idle;
    }

    pub const fn is_idle(&self) -> bool {
        matches!(self, Self::Idle)
    }

    pub const fn is_playing(&self) -> bool {
        matches!(self, Self::Playing { .. })
    }

    pub const fn is_skipped(&self) -> bool {
        matches!(self, Self::Skipped { .. })
    }

    pub const fn is_completed(&self) -> bool {
        matches!(self, Self::Completed { .. })
    }

    pub const fn is_fallback_unavailable(&self) -> bool {
        matches!(self, Self::FallbackUnavailable { .. })
    }

    /// Returns `true` once the intro transition has resolved (`Skipped`, `Completed`, or
    /// `FallbackUnavailable`) and gameplay handoff to [`Self::ready_target_map`] may proceed.
    pub const fn is_ready_for_gameplay(&self) -> bool {
        matches!(
            self,
            Self::Skipped { .. } | Self::Completed { .. } | Self::FallbackUnavailable { .. }
        )
    }

    /// Target map associated with this transition (`None` while [`Self::Idle`]).
    pub fn target_map(&self) -> Option<&str> {
        match self {
            Self::Idle => None,
            Self::Playing { target_map, .. }
            | Self::Skipped { target_map, .. }
            | Self::Completed { target_map, .. }
            | Self::FallbackUnavailable { target_map, .. } => Some(target_map.as_str()),
        }
    }

    /// Target gameplay map ready to launch (`Some("Glacial_P")` once `Skipped`, `Completed`, or
    /// `FallbackUnavailable`; `None` while `Idle` or still `Playing`).
    pub fn ready_target_map(&self) -> Option<&str> {
        if self.is_ready_for_gameplay() {
            self.target_map()
        } else {
            None
        }
    }

    /// Elapsed playback time in finite seconds (`0.0` in `Idle` or `FallbackUnavailable`).
    pub fn elapsed_sec(&self) -> f32 {
        let us = match self {
            Self::Playing { elapsed_us, .. }
            | Self::Skipped { elapsed_us, .. }
            | Self::Completed { elapsed_us, .. } => *elapsed_us,
            Self::Idle | Self::FallbackUnavailable { .. } => 0,
        };
        ((us as f64) / 1_000_000.0) as f32
    }

    /// Finite clamped timeout duration (seconds) while [`Self::Playing`].
    pub fn max_duration_sec(&self) -> Option<f32> {
        match self {
            Self::Playing {
                max_duration_us, ..
            } => Some(((*max_duration_us as f64) / 1_000_000.0) as f32),
            _ => None,
        }
    }

    /// Diagnostic fallback reason while [`Self::FallbackUnavailable`].
    pub fn fallback_reason(&self) -> Option<&str> {
        match self {
            Self::FallbackUnavailable { reason, .. } => Some(reason.as_str()),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn synthetic_bink_header(
        magic: [u8; 4],
        frames: u32,
        width: u32,
        height: u32,
        fps_num: u32,
        fps_den: u32,
        audio_tracks: u32,
    ) -> [u8; 44] {
        let mut buf = [0u8; 44];
        buf[0..4].copy_from_slice(&magic);
        buf[8..12].copy_from_slice(&frames.to_le_bytes());
        buf[20..24].copy_from_slice(&width.to_le_bytes());
        buf[24..28].copy_from_slice(&height.to_le_bytes());
        buf[28..32].copy_from_slice(&fps_num.to_le_bytes());
        buf[32..36].copy_from_slice(&fps_den.to_le_bytes());
        buf[40..44].copy_from_slice(&audio_tracks.to_le_bytes());
        buf
    }

    #[test]
    fn parse_bink1_header_validates_bounds_and_rejects_bink2() {
        let valid = synthetic_bink_header(*b"BIKi", 164, 1280, 720, 30000, 1001, 1);
        let hdr = parse_bink1_header(&valid).expect("valid BIKi header");
        assert_eq!(hdr.fourcc, *b"BIKi");
        assert_eq!(hdr.width, 1280);
        assert_eq!(hdr.height, 720);
        assert_eq!(hdr.frame_count, 164);
        assert!((hdr.fps - 29.97002997).abs() < 1e-4);
        assert_eq!(hdr.audio_tracks, Some(1));
        assert_eq!(hdr.frame_byte_len(), Some(1280 * 720 * 4));

        // FPS clamping within 1..=120.
        let fast = synthetic_bink_header(*b"BIKi", 10, 320, 180, 500, 1, 0);
        assert_eq!(parse_bink1_header(&fast).unwrap().fps, MAX_BINK_FPS);
        let slow = synthetic_bink_header(*b"BIKi", 10, 320, 180, 1, 5, 0);
        assert_eq!(parse_bink1_header(&slow).unwrap().fps, MIN_BINK_FPS);

        // Bink 2 (`KB2j`) is cleanly rejected as UnsupportedBink2.
        let b2 = synthetic_bink_header(*b"KB2j", 180, 3840, 2160, 30, 1, 1);
        assert!(matches!(
            parse_bink1_header(&b2),
            Err(BinkOpenError::UnsupportedBink2 { .. })
        ));

        // Oversized dimensions (> 4096) rejected.
        let huge = synthetic_bink_header(*b"BIKi", 10, 4097, 720, 30, 1, 0);
        assert!(matches!(
            parse_bink1_header(&huge),
            Err(BinkOpenError::InvalidHeader(_))
        ));

        // Zero dims / zero frames / zero fps / truncated rejected.
        let zero_w = synthetic_bink_header(*b"BIKi", 10, 0, 720, 30, 1, 0);
        assert!(parse_bink1_header(&zero_w).is_err());
        let zero_f = synthetic_bink_header(*b"BIKi", 0, 320, 180, 30, 1, 0);
        assert!(parse_bink1_header(&zero_f).is_err());
        let zero_den = synthetic_bink_header(*b"BIKi", 10, 320, 180, 30, 0, 0);
        assert!(parse_bink1_header(&zero_den).is_err());
        assert!(parse_bink1_header(&valid[..20]).is_err());
    }

    #[test]
    fn resolve_bink1_movie_prefers_bink1_over_4k_and_skips_kb2() {
        let dir = std::env::temp_dir().join(format!(
            "ow-bink-resolve-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let movies = dir.join("WillowGame").join("Movies");
        fs::create_dir_all(&movies).unwrap();

        let b1 = synthetic_bink_header(*b"BIKi", 70, 1280, 720, 30, 1, 0);
        let b1_4k = synthetic_bink_header(*b"BIKi", 181, 1920, 1088, 30, 1, 1);
        let b2_4k = synthetic_bink_header(*b"KB2j", 71, 3840, 2160, 30, 1, 0);

        fs::write(movies.join("Loading.bik"), b1).unwrap();
        fs::write(movies.join("Loading_4K.bik"), b2_4k).unwrap();
        fs::write(movies.join("Only4kBink1_4K.bik"), b1_4k).unwrap();
        fs::write(movies.join("OnlyBink2.bik"), b2_4k).unwrap();

        // Prefers standard Bink 1 `Loading.bik` even when `Loading_4K.bik` is present or requested.
        let got = resolve_bink1_movie(&dir, "Loading").expect("must find Loading.bik");
        assert_eq!(got.file_name().unwrap(), "Loading.bik");
        let got_4k_req =
            resolve_bink1_movie(&dir, "Loading_4K.bik").expect("must fall back to BIK1 Loading.bik");
        assert_eq!(got_4k_req.file_name().unwrap(), "Loading.bik");

        // Falls back to `_4K.bik` if it is itself Bink 1 (`BIK*`) and standard `.bik` is absent.
        let only4k = resolve_bink1_movie(&dir, "Only4kBink1").expect("BIK1 _4K fallback");
        assert_eq!(only4k.file_name().unwrap(), "Only4kBink1_4K.bik");

        // Never returns a Bink 2 (`KB2*`) file.
        assert!(resolve_bink1_movie(&dir, "OnlyBink2").is_none());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_and_bink2_return_clean_errors_without_spawning() {
        let dir = std::env::temp_dir().join(format!(
            "ow-bink-err-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let missing = dir.join("nope.bik");
        assert!(matches!(
            BinkVideoPlayer::open(&missing, BinkVideoOptions::oneshot_silent()),
            Err(BinkOpenError::Io(_))
        ));

        let b2_path = dir.join("fake_kb2.bik");
        let b2 = synthetic_bink_header(*b"KB2j", 100, 960, 540, 30, 1, 0);
        fs::write(&b2_path, b2).unwrap();
        assert!(matches!(
            BinkVideoPlayer::open(&b2_path, BinkVideoOptions::oneshot_silent()),
            Err(BinkOpenError::UnsupportedBink2 { .. })
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn intro_video_transition_state_skip_timeout_nan_guard_and_fallback() {
        let mut st = IntroVideoTransitionState::default();
        assert!(st.is_idle());
        assert!(!st.is_ready_for_gameplay());
        assert_eq!(st.ready_target_map(), None);

        // Non-finite duration falls back to DEFAULT_INTRO_MAX_DURATION_SEC and empty map to Glacial_P.
        st.begin_playing("MegaIntro", "", f32::NAN);
        assert!(st.is_playing());
        assert_eq!(st.target_map(), Some(DEFAULT_INTRO_FALLBACK_MAP));
        assert_eq!(st.max_duration_sec(), Some(DEFAULT_INTRO_MAX_DURATION_SEC));

        // NaN / Inf / negative dt are safe no-ops.
        assert!(!st.advance(f32::NAN));
        assert!(!st.advance(f32::INFINITY));
        assert!(!st.advance(f32::NEG_INFINITY));
        assert!(!st.advance(-0.5));
        assert_eq!(st.elapsed_sec(), 0.0);

        // Instant skip keys transition Playing -> Skipped.
        assert!(st.handle_skip_key(IntroVideoSkipKey::Space));
        assert!(st.is_skipped());
        assert!(st.is_ready_for_gameplay());
        assert_eq!(st.ready_target_map(), Some(DEFAULT_INTRO_FALLBACK_MAP));
        assert!(!st.handle_skip_key(IntroVideoSkipKey::Escape));

        // Natural end transition with finite timeout clamp.
        st.begin_playing("MegaIntro", "Glacial_P", 0.5);
        assert!(!st.advance(0.25));
        assert!(st.is_playing());
        assert!(st.advance(0.3));
        assert!(st.is_completed());
        assert_eq!(st.ready_target_map(), Some("Glacial_P"));

        // Missing path triggers immediate FallbackUnavailable.
        let missing = std::env::temp_dir().join(format!(
            "ow-intro-missing-{}.bik",
            std::process::id()
        ));
        assert!(!st.begin_from_path(&missing, "Glacial_P", None));
        assert!(st.is_fallback_unavailable());
        assert!(st.is_ready_for_gameplay());
        assert_eq!(st.ready_target_map(), Some("Glacial_P"));
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 .bik movies via local ffmpeg"]
    fn real_install_bink1_streams_frames_loops_and_stops_cleanly() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(root.is_dir(), "BL2 install not found at {:?}", root);
        assert!(
            find_ffmpeg_executable().is_some(),
            "local ffmpeg must be on PATH for real-install Bink test"
        );

        // 1. Resolve Bink 1 movies strictly over KB2 4K variants.
        for stem in ["2K_logo", "Gearbox_logo", "NVidia", "Loading", "Attract", "Ep10_AngelEvent"] {
            let p = resolve_bink1_movie(&root, stem)
                .unwrap_or_else(|| panic!("expected Bink 1 movie for stem {stem}"));
            let hdr = read_bink1_header(&p).expect("Bink 1 header must parse");
            assert_eq!(&hdr.fourcc[0..3], b"BIK");
            eprintln!(
                "[real-install bink] stem={stem} path={:?} {}x{} frames={} fps={}",
                p.file_name(),
                hdr.width,
                hdr.height,
                hdr.frame_count,
                ow_core::fmt::fmt_f(hdr.fps, 2)
            );
        }

        // 2. Decode real frames from Loading.bik in looping mode, restart, and stop cleanly.
        let mut player = BinkVideoPlayer::open_from_install(
            &root,
            "Loading",
            BinkVideoOptions::looping_silent(),
        )
        .expect("Loading.bik must open via ffmpeg");
        let first = player
            .wait_for_frame(Duration::from_secs(5))
            .expect("Loading.bik must decode frame 0")
            .clone();
        assert_eq!(first.width, 1280);
        assert_eq!(first.height, 720);
        assert_eq!(first.rgba.len(), 1280 * 720 * 4);
        assert!(!player.is_finished());
        player.restart().expect("restart must succeed");
        let after_restart = player
            .wait_for_frame(Duration::from_secs(5))
            .expect("Loading.bik must decode after restart");
        assert_eq!(after_restart.width, 1280);
        player.stop();
        assert!(player.is_finished());
    }
}
