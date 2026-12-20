//! Owner: lane W6-1 (`lane/w6-1-real-bl2-loading-screen-and-startup-intro`).
//! Authentic Borderlands 2 startup intro sequence (`2K_logo[_4K].bik` -> `Gearbox_logo[_4K].bik`
//! -> optional skippable `Attract[_4K].bik` -> `Complete`), dynamic movie discovery from the
//! player's own Borderlands 2 install, Bink 1/2 container header inspection, future live video
//! frame push hook (`push_video_frame`), and self-contained `wgpu` render pass
//! ([`StartupIntroPass`]) supporting both `Rgba8UnormSrgb` and `Rgba8Unorm` with zero per-frame
//! `BindGroup` churn.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Verification Status (`AGENTS.md` rules 1, 7, & 11):**
//! - **Observed read-only from installed Borderlands 2 `WillowGame/Movies/`:**
//!   - `2K_logo_4K.bik` (`BIKi`, `1920x1088`, 181 frames @ 30 fps) / `2K_logo.bik` (`BIKi`, `1280x720`, 164 frames)
//!   - `Gearbox_logo_4K.bik` (`BIKi`, `1920x1088`, 232 frames @ 30 fps) / `Gearbox_logo.bik` (`BIKi`, `1280x720`, 164 frames)
//!   - `Attract_4K.bik` (`KB2j`, `3840x2160`, 5459 frames @ 29.97 fps) / `Attract.bik` (`BIKi`, `1280x720`, 5460 frames) + `Attract.txt`
//!   - `Loading_4K.bik` (`KB2j`, `3840x2160`, 71 frames) / `Loading.bik` (`BIKi`, `1280x720`, 70 frames)
//! - **UNVERIFIED in the running game:** the clean-room animated Borderlands-styled splash title
//!   cards, fallback splash durations (`3.0 s` / `3.2 s` / `6.0 s`), fade envelope curves, skip
//!   prompt layout, and video letterbox framing are host-authored stand-ins until confirmed
//!   against a live `Borderlands2.exe` session or paired with a live Bink 1/2 decoder bridge.
//! - Zero Gearbox/2K assets, movie bytes, or game-derived payloads are embedded in this repository.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use ow_core::install;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};

use crate::loading_screen::resolve_movies_dir;
use crate::overlay::{Overlay, Rect};

/// Minimum valid Bink 1 (`BIK*`) / Bink 2 (`KB2*`) header bytes required to inspect resolution,
/// frame count, and frame rate.
const BINK_HEADER_MIN_BYTES: usize = 36;

/// Safety cap on pushed RGBA8 video frame dimensions (`8K` upper guard).
const MAX_VIDEO_DIM: u32 = 8192;

/// Uniform buffer size in bytes (`3 x vec4<f32>` = 48 bytes).
const INTRO_UNIFORMS_BYTES: u64 = 48;

/// Pre-allocated HUD rect scratch capacity on [`StartupIntroPass`] to avoid per-frame allocations
/// (**UNVERIFIED** host tuning).
const INTRO_HUD_SCRATCH_CAPACITY: usize = 3072;

/// Clean-room splash title card durations when no live video decoder frames are being pushed
/// (**UNVERIFIED** host stand-in timing).
pub const DEFAULT_PUBLISHER_CARD_DURATION_SEC: f32 = 3.0;
pub const DEFAULT_DEVELOPER_CARD_DURATION_SEC: f32 = 3.2;
pub const DEFAULT_ATTRACT_CARD_DURATION_SEC: f32 = 6.0;

/// Fade-in / fade-out duration in seconds at stage boundaries (**UNVERIFIED** host stand-in).
const STAGE_FADE_SEC: f32 = 0.35;

/// Comic ink & splash typography palette (**UNVERIFIED** host stand-in).
const INK_BLACK: [u8; 4] = [4, 6, 10, 248];
const SPLASH_GOLD: [u8; 4] = [250, 198, 44, 255];
const SPLASH_CRIMSON: [u8; 4] = [214, 38, 42, 255];
const SPLASH_CYAN: [u8; 4] = [64, 214, 250, 255];
const SPLASH_WHITE: [u8; 4] = [248, 250, 255, 255];
const SPLASH_SUBTEXT: [u8; 4] = [212, 224, 238, 255];
const SPLASH_OUTLINE: [u8; 4] = [5, 7, 12, 246];
const SPLASH_SHADOW: [u8; 4] = [3, 5, 10, 208];
const PROMPT_BG: [u8; 4] = [8, 12, 20, 226];
const PROMPT_BORDER: [u8; 4] = [250, 198, 44, 240];
const PROMPT_TEXT: [u8; 4] = [242, 246, 252, 255];
const BAR_TRACK: [u8; 4] = [14, 18, 28, 210];
const BAR_FILL: [u8; 4] = [250, 198, 44, 245];
const LETTERBOX_BLACK: [u8; 4] = [3, 4, 7, 255];

/// Self-contained WGSL shader rendering either a live pushed RGBA8 video frame (aspect-preserving
/// `contain` letterbox/pillarbox framing) or an animated clean-room Borderlands-styled splash
/// backdrop per [`IntroStage`] (**UNVERIFIED** host visual stand-in).
///
/// Every `pow()` base is strictly guarded with `max(..., 1e-6)` and every division is bounded so
/// zero `NaN` or `Inf` pixels can ever be emitted.
const STARTUP_INTRO_SHADER: &str = r#"
struct IntroUniforms {
    // x = stage_time_sec, y = stage_progress (0..1), z = stage_id (0=Pub, 1=Dev, 2=Attract, 3=Done), w = fade (0..1)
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

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    let t = u.stage_info.x;
    let progress = clamp(u.stage_info.y, 0.0, 1.0);
    let stage_id = u.stage_info.z;
    let fade = clamp(u.stage_info.w, 0.0, 1.0);
    let aspect = max(u.flags.y, 0.1);
    let height_px = max(u.flags.w, 1.0);

    // Always sample the video texture in uniform control flow for contain-fitted screen rect.
    let rect_span = max(u.video_rect.zw - u.video_rect.xy, vec2<f32>(0.0001));
    let local_uv = (in.uv - u.video_rect.xy) / rect_span;
    let clamped_uv = clamp(local_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let video_sample = textureSample(video_tex, video_sampler, clamped_uv);
    let inside_video = step(0.0, local_uv.x)
        * step(local_uv.x, 1.0)
        * step(0.0, local_uv.y)
        * step(local_uv.y, 1.0);
    let video_rgb = video_sample.rgb * inside_video;

    // Centered aspect-corrected coordinates for clean-room Borderlands-styled splash backdrop.
    let p = vec2<f32>((in.uv.x * 2.0 - 1.0) * aspect, in.uv.y * 2.0 - 1.0);
    let r = length(p);
    let safe_r = max(r, 0.0005);
    let angle = select(atan2(p.y, p.x), 0.0, r < 0.0005);

    // Animated diagonal comic spotlight sweep across the backdrop.
    let sweep_center = -1.35 + progress * 2.70;
    let diag = p.x * 0.72 + p.y * 0.38 - sweep_center;
    let sweep = exp(-diag * diag * 5.5) * 0.34;

    // Radial cel-shaded sunburst beams (all pow bases strictly guarded >= 1e-6).
    let ray_wave = 0.5 + 0.5 * cos(angle * 12.0 - t * 0.45);
    let rays = pow(max(ray_wave, 1e-6), 6.0) * smoothstep(0.18, 0.95, safe_r) * 0.24;

    // Subtle concentric comic ring pulse around the emblem focal center.
    let ring_dist = abs(safe_r - (0.52 + 0.04 * sin(t * 1.9)));
    let ring_glow = exp(-ring_dist * ring_dist * 42.0) * 0.28;

    // Stage-distinct clean-room Borderlands palettes (linear RGB; UNVERIFIED stand-in).
    var base_dark = vec3<f32>(0.015, 0.010, 0.014);
    var mid_glow = vec3<f32>(0.360, 0.030, 0.036);
    var accent_col = vec3<f32>(0.880, 0.220, 0.080);

    if (stage_id > 0.5 && stage_id < 1.5) {
        // DeveloperLogo: industrial warm gold & gunmetal comic workshop palette.
        base_dark = vec3<f32>(0.016, 0.014, 0.012);
        mid_glow = vec3<f32>(0.320, 0.195, 0.025);
        accent_col = vec3<f32>(0.960, 0.680, 0.110);
    } else if (stage_id >= 1.5 && stage_id < 2.5) {
        // AttractMovie: Pandora crimson-amber horizon with electric Vault rim.
        base_dark = vec3<f32>(0.012, 0.016, 0.032);
        mid_glow = vec3<f32>(0.340, 0.120, 0.035);
        accent_col = vec3<f32>(0.980, 0.560, 0.100);
    }

    let center_glow = exp(-safe_r * 1.65);
    let vig = 1.0 - smoothstep(0.55, 1.75, safe_r) * 0.68;
    let scan = 0.965 + 0.035 * sin(in.uv.y * height_px * 1.5707963);

    var splash = mix(base_dark, mid_glow, clamp(center_glow * 0.85, 0.0, 1.0));
    splash += accent_col * (sweep + rays + ring_glow);
    splash *= vig * scan;

    // Soft highlight rolloff.
    splash = splash / (splash + vec3<f32>(0.75, 0.75, 0.75)) * 1.32;
    splash = clamp(splash, vec3<f32>(0.0), vec3<f32>(1.0));

    // Completed stage renders clean matte black.
    let active_mask = select(1.0, 0.0, stage_id >= 2.5);
    var color = mix(splash, video_rgb, clamp(u.flags.z, 0.0, 1.0)) * fade * active_mask;

    // Encode linear -> sRGB only on linear targets (`Rgba8Unorm`); sRGB targets encode automatically.
    if (u.flags.x < 0.5) {
        let inv_gamma = vec3<f32>(1.0 / 2.2);
        let encoded = pow(max(color, vec3<f32>(1e-6)), inv_gamma);
        color = select(encoded, vec3<f32>(0.0), color <= vec3<f32>(1e-6));
    }

    return vec4<f32>(color, 1.0);
}
"#;

/// Ordered stages of the authentic Borderlands 2 startup intro sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntroStage {
    /// Publisher splash (`2K_logo_4K.bik` -> `2K_logo.bik`).
    PublisherLogo,
    /// Developer splash (`Gearbox_logo_4K.bik` -> `Gearbox_logo.bik`).
    DeveloperLogo,
    /// Optional skippable opening intro (`Attract_4K.bik` -> `Attract.bik`).
    AttractMovie,
    /// Intro finished; host proceeds to the main menu or map load.
    Complete,
}

impl IntroStage {
    /// Numeric shader identifier (`0.0`, `1.0`, `2.0`, `3.0`).
    const fn shader_id(self) -> f32 {
        match self {
            Self::PublisherLogo => 0.0,
            Self::DeveloperLogo => 1.0,
            Self::AttractMovie => 2.0,
            Self::Complete => 3.0,
        }
    }

    /// Clean-room fallback splash card duration when no live video stream is active (**UNVERIFIED**).
    pub const fn default_card_duration_sec(self) -> f32 {
        match self {
            Self::PublisherLogo => DEFAULT_PUBLISHER_CARD_DURATION_SEC,
            Self::DeveloperLogo => DEFAULT_DEVELOPER_CARD_DURATION_SEC,
            Self::AttractMovie => DEFAULT_ATTRACT_CARD_DURATION_SEC,
            Self::Complete => 0.0,
        }
    }

    /// Preferred (`_4K.bik`) and fallback (`.bik`) filenames inside `WillowGame/Movies/`.
    pub const fn movie_candidates(self) -> &'static [&'static str] {
        match self {
            Self::PublisherLogo => &["2K_logo_4K.bik", "2K_logo.bik"],
            Self::DeveloperLogo => &["Gearbox_logo_4K.bik", "Gearbox_logo.bik"],
            Self::AttractMovie => &["Attract_4K.bik", "Attract.bik"],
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
/// for unrecognized magic bytes, zero dimensions, or invalid frame rate fields.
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

/// Result of dynamically discovering startup movies inside `<BL2>/WillowGame/Movies/`
/// (preferring `_4K.bik` when installed, falling back to standard `.bik`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DiscoveredStartupMovies {
    pub movies_dir: Option<PathBuf>,
    pub publisher_logo: Option<DiscoveredIntroMovie>,
    pub developer_logo: Option<DiscoveredIntroMovie>,
    pub attract_movie: Option<DiscoveredIntroMovie>,
    pub loading_movie: Option<PathBuf>,
}

impl DiscoveredStartupMovies {
    /// Dynamically scans `<install_root>/WillowGame/Movies` (or Aspyr Linux lowercase equivalent,
    /// or a direct `Movies` directory) for Borderlands 2 startup `.bik` movies, preferring `_4K.bik`
    /// variants when available. Never panics on missing folders or partial installs.
    pub fn discover(install_root_or_movies: &Path) -> Self {
        let Some(movies_dir) = resolve_movies_dir(install_root_or_movies) else {
            return Self::default();
        };

        let find_stage = |stage: IntroStage, sub_txt: Option<&str>| -> Option<DiscoveredIntroMovie> {
            for &name in stage.movie_candidates() {
                if let Ok(Some(path)) = install::resolve_child(&movies_dir, name)
                    && path.is_file()
                {
                    let is_4k = name.to_ascii_lowercase().contains("_4k.");
                    let header = read_bink_header(&path);
                    let subtitle_script_path = sub_txt.and_then(|txt| {
                        install::resolve_child(&movies_dir, txt)
                            .ok()
                            .flatten()
                            .filter(|p| p.is_file())
                    });
                    return Some(DiscoveredIntroMovie {
                        stage,
                        path,
                        is_4k_variant: is_4k,
                        header,
                        subtitle_script_path,
                    });
                }
            }
            None
        };

        let loading_movie = ["Loading_4K.bik", "Loading.bik"].iter().find_map(|&name| {
            install::resolve_child(&movies_dir, name)
                .ok()
                .flatten()
                .filter(|p| p.is_file())
        });

        Self {
            movies_dir: Some(movies_dir.clone()),
            publisher_logo: find_stage(IntroStage::PublisherLogo, None),
            developer_logo: find_stage(IntroStage::DeveloperLogo, None),
            attract_movie: find_stage(IntroStage::AttractMovie, Some("Attract.txt")),
            loading_movie,
        }
    }

    /// Returns the discovered movie descriptor for `stage`, if installed.
    pub fn movie_for_stage(&self, stage: IntroStage) -> Option<&DiscoveredIntroMovie> {
        match stage {
            IntroStage::PublisherLogo => self.publisher_logo.as_ref(),
            IntroStage::DeveloperLogo => self.developer_logo.as_ref(),
            IntroStage::AttractMovie => self.attract_movie.as_ref(),
            IntroStage::Complete => None,
        }
    }
}

/// Configuration controlling Borderlands 2 startup intro playback (**UNVERIFIED** host flags).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupIntroConfig {
    /// Skips all startup intro stages immediately when `true`.
    pub skip_intro: bool,
    /// Plays the optional skippable opening `Attract[_4K].bik` stage after `Gearbox_logo`.
    pub play_attract: bool,
    /// Instant-boot fast path: bypasses startup logos straight into menu/gameplay when `true`.
    pub instant_boot: bool,
}

impl Default for StartupIntroConfig {
    fn default() -> Self {
        Self::standard()
    }
}

impl StartupIntroConfig {
    /// Standard authentic startup sequence: `2K_logo` -> `Gearbox_logo` -> `Complete`.
    pub const fn standard() -> Self {
        Self {
            skip_intro: false,
            play_attract: false,
            instant_boot: false,
        }
    }

    /// Full opening sequence including the skippable `Attract` movie.
    pub const fn with_attract() -> Self {
        Self {
            skip_intro: false,
            play_attract: true,
            instant_boot: false,
        }
    }

    /// Instant-boot configuration skipping the entire intro sequence.
    pub const fn instant_boot() -> Self {
        Self {
            skip_intro: false,
            play_attract: false,
            instant_boot: true,
        }
    }

    /// Explicit user skip configuration.
    pub const fn skipped() -> Self {
        Self {
            skip_intro: true,
            play_attract: false,
            instant_boot: false,
        }
    }

    /// Returns `true` when intro playback should be bypassed immediately.
    pub const fn should_bypass(self) -> bool {
        self.skip_intro || self.instant_boot
    }
}

/// Mutable state machine tracking the Borderlands 2 startup intro sequence, active discovered
/// movie path, skippable stage transitions, and optional pushed RGBA8 video frames from a future
/// live Bink 1/2 decoder bridge (**UNVERIFIED** host state machine).
#[derive(Debug, Clone)]
pub struct StartupIntroState {
    config: StartupIntroConfig,
    discovered: DiscoveredStartupMovies,
    stage: IntroStage,
    stage_elapsed_sec: f32,
    total_elapsed_sec: f32,
    // Reusable RGBA8 video frame buffer pushed by a future live Bink 1/2 decoder bridge.
    frame_width: u32,
    frame_height: u32,
    frame_rgba: Vec<u8>,
    has_video_frame: bool,
    frame_generation: u64,
}

impl StartupIntroState {
    /// Creates a new startup intro state machine from `config` and pre-discovered movies.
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
            frame_width: 0,
            frame_height: 0,
            frame_rgba: Vec::new(),
            has_video_frame: false,
            frame_generation: 0,
        }
    }

    /// Discovers installed startup movies under `install_root` and initializes the intro sequence.
    pub fn from_install(config: StartupIntroConfig, install_root: &Path) -> Self {
        let discovered = DiscoveredStartupMovies::discover(install_root);
        Self::new(config, discovered)
    }

    /// Returns the active [`IntroStage`].
    pub const fn active_stage(&self) -> IntroStage {
        self.stage
    }

    /// Returns `true` once the startup intro sequence has reached [`IntroStage::Complete`].
    pub const fn is_complete(&self) -> bool {
        matches!(self.stage, IntroStage::Complete)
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

    /// Duration in seconds of the currently active stage: uses the discovered `.bik` header
    /// duration when live video frames are actively pushed, otherwise uses the snappy clean-room
    /// splash title card duration (**UNVERIFIED** stand-in timing).
    pub fn stage_duration_sec(&self) -> f32 {
        if self.stage == IntroStage::Complete {
            return 0.0;
        }
        if self.has_video_frame
            && let Some(movie) = self.discovered.movie_for_stage(self.stage)
            && let Some(hdr) = movie.header
            && hdr.duration_sec.is_finite()
            && hdr.duration_sec > 0.25
        {
            return hdr.duration_sec;
        }
        self.stage.default_card_duration_sec()
    }

    /// Normalized stage completion fraction (`0.0..=1.0`, NaN-safe).
    pub fn stage_progress(&self) -> f32 {
        if self.stage == IntroStage::Complete {
            return 1.0;
        }
        let dur = self.stage_duration_sec();
        if !dur.is_finite() || dur <= 0.0 {
            1.0
        } else {
            (self.stage_elapsed_sec / dur).clamp(0.0, 1.0)
        }
    }

    /// Smooth fade envelope (`0.0..=1.0`) at the start and end of each stage (**UNVERIFIED**).
    pub fn stage_fade_factor(&self) -> f32 {
        if self.stage == IntroStage::Complete {
            return 0.0;
        }
        let dur = self.stage_duration_sec().max(0.01);
        let fade_window = STAGE_FADE_SEC.min(dur * 0.35);
        let fade_in = (self.stage_elapsed_sec / fade_window).clamp(0.0, 1.0);
        let remaining = (dur - self.stage_elapsed_sec).max(0.0);
        let fade_out = (remaining / fade_window).clamp(0.0, 1.0);
        fade_in.min(fade_out)
    }

    /// Advances the intro sequence by `dt_sec` seconds, transitioning cleanly to the next stage
    /// once the active stage finishes. Ignores negative, zero, or non-finite steps safely.
    pub fn tick(&mut self, dt_sec: f32) -> IntroStage {
        if self.stage == IntroStage::Complete || !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.stage;
        }
        let step = dt_sec.min(600.0);
        self.stage_elapsed_sec += step;
        self.total_elapsed_sec += step;
        let dur = self.stage_duration_sec();
        if dur <= 0.0 || self.stage_elapsed_sec >= dur {
            self.advance_stage();
        }
        self.stage
    }

    /// Immediately skips the active stage and advances to the next stage in sequence (clearing any
    /// previously pushed video frame so stale frames never flash across stage transitions).
    pub fn skip_current(&mut self) -> IntroStage {
        if self.stage == IntroStage::Complete {
            return IntroStage::Complete;
        }
        self.advance_stage();
        self.stage
    }

    /// Immediately skips all remaining intro stages and enters [`IntroStage::Complete`].
    pub fn skip_all(&mut self) {
        self.stage = IntroStage::Complete;
        self.stage_elapsed_sec = 0.0;
        self.clear_video_frame();
    }

    /// Future live Bink 1/2 video decoder hook: pushes one decoded RGBA8 video frame `(width,
    /// height, rgba)` into the active stage, reusing the internal byte buffer when dimensions stay
    /// constant. Returns `false` without mutating state if the intro is complete, dimensions are
    /// zero/oversized, or `rgba.len() != width * height * 4`.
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

    /// Clears any currently pushed video frame, reverting to the animated splash card fallback.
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

    fn advance_stage(&mut self) {
        self.stage = match self.stage {
            IntroStage::PublisherLogo => IntroStage::DeveloperLogo,
            IntroStage::DeveloperLogo => {
                if self.config.play_attract {
                    IntroStage::AttractMovie
                } else {
                    IntroStage::Complete
                }
            }
            IntroStage::AttractMovie | IntroStage::Complete => IntroStage::Complete,
        };
        self.stage_elapsed_sec = 0.0;
        self.clear_video_frame();
    }
}

/// Computes aspect-preserving `contain` destination rectangle `[u0, v0, u1, v1]` in normalized
/// screen UV space (`[0.0, 1.0]`) so live 16:9 / 4K intro videos never stretch or crop logos.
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
        // Viewport wider than video -> pillarbox symmetrically on X.
        let frac_w = (vid_aspect / vp_aspect).clamp(0.02, 1.0);
        let pad_x = ((1.0 - frac_w) * 0.5).clamp(0.0, 0.49);
        [pad_x, 0.0, (1.0 - pad_x).clamp(pad_x + 0.01, 1.0), 1.0]
    } else {
        // Viewport taller than video -> letterbox symmetrically on Y.
        let frac_h = (vp_aspect / vid_aspect).clamp(0.02, 1.0);
        let pad_y = ((1.0 - frac_h) * 0.5).clamp(0.0, 0.49);
        [0.0, pad_y, 1.0, (1.0 - pad_y).clamp(pad_y + 0.01, 1.0)]
    }
}

// -----------------------------------------------------------------------------------------------
// Clean-room splash title card geometry & comic typography (`UNVERIFIED` host stand-in)
// -----------------------------------------------------------------------------------------------

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'A' => [0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'B' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110],
        'C' => [0b01110, 0b10001, 0b10000, 0b10000, 0b10000, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'E' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111],
        'F' => [0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000],
        'G' => [0b01110, 0b10001, 0b10000, 0b10111, 0b10001, 0b10001, 0b01111],
        'H' => [0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'J' => [0b00111, 0b00010, 0b00010, 0b00010, 0b00010, 0b10010, 0b01100],
        'K' => [0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001],
        'L' => [0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111],
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'N' => [0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'P' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000],
        'Q' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101],
        'R' => [0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        'U' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'V' => [0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100],
        'W' => [0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'Y' => [0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100],
        'Z' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111],
        '0' => [0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110],
        '1' => [0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        '2' => [0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        '4' => [0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010],
        '5' => [0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110],
        '6' => [0b01110, 0b10000, 0b11110, 0b10001, 0b10001, 0b10001, 0b01110],
        '7' => [0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000],
        '8' => [0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110],
        '9' => [0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '-' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        _ => [0; 7],
    }
}

fn text_width_5x7(text: &str, scale: f32) -> f32 {
    let count = text.chars().count();
    if count == 0 {
        0.0
    } else {
        (count as f32) * 6.0 * scale - scale
    }
}

fn modulate_alpha(color: [u8; 4], alpha_scale: f32) -> [u8; 4] {
    let s = if alpha_scale.is_finite() {
        alpha_scale.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let a = ((f32::from(color[3]) * s) + 0.5).floor().clamp(0.0, 255.0) as u8;
    [color[0], color[1], color[2], a]
}

fn push_bitmap_text_runs(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    scale: f32,
    expand: f32,
    text: &str,
    color: [u8; 4],
) {
    if color[3] == 0 {
        return;
    }
    let mut cursor_x = x0;
    let advance = 6.0 * scale;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            if bits == 0 {
                continue;
            }
            let py0 = y0 + (ry as f32) * scale - expand;
            let py1 = y0 + (ry as f32 + 1.0) * scale + expand;
            let mut col = 0u8;
            while col < 5 {
                let mask = 1u8 << (4 - col);
                if (bits & mask) != 0 {
                    let start = col;
                    while col < 5 && (bits & (1u8 << (4 - col))) != 0 {
                        col += 1;
                    }
                    out.push(Rect::new(
                        cursor_x + f32::from(start) * scale - expand,
                        py0,
                        cursor_x + f32::from(col) * scale + expand,
                        py1,
                        color,
                    ));
                } else {
                    col += 1;
                }
            }
        }
        cursor_x += advance;
    }
}

fn push_outlined_text(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    scale: f32,
    text: &str,
    color: [u8; 4],
    fade: f32,
) {
    if text.is_empty() || fade <= 0.01 {
        return;
    }
    let outline_pad = (scale * 0.42).clamp(0.85, 2.6);
    let shadow = (scale * 0.65).clamp(1.0, 3.0);
    push_bitmap_text_runs(
        out,
        x0 + shadow,
        y0 + shadow,
        scale,
        outline_pad * 0.4,
        text,
        modulate_alpha(SPLASH_SHADOW, fade),
    );
    push_bitmap_text_runs(
        out,
        x0,
        y0,
        scale,
        outline_pad,
        text,
        modulate_alpha(SPLASH_OUTLINE, fade),
    );
    push_bitmap_text_runs(out, x0, y0, scale, 0.0, text, modulate_alpha(color, fade));
}

fn push_outlined_segment(
    out: &mut Vec<Rect>,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    thickness: f32,
    color: [u8; 4],
    fade: f32,
) {
    let dx = bx - ax;
    let dy = by - ay;
    let dist = sqrt_f64(f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy)) as f32;
    let half = (thickness * 0.5).max(1.0);
    let step = (thickness * 0.5).max(1.2);
    let count = ((dist / step).ceil() as usize).clamp(1, 28);
    let ink_col = modulate_alpha(INK_BLACK, fade);
    let fill_col = modulate_alpha(color, fade);
    let oh = half + 1.5;
    for i in 0..=count {
        let t = (i as f32) / (count as f32);
        let px = ax + dx * t;
        let py = ay + dy * t;
        out.push(Rect::new(px - oh, py - oh, px + oh, py + oh, ink_col));
    }
    for i in 0..=count {
        let t = (i as f32) / (count as f32);
        let px = ax + dx * t;
        let py = ay + dy * t;
        out.push(Rect::new(px - half, py - half, px + half, py + half, fill_col));
    }
}

/// Draws a clean-room geometric stage emblem (crimson diamond frame for Publisher, rotating cog
/// ring for Developer, Vault arch emblem for Attract; **UNVERIFIED** host visual stand-in).
fn push_stage_emblem(
    out: &mut Vec<Rect>,
    stage: IntroStage,
    cx: f32,
    cy: f32,
    radius: f32,
    elapsed_sec: f32,
    fade: f32,
) {
    if !radius.is_finite() || radius < 12.0 || fade <= 0.01 {
        return;
    }
    let ink = modulate_alpha(INK_BLACK, fade);
    let safe_t = if elapsed_sec.is_finite() && elapsed_sec >= 0.0 {
        elapsed_sec
    } else {
        0.0
    };

    match stage {
        IntroStage::PublisherLogo => {
            // Bold comic-inked crimson shield frame with twin horizontal accent wings.
            let bw = radius * 1.45;
            let bh = radius * 0.92;
            let stroke = (radius * 0.14).clamp(2.5, 6.0);
            out.push(Rect::new(
                cx - bw - 3.0,
                cy - bh - 3.0,
                cx + bw + 3.0,
                cy + bh + 3.0,
                ink,
            ));
            out.push(Rect::new(
                cx - bw,
                cy - bh,
                cx + bw,
                cy + bh,
                modulate_alpha([24, 10, 14, 240], fade),
            ));
            let rim = modulate_alpha(SPLASH_CRIMSON, fade);
            out.push(Rect::new(cx - bw, cy - bh, cx + bw, cy - bh + stroke, rim));
            out.push(Rect::new(cx - bw, cy + bh - stroke, cx + bw, cy + bh, rim));
            out.push(Rect::new(cx - bw, cy - bh, cx - bw + stroke, cy + bh, rim));
            out.push(Rect::new(cx + bw - stroke, cy - bh, cx + bw, cy + bh, rim));
            // Inner gold corner pips.
            let pip = (stroke * 1.4).max(4.0);
            let gold = modulate_alpha(SPLASH_GOLD, fade);
            out.push(Rect::new(cx - bw + stroke, cy - bh + stroke, cx - bw + stroke + pip, cy - bh + stroke + pip, gold));
            out.push(Rect::new(cx + bw - stroke - pip, cy + bh - stroke - pip, cx + bw - stroke, cy + bh - stroke, gold));
        }
        IntroStage::DeveloperLogo => {
            // Animated clean-room industrial gear-tooth ring in Borderlands gold.
            let teeth = 12usize;
            let spin = f64::from(safe_t) * 0.85;
            let ring_r = radius * 0.88;
            let tooth_r = radius * 1.06;
            let pip_half = (radius * 0.13).clamp(2.5, 6.5);
            let gold = modulate_alpha(SPLASH_GOLD, fade);
            for i in 0..teeth {
                let a = spin + ((i as f64) / (teeth as f64)) * std::f64::consts::TAU;
                let tx = cx + (cos_f64(a) as f32) * tooth_r;
                let ty = cy + (sin_f64(a) as f32) * tooth_r;
                out.push(Rect::new(tx - pip_half - 1.5, ty - pip_half - 1.5, tx + pip_half + 1.5, ty + pip_half + 1.5, ink));
                out.push(Rect::new(tx - pip_half, ty - pip_half, tx + pip_half, ty + pip_half, gold));
            }
            // Inner ring pips.
            let segs = 20usize;
            let rim_half = (radius * 0.09).clamp(2.0, 4.5);
            let steel = modulate_alpha([196, 208, 222, 245], fade);
            for i in 0..segs {
                let a = -spin * 0.5 + ((i as f64) / (segs as f64)) * std::f64::consts::TAU;
                let px = cx + (cos_f64(a) as f32) * ring_r;
                let py = cy + (sin_f64(a) as f32) * ring_r;
                out.push(Rect::new(px - rim_half - 1.0, py - rim_half - 1.0, px + rim_half + 1.0, py + rim_half + 1.0, ink));
                out.push(Rect::new(px - rim_half, py - rim_half, px + rim_half, py + rim_half, steel));
            }
        }
        IntroStage::AttractMovie => {
            // Iconic Borderlands Vault ring + inverted-V arch in crimson/gold.
            let segs = 24usize;
            let ring_r = radius * 0.94;
            let dot_half = (radius * 0.10).clamp(2.2, 5.2);
            let ring_col = modulate_alpha(SPLASH_CRIMSON, fade);
            for i in 0..segs {
                let a = ((i as f64) / (segs as f64)) * std::f64::consts::TAU;
                let px = cx + (cos_f64(a) as f32) * ring_r;
                let py = cy + (sin_f64(a) as f32) * ring_r;
                out.push(Rect::new(px - dot_half - 1.5, py - dot_half - 1.5, px + dot_half + 1.5, py + dot_half + 1.5, ink));
                out.push(Rect::new(px - dot_half, py - dot_half, px + dot_half, py + dot_half, ring_col));
            }
            let strut = (radius * 0.18).clamp(3.0, 7.5);
            push_outlined_segment(
                out,
                cx - radius * 0.58,
                cy + radius * 0.56,
                cx,
                cy - radius * 0.68,
                strut,
                SPLASH_GOLD,
                fade,
            );
            push_outlined_segment(
                out,
                cx + radius * 0.58,
                cy + radius * 0.56,
                cx,
                cy - radius * 0.68,
                strut,
                SPLASH_GOLD,
                fade,
            );
        }
        IntroStage::Complete => {}
    }
}

/// Builds the comic-outlined splash title card and `[SPACE / ESC / CLICK] SKIP` prompt quads
/// strictly clamped inside `(0..width, 0..height)` (**UNVERIFIED** host visual stand-in).
pub fn build_intro_overlay_rects(
    viewport: (u32, u32),
    state: &StartupIntroState,
    out: &mut Vec<Rect>,
    text_scratch: &mut String,
) {
    out.clear();
    let (width, height) = viewport;
    if width == 0 || height == 0 || state.is_complete() {
        return;
    }

    let (w, h) = (width as f32, height as f32);
    let ui_scale = (h / 720.0).clamp(0.45, 1.8);
    let fade = state.stage_fade_factor();
    let has_video = state.video_frame().is_some();

    if !has_video {
        // Dramatic widescreen comic letterbox bars on the attract card.
        if state.active_stage() == IntroStage::AttractMovie {
            let bar_h = (h * 0.08).clamp(6.0, 96.0);
            out.push(Rect::new(0.0, 0.0, w, bar_h, LETTERBOX_BLACK));
            out.push(Rect::new(0.0, h - bar_h, w, h, LETTERBOX_BLACK));
        }

        let cx = w * 0.5;
        let emblem_r = (56.0 * ui_scale).clamp(18.0, h * 0.16);
        let emblem_cy = h * 0.36;
        push_stage_emblem(
            out,
            state.active_stage(),
            cx,
            emblem_cy,
            emblem_r,
            state.stage_elapsed_sec(),
            fade,
        );

        let (title, subtitle, accent) = match state.active_stage() {
            IntroStage::PublisherLogo => ("2K", "PRESENTS", SPLASH_CRIMSON),
            IntroStage::DeveloperLogo => ("GEARBOX SOFTWARE", "STUDIO INTRO", SPLASH_GOLD),
            IntroStage::AttractMovie => ("BORDERLANDS 2", "OPENING INTRO SEQUENCE", SPLASH_GOLD),
            IntroStage::Complete => ("", "", SPLASH_WHITE),
        };

        let title_scale = (5.2 * ui_scale).clamp(1.8, 7.6);
        let title_w = text_width_5x7(title, title_scale);
        let title_y = emblem_cy + emblem_r + (26.0 * ui_scale);
        push_outlined_text(
            out,
            (cx - title_w * 0.5).max(8.0),
            title_y,
            title_scale,
            title,
            SPLASH_WHITE,
            fade,
        );

        // Accent rule beneath title.
        let rule_hw = (title_w * 0.45).clamp(32.0, w * 0.32);
        let rule_y = title_y + 7.0 * title_scale + (12.0 * ui_scale);
        let rule_h = (3.5 * ui_scale).clamp(2.0, 5.5);
        out.push(Rect::new(
            cx - rule_hw - 1.5,
            rule_y - 1.5,
            cx + rule_hw + 1.5,
            rule_y + rule_h + 1.5,
            modulate_alpha(INK_BLACK, fade),
        ));
        out.push(Rect::new(
            cx - rule_hw,
            rule_y,
            cx + rule_hw,
            rule_y + rule_h,
            modulate_alpha(accent, fade),
        ));

        // Subtitle + optional discovered `.bik` metadata tag (own-words technical readout).
        let sub_scale = (2.0 * ui_scale).clamp(1.0, 3.2);
        let sub_y = rule_y + rule_h + (12.0 * ui_scale);
        text_scratch.clear();
        text_scratch.push_str(subtitle);
        if let Some(movie) = state.active_movie()
            && let Some(hdr) = movie.header
        {
            let _ = write!(text_scratch, " - {}X{}", hdr.width, hdr.height);
        }
        let sub_w = text_width_5x7(text_scratch, sub_scale);
        push_outlined_text(
            out,
            (cx - sub_w * 0.5).max(8.0),
            sub_y,
            sub_scale,
            text_scratch,
            SPLASH_SUBTEXT,
            fade,
        );
    }

    // Subtle bottom stage progress rail.
    let rail_margin = (w * 0.05).clamp(12.0, 64.0);
    let rail_h = (5.0 * ui_scale).clamp(3.0, 8.0);
    let rail_y1 = (h - (16.0 * ui_scale).clamp(8.0, 28.0)).max(rail_h + 2.0);
    let rail_y0 = rail_y1 - rail_h;
    let rail_w = (w - rail_margin * 2.0).max(8.0);
    out.push(Rect::new(
        rail_margin - 1.0,
        rail_y0 - 1.0,
        rail_margin + rail_w + 1.0,
        rail_y1 + 1.0,
        INK_BLACK,
    ));
    out.push(Rect::new(
        rail_margin,
        rail_y0,
        rail_margin + rail_w,
        rail_y1,
        BAR_TRACK,
    ));
    let fill_w = rail_w * state.stage_progress();
    if fill_w > 0.5 {
        let fill_col = if state.active_stage() == IntroStage::PublisherLogo {
            SPLASH_CRIMSON
        } else if state.active_stage() == IntroStage::AttractMovie {
            SPLASH_CYAN
        } else {
            BAR_FILL
        };
        out.push(Rect::new(
            rail_margin,
            rail_y0,
            rail_margin + fill_w,
            rail_y1,
            fill_col,
        ));
    }

    // Bottom-right `[SPACE / ESC / CLICK] SKIP` comic prompt pill with gentle breathing pulse.
    let prompt = "[SPACE / ESC / CLICK] SKIP";
    let prompt_scale = (1.55 * ui_scale).clamp(0.95, 2.3);
    let prompt_w = text_width_5x7(prompt, prompt_scale);
    let prompt_h = 7.0 * prompt_scale;
    let pad_x = (12.0 * ui_scale).clamp(6.0, 20.0);
    let pad_y = (7.0 * ui_scale).clamp(4.0, 12.0);
    let box_w = prompt_w + pad_x * 2.0;
    let box_h = prompt_h + pad_y * 2.0;
    let box_x1 = (w - rail_margin).max(box_w + 4.0);
    let box_x0 = (box_x1 - box_w).max(4.0);
    let box_y1 = (rail_y0 - (10.0 * ui_scale).clamp(5.0, 16.0)).max(box_h + 4.0);
    let box_y0 = (box_y1 - box_h).max(2.0);
    let pulse = 0.78 + 0.22 * (sin_f64(f64::from(state.total_elapsed_sec()) * 3.0) as f32);

    out.push(Rect::new(
        box_x0 - 2.0,
        box_y0 - 2.0,
        box_x1 + 2.0,
        box_y1 + 2.0,
        INK_BLACK,
    ));
    out.push(Rect::new(box_x0, box_y0, box_x1, box_y1, PROMPT_BG));
    out.push(Rect::new(
        box_x0,
        box_y0,
        box_x1,
        box_y0 + 2.0,
        modulate_alpha(PROMPT_BORDER, pulse),
    ));
    out.push(Rect::new(
        box_x0,
        box_y1 - 1.5,
        box_x1,
        box_y1,
        modulate_alpha(SPLASH_CYAN, 0.7),
    ));
    push_outlined_text(
        out,
        box_x0 + pad_x,
        box_y0 + pad_y,
        prompt_scale,
        prompt,
        PROMPT_TEXT,
        pulse,
    );

    // Clamp strictly inside `(0..w, 0..h)`.
    out.retain_mut(|r| {
        if !(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()) {
            return false;
        }
        r.x0 = r.x0.clamp(0.0, w);
        r.x1 = r.x1.clamp(0.0, w);
        r.y0 = r.y0.clamp(0.0, h);
        r.y1 = r.y1.clamp(0.0, h);
        r.x1 > r.x0 && r.y1 > r.y0
    });
}

/// Self-contained `wgpu` render pass for the Borderlands 2 startup intro sequence supporting both
/// `Rgba8UnormSrgb` and `Rgba8Unorm` targets with zero per-frame `BindGroup` churn (**UNVERIFIED**
/// host rendering pass).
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
    overlay: Overlay,
    srgb_target: bool,
    // Persistent CPU scratch keeping live intro frames strictly zero-allocation.
    hud_scratch: Vec<Rect>,
    text_scratch: String,
}

impl StartupIntroPass {
    /// Compiles the startup intro WGSL pipeline and creates persistent GPU resources targeting
    /// `format` (handles both `Rgba8UnormSrgb` and linear `Rgba8Unorm` surfaces).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("startup intro backdrop and video shader"),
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
        let overlay = Overlay::new(device, format);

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
            overlay,
            srgb_target: format.is_srgb(),
            hud_scratch: Vec::with_capacity(INTRO_HUD_SCRATCH_CAPACITY),
            text_scratch: String::with_capacity(128),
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
    /// or video-to-fallback toggle). Constant-resolution playback performs zero per-frame rebuilds.
    pub const fn bind_group_rebuilds(&self) -> u64 {
        self.bind_group_rebuilds
    }

    /// Returns `true` when a live pushed video texture is currently bound.
    pub const fn has_live_video_texture(&self) -> bool {
        self.bound_to_video
    }

    /// Synchronizes any newly pushed video frame from `state` into the persistent GPU texture,
    /// rebuilding the `BindGroup` ONLY when video dimensions change or when switching between live
    /// video and splash fallback (zero per-frame BindGroup churn).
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

        Some((w, h))
    }

    /// Encodes one startup intro frame (live pushed RGBA8 video frame OR animated clean-room
    /// Borderlands-styled splash title card + `[SPACE / ESC / CLICK] SKIP` prompt) into `target`.
    /// Handles zero-sized viewports cleanly without encoding a pass.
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

        let uniform_floats: [f32; 12] = [
            state.stage_elapsed_sec(),
            state.stage_progress(),
            state.active_stage().shader_id(),
            state.stage_fade_factor(),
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

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("startup intro backdrop pass"),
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

        build_intro_overlay_rects(size, state, &mut self.hud_scratch, &mut self.text_scratch);
        if !self.hud_scratch.is_empty() {
            self.overlay
                .encode(queue, encoder, target, size, &self.hud_scratch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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

        // Corrupt magic, truncated buffer, zero fps_den, or zero size must return None safely.
        assert!(parse_bink_header(&b1[..16]).is_none());
        let bad_magic = make_synthetic_bink_header(*b"NOPE", 60, 1280, 720, 30, 1);
        assert!(parse_bink_header(&bad_magic).is_none());
        let zero_den = make_synthetic_bink_header(*b"BIKi", 60, 1280, 720, 30, 0);
        assert!(parse_bink_header(&zero_den).is_none());
        let zero_dim = make_synthetic_bink_header(*b"BIKi", 60, 0, 720, 30, 1);
        assert!(parse_bink_header(&zero_dim).is_none());
    }

    #[test]
    fn startup_movie_discovery_prefers_4k_and_falls_back_to_standard_bik() {
        let tmp = std::env::temp_dir().join(format!(
            "ow_startup_intro_discovery_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let movies = tmp.join("WillowGame").join("Movies");
        fs::create_dir_all(&movies).unwrap();

        let h_hd = make_synthetic_bink_header(*b"BIKi", 150, 1280, 720, 30, 1);
        let h_4k = make_synthetic_bink_header(*b"KB2j", 240, 3840, 2160, 30, 1);

        // Publisher has both standard and 4K -> must prefer 4K.
        fs::write(movies.join("2K_logo.bik"), h_hd).unwrap();
        fs::write(movies.join("2K_logo_4K.bik"), h_4k).unwrap();
        // Developer has only standard -> must fall back cleanly.
        fs::write(movies.join("Gearbox_logo.bik"), h_hd).unwrap();
        // Attract has 4K + subtitle cue sheet.
        fs::write(movies.join("Attract_4K.bik"), h_4k).unwrap();
        fs::write(movies.join("Attract.txt"), "1\n10,15,SyntheticCue\n").unwrap();
        fs::write(movies.join("Loading.bik"), h_hd).unwrap();

        let discovered = DiscoveredStartupMovies::discover(&tmp);
        assert!(discovered.movies_dir.is_some());

        let pub_mov = discovered.publisher_logo.as_ref().expect("publisher movie");
        assert!(pub_mov.is_4k_variant);
        assert!(
            pub_mov
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("2K_logo_4K.bik")
        );
        assert_eq!(pub_mov.header.unwrap().width, 3840);

        let dev_mov = discovered.developer_logo.as_ref().expect("developer movie");
        assert!(!dev_mov.is_4k_variant);
        assert!(
            dev_mov
                .path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("Gearbox_logo.bik")
        );
        assert_eq!(dev_mov.header.unwrap().width, 1280);

        let attr_mov = discovered.attract_movie.as_ref().expect("attract movie");
        assert!(attr_mov.is_4k_variant);
        assert!(attr_mov.subtitle_script_path.is_some());
        assert!(discovered.loading_movie.is_some());

        // Missing folder returns empty discovery cleanly.
        let empty = DiscoveredStartupMovies::discover(&tmp.join("does_not_exist"));
        assert!(empty.movies_dir.is_none());
        assert!(empty.publisher_logo.is_none());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn startup_intro_state_machine_handles_configs_ticks_skips_and_video_frames() {
        let mut discovered = DiscoveredStartupMovies::default();
        discovered.publisher_logo = Some(DiscoveredIntroMovie {
            stage: IntroStage::PublisherLogo,
            path: PathBuf::from("2K_logo_4K.bik"),
            is_4k_variant: true,
            header: parse_bink_header(&make_synthetic_bink_header(*b"BIKi", 180, 1920, 1088, 30, 1)),
            subtitle_script_path: None,
        });
        discovered.developer_logo = Some(DiscoveredIntroMovie {
            stage: IntroStage::DeveloperLogo,
            path: PathBuf::from("Gearbox_logo_4K.bik"),
            is_4k_variant: true,
            header: parse_bink_header(&make_synthetic_bink_header(*b"BIKi", 210, 1920, 1088, 30, 1)),
            subtitle_script_path: None,
        });
        discovered.attract_movie = Some(DiscoveredIntroMovie {
            stage: IntroStage::AttractMovie,
            path: PathBuf::from("Attract_4K.bik"),
            is_4k_variant: true,
            header: parse_bink_header(&make_synthetic_bink_header(*b"KB2j", 300, 3840, 2160, 30, 1)),
            subtitle_script_path: None,
        });

        // 1. `skip_intro` and `instant_boot` start immediately at Complete.
        let skipped = StartupIntroState::new(StartupIntroConfig::skipped(), discovered.clone());
        assert!(skipped.is_complete());
        assert_eq!(skipped.active_stage(), IntroStage::Complete);
        assert!(skipped.active_movie_path().is_none());

        let instant = StartupIntroState::new(StartupIntroConfig::instant_boot(), discovered.clone());
        assert!(instant.is_complete());
        assert_eq!(instant.active_stage(), IntroStage::Complete);

        // 2. Standard sequence (`play_attract: false`): PublisherLogo -> DeveloperLogo -> Complete.
        let mut std_state =
            StartupIntroState::new(StartupIntroConfig::standard(), discovered.clone());
        assert_eq!(std_state.active_stage(), IntroStage::PublisherLogo);
        assert_eq!(std_state.active_movie_path(), Some(Path::new("2K_logo_4K.bik")));
        // Non-finite and negative ticks are ignored cleanly.
        assert_eq!(std_state.tick(f32::NAN), IntroStage::PublisherLogo);
        assert_eq!(std_state.tick(-2.0), IntroStage::PublisherLogo);
        assert_eq!(std_state.stage_elapsed_sec(), 0.0);

        // Advance through PublisherLogo -> DeveloperLogo -> Complete.
        assert_eq!(std_state.tick(1.5), IntroStage::PublisherLogo);
        assert!((std_state.stage_progress() - 0.5).abs() < 1e-4);
        assert_eq!(std_state.tick(2.0), IntroStage::DeveloperLogo);
        assert_eq!(std_state.active_movie_path(), Some(Path::new("Gearbox_logo_4K.bik")));
        assert_eq!(std_state.tick(3.5), IntroStage::Complete);
        assert!(std_state.is_complete());
        assert!(std_state.active_movie_path().is_none());

        // 3. Full attract sequence with `skip_current()`, `push_video_frame()`, and `skip_all()`.
        let mut attract_state =
            StartupIntroState::new(StartupIntroConfig::with_attract(), discovered.clone());
        let frame_rgba = vec![200u8; 16 * 9 * 4];
        assert!(attract_state.push_video_frame(16, 9, &frame_rgba));
        assert!(attract_state.video_frame().is_some());
        // With live video pushed, stage duration switches to the `.bik` header duration (6.0 s).
        assert!((attract_state.stage_duration_sec() - 6.0).abs() < 1e-3);
        // Invalid video frames are rejected without altering state.
        assert!(!attract_state.push_video_frame(0, 9, &[]));
        assert!(!attract_state.push_video_frame(16, 9, &[0u8; 12]));

        // `skip_current` advances to DeveloperLogo and clears stale PublisherLogo video frame.
        assert_eq!(attract_state.skip_current(), IntroStage::DeveloperLogo);
        assert!(attract_state.video_frame().is_none());
        assert_eq!(attract_state.skip_current(), IntroStage::AttractMovie);
        assert_eq!(attract_state.active_movie_path(), Some(Path::new("Attract_4K.bik")));
        attract_state.skip_all();
        assert!(attract_state.is_complete());
        // Pushing video frame once complete is safely refused.
        assert!(!attract_state.push_video_frame(16, 9, &frame_rgba));
    }

    #[test]
    fn startup_intro_wgpu_pass_readback_covers_srgb_linear_video_frames_and_zero_churn() {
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
                // Zero-size viewport must be a safe no-op.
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

            // 1. Render PublisherLogo, DeveloperLogo, and AttractMovie clean-room splash cards.
            let mut state = StartupIntroState::new(
                StartupIntroConfig::with_attract(),
                DiscoveredStartupMovies::default(),
            );
            state.tick(1.0); // mid-stage (fade = 1.0)
            let pub_px = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            let pub_lit = pub_px
                .chunks_exact(4)
                .filter(|px| px[0] > 18 || px[1] > 18 || px[2] > 18)
                .count();
            assert!(
                pub_lit > 4000,
                "PublisherLogo splash card must render visible content on {:?}, got {}",
                format,
                pub_lit
            );
            assert_eq!(pass.bind_group_rebuilds(), 0);

            state.skip_current();
            state.tick(1.2);
            let dev_px = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            assert_ne!(
                pub_px, dev_px,
                "DeveloperLogo splash card should differ visually from PublisherLogo on {:?}",
                format
            );
            assert_eq!(pass.bind_group_rebuilds(), 0);

            state.skip_current();
            state.tick(1.5);
            let attr_px = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            assert_ne!(
                dev_px, attr_px,
                "AttractMovie splash card should differ visually from DeveloperLogo on {:?}",
                format
            );

            // 2. Push 10 consecutive frames of constant-resolution video -> exactly 1 BindGroup
            //    rebuild on first frame, ZERO per-frame churn on frames 2..=10!
            let mut green_frame = vec![0u8; 32 * 18 * 4];
            for px in green_frame.chunks_exact_mut(4) {
                px.copy_from_slice(&[24, 224, 96, 255]);
            }
            assert!(state.push_video_frame(32, 18, &green_frame));
            let vid_px = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            assert!(pass.has_live_video_texture());
            assert_eq!(pass.bind_group_rebuilds(), 1);

            // Center pixel must clearly reflect the bright green live video frame.
            let center_off = ((h as usize / 2) * (w as usize) + (w as usize / 2)) * 4;
            assert!(
                vid_px[center_off + 1] > vid_px[center_off].saturating_add(80)
                    && vid_px[center_off + 1] > vid_px[center_off + 2].saturating_add(40),
                "live video frame green channel must dominate center pixel on {:?}, got {:?}",
                format,
                &vid_px[center_off..center_off + 4]
            );

            // Subsequent frames at same resolution must cause ZERO additional BindGroup rebuilds!
            for frame_idx in 0..9u8 {
                let b_val = 60u8.saturating_add(frame_idx.saturating_mul(16));
                for px in green_frame.chunks_exact_mut(4) {
                    px.copy_from_slice(&[24, 180, b_val, 255]);
                }
                assert!(state.push_video_frame(32, 18, &green_frame));
                let _ = render_and_readback(&mut pass, &target_tex, &target_view, &readback, &state);
            }
            assert_eq!(
                pass.bind_group_rebuilds(),
                1,
                "constant-resolution video frames must trigger ZERO per-frame BindGroup rebuilds"
            );

            // 3. Completed state renders cleanly to matte black.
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
    #[ignore = "reads the installed Borderlands 2 WillowGame/Movies/*.bik startup movies"]
    fn real_install_startup_intro_discovers_bl2_movies_and_headers() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(root.is_dir(), "BL2 install folder not found at {:?}", root);

        let discovered = DiscoveredStartupMovies::discover(&root);
        assert!(discovered.movies_dir.is_some());

        let pub_mov = discovered
            .publisher_logo
            .as_ref()
            .expect("2K_logo[_4K].bik must be discovered");
        let dev_mov = discovered
            .developer_logo
            .as_ref()
            .expect("Gearbox_logo[_4K].bik must be discovered");
        let attr_mov = discovered
            .attract_movie
            .as_ref()
            .expect("Attract[_4K].bik must be discovered");
        assert!(
            discovered.loading_movie.is_some(),
            "Loading[_4K].bik must be discovered"
        );

        let pub_hdr = pub_mov.header.expect("2K_logo Bink header must parse");
        let dev_hdr = dev_mov.header.expect("Gearbox_logo Bink header must parse");
        let attr_hdr = attr_mov.header.expect("Attract Bink header must parse");
        assert!(pub_hdr.width >= 1280 && pub_hdr.height >= 720 && pub_hdr.duration_sec > 1.0);
        assert!(dev_hdr.width >= 1280 && dev_hdr.height >= 720 && dev_hdr.duration_sec > 1.0);
        assert!(attr_hdr.width >= 1280 && attr_hdr.height >= 720 && attr_hdr.duration_sec > 30.0);

        let mut state = StartupIntroState::from_install(StartupIntroConfig::with_attract(), &root);
        assert_eq!(state.active_stage(), IntroStage::PublisherLogo);
        assert_eq!(state.active_movie_path(), Some(pub_mov.path.as_path()));
        assert_eq!(state.skip_current(), IntroStage::DeveloperLogo);
        assert_eq!(state.active_movie_path(), Some(dev_mov.path.as_path()));
        assert_eq!(state.skip_current(), IntroStage::AttractMovie);
        assert_eq!(state.active_movie_path(), Some(attr_mov.path.as_path()));
        state.skip_all();
        assert!(state.is_complete());

        eprintln!(
            "[real-install startup_intro] pub={:?} ({}x{}, {:?}s, 4k={}) dev={:?} ({}x{}, {:?}s, 4k={}) attract={:?} ({}x{}, {:?}s, bink2={}, txt={:?}) loading={:?}",
            pub_mov.path.file_name(),
            pub_hdr.width,
            pub_hdr.height,
            pub_hdr.duration_sec,
            pub_mov.is_4k_variant,
            dev_mov.path.file_name(),
            dev_hdr.width,
            dev_hdr.height,
            dev_hdr.duration_sec,
            dev_mov.is_4k_variant,
            attr_mov.path.file_name(),
            attr_hdr.width,
            attr_hdr.height,
            attr_hdr.duration_sec,
            attr_hdr.is_bink2,
            attr_mov.subtitle_script_path.as_ref().and_then(|p| p.file_name()),
            discovered.loading_movie.as_ref().and_then(|p| p.file_name()),
        );
    }
}
