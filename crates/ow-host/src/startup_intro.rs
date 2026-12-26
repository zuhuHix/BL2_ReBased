//! Owner: lane W6-1 / NEXT-1 / LOADING-EXACT-1.
//! Authentic Borderlands 2 `[FullScreenMovie]` startup intro sequence (`2K_logo.bik` ->
//! `Gearbox_logo.bik` -> `Loading.bik` — driven by the install's shipped read-only
//! `WillowGame/Config/DefaultEngine.ini`, NOT `NVidia.bik`), plus New Game `MegaIntro.bik` playback,
//! localized `$WillowBody` Bink skip prompt (`BinkSkipDelay` / `BinkSkipTimeout` /
//! `BinkSkipTextX` / `BinkSkipTextY` / `ConfirmSkipMovies`), and timed `Movies/*.txt` ->
//! `Subtitles.int` subtitles, backed by real Bink 1 (`.bik`) streaming playback via
//! [`crate::bink_video::BinkVideoPlayer`] and a fullscreen `wgpu` video presentation pass
//! ([`StartupIntroPass`]).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Verification Status (`AGENTS.md` rules 1, 7, 10, 11):**
//! - **Observed read-only from installed Borderlands 2 `WillowGame/Config/DefaultEngine.ini`:**
//!   - `[FullScreenMovie]`: `+StartupMovies=2K_logo`, `+StartupMovies=Gearbox_logo`,
//!     `+StartupMovies=Loading`; `+SkippableMovies=2K_logo,Gearbox_logo,NVidia,Attract,MegaIntro`;
//!     `+ConfirmSkipMovies=MegaIntro`; `BinkSkipTimeout=5.0`, `BinkSkipDelay=0.5`,
//!     `BinkSkipTextX=0.6`, `BinkSkipTextY=0.8`.
//! - **Observed read-only from installed Borderlands 2 `WillowGame/Movies/` & `Subtitles.int`:**
//!   - `2K_logo.bik` (`BIKi`, `1280x720`, 164 frames @ 29.997 fps, stereo audio)
//!   - `Gearbox_logo.bik` (`BIKi`, `1280x720`, 164 frames @ 29.68 fps, stereo audio)
//!   - `Loading.bik` (`BIKi`, `1280x720`, 70 frames @ 29.97 fps)
//!   - `MegaIntro.bik` + `MegaIntro.txt` (timed subtitle cues resolved from `Subtitles.int`)
//!   - `Attract.bik` + `Attract.txt` (timed subtitle cues resolved from `Subtitles.int`)
//!   - `Subtitles.int` `[Subtitles]`: `SkipMovie`, `SkipDisabledLoading`.
//! - **UNVERIFIED in the running game:** the exact font size / outline stroke of the skip prompt
//!   and timed movie subtitles in `StartupIntroPass` are host calibrations until confirmed in a
//!   live `Borderlands2.exe` session.
//! - **Zero fake procedural splash cards:** if local `ffmpeg` is absent or a stage's Bink 1 `.bik`
//!   file is missing, that stage skips cleanly (`Complete`) instead of showing fake placeholder
//!   splash cards or blocky 5x7 text overlays.
//! - Zero Gearbox/2K assets, video frames, verbatim game strings, or third-party binaries are
//!   embedded in this repository.

use std::fs::File;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use ow_assets::localization::decode_int_text;
use ow_core::install;

use crate::bink_video::{
    BinkSkipLocalizedText, BinkVideoOptions, BinkVideoPlayer, TimedMovieSubtitles,
    find_ffmpeg_executable, resolve_bink1_movie,
};
use crate::loading_screen::{
    Bl2FontFamily, OVERLAY_CANVAS_H, OVERLAY_CANVAS_W, OverlayCanvas, load_bl2_font_family,
    resolve_movies_dir, wrap_text_lines,
};

/// Minimum valid Bink 1 (`BIK*`) / Bink 2 (`KB2*`) header bytes required to inspect resolution,
/// frame count, and frame rate.
const BINK_HEADER_MIN_BYTES: usize = 36;

/// Safety cap on pushed RGBA8 video frame dimensions (`4096x4096` upper guard).
const MAX_VIDEO_DIM: u32 = 4096;

/// Safety cap on INI config file reads (2 MiB).
const MAX_INI_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Uniform buffer size in bytes (`4 x vec4<f32>` = 64 bytes).
const INTRO_UNIFORMS_BYTES: u64 = 64;

/// Clean fullscreen letterboxed/pillarboxed video presentation WGSL shader with optional
/// `$WillowBody` skip prompt & timed subtitle overlay (`overlay_tex`).
///
/// Renders ONLY real decoded video frames aspect-preserving (`contain`) on pure matte black —
/// zero fake procedural splash cards, zero sunburst stand-ins, and exact IEC 61966-2-1 sRGB
/// encoding on linear (`Rgba8Unorm`) render targets.
const STARTUP_INTRO_SHADER: &str = r#"
struct IntroUniforms {
    // x = stage_time_sec, y = stage_progress (0..1), z = stage_id, w = fade (0..1)
    stage_info: vec4<f32>,
    // x = srgb_target (1.0 if sRGB else 0.0), y = vp_aspect (w/h), z = has_video (0/1), w = has_overlay (0/1)
    flags: vec4<f32>,
    // xy = video_rect_min_uv, zw = video_rect_max_uv (contain letterbox/pillarbox bounds in screen UV)
    video_rect: vec4<f32>,
    // xy = overlay_rect_min_uv, zw = overlay_rect_max_uv (16:9 contain bounds matching video)
    overlay_rect: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: IntroUniforms;
@group(0) @binding(1) var video_tex: texture_2d<f32>;
@group(0) @binding(2) var video_sampler: sampler;
@group(0) @binding(3) var overlay_tex: texture_2d<f32>;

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

    var color = video_sample.rgb * inside_video * has_video;

    let ov_span = max(u.overlay_rect.zw - u.overlay_rect.xy, vec2<f32>(0.0001));
    let ov_local_uv = (in.uv - u.overlay_rect.xy) / ov_span;
    let ov_clamped = clamp(ov_local_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let ov_inside = step(0.0, ov_local_uv.x)
        * step(ov_local_uv.x, 1.0)
        * step(0.0, ov_local_uv.y)
        * step(ov_local_uv.y, 1.0);
    let ov_sample = textureSample(overlay_tex, video_sampler, ov_clamped);
    let ov_alpha = clamp(ov_sample.a * ov_inside * u.flags.w, 0.0, 1.0);
    color = mix(color, ov_sample.rgb, ov_alpha) * fade;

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

// ------------------------------------------------------------------------------------------------
// `[FullScreenMovie]` INI Config Parser (`DefaultEngine.ini` + optional `WillowEngine.ini`)
// ------------------------------------------------------------------------------------------------

/// Parsed `[FullScreenMovie]` settings from `WillowGame/Config/DefaultEngine.ini` (with optional
/// user `WillowEngine.ini` overrides).
#[derive(Debug, Clone, PartialEq)]
pub struct FullScreenMovieConfig {
    /// Ordered startup movie stems (`+StartupMovies`, e.g. `["2K_logo", "Gearbox_logo", "Loading"]`;
    /// note: real Borderlands 2 does NOT include `NVidia`!).
    pub startup_movies: Vec<String>,
    /// Movie stems that allow skipping (`+SkippableMovies`).
    pub skippable_movies: Vec<String>,
    /// Movie stems that require confirmation on first key press before skipping (`+ConfirmSkipMovies`,
    /// e.g. `["MegaIntro"]`).
    pub confirm_skip_movies: Vec<String>,
    /// Seconds at the start of a movie during which skip input is ignored (`BinkSkipDelay`, default `0.5`).
    pub bink_skip_delay: f32,
    /// Seconds the localized skip prompt stays visible before auto-hiding (`BinkSkipTimeout`, default `5.0`).
    pub bink_skip_timeout: f32,
    /// Normalized horizontal screen position (`0..1`) of the skip prompt (`BinkSkipTextX`, default `0.6`).
    pub bink_skip_text_x: f32,
    /// Normalized vertical screen position (`0..1`) of the skip prompt (`BinkSkipTextY`, default `0.8`).
    pub bink_skip_text_y: f32,
}

impl Default for FullScreenMovieConfig {
    fn default() -> Self {
        Self {
            startup_movies: vec![
                "2K_logo".to_string(),
                "Gearbox_logo".to_string(),
                "Loading".to_string(),
            ],
            skippable_movies: vec![
                "2K_logo".to_string(),
                "Gearbox_logo".to_string(),
                "NVidia".to_string(),
                "Attract".to_string(),
                "MegaIntro".to_string(),
            ],
            confirm_skip_movies: vec!["MegaIntro".to_string()],
            bink_skip_delay: 0.5,
            bink_skip_timeout: 5.0,
            bink_skip_text_x: 0.6,
            bink_skip_text_y: 0.8,
        }
    }
}

fn apply_full_screen_movie_ini(cfg: &mut FullScreenMovieConfig, text: &str, reset_arrays_on_first_hit: bool) {
    let mut in_section = false;
    let mut cleared_startup = false;
    let mut cleared_skippable = false;
    let mut cleared_confirm = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim().trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let section = inner.trim();
            in_section = section.eq_ignore_ascii_case("FullScreenMovie");
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once('=') else {
            continue;
        };
        let key_trimmed = raw_key.trim();
        let val = raw_val
            .split(';')
            .next()
            .unwrap_or("")
            .trim()
            .trim_matches('"')
            .trim();
        if key_trimmed.is_empty() {
            continue;
        }
        let first_ch = key_trimmed.chars().next().unwrap_or('\0');
        let (op, key_name) = match first_ch {
            '+' | '-' | '.' | '!' => (
                Some(first_ch),
                key_trimmed.strip_prefix(first_ch).unwrap_or("").trim(),
            ),
            _ => (None, key_trimmed),
        };
        let key_lower = key_name.to_ascii_lowercase();

        let update_list = |list: &mut Vec<String>, cleared_flag: &mut bool| {
            if op == Some('!') || (op.is_none() && !*cleared_flag && reset_arrays_on_first_hit) {
                list.clear();
                *cleared_flag = true;
            }
            if op == Some('!') {
                return;
            }
            if reset_arrays_on_first_hit && !*cleared_flag && matches!(op, Some('+') | Some('.')) {
                list.clear();
                *cleared_flag = true;
            }
            if val.is_empty() {
                return;
            }
            match op {
                Some('-') => {
                    list.retain(|entry| !entry.eq_ignore_ascii_case(val));
                }
                Some('+') | Some('.') | None => {
                    if !list.iter().any(|entry| entry.eq_ignore_ascii_case(val)) {
                        list.push(val.to_string());
                    }
                }
                _ => {}
            }
        };

        match key_lower.as_str() {
            "startupmovies" => update_list(&mut cfg.startup_movies, &mut cleared_startup),
            "skippablemovies" => update_list(&mut cfg.skippable_movies, &mut cleared_skippable),
            "confirmskipmovies" => update_list(&mut cfg.confirm_skip_movies, &mut cleared_confirm),
            "binkskipdelay" => {
                if let Ok(v) = val.parse::<f32>()
                    && v.is_finite()
                    && v >= 0.0
                {
                    cfg.bink_skip_delay = v.min(30.0);
                }
            }
            "binkskiptimeout" => {
                if let Ok(v) = val.parse::<f32>()
                    && v.is_finite()
                    && v >= 0.1
                {
                    cfg.bink_skip_timeout = v.min(60.0);
                }
            }
            "binkskiptextx" => {
                if let Ok(v) = val.parse::<f32>()
                    && v.is_finite()
                {
                    cfg.bink_skip_text_x = v.clamp(0.0, 0.95);
                }
            }
            "binkskiptexty" => {
                if let Ok(v) = val.parse::<f32>()
                    && v.is_finite()
                {
                    cfg.bink_skip_text_y = v.clamp(0.0, 0.95);
                }
            }
            _ => {}
        }
    }
}

impl FullScreenMovieConfig {
    /// Parses `[FullScreenMovie]` from `DefaultEngine.ini` text and optionally overlays user
    /// `WillowEngine.ini` overrides (`+` adds, `-` removes, `!` clears, bare key replaces).
    pub fn parse_ini(default_engine_ini: &str, user_willow_engine_ini: Option<&str>) -> Self {
        let mut cfg = Self::default();
        apply_full_screen_movie_ini(&mut cfg, default_engine_ini, true);
        if let Some(user_ini) = user_willow_engine_ini {
            apply_full_screen_movie_ini(&mut cfg, user_ini, false);
        }
        cfg
    }

    /// Loads `[FullScreenMovie]` from the install's shipped, read-only, size-capped
    /// `<install_root>/WillowGame/Config/DefaultEngine.ini` (`steamassets/` fallback on Aspyr
    /// layout). Does NOT read player config folders (`NATIVE_LOGIN_URL_CONFIG_INPUT.md` / `#537`).
    pub fn load_from_install(install_root: &Path) -> Self {
        let read_rel = |rel: &str| -> Option<String> {
            let path = install::resolve(install_root, rel).ok().flatten()?;
            let file = File::open(&path).ok()?;
            let meta = file.metadata().ok()?;
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INI_FILE_BYTES {
                return None;
            }
            let cap = usize::try_from(meta.len().min(MAX_INI_FILE_BYTES)).ok()?;
            let mut bytes = Vec::with_capacity(cap);
            file.take(MAX_INI_FILE_BYTES.saturating_add(1))
                .read_to_end(&mut bytes)
                .ok()?;
            if bytes.is_empty() || (bytes.len() as u64) > MAX_INI_FILE_BYTES {
                return None;
            }
            Some(decode_int_text(&bytes))
        };

        let default_ini = read_rel("WillowGame/Config/DefaultEngine.ini")
            .or_else(|| read_rel("steamassets/WillowGame/Config/DefaultEngine.ini"));

        match default_ini {
            Some(def) => Self::parse_ini(&def, None),
            None => Self::default(),
        }
    }

    /// Returns the one-shot startup logo movie stems before the trailing looping loading movie
    /// (`["2K_logo", "Gearbox_logo"]` in stock Borderlands 2 — per `DefaultEngine.ini`, the last
    /// entry in `StartupMovies` is the generic looping loading movie `"Loading"`).
    pub fn startup_intro_stems(&self) -> &[String] {
        if let Some(last) = self.startup_movies.last()
            && last.eq_ignore_ascii_case("Loading")
        {
            return &self.startup_movies[..self.startup_movies.len() - 1];
        }
        &self.startup_movies
    }

    /// Returns the looping loading movie stem from `StartupMovies` (e.g. `Some("Loading")`).
    pub fn loading_movie_stem(&self) -> Option<&str> {
        self.startup_movies
            .last()
            .filter(|s| s.eq_ignore_ascii_case("Loading"))
            .map(String::as_str)
    }

    /// Returns `true` when `movie_stem` is listed in `+SkippableMovies`.
    pub fn is_skippable(&self, movie_stem: &str) -> bool {
        self.skippable_movies
            .iter()
            .any(|s| s.eq_ignore_ascii_case(movie_stem))
    }

    /// Returns `true` when `movie_stem` is listed in `+ConfirmSkipMovies` (e.g. `MegaIntro`).
    pub fn requires_confirm_skip(&self, movie_stem: &str) -> bool {
        self.confirm_skip_movies
            .iter()
            .any(|s| s.eq_ignore_ascii_case(movie_stem))
    }
}

/// Kind of player input received during a `.bik` movie for skip handling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipInputKind {
    /// Explicit Escape / cancel / confirm-skip key press.
    Escape,
    /// Any other key press or mouse click (shows the localized skip prompt or confirms skip).
    OtherKeyOrClick,
}

/// Result of feeding a skip input into [`BinkSkipPromptState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkipInputOutcome {
    /// Ignored because `movie_elapsed_sec < BinkSkipDelay` (`0.5 s`).
    IgnoredDelay,
    /// Displays the localized `Subtitles.int` `SkipMovie` prompt at `(BinkSkipTextX, BinkSkipTextY)`
    /// for `BinkSkipTimeout` (`5.0 s`).
    ShowPrompt(String),
    /// Displays the localized `Subtitles.int` `SkipDisabledLoading` prompt (unskippable or still loading).
    ShowDisabledLoading(String),
    /// Confirmed skip — caller should advance past the active movie cleanly!
    SkipMovie,
}

/// Authentic Borderlands 2 Bink skip prompt state machine (`BinkSkipDelay`, `BinkSkipTimeout`,
/// `SkippableMovies`, `ConfirmSkipMovies`).
#[derive(Debug, Clone, PartialEq)]
pub struct BinkSkipPromptState {
    movie_elapsed_sec: f32,
    prompt_remaining_sec: f32,
    prompt_text: Option<String>,
    awaiting_confirm: bool,
}

impl Default for BinkSkipPromptState {
    fn default() -> Self {
        Self::new()
    }
}

impl BinkSkipPromptState {
    pub const fn new() -> Self {
        Self {
            movie_elapsed_sec: 0.0,
            prompt_remaining_sec: 0.0,
            prompt_text: None,
            awaiting_confirm: false,
        }
    }

    pub fn reset_for_new_movie(&mut self) {
        self.movie_elapsed_sec = 0.0;
        self.prompt_remaining_sec = 0.0;
        self.prompt_text = None;
        self.awaiting_confirm = false;
    }

    pub const fn movie_elapsed_sec(&self) -> f32 {
        self.movie_elapsed_sec
    }

    pub const fn prompt_remaining_sec(&self) -> f32 {
        self.prompt_remaining_sec
    }

    pub fn active_prompt(&self) -> Option<&str> {
        if self.prompt_remaining_sec > 0.0 {
            self.prompt_text.as_deref().filter(|s| !s.is_empty())
        } else {
            None
        }
    }

    pub const fn is_prompt_visible(&self) -> bool {
        self.prompt_remaining_sec > 0.0 && self.prompt_text.is_some()
    }

    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let step = dt_sec.min(60.0);
        if !self.movie_elapsed_sec.is_finite() || self.movie_elapsed_sec < 0.0 {
            self.movie_elapsed_sec = 0.0;
        }
        self.movie_elapsed_sec += step;
        if self.prompt_remaining_sec > 0.0 {
            self.prompt_remaining_sec = (self.prompt_remaining_sec - step).max(0.0);
            if self.prompt_remaining_sec <= 0.0 {
                self.prompt_text = None;
                self.awaiting_confirm = false;
            }
        }
    }

    /// Processes a player key/click during movie playback honoring `BinkSkipDelay`,
    /// `BinkSkipTimeout`, `SkippableMovies`, and `ConfirmSkipMovies`.
    pub fn on_input(
        &mut self,
        kind: SkipInputKind,
        movie_stem: &str,
        can_skip_now: bool,
        cfg: &FullScreenMovieConfig,
        localized: &BinkSkipLocalizedText,
    ) -> SkipInputOutcome {
        let skip_delay = if cfg.bink_skip_delay.is_finite() {
            cfg.bink_skip_delay.clamp(0.0, 30.0)
        } else {
            0.5
        };
        let skip_timeout = if cfg.bink_skip_timeout.is_finite() {
            cfg.bink_skip_timeout.clamp(0.1, 60.0)
        } else {
            5.0
        };
        if !self.movie_elapsed_sec.is_finite() || self.movie_elapsed_sec < skip_delay {
            return SkipInputOutcome::IgnoredDelay;
        }
        let skippable = cfg.is_skippable(movie_stem);
        if !skippable || !can_skip_now {
            let text = localized.skip_disabled_loading.clone();
            self.prompt_remaining_sec = skip_timeout;
            self.prompt_text = if text.is_empty() { None } else { Some(text.clone()) };
            self.awaiting_confirm = false;
            return SkipInputOutcome::ShowDisabledLoading(text);
        }

        let has_skip_prompt_text = !localized.skip_movie.trim().is_empty();
        let needs_confirm = cfg.requires_confirm_skip(movie_stem);
        if needs_confirm {
            if kind == SkipInputKind::Escape
                && ((self.awaiting_confirm && self.prompt_remaining_sec > 0.0) || !has_skip_prompt_text)
            {
                self.prompt_remaining_sec = 0.0;
                self.prompt_text = None;
                self.awaiting_confirm = false;
                return SkipInputOutcome::SkipMovie;
            }
            let text = localized.skip_movie.clone();
            if has_skip_prompt_text {
                self.prompt_remaining_sec = skip_timeout;
                self.prompt_text = Some(text.clone());
                self.awaiting_confirm = true;
            } else {
                // Never arm an invisible confirmation state when no localized prompt string exists.
                self.prompt_remaining_sec = 0.0;
                self.prompt_text = None;
                self.awaiting_confirm = false;
            }
            return SkipInputOutcome::ShowPrompt(text);
        }

        // Standard skippable movie (`2K_logo`, `Gearbox_logo`, `Attract`):
        // Escape skips cleanly; any other key/click shows the localized `SkipMovie` prompt first
        // (or skips cleanly when no localized prompt text is available, avoiding an invisible hold).
        if kind == SkipInputKind::Escape
            || !has_skip_prompt_text
            || (self.awaiting_confirm && self.prompt_remaining_sec > 0.0)
        {
            self.prompt_remaining_sec = 0.0;
            self.prompt_text = None;
            self.awaiting_confirm = false;
            return SkipInputOutcome::SkipMovie;
        }
        let text = localized.skip_movie.clone();
        self.prompt_remaining_sec = skip_timeout;
        self.prompt_text = Some(text.clone());
        self.awaiting_confirm = true;
        SkipInputOutcome::ShowPrompt(text)
    }
}

/// Ordered stages of Borderlands 2's authentic startup & New Game movie sequences.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntroStage {
    /// Publisher logo (`2K_logo.bik`).
    PublisherLogo,
    /// Developer logo (`Gearbox_logo.bik`).
    DeveloperLogo,
    /// Partner logo (`NVidia.bik`, ONLY when explicitly enabled in user `WillowEngine.ini`).
    NvidiaLogo,
    /// Optional skippable opening intro (`Attract.bik`).
    AttractMovie,
    /// New Game opening cutscene (`MegaIntro.bik` + `MegaIntro.txt` timed subtitles).
    MegaIntro,
    /// Intro finished; host proceeds to the loading screen / `UI_Frontend_Legal` / gameplay.
    Complete,
}

impl IntroStage {
    /// Numeric shader identifier (`0.0..=5.0`).
    const fn shader_id(self) -> f32 {
        match self {
            Self::PublisherLogo => 0.0,
            Self::DeveloperLogo => 1.0,
            Self::NvidiaLogo => 2.0,
            Self::AttractMovie => 3.0,
            Self::MegaIntro => 4.0,
            Self::Complete => 5.0,
        }
    }

    /// Maps a `[FullScreenMovie]` INI stem (case-insensitive) to an [`IntroStage`].
    pub fn from_movie_stem(stem: &str) -> Option<Self> {
        let raw = stem.trim();
        let raw_bytes = raw.as_bytes();
        let trimmed = if raw_bytes.len() > 4
            && raw_bytes[raw_bytes.len() - 4..].eq_ignore_ascii_case(b".bik")
        {
            &raw[..raw.len() - 4]
        } else {
            raw
        };
        if trimmed.eq_ignore_ascii_case("2K_logo") {
            Some(Self::PublisherLogo)
        } else if trimmed.eq_ignore_ascii_case("Gearbox_logo") {
            Some(Self::DeveloperLogo)
        } else if trimmed.eq_ignore_ascii_case("NVidia") {
            Some(Self::NvidiaLogo)
        } else if trimmed.eq_ignore_ascii_case("Attract") {
            Some(Self::AttractMovie)
        } else if trimmed.eq_ignore_ascii_case("MegaIntro") {
            Some(Self::MegaIntro)
        } else {
            None
        }
    }

    /// Canonical movie stem inside `WillowGame/Movies/` (Bink 1 `.bik` preferred over `*_4K.bik`).
    pub const fn movie_stem(self) -> Option<&'static str> {
        match self {
            Self::PublisherLogo => Some("2K_logo"),
            Self::DeveloperLogo => Some("Gearbox_logo"),
            Self::NvidiaLogo => Some("NVidia"),
            Self::AttractMovie => Some("Attract"),
            Self::MegaIntro => Some("MegaIntro"),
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
            Self::MegaIntro => &["MegaIntro.bik", "MegaIntro_4K.bik"],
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
    pub mega_intro: Option<DiscoveredIntroMovie>,
    pub loading_movie: Option<PathBuf>,
    pub full_screen_movie_config: FullScreenMovieConfig,
    pub skip_text: BinkSkipLocalizedText,
}

impl DiscoveredStartupMovies {
    /// Dynamically scans `<install_root>/WillowGame/Movies`, `WillowGame/Config/DefaultEngine.ini`
    /// (+ optional `WillowEngine.ini`), and `Subtitles.int` for Borderlands 2 Bink 1 (`.bik`)
    /// startup movies (strictly preferring Bink 1 `.bik` over `*_4K.bik`).
    /// Never panics on missing folders or partial installs.
    pub fn discover(install_root_or_movies: &Path) -> Self {
        let full_screen_movie_config = FullScreenMovieConfig::load_from_install(install_root_or_movies);
        let skip_text = BinkSkipLocalizedText::load_from_install(install_root_or_movies);
        let Some(movies_dir) = resolve_movies_dir(install_root_or_movies) else {
            return Self {
                full_screen_movie_config,
                skip_text,
                ..Self::default()
            };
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
        let mega_intro = find_stage(IntroStage::MegaIntro, Some("MegaIntro.txt"));
        let loading_stem = full_screen_movie_config
            .loading_movie_stem()
            .unwrap_or("Loading");
        let loading_movie = resolve_bink1_movie(&movies_dir, loading_stem)
            .or_else(|| resolve_bink1_movie(&movies_dir, "Loading"));

        Self {
            movies_dir: Some(movies_dir),
            publisher_logo,
            developer_logo,
            nvidia_logo,
            attract_movie,
            mega_intro,
            loading_movie,
            full_screen_movie_config,
            skip_text,
        }
    }

    /// Returns the discovered movie descriptor for `stage`, if installed as a decodable Bink 1 file.
    pub fn movie_for_stage(&self, stage: IntroStage) -> Option<&DiscoveredIntroMovie> {
        match stage {
            IntroStage::PublisherLogo => self.publisher_logo.as_ref(),
            IntroStage::DeveloperLogo => self.developer_logo.as_ref(),
            IntroStage::NvidiaLogo => self.nvidia_logo.as_ref(),
            IntroStage::AttractMovie => self.attract_movie.as_ref(),
            IntroStage::MegaIntro => self.mega_intro.as_ref(),
            IntroStage::Complete => None,
        }
    }
}

/// Configuration controlling Borderlands 2 startup & New Game movie playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StartupIntroConfig {
    /// Skips all startup intro stages immediately when `true` (`--skip-intro` / `-nostartupmovies`).
    pub skip_intro: bool,
    /// Plays the optional skippable opening `Attract.bik` stage after the `[FullScreenMovie]` logos.
    pub play_attract: bool,
    /// Plays ONLY `MegaIntro.bik` (with `MegaIntro.txt` timed subtitles and `ConfirmSkipMovies`
    /// confirmation prompt) for New Game transitions into `Glacial_P`.
    pub play_mega_intro: bool,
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
    /// Authentic `[FullScreenMovie]` boot sequence from `DefaultEngine.ini` (`2K_logo.bik` ->
    /// `Gearbox_logo.bik` -> `Complete`; NO `NVidia.bik` unless explicitly enabled in `WillowEngine.ini`).
    pub const fn standard() -> Self {
        Self {
            skip_intro: false,
            play_attract: false,
            play_mega_intro: false,
            instant_boot: false,
            enable_audio: true,
        }
    }

    /// Full opening sequence including the skippable `Attract.bik` movie.
    pub const fn with_attract() -> Self {
        Self {
            skip_intro: false,
            play_attract: true,
            play_mega_intro: false,
            instant_boot: false,
            enable_audio: true,
        }
    }

    /// New Game opening sequence playing `MegaIntro.bik` (+ `MegaIntro.txt` subtitles,
    /// `ConfirmSkipMovies` skip confirmation).
    pub const fn mega_intro() -> Self {
        Self {
            skip_intro: false,
            play_attract: false,
            play_mega_intro: true,
            instant_boot: false,
            enable_audio: true,
        }
    }

    /// Instant-boot configuration skipping the entire intro sequence.
    pub const fn instant_boot() -> Self {
        Self {
            skip_intro: false,
            play_attract: false,
            play_mega_intro: false,
            instant_boot: true,
            enable_audio: false,
        }
    }

    /// Explicit user skip configuration (`--skip-intro` / `-nostartupmovies`).
    pub const fn skipped() -> Self {
        Self {
            skip_intro: true,
            play_attract: false,
            play_mega_intro: false,
            instant_boot: false,
            enable_audio: false,
        }
    }

    /// Returns `true` when intro playback should be bypassed immediately.
    pub const fn should_bypass(self) -> bool {
        self.skip_intro || self.instant_boot
    }
}

/// Mutable state machine driving real Borderlands 2 Bink 1 startup & New Game movie playback
/// driven by `[FullScreenMovie]` in `DefaultEngine.ini` (`2K_logo.bik` -> `Gearbox_logo.bik` ->
/// `Complete`, or `MegaIntro.bik` on New Game), with localized `BinkSkipDelay`/`BinkSkipTimeout`
/// skip prompts and timed `Movies/*.txt` -> `Subtitles.int` subtitles.
///
/// When `ffmpeg` is missing or a stage's `.bik` file is unavailable, that stage skips cleanly
/// without ever showing fake placeholder splash cards.
pub struct StartupIntroState {
    config: StartupIntroConfig,
    discovered: DiscoveredStartupMovies,
    install_root: Option<PathBuf>,
    stage_queue: Vec<IntroStage>,
    stage_cursor: usize,
    stage: IntroStage,
    stage_elapsed_sec: f32,
    total_elapsed_sec: f32,
    fade_out_duration_sec: f32,
    fade_out_elapsed_sec: f32,
    fading_out: bool,
    skip_prompt: BinkSkipPromptState,
    active_subtitles: Option<TimedMovieSubtitles>,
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
            .field("stage_queue", &self.stage_queue)
            .field("stage_elapsed_sec", &self.stage_elapsed_sec)
            .field("total_elapsed_sec", &self.total_elapsed_sec)
            .field("skip_prompt", &self.skip_prompt)
            .field("has_active_player", &self.active_player.is_some())
            .field("has_video_frame", &self.has_video_frame)
            .field("frame_size", &(self.frame_width, self.frame_height))
            .finish()
    }
}

fn build_stage_queue(
    config: StartupIntroConfig,
    fsm: &FullScreenMovieConfig,
) -> Vec<IntroStage> {
    if config.should_bypass() {
        return Vec::new();
    }
    if config.play_mega_intro {
        return vec![IntroStage::MegaIntro];
    }
    let mut stages = Vec::new();
    for stem in fsm.startup_intro_stems() {
        if let Some(st) = IntroStage::from_movie_stem(stem)
            && !stages.contains(&st)
        {
            stages.push(st);
        }
    }
    if config.play_attract && !stages.contains(&IntroStage::AttractMovie) {
        stages.push(IntroStage::AttractMovie);
    }
    stages
}

impl StartupIntroState {
    /// Creates a manual-frame startup intro state machine from `config` and `discovered` (does not
    /// spawn `ffmpeg` automatically; intended for unit tests pushing explicit video frames).
    pub fn new(config: StartupIntroConfig, discovered: DiscoveredStartupMovies) -> Self {
        let stage_queue = build_stage_queue(config, &discovered.full_screen_movie_config);
        let initial_stage = stage_queue.first().copied().unwrap_or(IntroStage::Complete);
        Self {
            config,
            discovered,
            install_root: None,
            stage_queue,
            stage_cursor: 0,
            stage: initial_stage,
            stage_elapsed_sec: 0.0,
            total_elapsed_sec: 0.0,
            fade_out_duration_sec: 0.0,
            fade_out_elapsed_sec: 0.0,
            fading_out: false,
            skip_prompt: BinkSkipPromptState::new(),
            active_subtitles: None,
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

    /// Discovers installed Bink 1 startup movies and `[FullScreenMovie]` INI settings under
    /// `install_root` and starts live [`BinkVideoPlayer`] playback for the first available stage.
    ///
    /// If `ffmpeg` is missing or no playable Bink 1 startup movie exists, transitions immediately
    /// to [`IntroStage::Complete`] (zero fake splash cards!).
    pub fn from_install(config: StartupIntroConfig, install_root: &Path) -> Self {
        let discovered = DiscoveredStartupMovies::discover(install_root);
        let mut state = Self::new(config, discovered);
        state.install_root = Some(install_root.to_path_buf());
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

    /// Returns the planned stage sequence built from `[FullScreenMovie]`.
    pub fn planned_stages(&self) -> &[IntroStage] {
        &self.stage_queue
    }

    /// Returns the parsed `[FullScreenMovie]` configuration.
    pub const fn full_screen_movie_config(&self) -> &FullScreenMovieConfig {
        &self.discovered.full_screen_movie_config
    }

    /// Returns the active Bink skip prompt state machine.
    pub const fn skip_prompt_state(&self) -> &BinkSkipPromptState {
        &self.skip_prompt
    }

    /// Returns the localized skip prompt text currently visible on screen, if any.
    pub fn active_skip_prompt(&self) -> Option<&str> {
        self.skip_prompt.active_prompt()
    }

    /// Returns the active timed subtitle line for the current playback timestamp, if any.
    pub fn active_subtitle(&self) -> Option<&str> {
        let t = self
            .active_player
            .as_ref()
            .map(|p| p.elapsed_sec() as f32)
            .filter(|t| t.is_finite() && *t > 0.0)
            .unwrap_or(self.stage_elapsed_sec);
        self.active_subtitles.as_ref()?.active_text(t)
    }

    /// Sets an explicit timed subtitle track for the current stage (useful for deterministic tests).
    pub fn set_timed_subtitles(&mut self, subtitles: Option<TimedMovieSubtitles>) {
        self.active_subtitles = subtitles;
    }

    /// Handles a player key/click input during active movie playback, enforcing `BinkSkipDelay`,
    /// `BinkSkipTimeout`, `SkippableMovies`, and `ConfirmSkipMovies` (`MegaIntro`).
    /// Advances past the current movie cleanly when [`SkipInputOutcome::SkipMovie`] is triggered.
    pub fn handle_skip_input(&mut self, kind: SkipInputKind, can_skip_now: bool) -> SkipInputOutcome {
        if self.stage == IntroStage::Complete {
            return SkipInputOutcome::SkipMovie;
        }
        let stem = self.stage.movie_stem().unwrap_or("");
        let outcome = self.skip_prompt.on_input(
            kind,
            stem,
            can_skip_now,
            &self.discovered.full_screen_movie_config,
            &self.discovered.skip_text,
        );
        if outcome == SkipInputOutcome::SkipMovie {
            self.advance_stage();
        }
        outcome
    }

    /// Returns `true` once the startup intro sequence has reached [`IntroStage::Complete`].
    pub const fn is_complete(&self) -> bool {
        matches!(self.stage, IntroStage::Complete)
    }

    /// Resets this state machine cleanly for a fresh startup or New Game movie sequence (`config`),
    /// stopping any active `BinkVideoPlayer`, clearing stale frames, skip prompts, fade-out state,
    /// and subtitles (`UNVERIFIED` host re-entry helper).
    pub fn reset_for_config(&mut self, config: StartupIntroConfig) {
        self.stop_active_player();
        self.config = config;
        self.stage_queue = build_stage_queue(config, &self.discovered.full_screen_movie_config);
        self.stage_cursor = 0;
        self.stage = self
            .stage_queue
            .first()
            .copied()
            .unwrap_or(IntroStage::Complete);
        self.stage_elapsed_sec = 0.0;
        self.total_elapsed_sec = 0.0;
        self.fade_out_duration_sec = 0.0;
        self.fade_out_elapsed_sec = 0.0;
        self.fading_out = false;
        self.skip_prompt.reset_for_new_movie();
        self.active_subtitles = None;
        self.clear_video_frame();
        if self.auto_bink_playback && self.stage != IntroStage::Complete {
            if find_ffmpeg_executable().is_none() {
                self.stage = IntroStage::Complete;
            } else {
                self.start_or_skip_current_stage();
            }
        }
    }

    /// Begins a smooth fade-out to matte black over `duration_sec` seconds (`UNVERIFIED` host
    /// transition guard; non-finite or `<= 1e-4` durations finish immediately via [`Self::skip_all`]).
    pub fn begin_fade_out(&mut self, duration_sec: f32) {
        if self.stage == IntroStage::Complete {
            return;
        }
        let dur = if duration_sec.is_finite() {
            duration_sec.clamp(0.0, 5.0)
        } else {
            0.0
        };
        if dur <= 1e-4 {
            self.skip_all();
            return;
        }
        self.fade_out_duration_sec = dur;
        self.fade_out_elapsed_sec = 0.0;
        self.fading_out = true;
    }

    /// Current finite presentation fade multiplier in `[0.0, 1.0]` (`1.0` during active playback,
    /// smoothstep `1.0 -> 0.0` during [`Self::begin_fade_out`], and `0.0` once [`IntroStage::Complete`];
    /// `UNVERIFIED` host transition curve).
    pub fn active_fade(&self) -> f32 {
        if self.stage == IntroStage::Complete {
            return 0.0;
        }
        if !self.fading_out {
            return 1.0;
        }
        if !self.fade_out_duration_sec.is_finite() || self.fade_out_duration_sec <= 1e-4 {
            return 0.0;
        }
        let elapsed = if self.fade_out_elapsed_sec.is_finite() {
            self.fade_out_elapsed_sec.max(0.0)
        } else {
            self.fade_out_duration_sec
        };
        let t = (elapsed / self.fade_out_duration_sec).clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        (1.0 - smooth).clamp(0.0, 1.0)
    }

    /// Returns `true` while a fade-out transition initiated by [`Self::begin_fade_out`] is running.
    pub const fn is_fading_out(&self) -> bool {
        self.fading_out && !matches!(self.stage, IntroStage::Complete)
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
        if !self.stage_elapsed_sec.is_finite() || self.stage_elapsed_sec < 0.0 {
            self.stage_elapsed_sec = 0.0;
        }
        if !self.total_elapsed_sec.is_finite() || self.total_elapsed_sec < 0.0 {
            self.total_elapsed_sec = 0.0;
        }
        self.stage_elapsed_sec += step;
        self.total_elapsed_sec += step;
        self.skip_prompt.tick(step);

        if self.fading_out {
            if !self.fade_out_elapsed_sec.is_finite() {
                self.fade_out_elapsed_sec = 0.0;
            }
            self.fade_out_elapsed_sec += step;
            let dur = if self.fade_out_duration_sec.is_finite() {
                self.fade_out_duration_sec.clamp(0.0, 5.0)
            } else {
                0.0
            };
            if self.fade_out_elapsed_sec >= dur {
                self.skip_all();
                return IntroStage::Complete;
            }
        }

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
        self.stage_cursor = self.stage_queue.len();
        self.stage_elapsed_sec = 0.0;
        self.fade_out_duration_sec = 0.0;
        self.fade_out_elapsed_sec = 0.0;
        self.fading_out = false;
        self.skip_prompt.reset_for_new_movie();
        self.active_subtitles = None;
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

    fn next_stage(&mut self) -> IntroStage {
        self.stage_cursor = self.stage_cursor.saturating_add(1);
        self.stage_queue
            .get(self.stage_cursor)
            .copied()
            .unwrap_or(IntroStage::Complete)
    }

    fn load_subtitles_for_stage(&mut self, stage: IntroStage) {
        self.active_subtitles = None;
        let Some(root) = self.install_root.as_deref() else {
            return;
        };
        let Some(stem) = stage.movie_stem() else {
            return;
        };
        self.active_subtitles = TimedMovieSubtitles::load_for_movie(root, stem);
    }

    fn start_or_skip_current_stage(&mut self) {
        self.stop_active_player();
        self.clear_video_frame();
        self.stage_elapsed_sec = 0.0;
        self.skip_prompt.reset_for_new_movie();
        self.active_subtitles = None;

        while self.stage != IntroStage::Complete {
            let Some(movie) = self.discovered.movie_for_stage(self.stage).cloned() else {
                // Missing `.bik` for this stage -> skip straight to the next stage (zero fake cards).
                self.stage = self.next_stage();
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
                    self.load_subtitles_for_stage(self.stage);
                    return;
                }
                Err(err) => {
                    eprintln!(
                        "startup_intro: skipping {:?} ({}): {err}",
                        self.stage,
                        movie.path.display()
                    );
                    self.stage = self.next_stage();
                }
            }
        }
    }

    fn advance_stage(&mut self) {
        self.stop_active_player();
        self.stage = self.next_stage();
        self.stage_elapsed_sec = 0.0;
        self.skip_prompt.reset_for_new_movie();
        self.active_subtitles = None;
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

#[derive(Debug, Default, PartialEq, Eq)]
struct IntroOverlayKey {
    skip_prompt: String,
    subtitle: String,
    skip_x_permille: i32,
    skip_y_permille: i32,
    has_fonts: bool,
}

/// Self-contained `wgpu` video presentation pass for real Borderlands 2 startup & New Game `.bik`
/// movies supporting both `Rgba8UnormSrgb` and `Rgba8Unorm` targets with zero per-frame `BindGroup`
/// churn, plus `$WillowBody` skip prompt & timed subtitle overlay.
pub struct StartupIntroPass {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    _fallback_tex: wgpu::Texture,
    fallback_view: wgpu::TextureView,
    overlay_tex: wgpu::Texture,
    overlay_view: wgpu::TextureView,
    overlay_canvas: OverlayCanvas,
    last_overlay_key: IntroOverlayKey,
    overlay_has_content: bool,
    bl2_fonts: Option<Arc<Bl2FontFamily>>,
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
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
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
        let overlay_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("startup intro bl2 skip and subtitle overlay"),
            size: wgpu::Extent3d {
                width: OVERLAY_CANVAS_W,
                height: OVERLAY_CANVAS_H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let overlay_view = overlay_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = Self::create_bind_group(
            device,
            &bind_group_layout,
            &uniforms,
            &fallback_view,
            &sampler,
            &overlay_view,
        );

        Self {
            pipeline,
            bind_group_layout,
            uniforms,
            sampler,
            _fallback_tex: fallback_tex,
            fallback_view,
            overlay_tex,
            overlay_view,
            overlay_canvas: OverlayCanvas::new(OVERLAY_CANVAS_W, OVERLAY_CANVAS_H),
            last_overlay_key: IntroOverlayKey::default(),
            overlay_has_content: false,
            bl2_fonts: None,
            video_tex: None,
            video_size: (0, 0),
            uploaded_generation: 0,
            bound_to_video: false,
            bind_group,
            bind_group_rebuilds: 0,
            srgb_target: format.is_srgb(),
        }
    }

    /// Loads real BL2 `$WillowBody` font from `Startup.upk` for crisp skip prompts & subtitles.
    pub fn load_bl2_fonts_from_install(&mut self, install_root: &Path) -> bool {
        if let Some(family) = load_bl2_font_family(install_root) {
            self.bl2_fonts = Some(family);
            true
        } else {
            false
        }
    }

    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniforms: &wgpu::Buffer,
        tex_view: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
        overlay_view: &wgpu::TextureView,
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
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(overlay_view),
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
        let max_dim = MAX_VIDEO_DIM.min(device.limits().max_texture_dimension_2d);
        if width == 0 || height == 0 || width > max_dim || height > max_dim {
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
        self.upload_video_frame_inner(device, queue, width, height, rgba, next_gen)
    }

    fn upload_video_frame_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        w: u32,
        h: u32,
        rgba: &[u8],
        generation: u64,
    ) -> bool {
        let max_dim = MAX_VIDEO_DIM.min(device.limits().max_texture_dimension_2d);
        if w == 0 || h == 0 || w > max_dim || h > max_dim {
            return false;
        }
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
                &self.overlay_view,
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
                &self.overlay_view,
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
        true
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
                    &self.overlay_view,
                );
                self.bound_to_video = false;
                self.bind_group_rebuilds = self.bind_group_rebuilds.saturating_add(1);
            }
            return None;
        };
        if !self.upload_video_frame_inner(device, queue, w, h, rgba, generation) {
            return None;
        }
        Some((w, h))
    }

    fn sync_overlay(&mut self, queue: &wgpu::Queue, state: &StartupIntroState) {
        let skip_text = if state.is_complete() {
            ""
        } else {
            state.active_skip_prompt().unwrap_or("")
        };
        let sub_text = if state.is_complete() {
            ""
        } else {
            state.active_subtitle().unwrap_or("")
        };
        let fsm = state.full_screen_movie_config();
        let skip_x = if fsm.bink_skip_text_x.is_finite() {
            fsm.bink_skip_text_x.clamp(0.0, 0.95)
        } else {
            0.6
        };
        let skip_y = if fsm.bink_skip_text_y.is_finite() {
            fsm.bink_skip_text_y.clamp(0.0, 0.95)
        } else {
            0.8
        };
        let key = IntroOverlayKey {
            skip_prompt: skip_text.to_string(),
            subtitle: sub_text.to_string(),
            skip_x_permille: (skip_x * 1000.0).round() as i32,
            skip_y_permille: (skip_y * 1000.0).round() as i32,
            has_fonts: self.bl2_fonts.is_some(),
        };
        if key == self.last_overlay_key {
            return;
        }
        self.overlay_canvas.clear();
        let has_content = !skip_text.is_empty() || !sub_text.is_empty();
        if has_content {
            let body_face = self.bl2_fonts.as_ref().map(|f| &f.body);
            // 1. Localized skip prompt positioned at `(BinkSkipTextX, BinkSkipTextY)` in `$WillowBody`.
            if !skip_text.is_empty() {
                let x = (skip_x * OVERLAY_CANVAS_W as f32).clamp(32.0, OVERLAY_CANVAS_W as f32 - 120.0);
                let y = (skip_y * OVERLAY_CANVAS_H as f32).clamp(36.0, OVERLAY_CANVAS_H as f32 - 24.0);
                self.overlay_canvas.draw_text_line(
                    body_face,
                    x,
                    y,
                    22.0,
                    skip_text,
                    [242, 244, 248, 255],
                );
            }
            // 2. Timed `.txt` -> `Subtitles.int` movie subtitle centered cleanly near the bottom.
            if !sub_text.is_empty() {
                let sub_size = 21.0_f32;
                let max_w = 960.0_f32;
                let lines = wrap_text_lines(sub_text, body_face, sub_size, max_w, 3);
                let line_step = sub_size * 1.24;
                let total_h = (lines.len() as f32) * line_step;
                let top_y = (684.0 - total_h).clamp(580.0, 660.0);
                for (i, line) in lines.iter().enumerate() {
                    let w = match body_face {
                        Some(f) => f.measure_width(line, sub_size),
                        None => (line.chars().count() as f32) * (sub_size * 0.58),
                    };
                    let x = ((OVERLAY_CANVAS_W as f32 - w) * 0.5).clamp(40.0, OVERLAY_CANVAS_W as f32 - 80.0);
                    let baseline_y = top_y + (i as f32) * line_step + sub_size * 0.84;
                    self.overlay_canvas.draw_text_line(
                        body_face,
                        x,
                        baseline_y,
                        sub_size,
                        line,
                        [246, 246, 246, 255],
                    );
                }
            }
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.overlay_tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                &self.overlay_canvas.rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(OVERLAY_CANVAS_W * 4),
                    rows_per_image: Some(OVERLAY_CANVAS_H),
                },
                wgpu::Extent3d {
                    width: OVERLAY_CANVAS_W,
                    height: OVERLAY_CANVAS_H,
                    depth_or_array_layers: 1,
                },
            );
        }
        self.overlay_has_content = has_content;
        self.last_overlay_key = key;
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
        self.sync_overlay(queue, state);
        let vp_aspect = (size.0 as f32 / size.1 as f32).clamp(0.1, 10.0);
        let video_rect = match video_dims {
            Some(dims) => compute_video_contain_uv_rect(size, dims),
            None => [0.0, 0.0, 1.0, 1.0],
        };
        let overlay_rect = compute_video_contain_uv_rect(size, (OVERLAY_CANVAS_W, OVERLAY_CANVAS_H));
        let active_fade = state.active_fade();

        let uniform_floats: [f32; 16] = [
            state.stage_elapsed_sec(),
            state.stage_progress(),
            state.active_stage().shader_id(),
            active_fade,
            if self.srgb_target { 1.0 } else { 0.0 },
            vp_aspect,
            if video_dims.is_some() { 1.0 } else { 0.0 },
            if self.overlay_has_content { 1.0 } else { 0.0 },
            video_rect[0],
            video_rect[1],
            video_rect[2],
            video_rect[3],
            overlay_rect[0],
            overlay_rect[1],
            overlay_rect[2],
            overlay_rect[3],
        ];
        let mut uniform_bytes = [0u8; 64];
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

// ------------------------------------------------------------------------------------------------
// Wave 23 Shell UX Polish: Intro Skip-Hold Ring Progress (`UNVERIFIED`)
// ------------------------------------------------------------------------------------------------

/// Default hold duration in seconds to confirm skipping an intro cutscene (**UNVERIFIED**).
pub const INTRO_SKIP_HOLD_DURATION_SEC: f32 = 0.75;
/// Default drain rate (normalized progress per second) when released early (**UNVERIFIED**).
pub const INTRO_SKIP_HOLD_DECAY_RATE: f32 = 2.0;
/// Maximum per-frame delta accepted by [`IntroSkipHoldRing::step`] in seconds (**UNVERIFIED**).
pub const INTRO_SKIP_HOLD_MAX_DT_SEC: f32 = 0.25;
/// Minimum allowed skip-hold duration in seconds (**UNVERIFIED**).
pub const INTRO_SKIP_HOLD_MIN_DURATION_SEC: f32 = 0.1;
/// Maximum allowed skip-hold duration in seconds (**UNVERIFIED**).
pub const INTRO_SKIP_HOLD_MAX_DURATION_SEC: f32 = 5.0;

/// Step outcome emitted by [`IntroSkipHoldRing::step`] (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IntroSkipHoldOutcome {
    /// Ring is empty and no skip input is held.
    Idle,
    /// Player is holding skip and ring progress is advancing toward `1.0`.
    Filling,
    /// Player released early and ring progress is draining back toward `0.0`.
    Draining,
    /// Hold reached `1.0`; caller should skip the active intro movie.
    Completed,
}

/// Smooth skip-hold ring progress state machine for intro movies (`0.0..=1.0`, finite-guarded,
/// drains smoothly on early release; **UNVERIFIED** host UI timing).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IntroSkipHoldRing {
    hold_duration_sec: f32,
    decay_rate: f32,
    progress: f32,
    holding: bool,
    completed: bool,
}

impl Default for IntroSkipHoldRing {
    fn default() -> Self {
        Self::new()
    }
}

impl IntroSkipHoldRing {
    /// Creates a skip-hold ring with default duration and drain rate.
    pub const fn new() -> Self {
        Self {
            hold_duration_sec: INTRO_SKIP_HOLD_DURATION_SEC,
            decay_rate: INTRO_SKIP_HOLD_DECAY_RATE,
            progress: 0.0,
            holding: false,
            completed: false,
        }
    }

    /// Creates a skip-hold ring with a sanitized custom hold duration in seconds.
    pub fn with_duration_sec(duration_sec: f32) -> Self {
        Self::with_duration_and_decay(duration_sec, INTRO_SKIP_HOLD_DECAY_RATE)
    }

    /// Creates a skip-hold ring with sanitized custom hold duration and release drain rate.
    pub fn with_duration_and_decay(duration_sec: f32, decay_rate: f32) -> Self {
        let dur = if duration_sec.is_finite() {
            duration_sec.clamp(
                INTRO_SKIP_HOLD_MIN_DURATION_SEC,
                INTRO_SKIP_HOLD_MAX_DURATION_SEC,
            )
        } else {
            INTRO_SKIP_HOLD_DURATION_SEC
        };
        let decay = if decay_rate.is_finite() && decay_rate >= 0.0 {
            decay_rate.min(20.0)
        } else {
            INTRO_SKIP_HOLD_DECAY_RATE
        };
        Self {
            hold_duration_sec: dur,
            decay_rate: decay,
            progress: 0.0,
            holding: false,
            completed: false,
        }
    }

    /// Current normalized ring fill progress (`0.0..=1.0`).
    pub const fn progress(&self) -> f32 {
        self.progress
    }

    /// Ring fill sweep angle in radians (`0.0..=TAU`).
    pub fn angle_radians(&self) -> f32 {
        let p = if self.progress.is_finite() {
            self.progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        p * std::f32::consts::TAU
    }

    /// Configured hold duration in seconds.
    pub const fn hold_duration_sec(&self) -> f32 {
        self.hold_duration_sec
    }

    /// True while the player is currently holding the skip key.
    pub const fn is_holding(&self) -> bool {
        self.holding
    }

    /// True once progress has reached `1.0` until [`Self::reset`] is called.
    pub const fn is_completed(&self) -> bool {
        self.completed
    }

    /// True when the hold ring HUD element should be drawn.
    pub const fn is_visible(&self) -> bool {
        self.holding || self.progress > 0.0
    }

    /// Updates whether the skip key is currently held.
    pub fn set_holding(&mut self, holding: bool) {
        self.holding = holding;
    }

    /// Resets progress, hold flag, and completion flag for a new movie stage.
    pub fn reset(&mut self) {
        self.progress = 0.0;
        self.holding = false;
        self.completed = false;
    }

    /// Advances ring progress by `dt_sec` seconds, ignoring non-finite or non-positive steps.
    pub fn step(&mut self, dt_sec: f32) -> IntroSkipHoldOutcome {
        if !self.progress.is_finite() {
            self.progress = 0.0;
        }
        if !self.hold_duration_sec.is_finite()
            || self.hold_duration_sec < INTRO_SKIP_HOLD_MIN_DURATION_SEC
        {
            self.hold_duration_sec = INTRO_SKIP_HOLD_DURATION_SEC;
        }
        if !self.decay_rate.is_finite() || self.decay_rate < 0.0 {
            self.decay_rate = INTRO_SKIP_HOLD_DECAY_RATE;
        }
        if self.completed {
            self.progress = 1.0;
            return IntroSkipHoldOutcome::Completed;
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return if self.holding {
                IntroSkipHoldOutcome::Filling
            } else if self.progress > 0.0 {
                IntroSkipHoldOutcome::Draining
            } else {
                IntroSkipHoldOutcome::Idle
            };
        }
        let dt = dt_sec.min(INTRO_SKIP_HOLD_MAX_DT_SEC);
        if self.holding {
            let next = self.progress + (dt / self.hold_duration_sec);
            if !next.is_finite() {
                return IntroSkipHoldOutcome::Filling;
            }
            if next >= 1.0 {
                self.progress = 1.0;
                self.completed = true;
                IntroSkipHoldOutcome::Completed
            } else {
                self.progress = next.clamp(0.0, 1.0);
                IntroSkipHoldOutcome::Filling
            }
        } else if self.progress > 0.0 {
            let next = self.progress - self.decay_rate * dt;
            self.progress = if next.is_finite() {
                next.clamp(0.0, 1.0)
            } else {
                0.0
            };
            if self.progress > 0.0 {
                IntroSkipHoldOutcome::Draining
            } else {
                IntroSkipHoldOutcome::Idle
            }
        } else {
            self.progress = 0.0;
            IntroSkipHoldOutcome::Idle
        }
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

        // 2. Standard order from `[FullScreenMovie]`: PublisherLogo -> DeveloperLogo -> Complete (NO NVidia!).
        let mut state = StartupIntroState::new(StartupIntroConfig::standard(), discovered.clone());
        assert_eq!(state.active_stage(), IntroStage::PublisherLogo);
        assert_eq!(state.skip_current(), IntroStage::DeveloperLogo);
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
        let mut candidates: Vec<PathBuf> = Vec::new();
        for key in [
            "OW_BL2_ROOT",
            "OPENWILLOW_BL2",
            "OW_GAME_DIR",
            "BL2_ROOT",
            "BL2_GAME_DIR",
        ] {
            if let Some(val) = std::env::var_os(key)
                && !val.is_empty()
            {
                candidates.push(PathBuf::from(val));
            }
        }
        candidates.push(PathBuf::from(
            "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
        ));
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        ));
        let root = candidates
            .into_iter()
            .find(|p| p.is_dir())
            .expect("BL2 install folder not found; set OW_BL2_ROOT or OW_GAME_DIR");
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

        // Live state machine (silent for test) follows DefaultEngine.ini (`2K_logo` -> `Gearbox_logo` -> `Attract` -> Complete).
        let mut cfg = StartupIntroConfig::with_attract();
        cfg.enable_audio = false;
        let mut state = StartupIntroState::from_install(cfg, &root);
        assert_eq!(state.active_stage(), IntroStage::PublisherLogo);
        assert!(state.wait_for_first_frame(Duration::from_secs(5)));
        assert!(state.video_frame().is_some());
        assert_eq!(state.skip_current(), IntroStage::DeveloperLogo);
        assert_eq!(state.active_movie_path(), Some(dev_mov.path.as_path()));
        assert_eq!(state.skip_current(), IntroStage::AttractMovie);
        assert_eq!(state.active_movie_path(), Some(attr_mov.path.as_path()));
        state.skip_all();
        assert!(state.is_complete());
        let _ = nv_mov;
    }
}
