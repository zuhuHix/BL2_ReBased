//! Owner: lane W6-1 / NEXT-1 (`lane/next-1-real-bik-movies-and-loading-screens`).
//! Authentic Borderlands 2 startup intro sequence (`2K_logo.bik` -> `Gearbox_logo.bik` ->
//! `NVidia.bik` -> optional skippable `Attract.bik` -> `Complete`) backed by real Bink 1 (`.bik`)
//! streaming playback via [`crate::bink_video::BinkVideoPlayer`] and a clean fullscreen
//! aspect-preserving `wgpu` video presentation pass ([`StartupIntroPass`]).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Verification Status (`AGENTS.md` rules 1, 7, 10, 11):**
//! - **Observed read-only from installed Borderlands 2 `WillowGame/Movies/`:**
//!   - `2K_logo.bik` (`BIKi`, `1280x720`, 164 frames @ 29.997 fps, stereo audio)
//!   - `Gearbox_logo.bik` (`BIKi`, `1280x720`, 164 frames @ 29.68 fps, stereo audio)
//!   - `NVidia.bik` (`BIKi`, `1280x720`, 200 frames @ 30.0 fps)
//!   - `Attract.bik` (`BIKi`, `1280x720`, 5460 frames @ 29.97 fps) + `Attract.txt`
//!   - `Loading.bik` (`BIKi`, `1280x720`, 70 frames @ 29.97 fps)
//! - **Zero fake procedural splash cards:** if local `ffmpeg` is absent or a stage's Bink 1 `.bik`
//!   file is missing, that stage skips cleanly (`Complete`) instead of showing fake placeholder
//!   splash cards or blocky 5x7 text overlays.
//! - Zero Gearbox/2K assets, video frames, or third-party binaries are embedded in this repository.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ow_core::install;

use crate::bink_video::{
    BinkVideoOptions, BinkVideoPlayer, find_ffmpeg_executable, resolve_bink1_movie,
};
use crate::loading_screen::resolve_movies_dir;

/// Minimum valid Bink 1 (`BIK*`) / Bink 2 (`KB2*`) header bytes required to inspect resolution,
/// frame count, and frame rate.
const BINK_HEADER_MIN_BYTES: usize = 36;

/// Safety cap on pushed RGBA8 video frame dimensions (`4096x4096` upper guard).
const MAX_VIDEO_DIM: u32 = 4096;

/// Uniform buffer size in bytes (`3 x vec4<f32>` = 48 bytes).
const INTRO_UNIFORMS_BYTES: u64 = 48;

/// Clean fullscreen letterboxed/pillarboxed video presentation WGSL shader.
///
/// Renders ONLY real decoded video frames aspect-preserving (`contain`) on pure matte black —
/// zero fake procedural splash cards, zero sunburst stand-ins, and exact IEC 61966-2-1 sRGB
/// encoding on linear (`Rgba8Unorm`) render targets.
const STARTUP_INTRO_SHADER: &str = r#"
struct IntroUniforms {
    // x = stage_time_sec, y = stage_progress (0..1), z = stage_id, w = fade (0..1)
    stage_info: vec4<f32>,
    // x = srgb_target (1.0 if sRGB else 0.0), y = vp_aspect (w/h), z = has_video (0/1), w = height_px
    flags: vec4<f32>,
    // xy = video_rect_min_uv, zw = video_rect_max_uv (contain letterbox/pillarbox bounds in screen UV)
    video_rect: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: IntroUniforms;
@group(0) @binding(1) var video_tex: texture_2d<f32>;
@group(0) @binding(2) var video_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn lin_to_srgb_ch(c: f32) -> f32 {
    let v = clamp(c, 0.0, 1.0);
    if (v <= 0.0031308) {
        return v * 12.92;
    }
    return 1.055 * pow(max(v, 1e-6), 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let rect_span = max(u.video_rect.zw - u.video_rect.xy, vec2<f32>(0.0001));
    let local_uv = (in.uv - u.video_rect.xy) / rect_span;
    let clamped_uv = clamp(local_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let video_sample = textureSample(video_tex, video_sampler, clamped_uv);
    let inside_video = step(0.0, local_uv.x)
        * step(local_uv.x, 1.0)
        * step(0.0, local_uv.y)
        * step(local_uv.y, 1.0);
    let has_video = clamp(u.flags.z, 0.0, 1.0);
    let fade = clamp(u.stage_info.w, 0.0, 1.0);

    var color = video_sample.rgb * inside_video * has_video * fade;

    // Encode linear -> sRGB only on linear targets (`Rgba8Unorm`); sRGB targets encode automatically.
    if (u.flags.x < 0.5) {
        color = vec3<f32>(
            lin_to_srgb_ch(color.r),
            lin_to_srgb_ch(color.g),
            lin_to_srgb_ch(color.b),
        );
    }

    return vec4<f32>(color, 1.0);
}
"#;

/// Ordered stages of Borderlands 2's authentic startup intro sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntroStage {
    /// Publisher logo (`2K_logo.bik`).
    PublisherLogo,
    /// Developer logo (`Gearbox_logo.bik`).
    DeveloperLogo,
    /// Partner logo (`NVidia.bik`).
    NvidiaLogo,
    /// Optional skippable opening intro (`Attract.bik`).
    AttractMovie,
    /// Intro finished; host proceeds to the loading screen / main menu / gameplay.
    Complete,
}

impl IntroStage {
    /// Numeric shader identifier (`0.0`, `1.0`, `2.0`, `3.0`, `4.0`).
    const fn shader_id(self) -> f32 {
        match self {
            Self::PublisherLogo => 0.0,
            Self::DeveloperLogo => 1.0,
            Self::NvidiaLogo => 2.0,
            Self::AttractMovie => 3.0,
            Self::Complete => 4.0,
        }
    }

    /// Canonical movie stem inside `WillowGame/Movies/` (Bink 1 `.bik` preferred over `*_4K.bik`).
    pub const fn movie_stem(self) -> Option<&'static str> {
        match self {
            Self::PublisherLogo => Some("2K_logo"),
            Self::DeveloperLogo => Some("Gearbox_logo"),
            Self::NvidiaLogo => Some("NVidia"),
            Self::AttractMovie => Some("Attract"),
            Self::Complete => None,
        }
    }

    /// Candidate filenames inside `WillowGame/Movies/`, strictly preferring Bink 1 (`.bik`)
    /// before `_4K.bik`.
    pub const fn movie_candidates(self) -> &'static [&'static str] {
        match self {
            Self::PublisherLogo => &["2K_logo.bik", "2K_logo_4K.bik"],
            Self::DeveloperLogo => &["Gearbox_logo.bik", "Gearbox_logo_4K.bik"],
            Self::NvidiaLogo => &["NVidia.bik", "NVidia_4K.bik"],
            Self::AttractMovie => &["Attract.bik", "Attract_4K.bik"],
            Self::Complete => &[],
        }
    }
}

/// Container header metadata read from the first 36 bytes of a Bink 1 (`BIK*`) or Bink 2 (`KB2*`)
/// movie file (standard container header layout; zero media payload decoded here).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BinkHeaderMetadata {
    pub codec_fourcc: [u8; 4],
    pub is_bink2: bool,
    pub width: u32,
    pub height: u32,
    pub frame_count: u32,
    pub fps_num: u32,
    pub fps_den: u32,
    pub duration_sec: f32,
}

/// Parses the 36-byte Bink 1 (`BIK*`) or Bink 2 (`KB2*`) header from `bytes`, returning `None`
/// for unrecognized magic bytes, zero/oversized dimensions, or invalid frame rate fields.
pub fn parse_bink_header(bytes: &[u8]) -> Option<BinkHeaderMetadata> {
    if bytes.len() < BINK_HEADER_MIN_BYTES {
        return None;
    }
    let fourcc = [bytes[0], bytes[1], bytes[2], bytes[3]];
    let is_bink1 = &fourcc[0..3] == b"BIK";
    let is_bink2 = &fourcc[0..3] == b"KB2";
    if !is_bink1 && !is_bink2 {
        return None;
    }

    let frame_count = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let width = u32::from_le_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    let height = u32::from_le_bytes([bytes[24], bytes[25], bytes[26], bytes[27]]);
    let fps_num = u32::from_le_bytes([bytes[28], bytes[29], bytes[30], bytes[31]]);
    let fps_den = u32::from_le_bytes([bytes[32], bytes[33], bytes[34], bytes[35]]);

    if width == 0 || height == 0 || width > MAX_VIDEO_DIM || height > MAX_VIDEO_DIM {
        return None;
    }
    if frame_count == 0 || fps_num == 0 || fps_den == 0 {
        return None;
    }
    let fps = f64::from(fps_num) / f64::from(fps_den);
    if !fps.is_finite() || fps < 1.0 || fps > 240.0 {
        return None;
    }
    let raw_dur = (f64::from(frame_count) / fps) as f32;
    if !raw_dur.is_finite() || raw_dur <= 0.0 {
        return None;
    }

    Some(BinkHeaderMetadata {
        codec_fourcc: fourcc,
        is_bink2,
        width,
        height,
        frame_count,
        fps_num,
        fps_den,
        duration_sec: raw_dur.clamp(0.25, 600.0),
    })
}

/// Reads only the first 40 bytes of `path` to parse its Bink 1/2 header metadata cleanly.
pub fn read_bink_header(path: &Path) -> Option<BinkHeaderMetadata> {
    let mut file = File::open(path).ok()?;
    let mut buf = [0u8; 40];
    let n = file.read(&mut buf).ok()?;
    parse_bink_header(&buf[..n])
}

/// One discovered Borderlands 2 startup movie file from `<BL2>/WillowGame/Movies/`.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscoveredIntroMovie {
    pub stage: IntroStage,
    pub path: PathBuf,
    pub is_4k_variant: bool,
    pub header: Option<BinkHeaderMetadata>,
    pub subtitle_script_path: Option<PathBuf>,
}

/// Result of dynamically discovering Bink 1 (`.bik`) startup movies inside
/// `<BL2>/WillowGame/Movies/` (strictly preferring Bink 1 `.bik` over `*_4K.bik` so external
/// `ffmpeg` decodes them natively).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiscoveredStartupMovies {
    pub movies_dir: Option<PathBuf>,
    pub publisher_logo: Option<DiscoveredIntroMovie>,
    pub developer_logo: Option<DiscoveredIntroMovie>,
    pub nvidia_logo: Option<DiscoveredIntroMovie>,
    pub attract_movie: Option<DiscoveredIntroMovie>,
    pub loading_movie: Option<PathBuf>,
}

impl DiscoveredStartupMovies {
    /// Dynamically scans `<install_root>/WillowGame/Movies` (Windows or Aspyr Linux lowercase
    /// layout, or a direct `Movies` directory) for Borderlands 2 Bink 1 (`.bik`) startup movies.
    /// Never panics on missing folders or partial installs.
    pub fn discover(install_root_or_movies: &Path) -> Self {
        let Some(movies_dir) = resolve_movies_dir(install_root_or_movies) else {
            return Self::default();
        };

        let find_stage = |stage: IntroStage, sub_txt: Option<&str>| -> Option<DiscoveredIntroMovie> {
            let stem = stage.movie_stem()?;
            let path = resolve_bink1_movie(&movies_dir, stem)?;
            let is_4k = path
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase().contains("_4k."))
                .unwrap_or(false);
            let header = read_bink_header(&path);
            let subtitle_script_path = sub_txt.and_then(|txt| {
                install::resolve_child(&movies_dir, txt)
                    .ok()
                    .flatten()
                    .filter(|p| p.is_file())
            });
            Some(DiscoveredIntroMovie {
                stage,
                path,
                is_4k_variant: is_4k,
                header,
                subtitle_script_path,
            })
        };

        let publisher_logo = find_stage(IntroStage::PublisherLogo, None);
        let developer_logo = find_stage(IntroStage::DeveloperLogo, None);
        let nvidia_logo = find_stage(IntroStage::NvidiaLogo, None);
        let attract_movie = find_stage(IntroStage::AttractMovie, Some("Attract.txt"));
        let loading_movie = resolve_bink1_movie(&movies_dir, "Loading");

        Self {
            movies_dir: Some(movies_dir),
            publisher_logo,
            developer_logo,
            nvidia_logo,
            attract_movie,
            loading_movie,
        }
    }

    /// Returns the discovered movie descriptor for `stage`, if installed as a decodable Bink 1 file.
    pub fn movie_for_stage(&self, stage: IntroStage) -> Option<&DiscoveredIntroMovie> {
        match stage {
            IntroStage::PublisherLogo => self.publisher_logo.as_ref(),
            IntroStage::DeveloperLogo => self.developer_logo.as_ref(),
            IntroStage::NvidiaLogo => self.nvidia_logo.as_ref(),
            IntroStage::AttractMovie => self.attract_movie.as_ref(),
            IntroStage::Complete => None,
        }
    }
}

/// Configuration controlling Borderlands 2 startup intro playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupIntroConfig {
    /// Skips all startup intro stages immediately when `true`.
    pub skip_intro: bool,
    /// Plays the optional skippable opening `Attract.bik` stage after `NVidia.bik`.
    pub play_attract: bool,
    /// Instant-boot fast path: bypasses startup logos straight into menu/gameplay when `true`.
    pub instant_boot: bool,
    /// Plays decoded `.bik` audio tracks alongside video when an OS audio device is available.
    pub enable_audio: bool,
}

impl Default for StartupIntroConfig {
    fn default() -> Self {
        Self::standard()
    }
}

impl StartupIntroConfig {
    /// Standard authentic startup sequence: `2K_logo.bik` -> `Gearbox_logo.bik` -> `NVidia.bik` -> `Complete`.
    pub const fn standard() -> Self {
        Self {
            skip_intro: false,
            play_attract: false,
            instant_boot: false,
            enable_audio: true,
        }
    }

    /// Full opening sequence including the skippable `Attract.bik` movie.
    pub const fn with_attract() -> Self {
        Self {
            skip_intro: false,
            play_attract: true,
            instant_boot: false,
            enable_audio: true,
        }
    }

    /// Instant-boot configuration skipping the entire intro sequence.
    pub const fn instant_boot() -> Self {
        Self {
            skip_intro: false,
            play_attract: false,
            instant_boot: true,
            enable_audio: false,
        }
    }

    /// Explicit user skip configuration.
    pub const fn skipped() -> Self {
        Self {
            skip_intro: true,
            play_attract: false,
            instant_boot: false,
            enable_audio: false,
        }
    }

    /// Returns `true` when intro playback should be bypassed immediately.
    pub const fn should_bypass(self) -> bool {
        self.skip_intro || self.instant_boot
    }
}

/// Mutable state machine driving real Borderlands 2 Bink 1 startup movie playback
/// (`2K_logo.bik` -> `Gearbox_logo.bik` -> `NVidia.bik` -> optional `Attract.bik` -> `Complete`).
///
/// When `ffmpeg` is missing or a stage's `.bik` file is unavailable, that stage skips cleanly
/// without ever showing fake placeholder splash cards.
pub struct StartupIntroState {
    config: StartupIntroConfig,
    discovered: DiscoveredStartupMovies,
    stage: IntroStage,
    stage_elapsed_sec: f32,
    total_elapsed_sec: f32,
    auto_bink_playback: bool,
    active_player: Option<BinkVideoPlayer>,
    last_player_frame_index: Option<u64>,
    // Reusable RGBA8 video frame buffer pushed from `BinkVideoPlayer` or direct frame feed.
    frame_width: u32,
    frame_height: u32,
    frame_rgba: Vec<u8>,
    has_video_frame: bool,
    frame_generation: u64,
}

impl std::fmt::Debug for StartupIntroState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartupIntroState")
            .field("config", &self.config)
            .field("stage", &self.stage)
            .field("stage_elapsed_sec", &self.stage_elapsed_sec)
            .field("total_elapsed_sec", &self.total_elapsed_sec)
            .field("has_active_player", &self.active_player.is_some())
            .field("has_video_frame", &self.has_video_frame)
            .field("frame_size", &(self.frame_width, self.frame_height))
            .finish()
    }
}

impl StartupIntroState {
    /// Creates a manual-frame startup intro state machine from `config` and `discovered` (does not
    /// spawn `ffmpeg` automatically; intended for unit tests pushing explicit video frames).
    pub fn new(config: StartupIntroConfig, discovered: DiscoveredStartupMovies) -> Self {
        let initial_stage = if config.should_bypass() {
            IntroStage::Complete
        } else {
            IntroStage::PublisherLogo
        };
        Self {
            config,
            discovered,
            stage: initial_stage,
            stage_elapsed_sec: 0.0,
            total_elapsed_sec: 0.0,
            auto_bink_playback: false,
            active_player: None,
            last_player_frame_index: None,
            frame_width: 0,
            frame_height: 0,
            frame_rgba: Vec::new(),
            has_video_frame: false,
            frame_generation: 0,
        }
    }

    /// Discovers installed Bink 1 startup movies under `install_root` and starts live
    /// [`BinkVideoPlayer`] playback for the first available stage.
    ///
    /// If `ffmpeg` is missing or no playable Bink 1 startup movie exists, transitions immediately
    /// to [`IntroStage::Complete`] (zero fake splash cards!).
    pub fn from_install(config: StartupIntroConfig, install_root: &Path) -> Self {
        let discovered = DiscoveredStartupMovies::discover(install_root);
        let mut state = Self::new(config, discovered);
        state.auto_bink_playback = true;
        if state.stage != IntroStage::Complete {
            if find_ffmpeg_executable().is_none() {
                state.stage = IntroStage::Complete;
            } else {
                state.start_or_skip_current_stage();
            }
        }
        state
    }

    /// Returns the active [`IntroStage`].
    pub const fn active_stage(&self) -> IntroStage {
        self.stage
    }

    /// Returns `true` once the startup intro sequence has reached [`IntroStage::Complete`].
    pub const fn is_complete(&self) -> bool {
        matches!(self.stage, IntroStage::Complete)
    }

    /// Returns `true` when a live [`BinkVideoPlayer`] is actively streaming the current stage.
    pub fn has_live_player(&self) -> bool {
        self.active_player.is_some()
    }

    /// Returns the discovered movie file path for the currently active stage, if installed.
    pub fn active_movie_path(&self) -> Option<&Path> {
        self.discovered
            .movie_for_stage(self.stage)
            .map(|m| m.path.as_path())
    }

    /// Returns the full discovered movie descriptor for the currently active stage, if installed.
    pub fn active_movie(&self) -> Option<&DiscoveredIntroMovie> {
        self.discovered.movie_for_stage(self.stage)
    }

    /// Returns the active [`StartupIntroConfig`].
    pub const fn config(&self) -> &StartupIntroConfig {
        &self.config
    }

    /// Returns the discovered movie inventory.
    pub const fn discovered(&self) -> &DiscoveredStartupMovies {
        &self.discovered
    }

    /// Seconds elapsed in the current [`IntroStage`].
    pub const fn stage_elapsed_sec(&self) -> f32 {
        self.stage_elapsed_sec
    }

    /// Total seconds elapsed across the entire intro sequence.
    pub const fn total_elapsed_sec(&self) -> f32 {
        self.total_elapsed_sec
    }

    /// Duration in seconds of the currently active `.bik` stage (from its Bink header).
    pub fn stage_duration_sec(&self) -> f32 {
        if self.stage == IntroStage::Complete {
            return 0.0;
        }
        if let Some(ref player) = self.active_player {
            let dur = player.header().duration_sec() as f32;
            if dur.is_finite() && dur > 0.1 {
                return dur;
            }
        }
        if let Some(movie) = self.discovered.movie_for_stage(self.stage)
            && let Some(hdr) = movie.header
            && hdr.duration_sec.is_finite()
            && hdr.duration_sec > 0.1
        {
            return hdr.duration_sec;
        }
        0.0
    }

    /// Normalized stage completion fraction (`0.0..=1.0`, NaN-safe).
    pub fn stage_progress(&self) -> f32 {
        if self.stage == IntroStage::Complete {
            return 1.0;
        }
        let dur = self.stage_duration_sec();
        if !dur.is_finite() || dur <= 0.0 {
            0.0
        } else {
            (self.stage_elapsed_sec / dur).clamp(0.0, 1.0)
        }
    }

    /// Waits up to `timeout` for the active `BinkVideoPlayer` to deliver its first decoded frame
    /// (useful for deterministic frame-0 captures and GPU tests).
    pub fn wait_for_first_frame(&mut self, timeout: Duration) -> bool {
        let Some(ref mut player) = self.active_player else {
            return self.has_video_frame;
        };
        if let Some(frame) = player.wait_for_frame(timeout).cloned() {
            self.last_player_frame_index = Some(frame.frame_index);
            return self.push_video_frame(frame.width, frame.height, &frame.rgba);
        }
        false
    }

    /// Advances the intro sequence by `dt_sec` seconds, polling the live [`BinkVideoPlayer`] for
    /// new RGBA8 frames and transitioning cleanly to the next movie once the active movie ends.
    ///
    /// Ignores negative or non-finite `dt_sec` safely (`0.0` still polls newly arrived frames).
    pub fn tick(&mut self, dt_sec: f32) -> IntroStage {
        if self.stage == IntroStage::Complete {
            return IntroStage::Complete;
        }
        let step = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(60.0)
        } else {
            0.0
        };
        self.stage_elapsed_sec += step;
        self.total_elapsed_sec += step;

        if self.active_player.is_some() {
            let polled = if let Some(ref mut player) = self.active_player {
                let maybe_frame = player.poll_frame().and_then(|f| {
                    if self.last_player_frame_index != Some(f.frame_index) {
                        Some(f.clone())
                    } else {
                        None
                    }
                });
                let finished = player.is_finished();
                (maybe_frame, finished)
            } else {
                (None, true)
            };

            if let Some(frame) = polled.0 {
                self.last_player_frame_index = Some(frame.frame_index);
                self.push_video_frame(frame.width, frame.height, &frame.rgba);
            }
            if polled.1 {
                self.advance_stage();
            }
            return self.stage;
        }

        // Manual-frame mode (tests pushing synthetic frames directly without `BinkVideoPlayer`).
        if self.auto_bink_playback {
            // No live player available -> skip immediately instead of showing a fake splash card!
            self.advance_stage();
            return self.stage;
        }
        let dur = self.stage_duration_sec();
        if dur > 0.0 && self.stage_elapsed_sec >= dur {
            self.advance_stage();
        }
        self.stage
    }

    /// Immediately skips the active movie (killing its `ffmpeg` child and silencing audio) and
    /// starts the next movie in sequence.
    pub fn skip_current(&mut self) -> IntroStage {
        if self.stage == IntroStage::Complete {
            return IntroStage::Complete;
        }
        self.advance_stage();
        self.stage
    }

    /// Immediately skips all remaining intro movies (killing any active `ffmpeg` child and
    /// silencing audio) and enters [`IntroStage::Complete`].
    pub fn skip_all(&mut self) {
        self.stop_active_player();
        self.stage = IntroStage::Complete;
        self.stage_elapsed_sec = 0.0;
        self.clear_video_frame();
    }

    /// Pushes one decoded RGBA8 video frame `(width, height, rgba)` into the active stage, reusing
    /// the internal byte buffer when dimensions stay constant. Returns `false` without mutating
    /// state if the intro is complete, dimensions are zero/oversized, or
    /// `rgba.len() != width * height * 4`.
    pub fn push_video_frame(&mut self, width: u32, height: u32, rgba: &[u8]) -> bool {
        if self.stage == IntroStage::Complete {
            return false;
        }
        if width == 0 || height == 0 || width > MAX_VIDEO_DIM || height > MAX_VIDEO_DIM {
            return false;
        }
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return false;
        };
        if rgba.len() != expected {
            return false;
        }
        self.frame_rgba.resize(expected, 0);
        self.frame_rgba.copy_from_slice(rgba);
        self.frame_width = width;
        self.frame_height = height;
        self.has_video_frame = true;
        self.frame_generation = self.frame_generation.wrapping_add(1);
        true
    }

    /// Clears any currently pushed video frame.
    pub fn clear_video_frame(&mut self) {
        self.has_video_frame = false;
        self.frame_width = 0;
        self.frame_height = 0;
        self.frame_generation = self.frame_generation.wrapping_add(1);
    }

    /// Returns the active pushed RGBA8 video frame `(width, height, rgba, generation)` if present.
    pub fn video_frame(&self) -> Option<(u32, u32, &[u8], u64)> {
        if !self.has_video_frame || self.frame_width == 0 || self.frame_height == 0 {
            return None;
        }
        let expected = (self.frame_width as usize)
            .checked_mul(self.frame_height as usize)?
            .checked_mul(4)?;
        if self.frame_rgba.len() != expected {
            return None;
        }
        Some((
            self.frame_width,
            self.frame_height,
            self.frame_rgba.as_slice(),
            self.frame_generation,
        ))
    }

    fn stop_active_player(&mut self) {
        if let Some(mut player) = self.active_player.take() {
            player.stop();
        }
        self.last_player_frame_index = None;
    }

    fn next_stage(&self, current: IntroStage) -> IntroStage {
        match current {
            IntroStage::PublisherLogo => IntroStage::DeveloperLogo,
            IntroStage::DeveloperLogo => IntroStage::NvidiaLogo,
            IntroStage::NvidiaLogo => {
                if self.config.play_attract {
                    IntroStage::AttractMovie
                } else {
                    IntroStage::Complete
                }
            }
            IntroStage::AttractMovie | IntroStage::Complete => IntroStage::Complete,
        }
    }

    fn start_or_skip_current_stage(&mut self) {
        self.stop_active_player();
        self.clear_video_frame();
        self.stage_elapsed_sec = 0.0;

        while self.stage != IntroStage::Complete {
            let Some(movie) = self.discovered.movie_for_stage(self.stage).cloned() else {
                // Missing `.bik` for this stage -> skip straight to the next stage (zero fake cards).
                self.stage = self.next_stage(self.stage);
                continue;
            };
            let opts = BinkVideoOptions {
                looping: false,
                enable_audio: self.config.enable_audio,
                volume: 1.0,
                start_sec: 0.0,
            };
            match BinkVideoPlayer::open(&movie.path, opts) {
                Ok(player) => {
                    self.active_player = Some(player);
                    return;
                }
                Err(err) => {
                    eprintln!(
                        "startup_intro: skipping {:?} ({}): {err}",
                        self.stage,
                        movie.path.display()
                    );
                    self.stage = self.next_stage(self.stage);
                }
            }
        }
    }

    fn advance_stage(&mut self) {
        self.stop_active_player();
        self.stage = self.next_stage(self.stage);
        self.stage_elapsed_sec = 0.0;
        self.clear_video_frame();
        if self.auto_bink_playback && self.stage != IntroStage::Complete {
            self.start_or_skip_current_stage();
        }
    }
}

impl Drop for StartupIntroState {
    fn drop(&mut self) {
        self.stop_active_player();
    }
}

/// Computes aspect-preserving `contain` destination rectangle `[u0, v0, u1, v1]` in normalized
/// screen UV space (`[0.0, 1.0]`) so live 16:9 intro videos never stretch or crop logos.
pub fn compute_video_contain_uv_rect(viewport: (u32, u32), video_size: (u32, u32)) -> [f32; 4] {
    let (vp_w, vp_h) = viewport;
    let (vid_w, vid_h) = video_size;
    if vp_w == 0 || vp_h == 0 || vid_w == 0 || vid_h == 0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let vp_aspect = (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0);
    let vid_aspect = (vid_w as f32 / vid_h as f32).clamp(0.1, 10.0);
    if (vp_aspect - vid_aspect).abs() <= 1.0e-4 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    if vp_aspect > vid_aspect {
        let frac_w = (vid_aspect / vp_aspect).clamp(0.02, 1.0);
        let pad_x = ((1.0 - frac_w) * 0.5).clamp(0.0, 0.49);
        [pad_x, 0.0, (1.0 - pad_x).clamp(pad_x + 0.01, 1.0), 1.0]
    } else {
        let frac_h = (vp_aspect / vid_aspect).clamp(0.02, 1.0);
        let pad_y = ((1.0 - frac_h) * 0.5).clamp(0.0, 0.49);
        [0.0, pad_y, 1.0, (1.0 - pad_y).clamp(pad_y + 0.01, 1.0)]
    }
}

/// Self-contained `wgpu` video presentation pass for real Borderlands 2 startup `.bik` movies
/// supporting both `Rgba8UnormSrgb` and `Rgba8Unorm` targets with zero per-frame `BindGroup` churn.
pub struct StartupIntroPass {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    _fallback_tex: wgpu::Texture,
    fallback_view: wgpu::TextureView,
    video_tex: Option<wgpu::Texture>,
    video_size: (u32, u32),
    uploaded_generation: u64,
    bound_to_video: bool,
    bind_group: wgpu::BindGroup,
    bind_group_rebuilds: u64,
    srgb_target: bool,
}

impl StartupIntroPass {
    /// Compiles the startup intro WGSL video pipeline and creates persistent GPU resources
    /// targeting `format` (handles both `Rgba8UnormSrgb` and linear `Rgba8Unorm` surfaces).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("startup intro video shader"),
            source: wgpu::ShaderSource::Wgsl(STARTUP_INTRO_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("startup intro bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(INTRO_UNIFORMS_BYTES),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("startup intro pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("startup intro pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("startup intro uniforms"),
            size: INTRO_UNIFORMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("startup intro video sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let fallback_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("startup intro fallback 1x1"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let fallback_view = fallback_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = Self::create_bind_group(
            device,
            &bind_group_layout,
            &uniforms,
            &fallback_view,
            &sampler,
        );

        Self {
            pipeline,
            bind_group_layout,
            uniforms,
            sampler,
            _fallback_tex: fallback_tex,
            fallback_view,
            video_tex: None,
            video_size: (0, 0),
            uploaded_generation: 0,
            bound_to_video: false,
            bind_group,
            bind_group_rebuilds: 0,
            srgb_target: format.is_srgb(),
        }
    }

    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        tex_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("startup intro bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(tex_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// Number of times the internal `BindGroup` had to be rebuilt (due to video resolution change
    /// or video-to-black toggle). Constant-resolution playback performs zero per-frame rebuilds.
    pub const fn bind_group_rebuilds(&self) -> u64 {
        self.bind_group_rebuilds
    }

    /// Returns `true` when a live video texture is currently bound.
    pub const fn has_live_video_texture(&self) -> bool {
        self.bound_to_video
    }

    /// Uploads one decoded RGBA8 video frame directly to the persistent GPU texture, reusing the
    /// texture and `BindGroup` whenever `(width, height)` is unchanged (zero per-frame churn).
    pub fn push_video_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> bool {
        if width == 0 || height == 0 || width > MAX_VIDEO_DIM || height > MAX_VIDEO_DIM {
            return false;
        }
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return false;
        };
        if rgba.len() != expected {
            return false;
        }
        let next_gen = self.uploaded_generation.wrapping_add(1).max(1);
        self.upload_video_frame_inner(device, queue, width, height, rgba, next_gen);
        true
    }

    fn upload_video_frame_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        rgba: &[u8],
        generation: u64,
    ) {
        let need_new_tex = self.video_tex.is_none() || self.video_size != (w, h);
        if need_new_tex {
            let size = wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            };
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("startup intro video frame"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.bind_group = Self::create_bind_group(
                device,
                &self.bind_group_layout,
                &self.uniforms,
                &view,
                &self.sampler,
            );
            self.video_tex = Some(tex);
            self.video_size = (w, h);
            self.bound_to_video = true;
            self.uploaded_generation = 0;
            self.bind_group_rebuilds = self.bind_group_rebuilds.saturating_add(1);
        } else if !self.bound_to_video
            && let Some(ref tex) = self.video_tex
        {
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.bind_group = Self::create_bind_group(
                device,
                &self.bind_group_layout,
                &self.uniforms,
                &view,
                &self.sampler,
            );
            self.bound_to_video = true;
            self.bind_group_rebuilds = self.bind_group_rebuilds.saturating_add(1);
        }

        if self.uploaded_generation != generation
            && let Some(ref tex) = self.video_tex
        {
            let size = wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(h),
                },
                size,
            );
            self.uploaded_generation = generation;
        }
    }

    fn sync_video_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        state: &StartupIntroState,
    ) -> Option<(u32, u32)> {
        let Some((w, h, rgba, generation)) = state.video_frame() else {
            if self.bound_to_video {
                self.bind_group = Self::create_bind_group(
                    device,
                    &self.bind_group_layout,
                    &self.uniforms,
                    &self.fallback_view,
                    &self.sampler,
                );
                self.bound_to_video = false;
                self.bind_group_rebuilds = self.bind_group_rebuilds.saturating_add(1);
            }
            return None;
        };
        self.upload_video_frame_inner(device, queue, w, h, rgba, generation);
        Some((w, h))
    }

    /// Encodes one fullscreen letterboxed video frame into `target` (pure matte black when no
    /// frame has arrived yet or the intro is complete — zero fake splash cards).
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        state: &StartupIntroState,
    ) {
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        let video_dims = self.sync_video_texture(device, queue, state);
        let vp_aspect = (size.0 as f32 / size.1 as f32).clamp(0.1, 10.0);
        let video_rect = match video_dims {
            Some(dims) => compute_video_contain_uv_rect(size, dims),
            None => [0.0, 0.0, 1.0, 1.0],
        };
        let active_fade = if state.is_complete() { 0.0 } else { 1.0 };

        let uniform_floats: [f32; 12] = [
            state.stage_elapsed_sec(),
            state.stage_progress(),
            state.active_stage().shader_id(),
            active_fade,
            if self.srgb_target { 1.0 } else { 0.0 },
            vp_aspect,
            if video_dims.is_some() { 1.0 } else { 0.0 },
            size.1 as f32,
            video_rect[0],
            video_rect[1],
            video_rect[2],
            video_rect[3],
        ];
        let mut uniform_bytes = [0u8; 48];
        for (idx, val) in uniform_floats.iter().enumerate() {
            uniform_bytes[idx * 4..(idx + 1) * 4].copy_from_slice(&val.to_le_bytes());
        }
        queue.write_buffer(&self.uniforms, 0, &uniform_bytes);

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("startup intro video pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bink_video::decode_bink1_single_frame;
    use crate::executor::block_on;
    use std::fs;
    use std::sync::{Arc, Mutex};

    fn make_synthetic_bink_header(
        magic: [u8; 4],
        frames: u32,
        width: u32,
        height: u32,
        fps_num: u32,
        fps_den: u32,
    ) -> [u8; 40] {
        let mut buf = [0u8; 40];
        buf[0..4].copy_from_slice(&magic);
        buf[8..12].copy_from_slice(&frames.to_le_bytes());
        buf[20..24].copy_from_slice(&width.to_le_bytes());
        buf[24..28].copy_from_slice(&height.to_le_bytes());
        buf[28..32].copy_from_slice(&fps_num.to_le_bytes());
        buf[32..36].copy_from_slice(&fps_den.to_le_bytes());
        buf
    }

    #[test]
    fn bink_header_parser_decodes_bink1_and_bink2_and_rejects_corrupt_inputs() {
        let b1 = make_synthetic_bink_header(*b"BIKi", 180, 1280, 720, 30, 1);
        let parsed1 = parse_bink_header(&b1).expect("valid Bink 1 header");
        assert!(!parsed1.is_bink2);
        assert_eq!(parsed1.width, 1280);
        assert_eq!(parsed1.height, 720);
        assert_eq!(parsed1.frame_count, 180);
        assert!((parsed1.duration_sec - 6.0).abs() < 1e-4);

        let b2 = make_synthetic_bink_header(*b"KB2j", 300, 3840, 2160, 30000, 1001);
        let parsed2 = parse_bink_header(&b2).expect("valid Bink 2 header");
        assert!(parsed2.is_bink2);
        assert_eq!(parsed2.width, 3840);
        assert_eq!(parsed2.height, 2160);
        assert!((parsed2.duration_sec - 10.01).abs() < 0.05);

        assert!(parse_bink_header(&b1[..16]).is_none());
        let bad_magic = make_synthetic_bink_header(*b"NOPE", 60, 1280, 720, 30, 1);
        assert!(parse_bink_header(&bad_magic).is_none());
        let zero_den = make_synthetic_bink_header(*b"BIKi", 60, 1280, 720, 30, 0);
        assert!(parse_bink_header(&zero_den).is_none());
        let zero_dim = make_synthetic_bink_header(*b"BIKi", 60, 0, 720, 30, 1);
        assert!(parse_bink_header(&zero_dim).is_none());
    }

    #[test]
    fn startup_movie_discovery_prefers_bink1_over_4k_and_skips_kb2() {
        let tmp = std::env::temp_dir().join(format!(
            "ow_startup_intro_discovery_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let movies = tmp.join("WillowGame").join("Movies");
        fs::create_dir_all(&movies).unwrap();

        let h_b1 = make_synthetic_bink_header(*b"BIKi", 164, 1280, 720, 30, 1);
        let h_b1_4k = make_synthetic_bink_header(*b"BIKi", 181, 1920, 1088, 30, 1);
        let h_kb2 = make_synthetic_bink_header(*b"KB2j", 240, 3840, 2160, 30, 1);

        // Publisher has both standard BIKi and 4K BIKi -> must prefer standard `2K_logo.bik`.
        fs::write(movies.join("2K_logo.bik"), h_b1).unwrap();
        fs::write(movies.join("2K_logo_4K.bik"), h_b1_4k).unwrap();
        // Developer has only standard BIKi.
        fs::write(movies.join("Gearbox_logo.bik"), h_b1).unwrap();
        // NVidia has BIKi standard + KB2j 4K -> must select BIKi `NVidia.bik`.
        fs::write(movies.join("NVidia.bik"), h_b1).unwrap();
        fs::write(movies.join("NVidia_4K.bik"), h_kb2).unwrap();
        // Attract has ONLY KB2j -> must be skipped (`None`).
        fs::write(movies.join("Attract_4K.bik"), h_kb2).unwrap();
        fs::write(movies.join("Attract.txt"), "1\n10,15,SyntheticCue\n").unwrap();
        fs::write(movies.join("Loading.bik"), h_b1).unwrap();
        fs::write(movies.join("Loading_4K.bik"), h_kb2).unwrap();

        let discovered = DiscoveredStartupMovies::discover(&tmp);
        assert!(discovered.movies_dir.is_some());

        let pub_mov = discovered.publisher_logo.as_ref().expect("2K_logo.bik");
        assert!(!pub_mov.is_4k_variant);
        assert!(
            pub_mov
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("2K_logo.bik")
        );

        let dev_mov = discovered.developer_logo.as_ref().expect("Gearbox_logo.bik");
        assert!(!dev_mov.is_4k_variant);
        assert!(
            dev_mov
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("Gearbox_logo.bik")
        );

        let nv_mov = discovered.nvidia_logo.as_ref().expect("NVidia.bik");
        assert!(!nv_mov.is_4k_variant);
        assert!(
            nv_mov
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("NVidia.bik")
        );

        // KB2-only Attract is rejected cleanly instead of failing at decode time.
        assert!(discovered.attract_movie.is_none());
        assert_eq!(
            discovered
                .loading_movie
                .as_ref()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str()),
            Some("Loading.bik")
        );

        // Missing folder degrades cleanly: `from_install` completes immediately (zero fake cards).
        let missing_state =
            StartupIntroState::from_install(StartupIntroConfig::standard(), &tmp.join("missing"));
        assert!(missing_state.is_complete());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn startup_intro_state_machine_handles_boot_order_skips_and_video_frames() {
        let mut discovered = DiscoveredStartupMovies::default();
        discovered.publisher_logo = Some(DiscoveredIntroMovie {
            stage: IntroStage::PublisherLogo,
            path: PathBuf::from("2K_logo.bik"),
            is_4k_variant: false,
            header: parse_bink_header(&make_synthetic_bink_header(*b"BIKi", 180, 1280, 720, 30, 1)),
            subtitle_script_path: None,
        });
        discovered.developer_logo = Some(DiscoveredIntroMovie {
            stage: IntroStage::DeveloperLogo,
            path: PathBuf::from("Gearbox_logo.bik"),
            is_4k_variant: false,
            header: parse_bink_header(&make_synthetic_bink_header(*b"BIKi", 180, 1280, 720, 30, 1)),
            subtitle_script_path: None,
        });
        discovered.nvidia_logo = Some(DiscoveredIntroMovie {
            stage: IntroStage::NvidiaLogo,
            path: PathBuf::from("NVidia.bik"),
            is_4k_variant: false,
            header: parse_bink_header(&make_synthetic_bink_header(*b"BIKi", 180, 1280, 720, 30, 1)),
            subtitle_script_path: None,
        });
        discovered.attract_movie = Some(DiscoveredIntroMovie {
            stage: IntroStage::AttractMovie,
            path: PathBuf::from("Attract.bik"),
            is_4k_variant: false,
            header: parse_bink_header(&make_synthetic_bink_header(*b"BIKi", 300, 1280, 720, 30, 1)),
            subtitle_script_path: None,
        });

        // 1. `skip_intro` and `instant_boot` start immediately at Complete.
        assert!(StartupIntroState::new(StartupIntroConfig::skipped(), discovered.clone()).is_complete());
        assert!(StartupIntroState::new(StartupIntroConfig::instant_boot(), discovered.clone()).is_complete());

        // 2. Standard order: PublisherLogo -> DeveloperLogo -> NvidiaLogo -> Complete.
        let mut state = StartupIntroState::new(StartupIntroConfig::standard(), discovered.clone());
        assert_eq!(state.active_stage(), IntroStage::PublisherLogo);
        assert_eq!(state.skip_current(), IntroStage::DeveloperLogo);
        assert_eq!(state.skip_current(), IntroStage::NvidiaLogo);
        assert_eq!(state.skip_current(), IntroStage::Complete);
        assert!(state.is_complete());

        // 3. Full attract order + `push_video_frame` validation + `skip_all`.
        let mut attract =
            StartupIntroState::new(StartupIntroConfig::with_attract(), discovered.clone());
        let frame_rgba = vec![200u8; 16 * 9 * 4];
        assert!(attract.push_video_frame(16, 9, &frame_rgba));
        assert!(attract.video_frame().is_some());
        assert!(!attract.push_video_frame(0, 9, &[]));
        assert!(!attract.push_video_frame(16, 9, &[0u8; 12]));

        assert_eq!(attract.skip_current(), IntroStage::DeveloperLogo);
        assert!(attract.video_frame().is_none());
        assert_eq!(attract.skip_current(), IntroStage::NvidiaLogo);
        assert_eq!(attract.skip_current(), IntroStage::AttractMovie);
        attract.skip_all();
        assert!(attract.is_complete());
        assert!(!attract.push_video_frame(16, 9, &frame_rgba));
    }

    #[test]
    fn startup_intro_wgpu_pass_renders_video_frames_with_zero_fake_splash_cards_and_zero_churn() {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        });
        let Some(adapter) = adapter else {
            return;
        };
        let Ok((device, queue)) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            return;
        };

        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (256u32, 144u32);
        let bytes_per_row = w * 4;

        let render_and_readback =
            |pass: &mut StartupIntroPass,
             target_tex: &wgpu::Texture,
             target_view: &wgpu::TextureView,
             readback: &wgpu::Buffer,
             state: &StartupIntroState|
             -> Vec<u8> {
                let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("startup intro readback encoder"),
                });
                pass.encode(&device, &queue, &mut encoder, target_view, (0, 0), state);
                pass.encode(&device, &queue, &mut encoder, target_view, (w, h), state);
                encoder.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        texture: target_tex,
                        mip_level: 0,
                        origin: wgpu::Origin3d::ZERO,
                        aspect: wgpu::TextureAspect::All,
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: readback,
                        layout: wgpu::TexelCopyBufferLayout {
                            offset: 0,
                            bytes_per_row: Some(bytes_per_row),
                            rows_per_image: Some(h),
                        },
                    },
                    wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                );
                queue.submit(std::iter::once(encoder.finish()));

                let slice = readback.slice(..);
                let (tx, rx) = std::sync::mpsc::channel();
                slice.map_async(wgpu::MapMode::Read, move |r| {
                    let _ = tx.send(r);
                });
                let _ = device.poll(wgpu::PollType::wait_indefinitely());
                rx.recv().unwrap().unwrap();
                let out = slice.get_mapped_range().expect("mapped intro readback").to_vec();
                readback.unmap();
                out
            };

        for format in [
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Rgba8Unorm,
        ] {
            let mut pass = StartupIntroPass::new(&device, format);
            let target_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("startup intro test target"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());
            let readback = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("startup intro readback buffer"),
                size: u64::from(bytes_per_row * h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            // 1. With no live video frame pushed, renders pure black (ZERO fake procedural splash cards!).
            let mut state = StartupIntroState::new(
                StartupIntroConfig::standard(),
                DiscoveredStartupMovies::default(),
            );
            let no_vid_px =
                render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            assert!(
                no_vid_px.chunks_exact(4).all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0),
                "without live video frame, must render pure black (zero fake splash cards) on {:?}",
                format
            );
            assert_eq!(pass.bind_group_rebuilds(), 0);

            // 2. Push 10 consecutive constant-resolution video frames -> 1 BindGroup rebuild, 0 churn.
            let mut green_frame = vec![0u8; 32 * 18 * 4];
            for px in green_frame.chunks_exact_mut(4) {
                px.copy_from_slice(&[24, 224, 96, 255]);
            }
            assert!(state.push_video_frame(32, 18, &green_frame));
            let vid_px = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            assert!(pass.has_live_video_texture());
            assert_eq!(pass.bind_group_rebuilds(), 1);

            let center_off = ((h as usize / 2) * (w as usize) + (w as usize / 2)) * 4;
            assert!(
                vid_px[center_off + 1] > vid_px[center_off].saturating_add(80)
                    && vid_px[center_off + 1] > vid_px[center_off + 2].saturating_add(40),
                "live video frame green channel must dominate center pixel on {:?}, got {:?}",
                format,
                &vid_px[center_off..center_off + 4]
            );

            for frame_idx in 0..9u8 {
                let b_val = 60u8.saturating_add(frame_idx.saturating_mul(16));
                for px in green_frame.chunks_exact_mut(4) {
                    px.copy_from_slice(&[24, 180, b_val, 255]);
                }
                assert!(state.push_video_frame(32, 18, &green_frame));
                let _ = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            }
            assert_eq!(pass.bind_group_rebuilds(), 1);

            // 3. Complete renders matte black.
            state.skip_all();
            let done_px = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            assert!(
                done_px.chunks_exact(4).all(|px| px[0] == 0 && px[1] == 0 && px[2] == 0),
                "completed intro stage must render clean matte black on {:?}",
                format
            );
        }

        let captured = errors.lock().unwrap();
        assert!(
            captured.is_empty(),
            "expected 0 wgpu validation errors in StartupIntroPass, got: {:?}",
            *captured
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 WillowGame/Movies/*.bik and streams live frames"]
    fn real_install_startup_intro_discovers_and_streams_bl2_bink1_movies() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(root.is_dir(), "BL2 install folder not found at {:?}", root);

        let discovered = DiscoveredStartupMovies::discover(&root);
        let pub_mov = discovered
            .publisher_logo
            .as_ref()
            .expect("2K_logo.bik must be discovered");
        let dev_mov = discovered
            .developer_logo
            .as_ref()
            .expect("Gearbox_logo.bik must be discovered");
        let nv_mov = discovered
            .nvidia_logo
            .as_ref()
            .expect("NVidia.bik must be discovered");
        let attr_mov = discovered
            .attract_movie
            .as_ref()
            .expect("Attract.bik must be discovered");
        assert!(discovered.loading_movie.is_some());

        // Verify live frame decode from 2K_logo.bik and Gearbox_logo.bik.
        let f_2k = decode_bink1_single_frame(&pub_mov.path, 2.5).expect("2K_logo frame");
        let f_gbx = decode_bink1_single_frame(&dev_mov.path, 3.0).expect("Gearbox_logo frame");
        assert_eq!((f_2k.width, f_2k.height), (1280, 720));
        assert_eq!((f_gbx.width, f_gbx.height), (1280, 720));

        // Live state machine (silent for test) opens 2K -> skips to Gearbox -> NVidia -> Attract -> Complete.
        let mut cfg = StartupIntroConfig::with_attract();
        cfg.enable_audio = false;
        let mut state = StartupIntroState::from_install(cfg, &root);
        assert_eq!(state.active_stage(), IntroStage::PublisherLogo);
        assert!(state.wait_for_first_frame(Duration::from_secs(5)));
        assert!(state.video_frame().is_some());
        assert_eq!(state.skip_current(), IntroStage::DeveloperLogo);
        assert_eq!(state.active_movie_path(), Some(dev_mov.path.as_path()));
        assert_eq!(state.skip_current(), IntroStage::NvidiaLogo);
        assert_eq!(state.active_movie_path(), Some(nv_mov.path.as_path()));
        assert_eq!(state.skip_current(), IntroStage::AttractMovie);
        assert_eq!(state.active_movie_path(), Some(attr_mov.path.as_path()));
        state.skip_all();
        assert!(state.is_complete());
    }
}
