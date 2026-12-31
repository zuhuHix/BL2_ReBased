//! Owner: lane P5-01. Screen-space Voice of God (`Part_VoG_Echo`) translucent cyan-blue hologram
//! overlay state machine and `wgpu` WGSL render pass for Borderlands 2's Angel (and Lilith) VoG
//! ECHO transmissions.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Architecture & Clean-Room Verification Status (`AGENTS.md` rules 1, 7, 11):**
//! - **Observed read-only from installed cooked packages (`Startup.upk`, `Glacial_Dynamic.upk`,
//!   `WillowGame.upk`):**
//!   - `GD_Globals.Dialog.DialogGlobals` -> `Behavior_VoGScreenParticle_0` spawns screen-space
//!     particle `FX_ENV_VOG.Particles.Part_VoG_Echo` (`ScreenAlignment = PSA_Rectangle`,
//!     `StartSize = (13.3333, 10.0, 0.0)`, `StartLocation = (0.01, 3.5, 0.0)`, `StartAlpha = 0.9`,
//!     `ContentDims = (16, 9)`, `ParticleDepth = 20`, `ScalingMode = ESPSM_FitToVertical`) bound to
//!     `FX_ENV_VOG.Materials.Angel_Echo_INST` (parent `FX_ENV_VOG.Materials.VOG_Echo_Master`:
//!     `BLEND_Translucent`, `MLM_Unlit`, `bDisableEdgeDetection = true`, `Hue = [1.5, 1.8, 3.0, 1.0]`,
//!     `EchoOpacity = 1.0`, `p_fade = 1.0`, `StaticAmount = 0.3`, `ScanLinesAmount = 0.1`).
//!   - `WillowPlayerController.EchoPSCFadeTime = 0.5 s` drives `D_Attributes.VogEcho.VogEchoOpacity`
//!     -> `EchoOpacity`.
//!   - `FX_ENV_VOG.Textures.Echo_Masks` packs a tight inner oval portrait mask in `R` and a softer
//!     outer halo/vignette mask in `G` (`B` is unused/zero); `FX_ENV_VOG.Textures.electric_light`
//!     provides wave (`R`), ethereal plasma (`G`), and scanline/electric static (`B`).
//!   - `Prop_Electronics.Textures.Tex_StaticAngelMonitor` (`Glacial_Dynamic.upk`, `256x256`,
//!     `PF_DXT1`) is a 2-row x 3-channel (6-frame) monochrome flipbook atlas (two stacked
//!     `256x128` widescreen portraits across `R`/`G`/`B` over a bright studio backdrop, with a
//!     strong horizontal seam at `y = height / 2`); [`AngelVogPass`] unpacks a single clean
//!     portrait frame (`G` channel, top half) into a `4:3` monochrome RGBA texture with a clean
//!     exterior silhouette alpha matte when live Bink 2 video frames are unavailable, while
//!     [`AngelVogState::push_video_frame`] accepts live RGBA8 frames from a future Bink 2 decoder
//!     bridge.
//! - **UNVERIFIED in the running game:** the host WGSL shader calibration (monochrome cyan-blue
//!   holographic grading ramp calibrated visually against `ref_angel_live.png`, halftone
//!   dot-matrix density/radius, scanline frequency/contrast, scrolling `electric_light` UV speeds,
//!   silhouette matte extraction/crown-neck feathering on `Tex_StaticAngelMonitor`, Lilith violet
//!   fallback tint, and synthetic procedural fallback textures when cooked assets are absent)
//!   remains **`UNVERIFIED`** against the compiled D3D9 `VOG_Echo_Master` pixel shader.

use std::collections::VecDeque;
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::time::Duration;

use ow_assets::vog_assets::{
    DEFAULT_ECHO_PSC_FADE_TIME_SEC, DecodedVogTexture, VogDialogPortraitTable, VogEchoAssets,
    VogMaterialParams, VogScalingMode, VogScreenParticleSpec,
};
use ow_core::num::{sin_f64, sqrt_f64};

use crate::bink_video::{BinkOpenError, BinkVideoOptions, BinkVideoPlayer, resolve_bink_movie};

/// Wrap period for shader `time_sec` (seconds) so floating-point precision stays crisp across long
/// play sessions.
const SHADER_TIME_WRAP_SEC: f32 = 3600.0;

/// Maximum per-tick phase advance (seconds) so a huge `dt` spike cannot jump shader animation phase
/// wildly while still permitting finite fade steps.
const MAX_PHASE_STEP_SEC: f32 = 10.0;

/// Hard dimension cap on pushed live RGBA video frames (`4096x4096`) to keep GPU uploads bounded.
pub const MAX_VIDEO_FRAME_DIM: u32 = 4096;

/// Bytes of `AngelVogUniform` (`6 x vec4<f32>` = 96 bytes).
const VOG_UNIFORM_BYTES: u64 = 96;

/// Default horizontal square LED-matrix column count across the `4:3` VoG quad (`84x63` cells gives
/// an exact 4.0 px LED pitch at 720p and 6.0 px at 1080p; **UNVERIFIED** host calibration).
pub const DEFAULT_VOG_LED_GRID_COLS: f32 = 84.0;

/// Default per-axis square LED cell fill fraction (`0.74` -> crisp glowing square pixels separated
/// by distinct dark-blue ~1 px inter-pixel gaps matching `ref_angel_live.png`; **UNVERIFIED**).
pub const DEFAULT_VOG_SQUARE_CELL_FILL: f32 = 0.74;

/// Default central-face white-cyan highlight core boost for eyes, nose bridge, cheeks, and smile
/// (**UNVERIFIED** host calibration).
pub const DEFAULT_VOG_CORE_WHITE_BOOST: f32 = 0.38;

/// Default live-tuning brightness multiplier (`1.0`; **UNVERIFIED** host calibration).
pub const DEFAULT_VOG_BRIGHTNESS: f32 = 1.0;

/// Default live-tuning alpha scale multiplier (`1.0`; **UNVERIFIED** host calibration).
pub const DEFAULT_VOG_ALPHA_SCALE: f32 = 1.0;

/// Default upper-center vertical screen anchor (`0.0 = top`, `1.0 = bottom`). Confirmed against
/// live `Borderlands2.exe` `ref_angel_live.png` (`ORACLE-LIVE-1`, 1280x720: Angel's floating
/// hologram spans `x ≈ 550..730, y ≈ 70..240`, center `y ≈ 155 px = 0.215 * 720`).
pub const DEFAULT_VOG_ANCHOR_Y_FRAC: f32 = 0.215;

/// Default vertical quad height fraction of viewport height under `ESPSM_FitToVertical`.
/// Confirmed against live `ref_angel_live.png` (`ORACLE-LIVE-1`: with `Echo_Masks` fading over
/// the outer ~15% vertical margin, a `0.35` quad yields the observed `~170 px` visible portrait
/// height cleanly above the screen-center crosshair).
pub const DEFAULT_VOG_HEIGHT_FRAC: f32 = 0.35;

/// Default horizontal chromatic aberration shift in UV space (**UNVERIFIED** host calibration).
pub const DEFAULT_VOG_CHROMA_SHIFT_UV: f32 = 0.0055;

/// Fallback linear HDR tint for Lilith VoG calls (**UNVERIFIED** host approximation; no separate
/// `Lilith_Echo_INST` exists in `Startup.upk`).
pub const DEFAULT_LILITH_VOG_HUE: [f32; 4] = [2.35, 0.90, 2.85, 1.0];

// ------------------------------------------------------------------------------------------------ Public Types

/// Derives a Borderlands 2 VoG `.bik` movie stem from an optional Wwise dialog event name or
/// explicit movie stem (e.g. `"Ak_Play_VO_Ep2_Pt1_01_echo_Angel"` -> `"VO_Ep2_Pt1_01_echo_Angel"`).
///
/// Strips any leading `"Ak_Play_"` prefix (ASCII case-insensitive) and trailing `".bik"` suffix
/// using byte-safe ASCII checks (never slicing mid-UTF-8 codepoint), and strictly rejects path
/// traversal (`..`, `.`, leading `/` or `\`, drive/stream `:`), control characters (including NUL),
/// empty leaves, and dot-prefixed stems.
pub fn derive_vog_movie_stem(event_or_stem: Option<&str>) -> Option<String> {
    let raw = event_or_stem?.trim();
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains(':')
        || raw.chars().any(char::is_control)
    {
        return None;
    }
    let mut leaf = "";
    for seg in raw.split(['/', '\\']) {
        let s = seg.trim();
        if s.is_empty() || s == "." || s == ".." {
            return None;
        }
        leaf = s;
    }
    if leaf.is_empty() {
        return None;
    }
    let leaf_bytes = leaf.as_bytes();
    let without_prefix = match (leaf_bytes.get(..8), leaf.get(8..)) {
        (Some(prefix), Some(rest)) if prefix.eq_ignore_ascii_case(b"ak_play_") => rest,
        _ => leaf,
    };
    let wp_bytes = without_prefix.as_bytes();
    let suffix_start = wp_bytes.len().saturating_sub(4);
    let without_ext = match (wp_bytes.get(suffix_start..), without_prefix.get(..suffix_start)) {
        (Some(suffix), Some(stem))
            if suffix_start > 0 && suffix.eq_ignore_ascii_case(b".bik") =>
        {
            stem
        }
        _ => without_prefix,
    };
    let clean = without_ext.trim();
    if clean.is_empty()
        || clean == "."
        || clean == ".."
        || clean.starts_with('.')
        || clean.contains("..")
        || clean.eq_ignore_ascii_case(".bik")
    {
        return None;
    }
    Some(clean.to_string())
}

/// Resolves the requested VoG movie stem for `caller` without letting unrelated NPC dialogue
/// (e.g. Claptrap speaking while Angel's ECHO banner is active) hijack Angel/Lilith's movie stem.
pub fn select_live_vog_movie_stem(
    caller: VogCaller,
    active_dialog_speaker: Option<&str>,
    active_dialog_event: Option<&str>,
    snapshot_echo_vog_movie: Option<&str>,
) -> Option<String> {
    let dialog_matches_caller = active_dialog_speaker
        .and_then(VogCaller::from_speaker_name)
        .is_some_and(|dialog_caller| dialog_caller == caller);
    if dialog_matches_caller
        && let Some(stem) = derive_vog_movie_stem(active_dialog_event)
    {
        return Some(stem);
    }
    derive_vog_movie_stem(snapshot_echo_vog_movie)
}

/// Active Voice of God (VoG) screen-space hologram speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VogCaller {
    Angel,
    Lilith,
}

impl VogCaller {
    /// Classifies a dialog speaker / portrait token (`"Angel"`, `"Echo-Angel"`, `"Lilith"`, etc.)
    /// into a VoG hologram caller when applicable.
    pub fn from_speaker_name(speaker: &str) -> Option<Self> {
        let lower = speaker.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return None;
        }
        if lower == "angel"
            || lower == "echo-angel"
            || lower == "guardian angel"
            || lower == "vog"
            || lower == "dialogname_angel"
        {
            Some(Self::Angel)
        } else if lower == "lilith"
            || lower == "echo-lilith"
            || lower == "dialogname_lilith"
        {
            Some(Self::Lilith)
        } else {
            None
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Angel => "Angel",
            Self::Lilith => "Lilith",
        }
    }
}

/// Screen-space placement rectangle (pixels, top-left origin) for the `Part_VoG_Echo` quad.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VogScreenRect {
    pub center_px: [f32; 2],
    pub half_size_px: [f32; 2],
}

impl VogScreenRect {
    pub fn left_px(self) -> f32 {
        self.center_px[0] - self.half_size_px[0]
    }

    pub fn right_px(self) -> f32 {
        self.center_px[0] + self.half_size_px[0]
    }

    pub fn top_px(self) -> f32 {
        self.center_px[1] - self.half_size_px[1]
    }

    pub fn bottom_px(self) -> f32 {
        self.center_px[1] + self.half_size_px[1]
    }

    pub fn width_px(self) -> f32 {
        self.half_size_px[0] * 2.0
    }

    pub fn height_px(self) -> f32 {
        self.half_size_px[1] * 2.0
    }
}

/// Live-tuning overrides for [`AngelVogPass`] (`--live-tune`; **UNVERIFIED** host calibration).
///
/// Any `None` field preserves the default shader calibration; non-finite or out-of-range inputs are
/// safely clamped/ignored before GPU uniform packing so live tuning can never inject `NaN`/`Inf`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AngelVogLiveOverrides {
    /// Overall hologram RGB brightness multiplier (default `1.0`, clamped `0.1..=4.0`).
    pub brightness: Option<f32>,
    /// Horizontal square LED-matrix column count across the `4:3` quad (default `84.0`, clamped
    /// `16.0..=256.0`; vertical rows scale by `0.75` for crisp square LED cells).
    pub dot_grid_cols: Option<f32>,
    /// Per-axis square LED cell fill fraction (default `0.74`, clamped `0.25..=0.98`; lower values
    /// widen the dark-blue grid gaps between square LED pixels).
    pub square_cell_fill: Option<f32>,
    /// Extra luminous white-cyan highlight boost for the central face core (eyes, nose bridge,
    /// cheeks, smile; default `0.38`, clamped `0.0..=1.5`).
    pub core_white_boost: Option<f32>,
    /// Overall hologram alpha scale multiplier (default `1.0`, clamped `0.0..=2.0`).
    pub alpha_scale: Option<f32>,
}

impl AngelVogLiveOverrides {
    fn resolve(self) -> (f32, f32, f32, f32, f32) {
        let clamp_opt = |opt: Option<f32>, lo: f32, hi: f32, default: f32| -> f32 {
            match opt {
                Some(v) if v.is_finite() => v.clamp(lo, hi),
                _ => default,
            }
        };
        (
            clamp_opt(self.brightness, 0.1, 4.0, DEFAULT_VOG_BRIGHTNESS),
            clamp_opt(self.dot_grid_cols, 16.0, 256.0, DEFAULT_VOG_LED_GRID_COLS),
            clamp_opt(self.square_cell_fill, 0.25, 0.98, DEFAULT_VOG_SQUARE_CELL_FILL),
            clamp_opt(self.core_white_boost, 0.0, 1.5, DEFAULT_VOG_CORE_WHITE_BOOST),
            clamp_opt(self.alpha_scale, 0.0, 2.0, DEFAULT_VOG_ALPHA_SCALE),
        )
    }
}

/// Latest live RGBA8 video frame pushed from an external Bink 2 / video decoder bridge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VogLiveVideoFrame {
    pub width: u32,
    pub height: u32,
    /// `width * height * 4` bytes, RGBA8 sRGB, top-to-bottom rows.
    pub rgba: Vec<u8>,
    /// Monotonically increasing revision counter used by [`AngelVogPass`] to avoid redundant GPU
    /// uploads when no new frame has arrived.
    pub generation: u64,
}

// ------------------------------------------------------------------------------------------------ State Machine

fn sanitize_unit(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        fallback
    }
}

fn sanitize_non_neg(v: f32, max_v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, max_v)
    } else {
        fallback
    }
}

/// Runtime state machine for BL2's screen-space `Part_VoG_Echo` hologram overlay.
///
/// Tracks the active VoG caller (`Angel` / `Lilith`), active emote & resolved `.bik` filename,
/// linear fade-in/out opacity matching cooked `WillowPlayerController.EchoPSCFadeTime = 0.5 s`,
/// shader animation phase `t`, and an optional live RGBA8 video frame buffer (falling back
/// automatically to cooked `Prop_Electronics.Textures.Tex_StaticAngelMonitor` when absent).
pub struct AngelVogState {
    active_caller: Option<VogCaller>,
    active_emote: Option<String>,
    active_movie: Option<String>,
    /// Last explicitly requested movie stem (kept separate from `active_movie` so falling back to
    /// a table movie never tricks per-frame sync into killing and respawning the Bink subprocess).
    requested_movie: Option<String>,
    desired_visible: bool,
    opacity: f32,
    fade_time_sec: f32,
    phase_sec: f32,
    /// Smoothed live voice RMS (`0.0..=1.0`) driving dynamic `Tex_StaticAngelMonitor` flipbook
    /// cadence & hologram responsiveness when no live Bink 2 decoder frame is attached.
    voice_rms: f32,
    /// Accumulated flipbook cursor phase advanced dynamically by [`Self::advance_with_voice_rms`].
    flipbook_phase: f32,
    /// `true` once [`Self::advance_with_voice_rms`] has driven this call.
    rms_driven: bool,
    material: VogMaterialParams,
    particle: VogScreenParticleSpec,
    angel_portraits: Option<VogDialogPortraitTable>,
    lilith_portraits: Option<VogDialogPortraitTable>,
    live_video_frame: Option<VogLiveVideoFrame>,
    next_video_generation: u64,
    movies_root: Option<PathBuf>,
    bink_player: Option<BinkVideoPlayer>,
    last_bink_frame_index: Option<u64>,
}

impl std::fmt::Debug for AngelVogState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AngelVogState")
            .field("active_caller", &self.active_caller)
            .field("active_emote", &self.active_emote)
            .field("active_movie", &self.active_movie)
            .field("requested_movie", &self.requested_movie)
            .field("desired_visible", &self.desired_visible)
            .field("opacity", &self.opacity)
            .field("voice_rms", &self.voice_rms)
            .field("has_live_video_frame", &self.live_video_frame.is_some())
            .field("has_bink_player", &self.bink_player.is_some())
            .finish()
    }
}

impl Clone for AngelVogState {
    fn clone(&self) -> Self {
        Self {
            active_caller: self.active_caller,
            active_emote: self.active_emote.clone(),
            active_movie: self.active_movie.clone(),
            requested_movie: self.requested_movie.clone(),
            desired_visible: self.desired_visible,
            opacity: self.opacity,
            fade_time_sec: self.fade_time_sec,
            phase_sec: self.phase_sec,
            voice_rms: self.voice_rms,
            flipbook_phase: self.flipbook_phase,
            rms_driven: self.rms_driven,
            material: self.material.clone(),
            particle: self.particle.clone(),
            angel_portraits: self.angel_portraits.clone(),
            lilith_portraits: self.lilith_portraits.clone(),
            live_video_frame: self.live_video_frame.clone(),
            next_video_generation: self.next_video_generation,
            movies_root: self.movies_root.clone(),
            bink_player: None,
            last_bink_frame_index: None,
        }
    }
}

impl Drop for AngelVogState {
    fn drop(&mut self) {
        self.stop_bink_movie();
    }
}

impl Default for AngelVogState {
    fn default() -> Self {
        Self::new()
    }
}

impl AngelVogState {
    /// Creates an idle VoG overlay state with cooked default parameters (`EchoPSCFadeTime = 0.5 s`,
    /// `Hue = [1.5, 1.8, 3.0, 1.0]`, `StaticAmount = 0.3`, `ScanLinesAmount = 0.1`).
    pub fn new() -> Self {
        Self {
            active_caller: None,
            active_emote: None,
            active_movie: None,
            requested_movie: None,
            desired_visible: false,
            opacity: 0.0,
            fade_time_sec: DEFAULT_ECHO_PSC_FADE_TIME_SEC,
            phase_sec: 0.0,
            voice_rms: 0.0,
            flipbook_phase: 0.0,
            rms_driven: false,
            material: VogMaterialParams::default(),
            particle: VogScreenParticleSpec::default(),
            angel_portraits: None,
            lilith_portraits: None,
            live_video_frame: None,
            next_video_generation: 1,
            movies_root: None,
            bink_player: None,
            last_bink_frame_index: None,
        }
    }

    /// Configures the Borderlands 2 install root (or `WillowGame/Movies` folder) so VoG calls
    /// automatically attempt to stream matching Bink 1 (`BIK*`) or Bink 2 (`KB2*` via
    /// `ow-bink2-bridge.exe` + installed `bink2w32.dll`) `.bik` Angel/Lilith videos when available,
    /// falling back cleanly to RMS-animated cooked `Tex_StaticAngelMonitor` when unavailable.
    pub fn set_movies_root(&mut self, install_root_or_movies: &Path) {
        self.movies_root = Some(install_root_or_movies.to_path_buf());
    }

    /// Starts streaming a live Bink 1 (`BIK*`) or Bink 2 (`KB2*`) `.bik` video directly into this
    /// hologram (`enable_audio: false`, since Wwise plays the dialogue voice track separately).
    pub fn start_bink_movie(&mut self, bik_path: &Path, looping: bool) -> Result<(), BinkOpenError> {
        self.stop_bink_movie();
        let opts = BinkVideoOptions {
            looping,
            enable_audio: false,
            volume: 0.0,
            start_sec: 0.0,
        };
        let player = BinkVideoPlayer::open(bik_path, opts)?;
        self.bink_player = Some(player);
        self.last_bink_frame_index = None;
        Ok(())
    }

    /// Resolves `stem_or_name` inside `install_root_or_movies` (supporting both Bink 1 `BIK*` and
    /// Bink 2 `KB2*` movies such as `VO_Ep2_Pt1_01_echo_Angel.bik` when `ow-bink2-bridge.exe` and
    /// installed `bink2w32.dll` are available) and starts streaming frames into the hologram.
    pub fn start_bink_movie_from_install(
        &mut self,
        install_root_or_movies: &Path,
        stem_or_name: &str,
        looping: bool,
    ) -> Result<(), BinkOpenError> {
        let Some(bik_path) = resolve_bink_movie(install_root_or_movies, stem_or_name) else {
            return Err(BinkOpenError::Io(format!(
                "no decodable Bink movie found for {:?} under {}",
                stem_or_name,
                install_root_or_movies.display()
            )));
        };
        self.start_bink_movie(&bik_path, looping)
    }

    /// Immediately stops any active Bink video player (killing ONLY its own `ffmpeg` or
    /// `ow-bink2-bridge.exe` child PID).
    pub fn stop_bink_movie(&mut self) {
        if let Some(mut player) = self.bink_player.take() {
            player.stop();
        }
        self.last_bink_frame_index = None;
    }

    /// Returns `true` when a live [`BinkVideoPlayer`] is attached and streaming frames.
    pub fn has_live_bink_player(&self) -> bool {
        self.bink_player.is_some()
    }

    /// Waits up to `timeout` for the attached [`BinkVideoPlayer`] to produce a frame and pushes it
    /// into the hologram's live video slot (useful for synchronous GPU tests).
    pub fn wait_for_bink_frame(&mut self, timeout: Duration) -> bool {
        let Some(ref mut player) = self.bink_player else {
            return self.live_video_frame.is_some();
        };
        if let Some(frame) = player.wait_for_frame(timeout).cloned() {
            self.last_bink_frame_index = Some(frame.frame_index);
            return self.push_video_frame(frame.width, frame.height, frame.rgba);
        }
        false
    }

    /// Non-blocking poll of the attached [`BinkVideoPlayer`], pushing any newly due RGBA8 frame
    /// into [`Self::push_video_frame`]. Returns `true` if a new frame was uploaded.
    pub fn poll_bink_frame(&mut self) -> bool {
        let polled = if let Some(ref mut player) = self.bink_player {
            let maybe_frame = player.poll_frame().and_then(|f| {
                if self.last_bink_frame_index != Some(f.frame_index) {
                    Some(f.clone())
                } else {
                    None
                }
            });
            let finished = player.is_finished();
            (maybe_frame, finished)
        } else {
            return false;
        };

        let mut pushed = false;
        if let Some(frame) = polled.0 {
            self.last_bink_frame_index = Some(frame.frame_index);
            pushed = self.push_video_frame(frame.width, frame.height, frame.rgba);
        }
        if polled.1 {
            self.stop_bink_movie();
        }
        pushed
    }

    fn begin_call_inner(
        &mut self,
        caller: VogCaller,
        emote: Option<&str>,
        explicit_movie: Option<&str>,
    ) {
        let clean_emote = emote
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let table = match caller {
            VogCaller::Angel => self.angel_portraits.as_ref(),
            VogCaller::Lilith => self.lilith_portraits.as_ref(),
        };
        let table_movie = table
            .and_then(|t| t.resolve_video_movie(clean_emote.as_deref()))
            .map(|m| m.movie_name.clone());
        let explicit_clean = derive_vog_movie_stem(explicit_movie);
        let resolved_movie = explicit_clean.clone().or_else(|| table_movie.clone());

        self.stop_bink_movie();
        self.live_video_frame = None;
        self.active_caller = Some(caller);
        self.active_emote = clean_emote;
        self.requested_movie = explicit_clean;
        self.active_movie = resolved_movie;
        self.desired_visible = true;
        self.voice_rms = 0.0;
        self.flipbook_phase = 0.0;
        self.rms_driven = false;

        let started = self.try_start_active_movie_stream();
        if !started
            && let (Some(root), Some(fallback_movie)) =
                (self.movies_root.clone(), table_movie.as_deref())
            && self.active_movie.as_deref() != Some(fallback_movie)
            && self.start_bink_movie_from_install(&root, fallback_movie, true).is_ok()
        {
            self.active_movie = Some(fallback_movie.to_string());
        }
    }

    fn try_start_active_movie_stream(&mut self) -> bool {
        let (Some(root), Some(movie)) = (self.movies_root.clone(), self.active_movie.clone()) else {
            return false;
        };
        self.start_bink_movie_from_install(&root, &movie, true)
            .is_ok()
    }

    /// Hydrates an idle VoG overlay state directly from dynamically extracted [`VogEchoAssets`].
    pub fn from_assets(assets: &VogEchoAssets) -> Self {
        let mut state = Self::new();
        state.apply_assets(assets);
        state
    }

    /// Updates material, particle, fade duration, and emote-to-movie tables from extracted
    /// [`VogEchoAssets`] without interrupting any active call.
    pub fn apply_assets(&mut self, assets: &VogEchoAssets) {
        self.material = assets.material.clone();
        self.particle = assets.particle.clone();
        self.set_fade_time_sec(assets.particle.echo_psc_fade_time_sec);
        self.angel_portraits = Some(assets.angel_portraits.clone());
        self.lilith_portraits = assets.lilith_portraits.clone();
    }

    /// Sets the fade-in / fade-out duration (`EchoPSCFadeTime`, seconds). Non-finite or negative
    /// inputs fall back cleanly to [`DEFAULT_ECHO_PSC_FADE_TIME_SEC`] (`0.5 s`); `0.0` enables
    /// instant show/hide transitions.
    pub fn set_fade_time_sec(&mut self, fade_time_sec: f32) {
        if fade_time_sec.is_finite() && fade_time_sec >= 0.0 {
            self.fade_time_sec = fade_time_sec.min(60.0);
        } else {
            self.fade_time_sec = DEFAULT_ECHO_PSC_FADE_TIME_SEC;
        }
    }

    /// Starts (or updates) a VoG hologram transmission for `caller` and optional `emote`, resolving
    /// the `.bik` movie filename dynamically from the extracted `DialogName_*` table when loaded.
    pub fn begin_call(&mut self, caller: VogCaller, emote: Option<&str>) {
        self.begin_call_inner(caller, emote, None);
    }

    /// Starts a VoG hologram transmission with an explicit `.bik` movie override (for story lines
    /// whose specific `VO_Ep*_echo_Angel.bik` differs from the generic emote portrait).
    pub fn begin_call_with_movie(
        &mut self,
        caller: VogCaller,
        emote: Option<&str>,
        movie_name: impl Into<String>,
    ) {
        let movie = movie_name.into();
        self.begin_call_inner(caller, emote, Some(&movie));
    }

    /// Begins the `EchoPSCFadeTime` fade-out of the active VoG hologram call.
    pub fn end_call(&mut self) {
        self.desired_visible = false;
    }

    /// Immediately clears active call state, opacity, and any pushed live RGBA video frame,
    /// stopping and reaping any attached Bink subprocess.
    pub fn reset(&mut self) {
        self.stop_bink_movie();
        self.active_caller = None;
        self.active_emote = None;
        self.active_movie = None;
        self.requested_movie = None;
        self.desired_visible = false;
        self.opacity = 0.0;
        self.phase_sec = 0.0;
        self.voice_rms = 0.0;
        self.flipbook_phase = 0.0;
        self.rms_driven = false;
        self.live_video_frame = None;
    }

    /// Stops and reaps any live Bink bridge subprocess and clears transient VoG state across map
    /// transitions while preserving configured `movies_root` and loaded portrait/material assets.
    pub fn reset_for_map_transition(&mut self) {
        self.reset();
    }

    /// Advances the fade-in/out state machine and animated scanline/static clock by `dt_sec`.
    ///
    /// Strictly ignores non-finite (`NaN`, `+Inf`, `-Inf`) or non-positive (`<= 0.0`) time deltas.
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        if !self.fade_time_sec.is_finite() || self.fade_time_sec < 0.0 {
            self.fade_time_sec = DEFAULT_ECHO_PSC_FADE_TIME_SEC;
        }
        if !self.opacity.is_finite() {
            self.opacity = 0.0;
        }
        if !self.phase_sec.is_finite() || self.phase_sec < 0.0 {
            self.phase_sec = 0.0;
        }

        let target = if self.desired_visible { 1.0 } else { 0.0 };
        if self.fade_time_sec <= 1.0e-6 {
            self.opacity = target;
        } else {
            let delta = (dt_sec / self.fade_time_sec).min(1.0);
            if target > self.opacity {
                self.opacity = (self.opacity + delta).min(1.0);
            } else if target < self.opacity {
                self.opacity = (self.opacity - delta).max(0.0);
            }
        }

        if self.desired_visible || self.opacity > 0.0 {
            let step = dt_sec.min(MAX_PHASE_STEP_SEC);
            self.phase_sec += step;
            if self.phase_sec >= SHADER_TIME_WRAP_SEC {
                self.phase_sec %= SHADER_TIME_WRAP_SEC;
            }
            let _ = self.poll_bink_frame();
        }

        if !self.desired_visible && self.opacity <= 0.0 {
            self.stop_bink_movie();
            self.live_video_frame = None;
            self.opacity = 0.0;
            self.active_caller = None;
            self.active_emote = None;
            self.active_movie = None;
            self.requested_movie = None;
            self.voice_rms = 0.0;
            self.flipbook_phase = 0.0;
            self.rms_driven = false;
        }
    }

    /// Canonical single-call advance integrating live Wwise dialogue voice RMS (`0.0..=1.0`):
    /// advances fade-in/out and shader phase via [`Self::tick`] while dynamically modulating the
    /// 6-frame `Tex_StaticAngelMonitor` flipbook cadence by live speech amplitude when no live
    /// Bink 2 video frame is attached (**UNVERIFIED**).
    pub fn advance_with_voice_rms(&mut self, dt_sec: f32, voice_rms: f32) {
        self.tick(dt_sec);
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        if !self.desired_visible && self.opacity <= 0.0 {
            return;
        }
        if !self.voice_rms.is_finite() || self.voice_rms < 0.0 {
            self.voice_rms = 0.0;
        }
        if !self.flipbook_phase.is_finite() || self.flipbook_phase < 0.0 {
            self.flipbook_phase = 0.0;
        }
        let target_rms = if voice_rms.is_finite() {
            voice_rms.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let step = dt_sec.min(MAX_PHASE_STEP_SEC);
        let tau = if target_rms >= self.voice_rms { 0.04 } else { 0.14 };
        let alpha = (step / (step + tau)).clamp(0.0, 1.0);
        self.voice_rms = (self.voice_rms + (target_rms - self.voice_rms) * alpha).clamp(0.0, 1.0);
        // Gentle idle head motion (~1.2 frames/s) accelerating expressively up to ~8.5 frames/s
        // during active speech syllables so Angel visibly speaks on Bink 2 fallback installs.
        // Wrap at LCM(1..=16) = 720,720.0 (exact in f32) so any flipbook strip length 1..=16
        // wraps seamlessly without phase jumps.
        let rate_fps = 1.2 + 7.3 * self.voice_rms;
        let next_flip = (self.flipbook_phase + step * rate_fps).rem_euclid(720_720.0);
        self.flipbook_phase = if next_flip.is_finite() { next_flip } else { 0.0 };
        self.rms_driven = true;
    }

    /// Uploads a live RGB24 video frame (`width * height * 3` bytes, sRGB) from a Bink 2 / video
    /// decoder bridge, expanding cleanly to opaque RGBA8 via [`Self::push_video_frame`].
    pub fn push_rgb_video_frame(&mut self, width: u32, height: u32, rgb: &[u8]) -> bool {
        if width == 0
            || height == 0
            || width > MAX_VIDEO_FRAME_DIM
            || height > MAX_VIDEO_FRAME_DIM
        {
            return false;
        }
        let Some(pixels) = (width as usize).checked_mul(height as usize) else {
            return false;
        };
        let Some(expected_rgb) = pixels.checked_mul(3) else {
            return false;
        };
        let Some(expected_rgba) = pixels.checked_mul(4) else {
            return false;
        };
        if rgb.len() != expected_rgb {
            return false;
        }
        let mut rgba = Vec::with_capacity(expected_rgba);
        for px in rgb.chunks_exact(3) {
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
        self.push_video_frame(width, height, rgba)
    }

    /// Returns the current smoothed live voice RMS (`0.0..=1.0`).
    pub fn voice_rms(&self) -> f32 {
        sanitize_unit(self.voice_rms, 0.0)
    }

    /// Returns `true` when the hologram is visible and currently animating the cooked
    /// `Tex_StaticAngelMonitor` flipbook fallback (no live Bink video frame attached).
    pub fn is_using_flipbook_fallback(&self) -> bool {
        self.is_visible() && !self.has_live_video_frame()
    }

    /// Evaluates the active flipbook cursor in `0.0..frame_count` for `Tex_StaticAngelMonitor`,
    /// using RMS-driven speech cadence when [`Self::advance_with_voice_rms`] is driving this state
    /// and falling back cleanly to `flipbook_frame_cursor(phase_sec, frame_count)` otherwise.
    pub fn flipbook_frame_pos(&self, frame_count: u32) -> f32 {
        if frame_count <= 1 {
            return 0.0;
        }
        if self.rms_driven && self.flipbook_phase.is_finite() {
            self.flipbook_phase.max(0.0).rem_euclid(frame_count as f32)
        } else {
            flipbook_frame_cursor(self.phase_sec(), frame_count)
        }
    }

    /// Uploads a live RGBA8 video frame (`width * height * 4` bytes, sRGB) for display inside the
    /// hologram quad (ready for a future Bink 2 decoder bridge).
    ///
    /// Returns `true` if accepted; returns `false` without mutating any existing valid frame when
    /// dimensions are zero, exceed [`MAX_VIDEO_FRAME_DIM`], or do not match `rgba.len()`.
    pub fn push_video_frame(&mut self, width: u32, height: u32, rgba: Vec<u8>) -> bool {
        if width == 0
            || height == 0
            || width > MAX_VIDEO_FRAME_DIM
            || height > MAX_VIDEO_FRAME_DIM
        {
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
        let generation = self.next_video_generation;
        self.next_video_generation = self.next_video_generation.wrapping_add(1).max(1);
        self.live_video_frame = Some(VogLiveVideoFrame {
            width,
            height,
            rgba,
            generation,
        });
        true
    }

    /// Drops the live RGBA8 video frame so [`AngelVogPass`] automatically falls back to cooked
    /// `Prop_Electronics.Textures.Tex_StaticAngelMonitor`.
    pub fn clear_video_frame(&mut self) {
        self.live_video_frame = None;
    }

    pub fn live_video_frame(&self) -> Option<&VogLiveVideoFrame> {
        self.live_video_frame.as_ref()
    }

    pub fn has_live_video_frame(&self) -> bool {
        self.live_video_frame.is_some()
    }

    pub fn active_caller(&self) -> Option<VogCaller> {
        self.active_caller
    }

    pub fn active_emote(&self) -> Option<&str> {
        self.active_emote.as_deref()
    }

    pub fn active_movie(&self) -> Option<&str> {
        self.active_movie.as_deref()
    }

    pub fn requested_movie(&self) -> Option<&str> {
        self.requested_movie.as_deref()
    }

    pub fn desired_visible(&self) -> bool {
        self.desired_visible
    }

    pub fn opacity(&self) -> f32 {
        sanitize_unit(self.opacity, 0.0)
    }

    pub fn fade_time_sec(&self) -> f32 {
        self.fade_time_sec
    }

    pub fn phase_sec(&self) -> f32 {
        sanitize_non_neg(self.phase_sec, SHADER_TIME_WRAP_SEC, 0.0)
    }

    pub fn material(&self) -> &VogMaterialParams {
        &self.material
    }

    pub fn particle(&self) -> &VogScreenParticleSpec {
        &self.particle
    }

    /// Combined scalar opacity fed into the hologram pass (`state.opacity * material.echo_opacity *
    /// material.p_fade * particle.start_alpha`).
    pub fn effective_opacity(&self) -> f32 {
        let base = sanitize_unit(self.opacity, 0.0);
        let echo_op = sanitize_unit(self.material.echo_opacity, 1.0);
        let p_fade = sanitize_unit(self.material.p_fade, 1.0);
        let start_a = sanitize_unit(self.particle.start_alpha, 0.9);
        (base * echo_op * p_fade * start_a).clamp(0.0, 1.0)
    }

    /// Returns `true` when the overlay should be drawn this frame.
    pub fn is_visible(&self) -> bool {
        self.effective_opacity() > 0.0005 && (self.desired_visible || self.active_caller.is_some())
    }

    /// Linear HDR hologram tint vector for the current caller (`Hue` from `Angel_Echo_INST` for
    /// Angel; **UNVERIFIED** siren-violet tint for Lilith).
    pub fn caller_hue(&self) -> [f32; 4] {
        let raw = match self.active_caller {
            Some(VogCaller::Lilith) => DEFAULT_LILITH_VOG_HUE,
            Some(VogCaller::Angel) | None => self.material.hue,
        };
        [
            sanitize_non_neg(raw[0], 16.0, 1.5),
            sanitize_non_neg(raw[1], 16.0, 1.8),
            sanitize_non_neg(raw[2], 16.0, 3.0),
            sanitize_unit(raw[3], 1.0),
        ]
    }

    /// Subtle deterministic holographic shimmer factor (**UNVERIFIED** host calibration; uses
    /// `ow_core::num::sin_f64` per workspace lint N3).
    pub fn flicker_factor(&self) -> f32 {
        let t = f64::from(self.phase_sec());
        let slow = sin_f64(t * 7.3);
        let fast = sin_f64(t * 31.7 + 0.6);
        let transition_boost = 1.0 - (f64::from(self.opacity()) * 2.0 - 1.0).abs();
        let voice_boost = f64::from(self.voice_rms()) * 0.03;
        let raw = 0.97 + voice_boost + 0.025 * slow + (0.015 + 0.06 * transition_boost) * fast;
        (raw as f32).clamp(0.82, 1.05)
    }

    /// Computes the screen-space quad rectangle (`center_px`, `half_size_px`) for `viewport`
    /// respecting the cooked `Part_VoG_Echo` scaling mode (`ESPSM_FitToVertical`), sprite aspect
    /// ratio (`StartSize = 13.3333 x 10.0` or live 16:9 video frame), and upper-center placement
    /// (**UNVERIFIED** host framing calibration until verified against `ref_angel_live.png`).
    pub fn compute_screen_rect(&self, viewport: (u32, u32)) -> Option<VogScreenRect> {
        let (vw_u, vh_u) = viewport;
        if vw_u == 0 || vh_u == 0 {
            return None;
        }
        let vw = vw_u as f32;
        let vh = vh_u as f32;

        // Derive quad aspect from cooked `StartSize` (`13.3333 / 10.0 = 4:3`) or live video
        // frame dimensions when a widescreen (e.g. `320x180`) live frame is active.
        let cooked_aspect = if self.particle.start_size[0].is_finite()
            && self.particle.start_size[1].is_finite()
            && self.particle.start_size[0] > 0.01
            && self.particle.start_size[1] > 0.01
        {
            (self.particle.start_size[0] / self.particle.start_size[1]).clamp(0.5, 3.0)
        } else {
            4.0 / 3.0
        };
        let quad_aspect = if let Some(frame) = self.live_video_frame.as_ref()
            && frame.width > 0
            && frame.height > 0
        {
            (frame.width as f32 / frame.height as f32).clamp(0.5, 3.0)
        } else {
            cooked_aspect
        };

        let content_aspect = if self.particle.content_dims[0].is_finite()
            && self.particle.content_dims[1].is_finite()
            && self.particle.content_dims[0] > 0.01
            && self.particle.content_dims[1] > 0.01
        {
            (self.particle.content_dims[0] / self.particle.content_dims[1]).clamp(0.5, 4.0)
        } else {
            16.0 / 9.0
        };

        let (mut quad_w, mut quad_h) = match self.particle.scaling_mode {
            VogScalingMode::FitToVertical => {
                let h = vh * DEFAULT_VOG_HEIGHT_FRAC;
                (h * quad_aspect, h)
            }
            VogScalingMode::FitToHorizontal => {
                let ref_h = vw / content_aspect;
                let h = ref_h * DEFAULT_VOG_HEIGHT_FRAC;
                (h * quad_aspect, h)
            }
            VogScalingMode::FitToInterior => {
                let h = vh.min(vw / content_aspect) * DEFAULT_VOG_HEIGHT_FRAC;
                (h * quad_aspect, h)
            }
            VogScalingMode::FitToExterior => {
                let h = vh.max(vw / content_aspect) * DEFAULT_VOG_HEIGHT_FRAC;
                (h * quad_aspect, h)
            }
            VogScalingMode::FitToViewport => {
                let h = vh * DEFAULT_VOG_HEIGHT_FRAC;
                let w = vw * (DEFAULT_VOG_HEIGHT_FRAC * quad_aspect / content_aspect);
                (w, h)
            }
        };

        // Never let narrow/portrait viewports clip the hologram horizontally past 92% width.
        if quad_w > vw * 0.92 && quad_w > 0.0 {
            let scale = (vw * 0.92) / quad_w;
            quad_w *= scale;
            quad_h *= scale;
        }

        // Subtle horizontal shift from `StartLocation.X` relative to `ContentDims.X` (`0.01 / 16`).
        let offset_x_frac = if self.particle.start_location[0].is_finite()
            && self.particle.content_dims[0].is_finite()
            && self.particle.content_dims[0] > 0.01
        {
            (self.particle.start_location[0] / self.particle.content_dims[0]).clamp(-0.35, 0.35)
        } else {
            0.0
        };

        let center_x = vw * (0.5 + offset_x_frac);
        let center_y = vh * DEFAULT_VOG_ANCHOR_Y_FRAC;
        let half_w = (quad_w * 0.5).max(1.0);
        let half_h = (quad_h * 0.5).max(1.0);
        if !center_x.is_finite()
            || !center_y.is_finite()
            || !half_w.is_finite()
            || !half_h.is_finite()
        {
            return None;
        }
        Some(VogScreenRect {
            center_px: [center_x, center_y],
            half_size_px: [half_w, half_h],
        })
    }
}

// =================================================================================================
// Wave 25B #1: AngelTransmissionPacingGuard (Stem Dedup, Smooth Fade Envelope & Audio-Only Fallback)
// AI-assisted (Antigravity / Gemini Helium).
//
// Status: UNVERIFIED host pacing/fade tunings (`AGENTS.md` rules 4 & 7).
// =================================================================================================

/// Default bounded history ring capacity for consecutive VoG stem deduplication (`UNVERIFIED`).
pub const DEFAULT_VOG_DEDUP_HISTORY_CAP: usize = 8;

/// Default cooldown window (seconds) during which an identical VoG stem is suppressed (`UNVERIFIED`).
pub const DEFAULT_VOG_DEDUP_COOLDOWN_SEC: f32 = 2.0;

/// Default portrait fade-in duration (seconds) (`UNVERIFIED`).
pub const DEFAULT_VOG_GUARD_FADE_IN_SEC: f32 = 0.35;

/// Default portrait full-opacity hold duration (seconds) (`UNVERIFIED`).
pub const DEFAULT_VOG_GUARD_HOLD_SEC: f32 = 2.5;

/// Default portrait fade-out duration (seconds) (`UNVERIFIED`).
pub const DEFAULT_VOG_GUARD_FADE_OUT_SEC: f32 = 0.45;

/// Maximum history ring size allowed in [`AngelPacingConfig`] (`UNVERIFIED`).
pub const MAX_VOG_DEDUP_HISTORY_CAP: usize = 64;

/// Maximum single-step delta (seconds) accepted by [`AngelTransmissionPacingGuard::tick`].
const MAX_GUARD_STEP_SEC: f32 = 120.0;

/// Current lifecycle phase of [`AngelTransmissionPacingGuard`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AngelTransmissionPhase {
    #[default]
    Idle,
    FadeIn,
    Hold,
    FadeOut,
}

/// Active media presentation path for an Angel VoG transmission (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AngelMediaMode {
    /// Decodable Bink video portrait is available alongside audio.
    BinkVideo,
    /// Bink media is unavailable; play dialogue audio without forcing a broken video portrait.
    #[default]
    AudioOnlyFallback,
}

/// Outcome returned by [`AngelTransmissionPacingGuard::trigger`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransmissionTriggerResult {
    /// Transmission accepted and fade envelope started.
    Accepted { media_mode: AngelMediaMode },
    /// Rapid or reloaded duplicate stem suppressed within the active window or cooldown ring.
    Deduplicated { stem: String },
    /// Stem was empty, malformed, or rejected by [`derive_vog_movie_stem`].
    RejectedInvalidStem,
}

/// Timing and deduplication configuration for [`AngelTransmissionPacingGuard`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AngelPacingConfig {
    pub history_cap: usize,
    pub dedup_cooldown_sec: f32,
    pub fade_in_sec: f32,
    pub hold_sec: f32,
    pub fade_out_sec: f32,
}

impl Default for AngelPacingConfig {
    fn default() -> Self {
        Self {
            history_cap: DEFAULT_VOG_DEDUP_HISTORY_CAP,
            dedup_cooldown_sec: DEFAULT_VOG_DEDUP_COOLDOWN_SEC,
            fade_in_sec: DEFAULT_VOG_GUARD_FADE_IN_SEC,
            hold_sec: DEFAULT_VOG_GUARD_HOLD_SEC,
            fade_out_sec: DEFAULT_VOG_GUARD_FADE_OUT_SEC,
        }
    }
}

impl AngelPacingConfig {
    /// Returns a strictly finite, bounded configuration copy (`UNVERIFIED`).
    pub fn sanitized(&self) -> Self {
        Self {
            history_cap: self.history_cap.clamp(1, MAX_VOG_DEDUP_HISTORY_CAP),
            dedup_cooldown_sec: sanitize_non_neg(
                self.dedup_cooldown_sec,
                60.0,
                DEFAULT_VOG_DEDUP_COOLDOWN_SEC,
            ),
            fade_in_sec: sanitize_non_neg(self.fade_in_sec, 10.0, DEFAULT_VOG_GUARD_FADE_IN_SEC),
            hold_sec: sanitize_non_neg(self.hold_sec, 120.0, DEFAULT_VOG_GUARD_HOLD_SEC),
            fade_out_sec: sanitize_non_neg(self.fade_out_sec, 10.0, DEFAULT_VOG_GUARD_FADE_OUT_SEC),
        }
    }
}

fn smoothstep_unit(t: f32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let u = t.clamp(0.0, 1.0);
    (u * u * (3.0 - 2.0 * u)).clamp(0.0, 1.0)
}

/// Pacing, deduplication, smooth fade envelope, and audio-only fallback guard for Angel VoG
/// transmissions (`UNVERIFIED` host tuning; strictly `Send + Sync`).
#[derive(Debug, Clone, PartialEq)]
pub struct AngelTransmissionPacingGuard {
    config: AngelPacingConfig,
    history: VecDeque<(String, f64)>,
    clock_sec: f64,
    active_stem: Option<String>,
    phase: AngelTransmissionPhase,
    phase_elapsed_sec: f32,
    fade_out_start_opacity: f32,
    media_mode: AngelMediaMode,
    dedup_suppressed_count: u64,
    accepted_count: u64,
}

impl Default for AngelTransmissionPacingGuard {
    fn default() -> Self {
        Self::new(AngelPacingConfig::default())
    }
}

impl AngelTransmissionPacingGuard {
    /// Creates a new idle pacing guard with sanitized `config` (`UNVERIFIED`).
    pub fn new(config: AngelPacingConfig) -> Self {
        let cfg = config.sanitized();
        Self {
            config: cfg,
            history: VecDeque::with_capacity(cfg.history_cap),
            clock_sec: 0.0,
            active_stem: None,
            phase: AngelTransmissionPhase::Idle,
            phase_elapsed_sec: 0.0,
            fade_out_start_opacity: 0.0,
            media_mode: AngelMediaMode::AudioOnlyFallback,
            dedup_suppressed_count: 0,
            accepted_count: 0,
        }
    }

    /// Creates a pacing guard using default `UNVERIFIED` timings.
    pub fn with_defaults() -> Self {
        Self::default()
    }

    /// Attempts to start a transmission for `event_or_stem`.
    ///
    /// - Rejects invalid/path-traversal stems via [`derive_vog_movie_stem`].
    /// - Suppresses duplicates if the normalized stem matches the active transmission or appears
    ///   inside the bounded recent history ring within `dedup_cooldown_sec`.
    /// - Selects [`AngelMediaMode::BinkVideo`] when `bink_available` is `true`, or
    ///   [`AngelMediaMode::AudioOnlyFallback`] when Bink media is unavailable (`UNVERIFIED`).
    pub fn trigger(
        &mut self,
        event_or_stem: &str,
        bink_available: bool,
    ) -> TransmissionTriggerResult {
        let Some(stem) = derive_vog_movie_stem(Some(event_or_stem)) else {
            return TransmissionTriggerResult::RejectedInvalidStem;
        };

        let is_active_dup = self.phase != AngelTransmissionPhase::Idle
            && self
                .active_stem
                .as_deref()
                .is_some_and(|cur| cur.eq_ignore_ascii_case(&stem));
        let cooldown = f64::from(self.config.dedup_cooldown_sec);
        let is_recent_dup = self.history.iter().any(|(prev, triggered_at)| {
            prev.eq_ignore_ascii_case(&stem) && (self.clock_sec - *triggered_at) <= cooldown
        });

        if is_active_dup || is_recent_dup {
            self.dedup_suppressed_count = self.dedup_suppressed_count.saturating_add(1);
            return TransmissionTriggerResult::Deduplicated { stem };
        }

        while self.history.len() >= self.config.history_cap {
            self.history.pop_front();
        }
        self.history.push_back((stem.clone(), self.clock_sec));

        let media_mode = if bink_available {
            AngelMediaMode::BinkVideo
        } else {
            AngelMediaMode::AudioOnlyFallback
        };
        self.active_stem = Some(stem);
        self.media_mode = media_mode;
        self.phase_elapsed_sec = 0.0;
        self.fade_out_start_opacity = 0.0;
        self.phase = if self.config.fade_in_sec > 0.0 {
            AngelTransmissionPhase::FadeIn
        } else if self.config.hold_sec > 0.0 {
            AngelTransmissionPhase::Hold
        } else if self.config.fade_out_sec > 0.0 {
            self.fade_out_start_opacity = 1.0;
            AngelTransmissionPhase::FadeOut
        } else {
            self.active_stem = None;
            AngelTransmissionPhase::Idle
        };
        self.accepted_count = self.accepted_count.saturating_add(1);
        TransmissionTriggerResult::Accepted { media_mode }
    }

    /// Transitions an active transmission smoothly into fade-out from its current opacity.
    pub fn request_fade_out(&mut self) {
        if matches!(
            self.phase,
            AngelTransmissionPhase::FadeIn | AngelTransmissionPhase::Hold
        ) {
            let cur_opacity = self.opacity();
            if self.config.fade_out_sec > 0.0 && cur_opacity > 0.0 {
                self.fade_out_start_opacity = cur_opacity;
                self.phase_elapsed_sec = 0.0;
                self.phase = AngelTransmissionPhase::FadeOut;
            } else {
                self.phase = AngelTransmissionPhase::Idle;
                self.phase_elapsed_sec = 0.0;
                self.fade_out_start_opacity = 0.0;
                self.active_stem = None;
            }
        }
    }

    /// Advances the guard clock and smooth fade-in/hold/fade-out envelope by `dt_sec`.
    ///
    /// Strictly ignores non-finite (`NaN`, `Inf`) or non-positive (`<= 0.0`) deltas and clamps
    /// extreme spikes to `MAX_GUARD_STEP_SEC`. Returns the updated transmission opacity
    /// (`0.0..=1.0`).
    pub fn tick(&mut self, dt_sec: f32) -> f32 {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.opacity();
        }
        let mut remaining = dt_sec.min(MAX_GUARD_STEP_SEC);
        self.clock_sec += f64::from(remaining);

        // Guard loop runs at most 4 phase transitions (`FadeIn -> Hold -> FadeOut -> Idle`).
        for _ in 0..4 {
            if remaining <= 0.0 || self.phase == AngelTransmissionPhase::Idle {
                break;
            }
            match self.phase {
                AngelTransmissionPhase::Idle => break,
                AngelTransmissionPhase::FadeIn => {
                    let dur = self.config.fade_in_sec;
                    let left = (dur - self.phase_elapsed_sec).max(0.0);
                    if remaining < left {
                        self.phase_elapsed_sec += remaining;
                        remaining = 0.0;
                    } else {
                        remaining -= left;
                        self.phase_elapsed_sec = 0.0;
                        if self.config.hold_sec > 0.0 {
                            self.phase = AngelTransmissionPhase::Hold;
                        } else if self.config.fade_out_sec > 0.0 {
                            self.fade_out_start_opacity = 1.0;
                            self.phase = AngelTransmissionPhase::FadeOut;
                        } else {
                            self.phase = AngelTransmissionPhase::Idle;
                            self.active_stem = None;
                        }
                    }
                }
                AngelTransmissionPhase::Hold => {
                    let dur = self.config.hold_sec;
                    let left = (dur - self.phase_elapsed_sec).max(0.0);
                    if remaining < left {
                        self.phase_elapsed_sec += remaining;
                        remaining = 0.0;
                    } else {
                        remaining -= left;
                        self.phase_elapsed_sec = 0.0;
                        if self.config.fade_out_sec > 0.0 {
                            self.fade_out_start_opacity = 1.0;
                            self.phase = AngelTransmissionPhase::FadeOut;
                        } else {
                            self.phase = AngelTransmissionPhase::Idle;
                            self.active_stem = None;
                        }
                    }
                }
                AngelTransmissionPhase::FadeOut => {
                    let dur = self.config.fade_out_sec;
                    let left = (dur - self.phase_elapsed_sec).max(0.0);
                    if remaining < left {
                        self.phase_elapsed_sec += remaining;
                        remaining = 0.0;
                    } else {
                        remaining -= left;
                        self.phase_elapsed_sec = 0.0;
                        self.fade_out_start_opacity = 0.0;
                        self.phase = AngelTransmissionPhase::Idle;
                        self.active_stem = None;
                    }
                }
            }
        }
        self.opacity()
    }

    /// Smooth transmission envelope opacity in `0.0..=1.0` (`UNVERIFIED` smoothstep curve).
    pub fn opacity(&self) -> f32 {
        let raw = match self.phase {
            AngelTransmissionPhase::Idle => 0.0,
            AngelTransmissionPhase::FadeIn => {
                if self.config.fade_in_sec <= 1.0e-6 {
                    1.0
                } else {
                    smoothstep_unit(self.phase_elapsed_sec / self.config.fade_in_sec)
                }
            }
            AngelTransmissionPhase::Hold => 1.0,
            AngelTransmissionPhase::FadeOut => {
                if self.config.fade_out_sec <= 1.0e-6 {
                    0.0
                } else {
                    let out = 1.0 - smoothstep_unit(self.phase_elapsed_sec / self.config.fade_out_sec);
                    sanitize_unit(self.fade_out_start_opacity, 1.0) * out
                }
            }
        };
        sanitize_unit(raw, 0.0)
    }

    /// Effective portrait render opacity (`0.0` during [`AngelMediaMode::AudioOnlyFallback`] or
    /// [`AngelTransmissionPhase::Idle`], otherwise matches [`Self::opacity`]).
    pub fn portrait_opacity(&self) -> f32 {
        if self.media_mode == AngelMediaMode::AudioOnlyFallback {
            0.0
        } else {
            self.opacity()
        }
    }

    /// Returns `true` when the active (or last triggered) transmission is in audio-only fallback
    /// mode because Bink media was unavailable.
    pub const fn is_audio_only_fallback(&self) -> bool {
        matches!(self.media_mode, AngelMediaMode::AudioOnlyFallback)
    }

    /// Returns `true` when a live video portrait should be drawn on screen this frame.
    pub fn should_render_portrait(&self) -> bool {
        self.media_mode == AngelMediaMode::BinkVideo && self.opacity() > 0.0
    }

    /// Returns `true` while dialogue audio should continue playing (including audio-only fallback).
    pub const fn should_play_audio(&self) -> bool {
        !matches!(self.phase, AngelTransmissionPhase::Idle)
    }

    pub const fn media_mode(&self) -> AngelMediaMode {
        self.media_mode
    }

    pub const fn phase(&self) -> AngelTransmissionPhase {
        self.phase
    }

    pub fn active_stem(&self) -> Option<&str> {
        self.active_stem.as_deref()
    }

    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    pub const fn history_cap(&self) -> usize {
        self.config.history_cap
    }

    pub const fn dedup_suppressed_count(&self) -> u64 {
        self.dedup_suppressed_count
    }

    pub const fn accepted_count(&self) -> u64 {
        self.accepted_count
    }

    /// Clears active transmission state and dedup history (e.g. map transition / new game).
    pub fn reset(&mut self) {
        self.history.clear();
        self.active_stem = None;
        self.phase = AngelTransmissionPhase::Idle;
        self.phase_elapsed_sec = 0.0;
        self.fade_out_start_opacity = 0.0;
        self.media_mode = AngelMediaMode::AudioOnlyFallback;
        self.dedup_suppressed_count = 0;
        self.accepted_count = 0;
    }
}

// ------------------------------------------------------------------------------------------------ WGSL Shader

/// Screen-space `Part_VoG_Echo` translucent cyan-blue hologram WGSL shader.
///
/// Combines:
/// - `video_tex`: live RGBA8 video frame (`VOG_Movie`) or unpacked `4:3` monochrome
///   `Tex_StaticAngelMonitor` portrait (RGB = monochrome luminance, A = silhouette matte)
/// - `mask_tex`: cooked `FX_ENV_VOG.Textures.Echo_Masks` (`R` = inner oval portrait mask, `G` =
///   outer halo mask, `B` = unused)
/// - `static_tex`: cooked `FX_ENV_VOG.Textures.electric_light` (`R` = horizontal phase wave, `G` =
///   ethereal plasma wisps, `B` = high-frequency electric static/scanline noise)
///
/// **UNVERIFIED** host shader calibration visually tuned against `ref_angel_live.png` (pure
/// glowing monochrome cyan-blue ramp, crisp halftone dot-matrix strictly inside the portrait
/// silhouette with zero outer box/halo haze, and zero WGSL `pow(0.0, y)` hazards).
const ANGEL_VOG_SHADER: &str = r#"
struct AngelVogUniform {
    // xy = center_px, zw = half_size_px
    rect: vec4<f32>,
    // xy = inv_viewport, z = effective_opacity (0..1), w = time_sec
    view_time: vec4<f32>,
    // xyz = linear HDR Hue (cooked Angel_Echo_INST: 1.5, 1.8, 3.0), w = flicker
    hue: vec4<f32>,
    // x = static_amount (0.3), y = scan_lines_amount (0.1), z = chroma_shift_uv,
    // w = video_mode (0.0 = pre-keyed silhouette fallback, 1.0 = live video, 2.0 = opaque fallback)
    fx_params: vec4<f32>,
    // x = dot_grid_cols (84.0), y = dot_grid_rows (63.0), z = square_cell_fill (0.74),
    // w = core_white_boost (0.38)
    led_params: vec4<f32>,
    // x = brightness (1.0), y = alpha_scale (1.0), z = flipbook_frame_count (1.0 or 6.0),
    // w = flipbook_frame_pos (0.0..frame_count)
    live_scale: vec4<f32>,
};

@group(0) @binding(0) var video_tex: texture_2d<f32>;
@group(0) @binding(1) var mask_tex: texture_2d<f32>;
@group(0) @binding(2) var static_tex: texture_2d<f32>;
@group(0) @binding(3) var clamp_sampler: sampler;
@group(0) @binding(4) var wrap_sampler: sampler;
@group(0) @binding(5) var<uniform> u: AngelVogUniform;

struct VsOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> VsOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0, -1.0),
        vec2<f32>( 1.0,  1.0),
        vec2<f32>(-1.0,  1.0),
    );
    let c = corners[vid];
    let px = u.rect.x + c.x * u.rect.z;
    let py = u.rect.y + c.y * u.rect.w;
    let ndc_x = px * u.view_time.x * 2.0 - 1.0;
    let ndc_y = 1.0 - py * u.view_time.y * 2.0;

    var out: VsOut;
    out.position = vec4<f32>(ndc_x, ndc_y, 0.0, 1.0);
    out.uv = vec2<f32>(c.x * 0.5 + 0.5, c.y * 0.5 + 0.5);
    return out;
}

fn lin_to_srgb_ch(c: f32) -> f32 {
    let v = clamp(c, 0.0, 1.0);
    if (v <= 0.0031308) {
        return v * 12.92;
    }
    return 1.055 * pow(max(v, 1e-6), 1.0 / 2.4) - 0.055;
}

fn sample_portrait_video(uv: vec2<f32>, frame_count: f32, frame_pos: f32) -> vec4<f32> {
    if (frame_count <= 1.5) {
        return textureSample(video_tex, clamp_sampler, uv);
    }
    let fc = floor(frame_count + 0.5);
    let wrapped = frame_pos - floor(frame_pos / fc) * fc;
    let f0 = floor(wrapped);
    let f1 = select(f0 + 1.0, 0.0, f0 + 1.0 >= fc);
    let blend = smoothstep(0.18, 0.82, fract(wrapped));
    let ux = clamp(uv.x, 0.004, 0.996);
    let uv0 = vec2<f32>((f0 + ux) / fc, uv.y);
    let uv1 = vec2<f32>((f1 + ux) / fc, uv.y);
    return mix(
        textureSample(video_tex, clamp_sampler, uv0),
        textureSample(video_tex, clamp_sampler, uv1),
        blend,
    );
}

fn eval_angel_vog(uv: vec2<f32>) -> vec4<f32> {
    let t = u.view_time.w;
    let static_amt = clamp(u.fx_params.x, 0.0, 2.0);
    let scan_amt = clamp(u.fx_params.y, 0.0, 2.0);
    let chroma_uv = clamp(u.fx_params.z, 0.0, 0.04);
    let video_mode = u.fx_params.w;

    let grid_cols = clamp(u.led_params.x, 16.0, 256.0);
    let grid_rows = clamp(u.led_params.y, 12.0, 192.0);
    let cell_fill = clamp(u.led_params.z, 0.25, 0.98);
    let core_white_boost = clamp(u.led_params.w, 0.0, 1.5);
    let brightness = clamp(u.live_scale.x, 0.1, 4.0);
    let alpha_scale = clamp(u.live_scale.y, 0.0, 2.0);
    let flipbook_frames = max(u.live_scale.z, 1.0);
    let flipbook_pos = max(u.live_scale.w, 0.0);

    // 1. Sample cooked `Echo_Masks` (`R` = inner oval portrait mask) and dual-scrolling
    // `electric_light` (`VOG_static` / `Lilith_Ethereal`) layers.
    let mask_sample = textureSample(mask_tex, clamp_sampler, uv);
    let inner_mask = smoothstep(0.03, 0.72, mask_sample.r);

    let static_uv_a = vec2<f32>(
        fract(uv.x * 1.15 + sin(t * 2.1) * 0.035),
        fract(uv.y * 1.35 - t * 0.62),
    );
    let static_uv_b = vec2<f32>(
        fract(uv.x * 0.85 - t * 0.16),
        fract(uv.y * 2.10 + t * 1.28),
    );
    let s1 = textureSample(static_tex, wrap_sampler, static_uv_a);
    let s2 = textureSample(static_tex, wrap_sampler, static_uv_b);

    // Subtle horizontal holographic jitter driven by `electric_light` surges (never tears face),
    // plus subtle organic speaking head-sway when animating the 6-frame `Tex_StaticAngelMonitor` flipbook.
    let jitter_pulse = smoothstep(0.82, 0.99, s1.b * s2.b);
    let jitter_x = (s1.r - 0.5) * 0.010 * static_amt * jitter_pulse;
    let sway_amp = select(0.0, 1.0, flipbook_frames > 1.5);
    let sway_x = sin(t * 1.85) * 0.013 * sway_amp;
    let sway_y = cos(t * 2.40) * 0.008 * sway_amp;
    let base_uv = clamp(vec2<f32>(uv.x + jitter_x + sway_x, uv.y + sway_y), vec2<f32>(0.0), vec2<f32>(1.0));

    // 2. Sample portrait / live video luminance cleanly (strictly monochrome -> zero warm/pink
    // skin-tone bleed; `sqrt(max(..., 0.0))` converts linear sRGB fetch to perceptual brightness
    // with zero WGSL `pow(0.0, y)` hazard).
    let vid = sample_portrait_video(base_uv, flipbook_frames, flipbook_pos);

    // 2b. Fast-path for real Borderlands 2 live-action Bink 2 (`KB2j`) RGBA holograms such as
    // `VO_Ep2_Pt1_01_echo_Angel.bik` (`960x540`, `A in 0..213`): Gearbox pre-baked both the
    // electric-blue/white LED dot-matrix portrait into `RGB` and the exact soft hair/head
    // silhouette matte into `A`. Preserve those directly without a second mismatched LED grid
    // or luma-thresholding that would punch holes through dark eyes/eyebrows/hair over bright
    // daytime skies (verified visually against `ref_angel_live.png`; subtle shimmer UNVERIFIED).
    if (video_mode > 2.5) {
        let raw_a = clamp(vid.a, 0.0, 1.0);
        if (raw_a <= 0.004) {
            return vec4<f32>(0.0);
        }
        let max_h = max(max(u.hue.r, u.hue.g), max(u.hue.b, 0.001));
        let h1 = clamp(u.hue.rgb / max_h, vec3<f32>(0.0), vec3<f32>(1.0));
        let is_cyan = smoothstep(0.25, 0.45, h1.b - h1.r);
        let vid_luma = clamp(dot(vid.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
        let tinted_alt = mix(h1 * h1 * 0.45, mix(h1, vec3<f32>(1.0), 0.72), sqrt(max(vid_luma, 0.0)));
        // Maintain a deep cobalt floor inside Angel's opaque silhouette (`raw_a`) so her dark
        // eyes, eyebrows, and hair remain crisp dark cobalt even over bright daytime skies.
        let cobalt_floor = vec3<f32>(0.008, 0.048, 0.230) * raw_a;
        let angel_rgb = max(vid.rgb * 1.18, cobalt_floor);
        let scan_phase = uv.y * 220.0 + t * 12.0;
        let scan_wave = 0.5 + 0.5 * sin(scan_phase);
        let scan_mod = 1.0 - scan_amt * 0.24 * (1.0 - scan_wave);
        let electric_shimmer = (s1.b * 0.55 + s2.b * 0.45 - 0.5) * 0.07 * static_amt;
        let rgb = clamp(
            mix(tinted_alt, angel_rgb, is_cyan) * clamp(scan_mod + electric_shimmer, 0.84, 1.18) * brightness,
            vec3<f32>(0.0),
            vec3<f32>(1.0),
        );
        // Scale Bink 2 alpha (`0..0.835`) gently so solid facial features reach ~0.95 opacity
        // while keeping feathered hair wisps soft and translucent.
        let alpha = clamp(raw_a * 1.15 * u.view_time.z * u.hue.w * alpha_scale, 0.0, 0.96);
        return vec4<f32>(rgb, alpha);
    }

    let lin_luma = clamp(dot(vid.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0);
    let luma = sqrt(max(lin_luma, 0.0));

    // Cell-quantized luminance for crisp per-LED pixel uniformity inside the square LED matrix.
    let grid_dims = vec2<f32>(grid_cols, grid_rows);
    let cell_uv = clamp((floor(base_uv * grid_dims) + vec2<f32>(0.5, 0.5)) / grid_dims, vec2<f32>(0.0), vec2<f32>(1.0));
    let vid_cell = sample_portrait_video(cell_uv, flipbook_frames, flipbook_pos);
    let cell_luma = sqrt(max(clamp(dot(vid_cell.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0), 0.0));
    let led_luma = mix(luma, cell_luma, 0.65);

    // Subtle horizontal edge luminance gradient for crisp holographic contour shimmer (monochrome).
    let uv_l = clamp(base_uv - vec2<f32>(chroma_uv, 0.0), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv_r = clamp(base_uv + vec2<f32>(chroma_uv, 0.0), vec2<f32>(0.0), vec2<f32>(1.0));
    let vid_l = sample_portrait_video(uv_l, flipbook_frames, flipbook_pos);
    let vid_r = sample_portrait_video(uv_r, flipbook_frames, flipbook_pos);
    let luma_l = sqrt(max(clamp(dot(vid_l.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0), 0.0));
    let luma_r = sqrt(max(clamp(dot(vid_r.rgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 0.0, 1.0), 0.0));
    let chroma_edge = abs(luma_r - luma_l);

    // 3. Clean silhouette cutout (zero outer dot-grid box or foggy halo rectangle!).
    var sil: f32;
    if (video_mode < 0.5) {
        let edge_keep = mix(0.72, 1.0, smoothstep(0.02, 0.35, mask_sample.r));
        sil = clamp(vid.a * edge_keep, 0.0, 1.0);
    } else {
        let luma_fg = smoothstep(0.08, 0.28, luma);
        sil = clamp(vid.a * luma_fg * inner_mask, 0.0, 1.0);
    }
    if (sil <= 0.004) {
        return vec4<f32>(0.0);
    }

    // 4. Crisp glowing monochrome cyan-blue holographic grading driven strictly by `u.hue.rgb`
    // (calibrated visually against `ref_angel_live.png`: deep cobalt hair fringe & lower neck
    // dissolving into electric blue -> vibrant cyan midtones -> luminous white-cyan face core on
    // eyes, nose bridge, cheeks, and smile; falls back smoothly to hue-derived monochrome such as
    // Lilith siren-violet when `Hue` is not cyan-dominant; UNVERIFIED host calibration).
    let max_h = max(max(u.hue.r, u.hue.g), max(u.hue.b, 0.001));
    let h1 = clamp(u.hue.rgb / max_h, vec3<f32>(0.0), vec3<f32>(1.0));
    let h2 = h1 * h1;
    let h4 = h2 * h2;
    let is_cyan = smoothstep(0.25, 0.45, h1.b - h1.r);

    let hair_col   = mix(h4 * 0.36, vec3<f32>(0.018, 0.072, 0.360), is_cyan);
    let shadow_col = mix(h4,        vec3<f32>(0.024, 0.195, 1.000), is_cyan);
    let mid_col    = mix(h2,        vec3<f32>(0.075, 0.660, 1.000), is_cyan);
    let hi_col     = mix(mix(h1, vec3<f32>(1.0), 0.62), vec3<f32>(0.560, 0.960, 1.000), is_cyan);
    let white_core = mix(mix(h1, vec3<f32>(1.0), 0.78), vec3<f32>(0.700, 0.985, 1.000), is_cyan);

    let hair_to_face = smoothstep(0.16, 0.40, led_luma);
    let face_mid = smoothstep(0.24, 0.72, led_luma);
    let face_hi = smoothstep(0.46, 0.86, led_luma);

    // Central face core proximity (eyes, nose bridge, cheeks, smile near center `uv ~ (0.50, 0.50)`)
    // keeps upper hair fringe and lower neck dissolving cleanly into electric blue while boosting
    // central facial highlights toward a luminous white-cyan core (`ref_angel_live.png`).
    let core_d = length((base_uv - vec2<f32>(0.50, 0.50)) * vec2<f32>(2.35, 2.05));
    let core_region = 1.0 - smoothstep(0.32, 0.96, core_d);
    let neck_fade_blue = smoothstep(0.70, 0.92, base_uv.y);
    let core_hot = clamp(
        smoothstep(0.48, 0.88, led_luma) * (0.45 + 0.55 * core_region) * (1.0 - 0.65 * neck_fade_blue) * core_white_boost,
        0.0,
        1.0,
    );

    // 5. Crisp square LED-matrix pixel grid strictly inside `sil` (Chebyshev L-inf distance
    // `max(|dx|, |dy|)` produces sharp glowing square cells separated by distinct dark-blue ~1 px
    // inter-pixel gaps, matching `ref_angel_live.png`; UNVERIFIED against compiled D3D9 bytecode)
    // + fine horizontal ECHO scanlines + subtle silhouette-edge electric shimmer.
    let cell_f = fract(base_uv * grid_dims) - vec2<f32>(0.5, 0.5);
    let square_d = max(abs(cell_f.x), abs(cell_f.y));
    let half_fill = clamp(cell_fill * 0.5 * (0.86 + 0.14 * face_mid), 0.12, 0.49);
    let aa_edge = 0.042;
    let led_square = 1.0 - smoothstep(half_fill - aa_edge, half_fill + aa_edge, square_d);
    let led_vis = led_square * (0.34 + 0.66 * hair_to_face);

    let scan_phase = uv.y * 220.0 + t * 12.0;
    let scan_wave = 0.5 + 0.5 * sin(scan_phase);
    let scan_bar_d = fract(uv.y - t * 0.28) - 0.5;
    let scan_bar = exp(-(scan_bar_d * scan_bar_d) * 64.0);
    let scan_mod = 1.0 - scan_amt * 0.40 * (1.0 - scan_wave) + scan_amt * 0.20 * scan_bar;

    let electric_shimmer = (s1.b * 0.55 + s2.b * 0.45 - 0.5) * 0.09 * static_amt;
    let rim_band = sil * (1.0 - sil) * 4.0;
    let rim_wisps = (s1.g * s2.g) * rim_band * (0.20 + 0.28 * static_amt);

    // Dark-blue inter-pixel LED gap color vs glowing cyan-white LED cell color.
    let gap_col = mix(hair_col * 0.42, shadow_col * 0.48, hair_to_face * 0.72);
    var led_col = mix(hair_col * 1.15, shadow_col, hair_to_face);
    led_col = mix(led_col, mid_col, face_mid);
    led_col = mix(led_col, hi_col, face_hi);
    led_col = mix(led_col, white_core, core_hot);
    // Keep outer hair fringe & lower neck dissolving cleanly into electric blue.
    led_col = mix(led_col, shadow_col * 0.92, neck_fade_blue * 0.45);

    var rgb = mix(gap_col, led_col, led_vis) * clamp(scan_mod + electric_shimmer, 0.78, 1.20) * brightness;
    rgb += mid_col * (rim_wisps + chroma_edge * 0.16 * hair_to_face) * brightness;
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));

    // 6. Translucent silhouette alpha: silky cobalt hair (~0.52), crisp dark-blue LED gaps (~0.62),
    // vivid glowing face LED cells (~0.88..0.95), and strictly `0.0` outside portrait silhouette.
    let alpha_fill = 0.50 + 0.28 * hair_to_face + 0.18 * led_vis;
    let alpha = clamp(sil * alpha_fill * u.view_time.z * u.hue.w * alpha_scale, 0.0, 0.96);

    return vec4<f32>(rgb, alpha);
}

@fragment
fn fs_linear_target(in: VsOut) -> @location(0) vec4<f32> {
    let c = eval_angel_vog(in.uv);
    if (c.a <= 0.002) {
        discard;
    }
    return c;
}

@fragment
fn fs_srgb_target(in: VsOut) -> @location(0) vec4<f32> {
    let c = eval_angel_vog(in.uv);
    if (c.a <= 0.002) {
        discard;
    }
    let rgb = vec3<f32>(lin_to_srgb_ch(c.r), lin_to_srgb_ch(c.g), lin_to_srgb_ch(c.b));
    return vec4<f32>(rgb, c.a);
}
"#;

// ------------------------------------------------------------------------------------------------ GPU Helpers

fn pack_uniforms(vecs: [[f32; 4]; 6]) -> [u8; 96] {
    let mut out = [0u8; 96];
    for (dst, v) in out.chunks_exact_mut(4).zip(vecs.into_iter().flatten()) {
        let safe = if v.is_finite() { v } else { 0.0 };
        dst.copy_from_slice(&safe.to_le_bytes());
    }
    out
}

fn upload_rgba_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let size = wgpu::Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(width * 4),
            rows_per_image: Some(height),
        },
        size,
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

/// First-hour campaign map names audited for Angel VoG cooked asset binding continuity.
pub const FIRST_HOUR_VOG_MAPS: [&str; 4] = [
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
];

/// Validates that a decoded VoG texture has non-zero dimensions and exact tightly-packed RGBA8
/// byte length without integer overflow.
pub fn is_valid_decoded_vog_texture(tex: &DecodedVogTexture) -> bool {
    if tex.width == 0 || tex.height == 0 {
        return false;
    }
    let expected = (tex.width as usize)
        .checked_mul(tex.height as usize)
        .and_then(|px| px.checked_mul(4));
    expected == Some(tex.rgba.len())
}

/// Binding provenance for an Angel/Lilith VoG texture, mask, portrait, or video slot.
///
/// Procedural stand-ins are strictly **`UNVERIFIED`** host approximations used only when cooked
/// package assets or live Bink video frames are absent or invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VogMaskBindingMode {
    /// Bound to a real cooked package texture (`Startup.upk` / `Glacial_Dynamic.upk`).
    CookedAsset,
    /// Bound to a live decoded Bink / external RGBA8 video frame.
    LiveVideo,
    /// Using an **`UNVERIFIED`** procedural fallback stand-in because the cooked or live source
    /// was absent or invalid.
    #[default]
    ProceduralFallback,
}

impl VogMaskBindingMode {
    pub const fn is_cooked(self) -> bool {
        matches!(self, Self::CookedAsset)
    }

    pub const fn is_live_video(self) -> bool {
        matches!(self, Self::LiveVideo)
    }

    pub const fn is_procedural_fallback(self) -> bool {
        matches!(self, Self::ProceduralFallback)
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CookedAsset => "cooked_asset",
            Self::LiveVideo => "live_video",
            Self::ProceduralFallback => "procedural_fallback",
        }
    }
}

/// Structured cooked-vs-procedural binding diagnostics for the Angel/Lilith VoG overlay.
///
/// Reports exactly which cooked masks, textures, and Bink movie stems bound versus fell back to
/// `UNVERIFIED` procedural stand-ins. Whenever real cooked [`VogEchoAssets`] are bound, they
/// strictly override procedural fallbacks across all maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VogAssetBindingDiagnostics {
    /// Optional active map name tag (e.g. `"Glacial_P"`).
    pub map_name: Option<String>,
    /// Binding mode for `FX_ENV_VOG.Textures.Echo_Masks` (oval/halo mask).
    pub echo_masks: VogMaskBindingMode,
    /// Binding mode for `FX_ENV_VOG.Textures.electric_light` (wave/cloud/scanline noise).
    pub electric_light: VogMaskBindingMode,
    /// Binding mode for the static portrait fallback (`Tex_StaticAngelMonitor` vs procedural oval).
    pub portrait_fallback: VogMaskBindingMode,
    /// Active video/portrait slot source (`LiveVideo`, cooked monitor fallback, or procedural).
    pub video_source: VogMaskBindingMode,
    /// Cooked object path bound for `echo_masks`, when available.
    pub echo_masks_object_path: Option<String>,
    /// Cooked object path bound for `electric_light`, when available.
    pub electric_light_object_path: Option<String>,
    /// Cooked object path bound for `portrait_fallback`, when available.
    pub portrait_object_path: Option<String>,
    /// Sanitized active Bink movie stem (via [`derive_vog_movie_stem`]), when present.
    pub bink_movie_stem: Option<String>,
    /// Number of unpacked flipbook frames in the bound fallback portrait texture (`>= 1`).
    pub fallback_frame_count: u32,
    /// Monotonic count of slot transitions where real cooked assets overrode procedural fallbacks.
    pub cooked_override_count: u64,
    /// Monotonic count of once-per-transition fallback warnings emitted (zero per-frame spam).
    pub fallback_warning_count: u64,
}

impl Default for VogAssetBindingDiagnostics {
    fn default() -> Self {
        Self {
            map_name: None,
            echo_masks: VogMaskBindingMode::ProceduralFallback,
            electric_light: VogMaskBindingMode::ProceduralFallback,
            portrait_fallback: VogMaskBindingMode::ProceduralFallback,
            video_source: VogMaskBindingMode::ProceduralFallback,
            echo_masks_object_path: None,
            electric_light_object_path: None,
            portrait_object_path: None,
            bink_movie_stem: None,
            fallback_frame_count: 1,
            cooked_override_count: 0,
            fallback_warning_count: 0,
        }
    }
}

impl VogAssetBindingDiagnostics {
    /// Builds a binding diagnostics snapshot from optional cooked [`VogEchoAssets`], live video
    /// state, optional Bink movie stem, and an optional already-bound cooked monitor fallback to
    /// preserve across map reloads where `static_angel_monitor` is omitted.
    pub fn from_optional_assets(
        map_name: Option<&str>,
        assets: Option<&VogEchoAssets>,
        has_live_video: bool,
        bink_movie_stem: Option<&str>,
        preserve_cooked_monitor: Option<(&str, u32)>,
    ) -> Self {
        let clean_map = map_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let clean_stem = derive_vog_movie_stem(bink_movie_stem);

        let (echo_masks, echo_masks_object_path) = match assets {
            Some(a) if is_valid_decoded_vog_texture(&a.echo_masks) => (
                VogMaskBindingMode::CookedAsset,
                Some(a.echo_masks.source_path.clone()),
            ),
            _ => (VogMaskBindingMode::ProceduralFallback, None),
        };
        let (electric_light, electric_light_object_path) = match assets {
            Some(a) if is_valid_decoded_vog_texture(&a.electric_light) => (
                VogMaskBindingMode::CookedAsset,
                Some(a.electric_light.source_path.clone()),
            ),
            _ => (VogMaskBindingMode::ProceduralFallback, None),
        };
        let (portrait_fallback, portrait_object_path, fallback_frame_count) =
            if let Some(mon) = assets.and_then(|a| a.static_angel_monitor.as_ref())
                && is_valid_decoded_vog_texture(mon)
            {
                let count = unpack_all_angel_monitor_frames(mon)
                    .map(|f| f.len().max(1) as u32)
                    .unwrap_or(1);
                (
                    VogMaskBindingMode::CookedAsset,
                    Some(mon.source_path.clone()),
                    count,
                )
            } else if let Some((path, count)) = preserve_cooked_monitor {
                (
                    VogMaskBindingMode::CookedAsset,
                    Some(path.to_string()),
                    count.max(1),
                )
            } else {
                (VogMaskBindingMode::ProceduralFallback, None, 1)
            };

        let video_source = if has_live_video {
            VogMaskBindingMode::LiveVideo
        } else if portrait_fallback.is_cooked() {
            VogMaskBindingMode::CookedAsset
        } else {
            VogMaskBindingMode::ProceduralFallback
        };

        Self {
            map_name: clean_map,
            echo_masks,
            electric_light,
            portrait_fallback,
            video_source,
            echo_masks_object_path,
            electric_light_object_path,
            portrait_object_path,
            bink_movie_stem: clean_stem,
            fallback_frame_count,
            cooked_override_count: 0,
            fallback_warning_count: 0,
        }
    }

    /// Returns `true` when any VoG mask, static noise, portrait, or video slot is currently using
    /// an `UNVERIFIED` procedural fallback stand-in.
    pub fn has_any_procedural_fallback(&self) -> bool {
        self.echo_masks.is_procedural_fallback()
            || self.electric_light.is_procedural_fallback()
            || self.portrait_fallback.is_procedural_fallback()
            || self.video_source.is_procedural_fallback()
    }

    /// Returns `true` when both cooked shader masks (`Echo_Masks` and `electric_light`) are bound.
    pub fn all_cooked_masks_bound(&self) -> bool {
        self.echo_masks.is_cooked() && self.electric_light.is_cooked()
    }

    /// Returns `true` when zero slots rely on procedural stand-ins.
    pub fn is_fully_cooked_or_live(&self) -> bool {
        !self.has_any_procedural_fallback()
    }

    /// Lists slot names currently bound to `UNVERIFIED` procedural fallback stand-ins.
    pub fn procedural_fallback_slots(&self) -> Vec<&'static str> {
        let mut slots = Vec::with_capacity(4);
        if self.echo_masks.is_procedural_fallback() {
            slots.push("echo_masks");
        }
        if self.electric_light.is_procedural_fallback() {
            slots.push("electric_light");
        }
        if self.portrait_fallback.is_procedural_fallback() {
            slots.push("portrait_fallback");
        }
        if self.video_source.is_procedural_fallback() {
            slots.push("video_source");
        }
        slots
    }

    /// Compact single-line diagnostic summary (no N6 float formatters).
    pub fn format_summary(&self) -> String {
        let map = self.map_name.as_deref().unwrap_or("<none>");
        let stem = self.bink_movie_stem.as_deref().unwrap_or("<none>");
        format!(
            "map={} echo_masks={} electric_light={} portrait={} video={} bink={} frames={} overrides={} warnings={}",
            map,
            self.echo_masks.as_str(),
            self.electric_light.as_str(),
            self.portrait_fallback.as_str(),
            self.video_source.as_str(),
            stem,
            self.fallback_frame_count,
            self.cooked_override_count,
            self.fallback_warning_count,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct FallbackWarningSignature {
    map_name: Option<String>,
    echo_masks_fb: bool,
    electric_light_fb: bool,
    portrait_fb: bool,
    video_fb: bool,
}

impl FallbackWarningSignature {
    fn from_diag(d: &VogAssetBindingDiagnostics) -> Self {
        Self {
            map_name: d.map_name.clone(),
            echo_masks_fb: d.echo_masks.is_procedural_fallback(),
            electric_light_fb: d.electric_light.is_procedural_fallback(),
            portrait_fb: d.portrait_fallback.is_procedural_fallback(),
            video_fb: d.video_source.is_procedural_fallback(),
        }
    }
}

/// Pure-CPU transition tracker guaranteeing:
/// 1. Real cooked [`VogEchoAssets`] binding always upgrades and overrides procedural fallback slots.
/// 2. Missing-asset fallbacks emit an explicit, structured warning **once per transition** (zero
///    per-frame log spam on steady-state fallback frames).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VogAssetBindingTracker {
    diagnostics: VogAssetBindingDiagnostics,
    last_warning_sig: Option<FallbackWarningSignature>,
    last_fallback_warning: Option<String>,
    emit_stderr: bool,
}

impl Default for VogAssetBindingTracker {
    fn default() -> Self {
        Self::new(false)
    }
}

impl VogAssetBindingTracker {
    /// Creates a new tracker; when `emit_stderr` is `true`, each new fallback transition also logs
    /// its one-line warning to stderr.
    pub fn new(emit_stderr: bool) -> Self {
        Self {
            diagnostics: VogAssetBindingDiagnostics::default(),
            last_warning_sig: None,
            last_fallback_warning: None,
            emit_stderr,
        }
    }

    pub fn diagnostics(&self) -> &VogAssetBindingDiagnostics {
        &self.diagnostics
    }

    pub fn last_fallback_warning(&self) -> Option<&str> {
        self.last_fallback_warning.as_deref()
    }

    /// Clears the deduplication latch so the next fallback observation emits a fresh warning.
    pub fn reset_warning_latch(&mut self) {
        self.last_warning_sig = None;
    }

    /// Records a newly applied binding state, returning `Some(warning)` ONLY when entering a new
    /// procedural fallback state (suppressing duplicate warnings for identical steady-state calls).
    pub fn record_binding(&mut self, mut next: VogAssetBindingDiagnostics) -> Option<&str> {
        let mut upgrades: u64 = 0;
        if self.diagnostics.echo_masks.is_procedural_fallback() && next.echo_masks.is_cooked() {
            upgrades = upgrades.saturating_add(1);
        }
        if self.diagnostics.electric_light.is_procedural_fallback()
            && next.electric_light.is_cooked()
        {
            upgrades = upgrades.saturating_add(1);
        }
        if self.diagnostics.portrait_fallback.is_procedural_fallback()
            && next.portrait_fallback.is_cooked()
        {
            upgrades = upgrades.saturating_add(1);
        }
        next.cooked_override_count = self
            .diagnostics
            .cooked_override_count
            .saturating_add(upgrades);
        next.fallback_warning_count = self.diagnostics.fallback_warning_count;

        if next.has_any_procedural_fallback() {
            let sig = FallbackWarningSignature::from_diag(&next);
            if self.last_warning_sig.as_ref() != Some(&sig) {
                next.fallback_warning_count = next.fallback_warning_count.saturating_add(1);
                let map_label = next.map_name.as_deref().unwrap_or("<unknown>");
                let slots = next.procedural_fallback_slots().join(",");
                let warning = format!(
                    "[ow-host angel_vog] warning: procedural UNVERIFIED fallback active on map={} slots=[{}] ({})",
                    map_label,
                    slots,
                    next.format_summary()
                );
                if self.emit_stderr {
                    eprintln!("{warning}");
                }
                self.last_warning_sig = Some(sig);
                self.last_fallback_warning = Some(warning);
                self.diagnostics = next;
                return self.last_fallback_warning.as_deref();
            }
            self.diagnostics = next;
            None
        } else {
            self.last_warning_sig = None;
            self.last_fallback_warning = None;
            self.diagnostics = next;
            None
        }
    }

    /// Convenience helper applying optional [`VogEchoAssets`] for `map_name` while preserving an
    /// already-bound cooked monitor texture if the new map omits `static_angel_monitor`.
    pub fn record_assets_for_map(
        &mut self,
        map_name: Option<&str>,
        assets: Option<&VogEchoAssets>,
        has_live_video: bool,
        bink_movie_stem: Option<&str>,
    ) -> Option<&str> {
        let preserve = if self.diagnostics.portrait_fallback.is_cooked() {
            self.diagnostics
                .portrait_object_path
                .as_deref()
                .map(|p| (p, self.diagnostics.fallback_frame_count))
        } else {
            None
        };
        let next = VogAssetBindingDiagnostics::from_optional_assets(
            map_name,
            assets,
            has_live_video,
            bink_movie_stem,
            preserve,
        );
        self.record_binding(next)
    }

    /// Updates only the active video slot source (`LiveVideo` vs `CookedAsset` vs
    /// `ProceduralFallback`) and sanitized Bink movie stem without touching mask/static bindings.
    /// Zero allocations on unchanged steady-state frames.
    pub fn update_video_source(
        &mut self,
        has_live_video: bool,
        bink_movie_stem: Option<&str>,
    ) -> Option<&str> {
        let next_video = if has_live_video {
            VogMaskBindingMode::LiveVideo
        } else if self.diagnostics.portrait_fallback.is_cooked() {
            VogMaskBindingMode::CookedAsset
        } else {
            VogMaskBindingMode::ProceduralFallback
        };
        let clean_stem = derive_vog_movie_stem(bink_movie_stem);
        if self.diagnostics.video_source == next_video
            && self.diagnostics.bink_movie_stem == clean_stem
        {
            return None;
        }
        let mut next = self.diagnostics.clone();
        next.video_source = next_video;
        next.bink_movie_stem = clean_stem;
        self.record_binding(next)
    }

    /// Updates the diagnostic active map tag (e.g. `"Glacial_P"` -> `"SouthernShelf_P"` ->
    /// `"Ice_P"` -> `"Sanctuary_P"`) without dropping already-bound cooked textures.
    pub fn set_map_name(&mut self, map_name: Option<&str>) -> Option<&str> {
        let clean = map_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if self.diagnostics.map_name == clean {
            return None;
        }
        let mut next = self.diagnostics.clone();
        next.map_name = clean;
        self.record_binding(next)
    }
}

/// Procedural radial oval fallback mask matching the channel layout of `Echo_Masks` (`R` = inner
/// oval portrait mask, `G` = broader soft halo, `B` = 0) when cooked assets are not yet bound.
///
/// **`UNVERIFIED`** host-tuned fallback geometry/alphas (`0.78`, `0.62`, `0.94`, `0.84` smoothstep
/// ellipses); always overridden when real cooked `FX_ENV_VOG.Textures.Echo_Masks` is bound.
fn build_procedural_mask_rgba(width: u32, height: u32) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let Some(byte_len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return Vec::new();
    };
    let mut out = vec![0u8; byte_len];
    for y in 0..height {
        let ny = ((y as f64 + 0.5) / height as f64) * 2.0 - 1.0;
        for x in 0..width {
            let nx = ((x as f64 + 0.5) / width as f64) * 2.0 - 1.0;
            // Slightly horizontally elongated ellipse matching `Echo_Masks` (`UNVERIFIED`).
            let d_inner = sqrt_f64((nx / 0.78) * (nx / 0.78) + (ny / 0.62) * (ny / 0.62));
            let d_outer = sqrt_f64((nx / 0.94) * (nx / 0.94) + (ny / 0.84) * (ny / 0.84));
            let r = (1.0 - d_inner).clamp(0.0, 1.0);
            let g = (1.0 - d_outer).clamp(0.0, 1.0);
            let r_smooth = r * r * (3.0 - 2.0 * r);
            let g_smooth = g * g * (3.0 - 2.0 * g);
            let i = ((y as usize) * (width as usize) + (x as usize)) * 4;
            out[i] = (r_smooth * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            out[i + 1] = (g_smooth * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            out[i + 2] = 0;
            out[i + 3] = 255;
        }
    }
    out
}

/// Procedural fallback static texture matching `electric_light`'s channel structure (`R` = wave,
/// `G` = soft cloud, `B` = scanline static) when cooked assets are not yet bound.
///
/// **`UNVERIFIED`** host-tuned fallback wave/cloud/scanline frequencies; always overridden when real
/// cooked `FX_ENV_VOG.Textures.electric_light` is bound.
fn build_procedural_static_rgba(width: u32, height: u32) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let Some(byte_len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return Vec::new();
    };
    let mut out = vec![0u8; byte_len];
    for y in 0..height {
        let v = (y as f64 + 0.5) / height as f64;
        for x in 0..width {
            let u = (x as f64 + 0.5) / width as f64;
            let wave = (u * 255.0).clamp(0.0, 255.0) as u8;
            let cloud = ((0.5 + 0.5 * sin_f64(u * 12.566 + v * 6.283)) * 210.0)
                .clamp(0.0, 255.0) as u8;
            let scan = (((x.wrapping_mul(37) ^ y.wrapping_mul(91)) & 0xFF) as u8)
                .saturating_add(48);
            let i = ((y as usize) * (width as usize) + (x as usize)) * 4;
            out[i] = wave;
            out[i + 1] = cloud;
            out[i + 2] = scan;
            out[i + 3] = 255;
        }
    }
    out
}

/// Smooth Hermite interpolation (`0.0..=1.0`, safe even when `edge0 > edge1`).
fn smoothstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    let denom = edge1 - edge0;
    if denom.abs() < 1.0e-12 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Detects whether `mon` is Borderlands 2's 2-row x 3-channel packed `Tex_StaticAngelMonitor`
/// monochrome flipbook atlas (`256x256` with two stacked `256x128` widescreen panels packed
/// independently across `R`/`G`/`B` over a bright studio backdrop, creating a sharp horizontal
/// discontinuity at `y = height / 2`).
fn is_packed_angel_monitor_atlas(mon: &DecodedVogTexture) -> bool {
    let w = mon.width as usize;
    let h = mon.height as usize;
    let Some(expected_len) = w.checked_mul(h).and_then(|px| px.checked_mul(4)) else {
        return false;
    };
    if w < 64 || h < 64 || !h.is_multiple_of(2) || mon.rgba.len() != expected_len {
        return false;
    }
    let half_h = h / 2;

    // 1. Measure RGB L1 jump across the horizontal mid-seam `half_h - 1 -> half_h` vs average jump.
    let mut mid_diff: u64 = 0;
    for x in 0..w {
        let i0 = ((half_h - 1) * w + x) * 4;
        let i1 = (half_h * w + x) * 4;
        for c in 0..3 {
            mid_diff += u64::from(mon.rgba[i0 + c].abs_diff(mon.rgba[i1 + c]));
        }
    }
    let mid_avg = mid_diff / (w as u64);

    let mut other_diff: u64 = 0;
    let mut other_rows: u64 = 0;
    let step = (h / 32).max(1);
    let mut y = 0usize;
    while y + 1 < h {
        if y != half_h - 1 {
            let mut row_d: u64 = 0;
            for x in 0..w {
                let i0 = (y * w + x) * 4;
                let i1 = ((y + 1) * w + x) * 4;
                for c in 0..3 {
                    row_d += u64::from(mon.rgba[i0 + c].abs_diff(mon.rgba[i1 + c]));
                }
            }
            other_diff += row_d / (w as u64);
            other_rows += 1;
        }
        y += step;
    }
    let other_avg = other_diff / other_rows.max(1);
    if mid_avg < 48 || mid_avg < other_avg.saturating_mul(3) {
        return false;
    }

    // 2. Verify top panel (`0..half_h`, G channel) has bright outer left/right backdrop borders
    // and darker interior portrait features (silhouette structure).
    let border_w = (w / 16).max(2);
    let mut border_sum: u64 = 0;
    let mut border_cnt: u64 = 0;
    let mut inner_min: u8 = 255;
    for row in 0..half_h {
        for col in 0..w {
            let g = mon.rgba[(row * w + col) * 4 + 1];
            if col < border_w || col >= w - border_w {
                border_sum += u64::from(g);
                border_cnt += 1;
            } else if col >= w / 4 && col < (w * 3) / 4 && g < inner_min {
                inner_min = g;
            }
        }
    }
    let border_avg = border_sum / border_cnt.max(1);
    border_avg >= 140 && inner_min <= 115
}

/// Unpacks one seamless monochrome portrait frame (`row_idx` in `0..2`, `channel_idx` in `0..3` for
/// `R`/`G`/`B`) from the 2-row x 3-channel `Tex_StaticAngelMonitor` flipbook atlas into a `4:3`
/// RGBA8 buffer (`RGB` = monochrome luminance, `A` = tight exterior-keyed head/hair/neck silhouette
/// matte with smooth crown dome and bottom neck feathering; **UNVERIFIED** host calibration).
fn unpack_packed_angel_monitor_frame(
    mon: &DecodedVogTexture,
    row_idx: usize,
    channel_idx: usize,
) -> (u32, u32, Vec<u8>) {
    let w = mon.width as usize;
    let h = (mon.height / 2) as usize;
    let y_base = (row_idx.min(1)) * h;
    let ch = channel_idx.min(2);
    let mut raw = vec![0.0_f64; w * h];
    for y in 0..h {
        let src_y = y_base + y;
        for x in 0..w {
            raw[y * w + x] = f64::from(mon.rgba[(src_y * w + x) * 4 + ch]) / 255.0;
        }
    }

    // 1. 3x3 box smooth to suppress DXT1 block noise during silhouette segmentation.
    let mut sm = vec![0.0_f64; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut s = 0.0;
            for dy in -1_isize..=1 {
                let yy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                for dx in -1_isize..=1 {
                    let xx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                    s += raw[yy * w + xx];
                }
            }
            sm[y * w + x] = s / 9.0;
        }
    }

    // 2. Locate upper hair span and mid-face eye span to center the protective face-core ellipse
    // (prevents overexposed cheek rim-lighting from leaking exterior backdrop flood-fill inward).
    let margin_x = (w * 5) / 32;
    let upper_h = ((h * 3) / 16).max(1);
    let mut hair_min_x = w;
    let mut hair_max_x = 0usize;
    for y in 0..upper_h {
        for x in margin_x..w.saturating_sub(margin_x) {
            if sm[y * w + x] < 0.42 {
                hair_min_x = hair_min_x.min(x);
                hair_max_x = hair_max_x.max(x);
            }
        }
    }
    let (cx_head, half_head_w) = if hair_min_x < hair_max_x {
        (
            (hair_min_x + hair_max_x) as f64 * 0.5,
            ((hair_max_x - hair_min_x) as f64 * 0.5).max(w as f64 * 0.11),
        )
    } else {
        (w as f64 * 0.5, w as f64 * 0.17)
    };

    let eye_y0 = (h * 21) / 64;
    let eye_y1 = ((h * 34) / 64).min(h);
    let eye_x0 = (cx_head - w as f64 * 0.17).clamp(0.0, (w - 1) as f64) as usize;
    let eye_x1 = (cx_head + w as f64 * 0.14).clamp(0.0, (w - 1) as f64) as usize;
    let mut eye_min_x = w;
    let mut eye_max_x = 0usize;
    for y in eye_y0..eye_y1 {
        for x in eye_x0..=eye_x1 {
            if sm[y * w + x] < 0.40 {
                eye_min_x = eye_min_x.min(x);
                eye_max_x = eye_max_x.max(x);
            }
        }
    }
    let face_cx = if eye_min_x < eye_max_x {
        (eye_min_x + eye_max_x) as f64 * 0.5
    } else {
        cx_head
    };

    let in_face_core = |nx: usize, ny: usize| -> bool {
        let min_y = (h / 32).max(1);
        if ny < min_y || ny >= h {
            return false;
        }
        let t = ny as f64 / (h.saturating_sub(1).max(1) as f64);
        let rx = if t < 0.62 {
            let ry_t = (t - 0.36) / 0.38;
            let rad = (1.0 - (ry_t * ry_t * 0.35).min(1.0)).max(0.0);
            half_head_w * 0.72 * sqrt_f64(rad)
        } else if t < 0.88 {
            let u = (t - 0.62) / 0.26;
            half_head_w * (0.70 * (1.0 - u) + 0.42 * u)
        } else {
            half_head_w * 0.40
        };
        (nx as f64 - face_cx).abs() <= rx
    };

    // 3. Exterior bright studio backdrop flood-fill seeded along left, right, and outer top
    // frame borders (so row-1 frames never leave upper-corner DXT1 artifacts un-keyed).
    let mut is_bg = vec![false; w * h];
    let mut queue: VecDeque<(usize, usize)> = VecDeque::with_capacity(h * 4 + w);
    for y in 0..h {
        for x in [0usize, 1, w.saturating_sub(2), w.saturating_sub(1)] {
            if x < w && !is_bg[y * w + x] {
                is_bg[y * w + x] = true;
                queue.push_back((x, y));
            }
        }
    }
    let top_hair_l = (cx_head - half_head_w * 1.15).clamp(0.0, (w - 1) as f64) as usize;
    let top_hair_r = (cx_head + half_head_w * 1.15).clamp(0.0, (w - 1) as f64) as usize;
    for x in 0..w {
        if (x < top_hair_l || x > top_hair_r) && sm[x] >= 0.56 && !is_bg[x] {
            is_bg[x] = true;
            queue.push_back((x, 0));
        }
    }
    let lower_jaw_y = (h * 15) / 32;
    while let Some((x, y)) = queue.pop_front() {
        for (dx, dy) in [(-1_isize, 0_isize), (1, 0), (0, -1), (0, 1)] {
            let nx_i = x as isize + dx;
            let ny_i = y as isize + dy;
            if nx_i < 0 || ny_i < 0 || nx_i >= w as isize || ny_i >= h as isize {
                continue;
            }
            let nx = nx_i as usize;
            let ny = ny_i as usize;
            let idx = ny * w + nx;
            if is_bg[idx] || in_face_core(nx, ny) {
                continue;
            }
            let thresh = if ny > lower_jaw_y { 0.72 } else { 0.62 };
            if sm[idx] >= thresh {
                is_bg[idx] = true;
                queue.push_back((nx, ny));
            }
        }
    }

    let mut fg = vec![0.0_f64; w * h];
    for i in 0..(w * h) {
        fg[i] = if is_bg[i] { 0.0 } else { 1.0 };
    }

    // 4. Bridge shallow concave rim-light notches along the left & lower-right jawline contours
    // via 2D monotonic convex hull chords, then close any narrow interior face/temple gaps.
    let max_left_bridge = ((w * 18) / 256).max(3) as isize;
    let max_right_bridge = ((w * 12) / 256).max(2) as isize;
    let right_jaw_y = (h * 9) / 16;
    for is_left in [true, false] {
        let mut edges: Vec<Option<usize>> = vec![None; h];
        for (y, slot) in edges.iter_mut().enumerate() {
            if is_left {
                for x in 0..w {
                    if fg[y * w + x] > 0.5 {
                        *slot = Some(x);
                        break;
                    }
                }
            } else {
                for x in (0..w).rev() {
                    if fg[y * w + x] > 0.5 {
                        *slot = Some(x);
                        break;
                    }
                }
            }
        }
        let mut hull: Vec<(usize, usize)> = Vec::with_capacity(h);
        for (y, edge) in edges.iter().enumerate() {
            let Some(x) = *edge else {
                continue;
            };
            while hull.len() >= 2 {
                let (y1, x1) = hull[hull.len() - 2];
                let (y2, x2) = hull[hull.len() - 1];
                let cross = (y2 as isize - y1 as isize) * (x as isize - x1 as isize)
                    - (x2 as isize - x1 as isize) * (y as isize - y1 as isize);
                let pop = if is_left { cross <= 0 } else { cross >= 0 };
                if pop {
                    hull.pop();
                } else {
                    break;
                }
            }
            hull.push((y, x));
        }
        for seg in hull.windows(2) {
            let (ya, xa) = seg[0];
            let (yb, xb) = seg[1];
            if yb <= ya + 1 {
                continue;
            }
            let span = (yb - ya) as f64;
            for y in (ya + 1)..yb {
                let t = (y - ya) as f64 / span;
                let hx = ((xa as f64) * (1.0 - t) + (xb as f64) * t).round() as isize;
                if let Some(cur_x) = edges[y] {
                    let cur_i = cur_x as isize;
                    if is_left && cur_i > hx && cur_i - hx <= max_left_bridge {
                        let x0 = hx.clamp(0, (w - 1) as isize) as usize;
                        for x in x0..cur_x {
                            fg[y * w + x] = 1.0;
                        }
                    } else if !is_left
                        && y >= right_jaw_y
                        && hx > cur_i
                        && hx - cur_i <= max_right_bridge
                    {
                        let x1 = hx.clamp(0, (w - 1) as isize) as usize;
                        for x in (cur_x + 1)..=x1 {
                            fg[y * w + x] = 1.0;
                        }
                    }
                }
            }
        }
    }

    // Close any small enclosed gaps inside the head/temple silhouette while preserving wispy
    // right-side hair gaps beyond `face_cx + half_head_w * 0.90`.
    let right_fill_cap = (face_cx + half_head_w * 0.90).clamp(0.0, (w - 1) as f64) as usize;
    for y in 0..h {
        let mut lx: Option<usize> = None;
        let mut rx: Option<usize> = None;
        for x in 0..=right_fill_cap {
            if fg[y * w + x] > 0.5 {
                if lx.is_none() {
                    lx = Some(x);
                }
                rx = Some(x);
            }
        }
        if let (Some(l), Some(r)) = (lx, rx) {
            for x in l..=r {
                fg[y * w + x] = 1.0;
            }
        }
    }

    // 5. Two passes of 3x3 box blur for a silky anti-aliased silhouette boundary.
    let mut cur = fg;
    let mut nxt = vec![0.0_f64; w * h];
    for _ in 0..2 {
        for y in 0..h {
            for x in 0..w {
                let mut s = 0.0;
                for dy in -1_isize..=1 {
                    let yy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                    for dx in -1_isize..=1 {
                        let xx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                        s += cur[yy * w + xx];
                    }
                }
                nxt[y * w + x] = s / 9.0;
            }
        }
        std::mem::swap(&mut cur, &mut nxt);
    }

    // 6. Embed the `w x h` portrait cleanly into a `4:3` (`w x (w*3/4)`) RGBA8 buffer matching
    // cooked `Part_VoG_Echo` `StartSize = (13.3333, 10.0)` with a seamless arched hair-crown dome
    // and smooth bottom neck fade (zero flat top/bottom crop, zero chin seam).
    let top_rows = ((h * 10) / 128).max(2);
    let mut top_min_x = w;
    let mut top_max_x = 0usize;
    for y in 0..top_rows {
        for x in 0..w {
            if cur[y * w + x] > 0.35 {
                top_min_x = top_min_x.min(x);
                top_max_x = top_max_x.max(x);
            }
        }
    }
    let crown_cx = if top_min_x < top_max_x {
        (top_min_x + top_max_x) as f64 * 0.5
    } else {
        face_cx
    };
    let crown_rx = if top_min_x < top_max_x {
        ((top_max_x - top_min_x) as f64 * 0.5).max(w as f64 * 0.095)
    } else {
        half_head_w
    };

    let out_w = w;
    let out_h = ((w * 3) / 4).max(h);
    let y_off = ((out_h.saturating_sub(h)) * 9) / 16;
    let crown_h = (h as f64 * (22.0 / 128.0)).clamp(4.0, y_off as f64);
    let shoulder_h = (h as f64 * (14.0 / 128.0)).max(2.0);
    let neck_fade_start = h as f64 * (98.0 / 128.0);
    let neck_fade_end = (h.saturating_sub(1)) as f64;

    let mut out = vec![0u8; out_w * out_h * 4];
    for oy in 0..out_h {
        let sy_i = oy as isize - y_off as isize;
        for ox in 0..out_w {
            let (v, a) = if sy_i >= 0 && (sy_i as usize) < h {
                let sy = sy_i as usize;
                let v = raw[sy * w + ox];
                let mut a = cur[sy * w + ox];
                if (sy as f64) < shoulder_h {
                    let dx = (ox as f64 - crown_cx) / (crown_rx * 1.02);
                    let dy = (shoulder_h - sy as f64) / (shoulder_h + crown_h);
                    let dome_r = sqrt_f64(dx * dx + dy * dy);
                    a *= smoothstep_f64(1.04, 0.86, dome_r);
                }
                if (sy as f64) > neck_fade_start {
                    a *= smoothstep_f64(neck_fade_end, neck_fade_start, sy as f64);
                }
                (v, a)
            } else if sy_i < 0 && (-sy_i as f64) <= crown_h {
                let up = -sy_i as f64;
                let dx = (ox as f64 - crown_cx) / (crown_rx * 1.02);
                let dy = (shoulder_h + up) / (shoulder_h + crown_h);
                let dome_r = sqrt_f64(dx * dx + dy * dy);
                if dome_r < 1.04 {
                    let row_half_scale = sqrt_f64((1.0 - (dy * dy).min(0.99)).max(0.08));
                    let src_x = (crown_cx + (ox as f64 - crown_cx) / row_half_scale * 0.92)
                        .round()
                        .clamp(0.0, (w - 1) as f64) as usize;
                    let t_up = (up / crown_h).clamp(0.0, 1.0);
                    let cap_a = smoothstep_f64(1.04, 0.82, dome_r)
                        * smoothstep_f64(1.0, 0.62, t_up);
                    let row0_v = raw[src_x];
                    let target_v = (row0_v * 0.45).min(0.20);
                    let v_hair = row0_v * (1.0 - t_up) + target_v * t_up;
                    (v_hair, cap_a)
                } else {
                    (0.0, 0.0)
                }
            } else {
                (0.0, 0.0)
            };

            let vi = (v.clamp(0.0, 1.0) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            let ai = (a.clamp(0.0, 1.0) * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            let idx = (oy * out_w + ox) * 4;
            out[idx] = vi;
            out[idx + 1] = vi;
            out[idx + 2] = vi;
            out[idx + 3] = ai;
        }
    }

    (out_w as u32, out_h as u32, out)
}

/// Returns `true` when panel `(row_idx, channel_idx)` of a packed `Tex_StaticAngelMonitor` atlas
/// contains a valid bright-backdrop monochrome portrait (bright left/right studio margins and
/// darker interior portrait features, filtering out unpopulated/noise channels in single-channel
/// test fixtures).
fn is_valid_atlas_portrait_channel(
    mon: &DecodedVogTexture,
    row_idx: usize,
    channel_idx: usize,
) -> bool {
    let w = mon.width as usize;
    let half_h = (mon.height / 2) as usize;
    let y_base = (row_idx.min(1)) * half_h;
    let ch = channel_idx.min(2);
    let border_w = (w / 16).max(2);
    let mut border_sum: u64 = 0;
    let mut border_cnt: u64 = 0;
    let mut inner_min: u8 = 255;
    let mut inner_max: u8 = 0;
    for row in 0..half_h {
        let src_y = y_base + row;
        for col in 0..w {
            let v = mon.rgba[(src_y * w + col) * 4 + ch];
            if col < border_w || col >= w - border_w {
                border_sum += u64::from(v);
                border_cnt += 1;
            } else if col >= w / 4 && col < (w * 3) / 4 {
                inner_min = inner_min.min(v);
                inner_max = inner_max.max(v);
            }
        }
    }
    let border_avg = border_sum / border_cnt.max(1);
    border_avg >= 90 && inner_min <= 135 && inner_max.saturating_sub(inner_min) >= 24
}

/// Unpacks all valid monochrome portrait frames (`2 rows x 3 channels: G, R, B`) from
/// Borderlands 2's `Tex_StaticAngelMonitor` flipbook atlas into `4:3` RGBA8 frames with exterior
/// silhouette alpha mattes. Frame `0` is `(row=0, G)` so `t = 0.0` always opens on the canonical
/// centered portrait while advancing cleanly across all populated frames (all 6 on real cooked
/// `Tex_StaticAngelMonitor`). Returns `None` if `mon` does not match the packed atlas signature.
pub fn unpack_all_angel_monitor_frames(
    mon: &DecodedVogTexture,
) -> Option<Vec<(u32, u32, Vec<u8>)>> {
    if !is_packed_angel_monitor_atlas(mon) {
        return None;
    }
    let mut frames = Vec::with_capacity(6);
    for (row, ch) in [(0, 1), (0, 0), (0, 2), (1, 1), (1, 0), (1, 2)] {
        if is_valid_atlas_portrait_channel(mon, row, ch) {
            frames.push(unpack_packed_angel_monitor_frame(mon, row, ch));
        }
    }
    if frames.is_empty() {
        frames.push(unpack_packed_angel_monitor_frame(mon, 0, 1));
    }
    Some(frames)
}

/// Computes the continuous flipbook animation frame cursor (`0.0..frame_count`) for `phase_sec`,
/// advancing at natural speaking cadence (~`4.6 fps` with subtle phrase rhythm modulation) across
/// all unpacked `Tex_StaticAngelMonitor` frames (**UNVERIFIED** host calibration).
pub fn flipbook_frame_cursor(phase_sec: f32, frame_count: u32) -> f32 {
    if frame_count <= 1 || !phase_sec.is_finite() {
        return 0.0;
    }
    let t = phase_sec.max(0.0);
    let cadence = t * 4.6 + 0.35 * (sin_f64(f64::from(t) * 2.1) as f32);
    cadence.rem_euclid(frame_count as f32)
}

/// Prepares `Tex_StaticAngelMonitor` (or synthetic monitor fallback) for GPU upload.
///
/// Returns `(width, height, rgba, has_prekeyed_alpha, frame_count)`. When `mon` matches the
/// 2-row x 3-channel packed monitor atlas signature, unpacks all valid `4:3` monochrome
/// silhouette portrait frames (all 6 on cooked `Tex_StaticAngelMonitor`) and packs them into a
/// seamless horizontal flipbook strip so Angel visibly animates on UHD Bink 2 (`KB2j`) installs;
/// otherwise uploads `mon` directly (`frame_count = 1`) without altering synthetic/custom fixtures.
fn prepare_fallback_monitor_rgba(mon: &DecodedVogTexture) -> (u32, u32, Vec<u8>, bool, u32) {
    if let Some(frames) = unpack_all_angel_monitor_frames(mon)
        && let Some(&(fw, fh, _)) = frames.first()
    {
        let frame_count = frames.len() as u32;
        if frame_count == 1 {
            if let Some((w, h, rgba)) = frames.into_iter().next() {
                return (w, h, rgba, true, 1);
            }
            return (mon.width, mon.height, mon.rgba.clone(), false, 1);
        }
        let Some(strip_w) = fw.checked_mul(frame_count) else {
            return (mon.width, mon.height, mon.rgba.clone(), false, 1);
        };
        let Some(frame_row_bytes) = (fw as usize).checked_mul(4) else {
            return (mon.width, mon.height, mon.rgba.clone(), false, 1);
        };
        let Some(expected_frame_bytes) = (fh as usize).checked_mul(frame_row_bytes) else {
            return (mon.width, mon.height, mon.rgba.clone(), false, 1);
        };
        let Some(strip_bytes) = (strip_w as usize)
            .checked_mul(fh as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return (mon.width, mon.height, mon.rgba.clone(), false, 1);
        };
        if !frames
            .iter()
            .all(|&(w, h, ref rgba)| w == fw && h == fh && rgba.len() == expected_frame_bytes)
        {
            return (mon.width, mon.height, mon.rgba.clone(), false, 1);
        }
        let mut strip = vec![0u8; strip_bytes];
        for (fi, &(_, _, ref rgba)) in frames.iter().enumerate() {
            let x_off = fi * (fw as usize);
            for y in 0..(fh as usize) {
                let src_row = y * frame_row_bytes;
                let dst_row = (y * (strip_w as usize) + x_off) * 4;
                strip[dst_row..dst_row + frame_row_bytes]
                    .copy_from_slice(&rgba[src_row..src_row + frame_row_bytes]);
            }
        }
        (strip_w, fh, strip, true, frame_count)
    } else {
        (mon.width, mon.height, mon.rgba.clone(), false, 1)
    }
}

/// Procedural neutral monochrome portrait silhouette fallback when neither a live video frame nor
/// cooked `Tex_StaticAngelMonitor` has been uploaded (**UNVERIFIED** stand-in).
fn build_procedural_portrait_rgba(width: u32, height: u32) -> Vec<u8> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let Some(byte_len) = (width as usize)
        .checked_mul(height as usize)
        .and_then(|px| px.checked_mul(4))
    else {
        return Vec::new();
    };
    let mut out = vec![0u8; byte_len];
    for y in 0..height {
        let ny = ((y as f64 + 0.5) / height as f64) * 2.0 - 1.0;
        for x in 0..width {
            let nx = ((x as f64 + 0.5) / width as f64) * 2.0 - 1.0;
            let head_d = sqrt_f64((nx / 0.44) * (nx / 0.44) + ((ny + 0.08) / 0.62) * ((ny + 0.08) / 0.62));
            let neck_d = sqrt_f64((nx / 0.24) * (nx / 0.24) + ((ny - 0.52) / 0.34) * ((ny - 0.52) / 0.34));
            let sil = smoothstep_f64(1.0, 0.78, head_d).max(smoothstep_f64(1.0, 0.72, neck_d));
            let lum = (0.85 - head_d * 0.42).clamp(0.18, 0.92);
            let vi = (lum * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            let ai = (sil * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            let i = ((y as usize) * (width as usize) + (x as usize)) * 4;
            out[i] = vi;
            out[i + 1] = vi;
            out[i + 2] = vi;
            out[i + 3] = ai;
        }
    }
    out
}

// ------------------------------------------------------------------------------------------------ GPU Render Pass

/// Dedicated translucent screen-space `wgpu` pass compositing Borderlands 2's `Part_VoG_Echo`
/// Angel/Lilith hologram overlay (`BLEND_Translucent`, `MLM_Unlit`, no depth test, no comic ink
/// edge detection).
pub struct AngelVogPass {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    uniform_buf: wgpu::Buffer,
    clamp_sampler: wgpu::Sampler,
    wrap_sampler: wgpu::Sampler,
    _fallback_video_tex: wgpu::Texture,
    fallback_video_view: wgpu::TextureView,
    live_video_tex: Option<(wgpu::Texture, wgpu::TextureView, u32, u32)>,
    bound_live_generation: Option<u64>,
    live_video_has_prekeyed_alpha: bool,
    _mask_tex: wgpu::Texture,
    mask_view: wgpu::TextureView,
    _static_tex: wgpu::Texture,
    static_view: wgpu::TextureView,
    has_cooked_monitor_fallback: bool,
    fallback_has_prekeyed_alpha: bool,
    fallback_frame_count: u32,
    live_overrides: AngelVogLiveOverrides,
    binding_tracker: VogAssetBindingTracker,
}

impl AngelVogPass {
    /// Creates the `AngelVogPass` pipeline and uploads cooked `Echo_Masks`, `electric_light`, and
    /// `Tex_StaticAngelMonitor` textures when `assets` is provided (falling back cleanly to
    /// `UNVERIFIED` procedural stand-ins when `assets` is `None`).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        assets: Option<&VogEchoAssets>,
    ) -> Self {
        Self::new_for_map(device, queue, target_format, None, assets)
    }

    /// Creates the `AngelVogPass` pipeline tagged with `map_name` for structured cooked-vs-
    /// procedural binding diagnostics across maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
    /// `Sanctuary_P`).
    pub fn new_for_map(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
        map_name: Option<&str>,
        assets: Option<&VogEchoAssets>,
    ) -> Self {
        let fragment_entry = if target_format.is_srgb() {
            "fs_linear_target"
        } else {
            "fs_srgb_target"
        };

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("ow-host angel vog hologram shader"),
            source: wgpu::ShaderSource::Wgsl(ANGEL_VOG_SHADER.into()),
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ow-host angel vog bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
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
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: NonZeroU64::new(VOG_UNIFORM_BYTES),
                    },
                    count: None,
                },
            ],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("ow-host angel vog pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("ow-host angel vog pipeline"),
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
                entry_point: Some(fragment_entry),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let clamp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ow-host angel vog clamp sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let wrap_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ow-host angel vog wrap sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let uniform_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ow-host angel vog uniform buffer"),
            size: VOG_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let (
            fallback_video_tex,
            fallback_video_view,
            has_cooked_monitor_fallback,
            fallback_has_prekeyed_alpha,
            fallback_frame_count,
            portrait_object_path,
        ) = if let Some(mon) = assets.and_then(|a| a.static_angel_monitor.as_ref())
            && is_valid_decoded_vog_texture(mon)
        {
            let (fw, fh, frgba, prekeyed, frame_count) = prepare_fallback_monitor_rgba(mon);
            let (t, v) = upload_rgba_texture(
                device,
                queue,
                "ow-host angel vog static monitor",
                fw,
                fh,
                &frgba,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            );
            (
                t,
                v,
                true,
                prekeyed,
                frame_count,
                Some(mon.source_path.clone()),
            )
        } else {
            let rgba = build_procedural_portrait_rgba(48, 36);
            let (t, v) = upload_rgba_texture(
                device,
                queue,
                "ow-host angel vog fallback portrait",
                48,
                36,
                &rgba,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            );
            (t, v, false, true, 1, None)
        };

        let (mask_tex, mask_view, mask_mode, mask_path) = if let Some(a) = assets
            && is_valid_decoded_vog_texture(&a.echo_masks)
        {
            let (t, v) = upload_decoded_tex(
                device,
                queue,
                "ow-host angel vog echo masks",
                &a.echo_masks,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            (
                t,
                v,
                VogMaskBindingMode::CookedAsset,
                Some(a.echo_masks.source_path.clone()),
            )
        } else {
            let rgba = build_procedural_mask_rgba(64, 64);
            let (t, v) = upload_rgba_texture(
                device,
                queue,
                "ow-host angel vog fallback mask",
                64,
                64,
                &rgba,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            (t, v, VogMaskBindingMode::ProceduralFallback, None)
        };

        let (static_tex, static_view, static_mode, static_path) = if let Some(a) = assets
            && is_valid_decoded_vog_texture(&a.electric_light)
        {
            let (t, v) = upload_decoded_tex(
                device,
                queue,
                "ow-host angel vog electric light",
                &a.electric_light,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            (
                t,
                v,
                VogMaskBindingMode::CookedAsset,
                Some(a.electric_light.source_path.clone()),
            )
        } else {
            let rgba = build_procedural_static_rgba(64, 64);
            let (t, v) = upload_rgba_texture(
                device,
                queue,
                "ow-host angel vog fallback static",
                64,
                64,
                &rgba,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            (t, v, VogMaskBindingMode::ProceduralFallback, None)
        };

        let mut binding_tracker = VogAssetBindingTracker::new(true);
        let initial_portrait_mode = if has_cooked_monitor_fallback {
            VogMaskBindingMode::CookedAsset
        } else {
            VogMaskBindingMode::ProceduralFallback
        };
        binding_tracker.record_binding(VogAssetBindingDiagnostics {
            map_name: map_name
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            echo_masks: mask_mode,
            electric_light: static_mode,
            portrait_fallback: initial_portrait_mode,
            video_source: initial_portrait_mode,
            echo_masks_object_path: mask_path,
            electric_light_object_path: static_path,
            portrait_object_path,
            bink_movie_stem: None,
            fallback_frame_count,
            cooked_override_count: 0,
            fallback_warning_count: 0,
        });

        let bind_group = build_bind_group(
            device,
            &bind_group_layout,
            &fallback_video_view,
            &mask_view,
            &static_view,
            &clamp_sampler,
            &wrap_sampler,
            &uniform_buf,
        );

        Self {
            pipeline,
            bind_group_layout,
            bind_group,
            uniform_buf,
            clamp_sampler,
            wrap_sampler,
            _fallback_video_tex: fallback_video_tex,
            fallback_video_view,
            live_video_tex: None,
            bound_live_generation: None,
            live_video_has_prekeyed_alpha: false,
            _mask_tex: mask_tex,
            mask_view,
            _static_tex: static_tex,
            static_view,
            has_cooked_monitor_fallback,
            fallback_has_prekeyed_alpha,
            fallback_frame_count,
            live_overrides: AngelVogLiveOverrides::default(),
            binding_tracker,
        }
    }

    /// Updates live-tuning visual overrides (`--live-tune`; **UNVERIFIED** host calibration).
    /// Non-finite or out-of-range fields are safely clamped/ignored during uniform packing.
    pub fn set_live_overrides(&mut self, overrides: AngelVogLiveOverrides) {
        self.live_overrides = overrides;
    }

    /// Returns the currently configured live-tuning visual overrides.
    pub fn live_overrides(&self) -> AngelVogLiveOverrides {
        self.live_overrides
    }

    /// Uploads (or replaces) cooked `Echo_Masks`, `electric_light`, and optional
    /// `Tex_StaticAngelMonitor` textures on an existing pass, strictly overriding any prior
    /// procedural stand-ins whenever valid cooked textures are supplied.
    pub fn upload_cooked_assets(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        assets: &VogEchoAssets,
    ) {
        self.upload_cooked_assets_for_map(device, queue, None, assets);
    }

    /// Uploads cooked [`VogEchoAssets`] tagged with `map_name` for structured binding diagnostics.
    /// When `map_name` is `None`, preserves the currently recorded map name.
    pub fn upload_cooked_assets_for_map(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map_name: Option<&str>,
        assets: &VogEchoAssets,
    ) {
        let mut next_diag = self.binding_tracker.diagnostics().clone();
        if let Some(m) = map_name.map(str::trim).filter(|s| !s.is_empty()) {
            next_diag.map_name = Some(m.to_string());
        }

        if is_valid_decoded_vog_texture(&assets.echo_masks) {
            let (mask_tex, mask_view) = upload_decoded_tex(
                device,
                queue,
                "ow-host angel vog echo masks",
                &assets.echo_masks,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            self._mask_tex = mask_tex;
            self.mask_view = mask_view;
            next_diag.echo_masks = VogMaskBindingMode::CookedAsset;
            next_diag.echo_masks_object_path = Some(assets.echo_masks.source_path.clone());
        } else if !next_diag.echo_masks.is_cooked() {
            next_diag.echo_masks = VogMaskBindingMode::ProceduralFallback;
            next_diag.echo_masks_object_path = None;
        }

        if is_valid_decoded_vog_texture(&assets.electric_light) {
            let (static_tex, static_view) = upload_decoded_tex(
                device,
                queue,
                "ow-host angel vog electric light",
                &assets.electric_light,
                wgpu::TextureFormat::Rgba8Unorm,
            );
            self._static_tex = static_tex;
            self.static_view = static_view;
            next_diag.electric_light = VogMaskBindingMode::CookedAsset;
            next_diag.electric_light_object_path = Some(assets.electric_light.source_path.clone());
        } else if !next_diag.electric_light.is_cooked() {
            next_diag.electric_light = VogMaskBindingMode::ProceduralFallback;
            next_diag.electric_light_object_path = None;
        }

        if let Some(mon) = assets.static_angel_monitor.as_ref()
            && is_valid_decoded_vog_texture(mon)
        {
            let (fw, fh, frgba, prekeyed, frame_count) = prepare_fallback_monitor_rgba(mon);
            let (tex, view) = upload_rgba_texture(
                device,
                queue,
                "ow-host angel vog static monitor",
                fw,
                fh,
                &frgba,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            );
            self._fallback_video_tex = tex;
            self.fallback_video_view = view;
            self.has_cooked_monitor_fallback = true;
            self.fallback_has_prekeyed_alpha = prekeyed;
            self.fallback_frame_count = frame_count;
            next_diag.portrait_fallback = VogMaskBindingMode::CookedAsset;
            next_diag.portrait_object_path = Some(mon.source_path.clone());
            next_diag.fallback_frame_count = frame_count.max(1);
        }

        next_diag.video_source = if self.bound_live_generation.is_some() {
            VogMaskBindingMode::LiveVideo
        } else if self.has_cooked_monitor_fallback {
            VogMaskBindingMode::CookedAsset
        } else {
            VogMaskBindingMode::ProceduralFallback
        };
        self.binding_tracker.record_binding(next_diag);

        let active_video_view = if self.bound_live_generation.is_some()
            && let Some((_, view, _, _)) = self.live_video_tex.as_ref()
        {
            view
        } else {
            &self.fallback_video_view
        };
        self.bind_group = build_bind_group(
            device,
            &self.bind_group_layout,
            active_video_view,
            &self.mask_view,
            &self.static_view,
            &self.clamp_sampler,
            &self.wrap_sampler,
            &self.uniform_buf,
        );
    }

    /// Updates the diagnostic active map tag across map transitions (`Glacial_P`,
    /// `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`) without dropping bound cooked assets.
    pub fn set_active_map_name(&mut self, map_name: Option<&str>) {
        self.binding_tracker.set_map_name(map_name);
    }

    /// Returns structured cooked-vs-procedural binding diagnostics for this pass.
    pub fn binding_diagnostics(&self) -> &VogAssetBindingDiagnostics {
        self.binding_tracker.diagnostics()
    }

    /// Returns the most recent once-per-transition procedural fallback warning, if any fallback
    /// slot is currently active.
    pub fn last_fallback_warning(&self) -> Option<&str> {
        self.binding_tracker.last_fallback_warning()
    }

    /// Returns `true` when the pass is currently bound to a live pushed RGBA video frame rather
    /// than the static cooked fallback texture.
    pub fn using_live_video(&self) -> bool {
        self.bound_live_generation.is_some()
    }

    /// Returns the currently uploaded live video frame generation, or `None` when using fallback.
    pub fn bound_video_generation(&self) -> Option<u64> {
        self.bound_live_generation
    }

    /// Returns `true` when cooked `Prop_Electronics.Textures.Tex_StaticAngelMonitor` was uploaded.
    pub fn has_cooked_monitor_fallback(&self) -> bool {
        self.has_cooked_monitor_fallback
    }

    /// Number of animation frames unpacked into the fallback portrait texture (`6` when cooked
    /// `Tex_StaticAngelMonitor` 2x3 flipbook atlas was unpacked, `1` for single-frame fixtures).
    pub fn fallback_frame_count(&self) -> u32 {
        self.fallback_frame_count
    }

    /// Synchronizes the GPU video texture slot with `state.live_video_frame()`, reusing the
    /// existing GPU texture when dimensions match and reverting cleanly to cooked
    /// `Tex_StaticAngelMonitor` when `live_video_frame()` is `None`.
    pub fn sync_video_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        state: &AngelVogState,
    ) {
        match state.live_video_frame() {
            Some(frame) => {
                if self.bound_live_generation == Some(frame.generation) {
                    self.binding_tracker
                        .update_video_source(true, state.active_movie());
                    return;
                }
                self.live_video_has_prekeyed_alpha = has_prekeyed_rgba_alpha(&frame.rgba);
                let same_dims = self
                    .live_video_tex
                    .as_ref()
                    .is_some_and(|(_, _, w, h)| *w == frame.width && *h == frame.height);
                if same_dims {
                    if let Some((tex, _, _, _)) = self.live_video_tex.as_ref() {
                        queue.write_texture(
                            wgpu::TexelCopyTextureInfo {
                                texture: tex,
                                mip_level: 0,
                                origin: wgpu::Origin3d::ZERO,
                                aspect: wgpu::TextureAspect::All,
                            },
                            &frame.rgba,
                            wgpu::TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(frame.width * 4),
                                rows_per_image: Some(frame.height),
                            },
                            wgpu::Extent3d {
                                width: frame.width,
                                height: frame.height,
                                depth_or_array_layers: 1,
                            },
                        );
                    }
                    if self.bound_live_generation.is_none()
                        && let Some((_, view, _, _)) = self.live_video_tex.as_ref()
                    {
                        self.bind_group = build_bind_group(
                            device,
                            &self.bind_group_layout,
                            view,
                            &self.mask_view,
                            &self.static_view,
                            &self.clamp_sampler,
                            &self.wrap_sampler,
                            &self.uniform_buf,
                        );
                    }
                } else {
                    let (tex, view) = upload_rgba_texture(
                        device,
                        queue,
                        "ow-host angel vog live video frame",
                        frame.width,
                        frame.height,
                        &frame.rgba,
                        wgpu::TextureFormat::Rgba8UnormSrgb,
                    );
                    self.bind_group = build_bind_group(
                        device,
                        &self.bind_group_layout,
                        &view,
                        &self.mask_view,
                        &self.static_view,
                        &self.clamp_sampler,
                        &self.wrap_sampler,
                        &self.uniform_buf,
                    );
                    self.live_video_tex = Some((tex, view, frame.width, frame.height));
                }
                self.bound_live_generation = Some(frame.generation);
                self.binding_tracker
                    .update_video_source(true, state.active_movie());
            }
            None => {
                self.live_video_has_prekeyed_alpha = false;
                if self.bound_live_generation.is_some() {
                    self.bound_live_generation = None;
                    self.bind_group = build_bind_group(
                        device,
                        &self.bind_group_layout,
                        &self.fallback_video_view,
                        &self.mask_view,
                        &self.static_view,
                        &self.clamp_sampler,
                        &self.wrap_sampler,
                        &self.uniform_buf,
                    );
                }
                self.binding_tracker
                    .update_video_source(false, state.active_movie());
            }
        }
    }

    /// Encodes the translucent `Part_VoG_Echo` screen-space hologram overlay pass onto
    /// `target_view` (`LoadOp::Load`, no depth attachment).
    ///
    /// Returns `true` when a quad draw was encoded, or `false` when `state` is invisible or
    /// `viewport` has zero area.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target_view: &wgpu::TextureView,
        viewport: (u32, u32),
        state: &AngelVogState,
    ) -> bool {
        if !state.is_visible() {
            return false;
        }
        let Some(rect) = state.compute_screen_rect(viewport) else {
            return false;
        };

        self.sync_video_frame(device, queue, state);

        let inv_w = 1.0 / viewport.0 as f32;
        let inv_h = 1.0 / viewport.1 as f32;
        let hue = state.caller_hue();
        let mat = state.material();
        let video_mode = if state.has_live_video_frame() {
            if self.live_video_has_prekeyed_alpha {
                3.0
            } else {
                1.0
            }
        } else if self.fallback_has_prekeyed_alpha {
            0.0
        } else {
            2.0
        };
        let (brightness, dot_grid_cols, square_cell_fill, core_white_boost, alpha_scale) =
            self.live_overrides.resolve();
        let dot_grid_rows = (dot_grid_cols * 0.75).clamp(12.0, 192.0);
        let (flipbook_count, flipbook_pos) = if state.has_live_video_frame() {
            (1.0_f32, 0.0_f32)
        } else {
            let count = self.fallback_frame_count.max(1);
            (count as f32, state.flipbook_frame_pos(count))
        };
        let uniforms = pack_uniforms([
            [
                rect.center_px[0],
                rect.center_px[1],
                rect.half_size_px[0],
                rect.half_size_px[1],
            ],
            [inv_w, inv_h, state.effective_opacity(), state.phase_sec()],
            [hue[0], hue[1], hue[2], state.flicker_factor()],
            [
                sanitize_non_neg(mat.static_amount, 2.0, 0.3),
                sanitize_non_neg(mat.scan_lines_amount, 2.0, 0.1),
                DEFAULT_VOG_CHROMA_SHIFT_UV,
                video_mode,
            ],
            [dot_grid_cols, dot_grid_rows, square_cell_fill, core_white_boost],
            [brightness, alpha_scale, flipbook_count, flipbook_pos],
        ]);
        queue.write_buffer(&self.uniform_buf, 0, &uniforms);

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ow-host angel vog hologram pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..6, 0..1);
        true
    }
}

fn has_prekeyed_rgba_alpha(rgba: &[u8]) -> bool {
    let pixel_count = rgba.len() / 4;
    if pixel_count == 0 {
        return false;
    }
    // Strided scan (~O(4000) samples on 960x540) to detect real Bink 2 pre-keyed alpha planes
    // (`min_a < 250 && max_a > 16`) vs opaque RGB-only frames (`all alpha == 255`).
    let step = (pixel_count / 4096).max(1);
    let mut min_a = 255u8;
    let mut max_a = 0u8;
    let mut idx = 0usize;
    while idx < pixel_count {
        let a = rgba[idx * 4 + 3];
        if a < min_a {
            min_a = a;
        }
        if a > max_a {
            max_a = a;
        }
        if min_a < 250 && max_a > 16 {
            return true;
        }
        idx += step;
    }
    min_a < 250 && max_a > 16
}

fn upload_decoded_tex(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    tex: &DecodedVogTexture,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    upload_rgba_texture(device, queue, label, tex.width, tex.height, &tex.rgba, format)
}

#[allow(clippy::too_many_arguments)]
fn build_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    video_view: &wgpu::TextureView,
    mask_view: &wgpu::TextureView,
    static_view: &wgpu::TextureView,
    clamp_sampler: &wgpu::Sampler,
    wrap_sampler: &wgpu::Sampler,
    uniform_buf: &wgpu::Buffer,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ow-host angel vog bind group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(video_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(mask_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(static_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(clamp_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(wrap_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: uniform_buf.as_entire_binding(),
            },
        ],
    })
}

// ------------------------------------------------------------------------------------------------ Tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_assets::vog_assets::{
        VogEmotePortraitEntry, VogPortraitKind, VogVideoMovieRef,
    };
    use std::sync::{Arc, Mutex};

    fn make_synthetic_assets() -> VogEchoAssets {
        let mask_rgba = build_procedural_mask_rgba(32, 32);
        let static_rgba = build_procedural_static_rgba(32, 32);
        // Distinct synthetic bright warm monitor fallback portrait (red-ish warm tones so swapping
        // to a distinct green live video frame is unmistakable on pixel readback).
        let mut monitor_rgba = vec![0u8; 32 * 32 * 4];
        for px in monitor_rgba.chunks_exact_mut(4) {
            px.copy_from_slice(&[220, 175, 130, 255]);
        }

        let angel_portraits = VogDialogPortraitTable {
            dialog_name_path: "Synth.DialogName_Angel".to_string(),
            caller_name: "Angel".to_string(),
            name_tag: "Angel".to_string(),
            default_portrait_kind: VogPortraitKind::Video,
            default_video_movie: Some(VogVideoMovieRef {
                object_path: "Synth.NormalMovie".to_string(),
                movie_name: "Synth_Normal.bik".to_string(),
                width: 320,
                height: 180,
                looping: true,
            }),
            default_scaleform_name: Some("vog".to_string()),
            default_scaleform_movie_path: None,
            emote_portraits: vec![
                VogEmotePortraitEntry {
                    emote_path: "Synth.Emotes.Angel_Emote_Happy".to_string(),
                    emote_leaf: "Angel_Emote_Happy".to_string(),
                    portrait_kind: VogPortraitKind::Video,
                    video_movie: Some(VogVideoMovieRef {
                        object_path: "Synth.HappyMovie".to_string(),
                        movie_name: "Synth_Happy.bik".to_string(),
                        width: 320,
                        height: 180,
                        looping: true,
                    }),
                    scaleform_name: None,
                    scaleform_movie_path: None,
                },
                VogEmotePortraitEntry {
                    emote_path: "Synth.Emotes.Angel_Emote_Pain".to_string(),
                    emote_leaf: "Angel_Emote_Pain".to_string(),
                    portrait_kind: VogPortraitKind::Video,
                    video_movie: Some(VogVideoMovieRef {
                        object_path: "Synth.PainMovie".to_string(),
                        movie_name: "Synth_Pain.bik".to_string(),
                        width: 320,
                        height: 180,
                        looping: true,
                    }),
                    scaleform_name: None,
                    scaleform_movie_path: None,
                },
            ],
        };

        let lilith_portraits = VogDialogPortraitTable {
            dialog_name_path: "Synth.DialogName_Lilith".to_string(),
            caller_name: "Lilith".to_string(),
            name_tag: "Lilith".to_string(),
            default_portrait_kind: VogPortraitKind::Scaleform,
            default_video_movie: None,
            default_scaleform_name: Some("lilith".to_string()),
            default_scaleform_movie_path: None,
            emote_portraits: vec![VogEmotePortraitEntry {
                emote_path: "Synth.Emotes.Lilith_Emote_Eyes".to_string(),
                emote_leaf: "Lilith_Emote_Eyes".to_string(),
                portrait_kind: VogPortraitKind::Video,
                video_movie: Some(VogVideoMovieRef {
                    object_path: "Synth.LilithEyes".to_string(),
                    movie_name: "Synth_Lilith_Eyes.bik".to_string(),
                    width: 320,
                    height: 180,
                    looping: false,
                }),
                scaleform_name: None,
                scaleform_movie_path: None,
            }],
        };

        VogEchoAssets {
            echo_masks: DecodedVogTexture::new(
                32,
                32,
                mask_rgba,
                "Synth.Echo_Masks",
                "PF_A8R8G8B8",
                0,
                false,
            )
            .unwrap(),
            electric_light: DecodedVogTexture::new(
                32,
                32,
                static_rgba,
                "Synth.electric_light",
                "PF_A8R8G8B8",
                0,
                false,
            )
            .unwrap(),
            static_angel_monitor: Some(
                DecodedVogTexture::new(
                    32,
                    32,
                    monitor_rgba,
                    "Synth.Tex_StaticAngelMonitor",
                    "PF_A8R8G8B8",
                    0,
                    false,
                )
                .unwrap(),
            ),
            material: VogMaterialParams::default(),
            particle: VogScreenParticleSpec::default(),
            angel_portraits,
            lilith_portraits: Some(lilith_portraits),
        }
    }

    fn request_test_device() -> Option<(wgpu::Device, wgpu::Queue, Arc<Mutex<Vec<String>>>)> {
        let instance = wgpu::Instance::new(
            wgpu::InstanceDescriptor::new_without_display_handle_from_env(),
        );
        let adapter = crate::executor::block_on(instance.request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                ..Default::default()
            },
        ))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })?;
        let (device, queue) =
            crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .ok()?;
        let errors: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let errors_cb = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |err| {
            errors_cb.lock().unwrap().push(err.to_string());
        }));
        Some((device, queue, errors))
    }

    fn render_and_readback(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        pass: &mut AngelVogPass,
        state: &AngelVogState,
        format: wgpu::TextureFormat,
        clear_color: wgpu::Color,
    ) -> (bool, Vec<u8>) {
        let width = 256u32;
        let height = 144u32;
        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("angel vog test target"),
            size: wgpu::Extent3d {
                width,
                height,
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

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("angel vog test encoder"),
        });
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("angel vog clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear_color),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
        }
        let drew = pass.encode(
            device,
            queue,
            &mut encoder,
            &target_view,
            (width, height),
            state,
        );

        let bytes_per_row = width * 4;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("angel vog readback"),
            size: u64::from(bytes_per_row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv().unwrap().unwrap();
        let pixels = slice.get_mapped_range().unwrap().to_vec();
        readback.unmap();
        (drew, pixels)
    }

    #[test]
    fn fade_in_out_state_machine_matches_echo_psc_fade_time() {
        let assets = make_synthetic_assets();
        let mut state = AngelVogState::from_assets(&assets);
        assert!(!state.is_visible());
        assert_eq!(state.opacity(), 0.0);
        assert!((state.fade_time_sec() - 0.5).abs() < 1e-6);

        // Begin Angel call -> resolves emote movie and ramps linearly over 0.5 s.
        state.begin_call(VogCaller::Angel, Some("Happy"));
        assert_eq!(state.active_caller(), Some(VogCaller::Angel));
        assert_eq!(state.active_movie(), Some("Synth_Happy.bik"));
        assert!(state.desired_visible());
        assert_eq!(state.opacity(), 0.0);

        state.tick(0.25);
        assert!((state.opacity() - 0.5).abs() < 1e-5, "halfway fade-in: {:?}", state.opacity());
        assert!(state.is_visible());
        assert!((state.phase_sec() - 0.25).abs() < 1e-5);

        state.tick(0.25);
        assert!((state.opacity() - 1.0).abs() < 1e-5, "full fade-in: {:?}", state.opacity());

        // End call -> ramps smoothly down over 0.5 s and clears caller once fully faded out.
        state.end_call();
        assert!(!state.desired_visible());
        state.tick(0.25);
        assert!((state.opacity() - 0.5).abs() < 1e-5, "halfway fade-out: {:?}", state.opacity());
        assert!(state.is_visible());
        assert_eq!(state.active_caller(), Some(VogCaller::Angel));

        // Re-triggering mid-fade-out resumes smoothly from 0.5 upward without popping to 0.
        state.begin_call(VogCaller::Lilith, Some("Eyes"));
        assert_eq!(state.active_caller(), Some(VogCaller::Lilith));
        assert_eq!(state.active_movie(), Some("Synth_Lilith_Eyes.bik"));
        assert!((state.opacity() - 0.5).abs() < 1e-5);
        state.tick(0.25);
        assert!((state.opacity() - 1.0).abs() < 1e-5);

        // Complete fade-out clears caller and movie.
        state.end_call();
        state.tick(0.5);
        assert_eq!(state.opacity(), 0.0);
        assert!(!state.is_visible());
        assert_eq!(state.active_caller(), None);
        assert_eq!(state.active_movie(), None);

        // Instant transition when fade_time_sec == 0.0.
        state.set_fade_time_sec(0.0);
        state.begin_call(VogCaller::Angel, None);
        state.tick(0.016);
        assert!((state.opacity() - 1.0).abs() < 1e-6);
        assert_eq!(state.active_movie(), Some("Synth_Normal.bik"));
    }

    #[test]
    fn nan_inf_and_negative_inputs_are_strictly_guarded() {
        let mut state = AngelVogState::new();
        state.set_fade_time_sec(f32::NAN);
        assert!((state.fade_time_sec() - DEFAULT_ECHO_PSC_FADE_TIME_SEC).abs() < 1e-6);
        state.set_fade_time_sec(f32::INFINITY);
        assert!((state.fade_time_sec() - DEFAULT_ECHO_PSC_FADE_TIME_SEC).abs() < 1e-6);
        state.set_fade_time_sec(-2.0);
        assert!((state.fade_time_sec() - DEFAULT_ECHO_PSC_FADE_TIME_SEC).abs() < 1e-6);

        state.begin_call(VogCaller::Angel, None);
        state.tick(0.25);
        let op_before = state.opacity();
        let phase_before = state.phase_sec();

        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -0.5, 0.0] {
            state.tick(bad_dt);
            assert_eq!(state.opacity(), op_before, "bad dt {:?} mutated opacity", bad_dt);
            assert_eq!(state.phase_sec(), phase_before, "bad dt {:?} mutated phase", bad_dt);
        }

        // Phase wraps cleanly across long runs and flicker stays strictly finite & bounded.
        for _ in 0..400 {
            state.tick(10.0);
        }
        assert!(state.phase_sec().is_finite() && state.phase_sec() < SHADER_TIME_WRAP_SEC);
        let flicker = state.flicker_factor();
        assert!(flicker.is_finite() && (0.82..=1.05).contains(&flicker));

        // Zero viewport returns None cleanly.
        assert!(state.compute_screen_rect((0, 720)).is_none());
        assert!(state.compute_screen_rect((1280, 0)).is_none());
    }

    #[test]
    fn speaker_classification_and_fit_to_vertical_placement() {
        assert_eq!(VogCaller::from_speaker_name("Angel"), Some(VogCaller::Angel));
        assert_eq!(VogCaller::from_speaker_name("Echo-Angel"), Some(VogCaller::Angel));
        assert_eq!(VogCaller::from_speaker_name("Lilith"), Some(VogCaller::Lilith));
        assert_eq!(VogCaller::from_speaker_name("Claptrap"), None);
        assert_eq!(VogCaller::from_speaker_name(""), None);

        let state = AngelVogState::new();
        let r_16_9 = state.compute_screen_rect((1280, 720)).unwrap();
        let r_ultrawide = state.compute_screen_rect((2560, 720)).unwrap();
        // `ESPSM_FitToVertical`: identical viewport height yields identical quad pixel height & width,
        // centered horizontally in the upper-center above the screen-center crosshair (`y = 360`).
        assert!((r_16_9.height_px() - r_ultrawide.height_px()).abs() < 1e-3);
        assert!((r_16_9.width_px() - r_ultrawide.width_px()).abs() < 1e-3);
        assert!(r_16_9.center_px[1] < 360.0, "hologram must sit in upper-center above crosshair");
        assert!((r_16_9.center_px[0] - 640.0).abs() < 8.0, "hologram must stay horizontally centered");
    }

    #[test]
    fn live_video_frame_validation_and_fallback_lifecycle() {
        let mut state = AngelVogState::new();
        assert!(!state.has_live_video_frame());

        // Reject invalid dimensions and byte-count mismatches.
        assert!(!state.push_video_frame(0, 16, Vec::new()));
        assert!(!state.push_video_frame(16, 0, Vec::new()));
        assert!(!state.push_video_frame(MAX_VIDEO_FRAME_DIM + 1, 2, vec![0u8; 32]));
        assert!(!state.push_video_frame(4, 4, vec![0u8; 16]));
        assert!(!state.has_live_video_frame());

        // Valid live RGBA frame uploads and increments monotonic generation.
        assert!(state.push_video_frame(8, 8, vec![255u8; 8 * 8 * 4]));
        let g1 = state.live_video_frame().unwrap().generation;
        assert!(state.push_video_frame(16, 9, vec![128u8; 16 * 9 * 4]));
        let g2 = state.live_video_frame().unwrap().generation;
        assert!(g2 > g1);

        // Invalid subsequent frame does NOT clobber existing valid frame.
        assert!(!state.push_video_frame(4, 4, vec![0u8; 4]));
        assert_eq!(state.live_video_frame().unwrap().generation, g2);

        // Clearing returns cleanly to static fallback mode.
        state.clear_video_frame();
        assert!(!state.has_live_video_frame());
    }

    #[test]
    fn wgpu_angel_vog_pass_renders_translucent_hologram_and_switches_live_vs_fallback() {
        let Some((device, queue, gpu_errors)) = request_test_device() else {
            return;
        };

        let assets = make_synthetic_assets();
        let mut state = AngelVogState::from_assets(&assets);
        let clear = wgpu::Color {
            r: 0.08,
            g: 0.10,
            b: 0.14,
            a: 1.0,
        };

        for format in [
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Rgba8Unorm,
        ] {
            let mut pass = AngelVogPass::new(&device, &queue, format, Some(&assets));
            assert!(pass.has_cooked_monitor_fallback());
            assert!(!pass.using_live_video());

            // 1. Inactive state encodes zero draws and leaves background untouched.
            state.reset();
            let (drew_idle, idle_px) =
                render_and_readback(&device, &queue, &mut pass, &state, format, clear);
            assert!(!drew_idle, "inactive VoG state must not emit a draw pass");

            // 2. Active Angel call renders translucent cyan hologram in upper-center using static
            // monitor fallback, with soft vignette leaving corners untouched.
            state.begin_call(VogCaller::Angel, Some("Happy"));
            state.tick(0.5);
            assert!(state.is_visible());
            let (drew_fallback, fallback_px) =
                render_and_readback(&device, &queue, &mut pass, &state, format, clear);
            assert!(drew_fallback);
            assert!(!pass.using_live_video());

            let px = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
                let i = (y * 256 + x) * 4;
                [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
            };
            // Top-left corner & bottom-right corner outside upper-center oval must remain untouched!
            assert_eq!(px(&fallback_px, 2, 2), px(&idle_px, 2, 2));
            assert_eq!(px(&fallback_px, 250, 140), px(&idle_px, 250, 140));

            // Center of hologram (`x = 128, y = 35`) must be distinctly brighter & cyan-blue tinted!
            let center_idle = px(&idle_px, 128, 35);
            let center_fallback = px(&fallback_px, 128, 35);
            assert!(
                center_fallback[2] > center_idle[2].saturating_add(40),
                "Angel hologram center must add cyan-blue luminance (format={:?}, idle={:?}, fb={:?})",
                format,
                center_idle,
                center_fallback
            );
            assert!(
                center_fallback[2] >= center_fallback[0],
                "Angel hologram hue must stay cyan-blue dominant (got {:?})",
                center_fallback
            );

            // 3. Push a distinct dim live RGBA video frame -> pass binds live video texture and
            // changes rendered center output.
            assert!(state.push_video_frame(16, 16, vec![20, 20, 20, 255].repeat(16 * 16)));
            let (drew_live, live_px) =
                render_and_readback(&device, &queue, &mut pass, &state, format, clear);
            assert!(drew_live);
            assert!(pass.using_live_video());
            let center_live = px(&live_px, 128, 35);
            assert_ne!(
                center_live, center_fallback,
                "live RGBA frame must replace static monitor fallback output"
            );

            // 4. Clearing live video frame reverts pass seamlessly back to static monitor fallback.
            state.clear_video_frame();
            let (drew_reverted, reverted_px) =
                render_and_readback(&device, &queue, &mut pass, &state, format, clear);
            assert!(drew_reverted);
            assert!(!pass.using_live_video());
            assert_eq!(
                px(&reverted_px, 128, 35),
                center_fallback,
                "clearing live video frame must restore static monitor fallback identically"
            );
        }

        let errs = gpu_errors.lock().unwrap();
        assert!(
            errs.is_empty(),
            "AngelVogPass must trigger zero wgpu validation errors, got {:?}",
            *errs
        );
    }

    /// Builds a synthetic `64x64` 2-row x 3-channel packed portrait flipbook atlas matching the
    /// structural layout of `Tex_StaticAngelMonitor` (bright studio backdrop outside a centered
    /// head-and-neck silhouette in top half `G` channel, distinct shifted `R`/`B` channels, and a
    /// sharp horizontal panel discontinuity at `y = 32`).
    fn make_synthetic_packed_monitor_atlas() -> DecodedVogTexture {
        let w = 64usize;
        let h = 64usize;
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                if y < 32 {
                    // Top half (`64x32`): bright white studio backdrop (`242`) around a centered
                    // portrait oval (`x ~ 20..44`) with dark hair (`32`), mid-lit face (`185`),
                    // and dark jawline/contour (`52`).
                    let nx = (x as f64 - 32.0) / 11.5;
                    let ny = (y as f64 - 14.0) / 14.0;
                    let d = sqrt_f64(nx * nx + ny * ny);
                    let in_neck = (x as f64 - 32.0).abs() <= 5.5 && y >= 22;
                    let g_val: u8 = if y < 6 && d <= 1.0 {
                        32 // dark hair crown
                    } else if d <= 0.72 {
                        185 // illuminated face interior
                    } else if d <= 1.0 || in_neck {
                        52 // dark hair/jawline/neck silhouette contour
                    } else {
                        242 // bright overexposed studio backdrop
                    };
                    // Divergent R and B channels (simulating shifted channel-packed frames) so any
                    // raw RGB leak would produce warm pink/magenta contamination.
                    let r_val: u8 = if x > 10 && x < 54 { 235 } else { 245 };
                    let b_val: u8 = if x > 14 && x < 50 { 95 } else { 240 };
                    rgba[i] = r_val;
                    rgba[i + 1] = g_val;
                    rgba[i + 2] = b_val;
                    rgba[i + 3] = 255;
                } else {
                    // Bottom half (`64x32`): distinct dark/warm lower panel creating a large
                    // horizontal seam at `y = 31 -> 32`.
                    rgba[i] = 45;
                    rgba[i + 1] = 35;
                    rgba[i + 2] = 60;
                    rgba[i + 3] = 255;
                }
            }
        }
        DecodedVogTexture::new(
            w as u32,
            h as u32,
            rgba,
            "Synth.Tex_StaticAngelMonitor",
            "PF_DXT1",
            0,
            false,
        )
        .unwrap()
    }

    #[test]
    fn packed_angel_monitor_atlas_unpacks_seamless_4x3_silhouette_without_chin_seam() {
        let atlas = make_synthetic_packed_monitor_atlas();
        assert!(
            is_packed_angel_monitor_atlas(&atlas),
            "2-row bright-backdrop packed flipbook atlas must be detected"
        );

        // Flat synthetic monitor texture is NOT misclassified as a packed atlas.
        let flat = make_synthetic_assets().static_angel_monitor.unwrap();
        assert!(!is_packed_angel_monitor_atlas(&flat));

        let (uw, uh, strip, prekeyed, frame_count) = prepare_fallback_monitor_rgba(&atlas);
        assert!(prekeyed);
        assert_eq!(frame_count, 1, "single-channel synthetic atlas must keep only the valid G portrait channel");
        assert_eq!(
            (uw, uh),
            (64, 48),
            "unpacked portrait must preserve 4:3 per-frame quad aspect"
        );
        assert_eq!(strip.len(), 64 * 48 * 4);

        // 1. Strictly monochrome RGB (`r == g == b`) across all 6 frames -> zero warm/pink bleed.
        for px in strip.chunks_exact(4) {
            assert_eq!(px[0], px[1]);
            assert_eq!(px[1], px[2]);
        }

        // Frame 0 in the strip is `(row=0, G)`, the canonical centered portrait.
        let px_at = |x: usize, y: usize| -> [u8; 4] {
            let i = (y * (uw as usize) + x) * 4;
            [strip[i], strip[i + 1], strip[i + 2], strip[i + 3]]
        };

        // 2. Exterior bright studio backdrop on left/right margins and top/bottom edges is 100%
        // keyed out (`alpha == 0`), eliminating the soft foggy dot-grid box border.
        assert_eq!(px_at(2, 24)[3], 0, "left studio backdrop must drop to alpha=0");
        assert_eq!(px_at(61, 24)[3], 0, "right studio backdrop must drop to alpha=0");
        assert_eq!(px_at(32, 0)[3], 0, "top padding margin must stay transparent");
        assert_eq!(px_at(32, 47)[3], 0, "bottom neck margin must taper cleanly to alpha=0");

        // 3. Center face interior stays solid opaque (`alpha >= 240`) with zero horizontal chin seam.
        let face_center = px_at(32, 23);
        assert!(
            face_center[3] >= 240,
            "face interior must stay solid foreground, got {:?}",
            face_center
        );
        for y in 20..27 {
            let a = px_at(32, y)[0];
            let b = px_at(32, y + 1)[0];
            assert!(
                a.abs_diff(b) < 30,
                "unpacked face center must have zero horizontal chin seam at row {:?} ({:?} -> {:?})",
                y,
                a,
                b
            );
        }
    }

    #[test]
    fn wgpu_angel_vog_crisp_cyan_silhouette_zero_pink_leak_and_dark_bg_cutout() {
        let Some((device, queue, gpu_errors)) = request_test_device() else {
            return;
        };

        let mut assets = make_synthetic_assets();
        assets.static_angel_monitor = Some(make_synthetic_packed_monitor_atlas());

        let mut state = AngelVogState::from_assets(&assets);
        state.begin_call(VogCaller::Angel, Some("Happy"));
        state.tick(0.5);
        assert!(state.is_visible());

        // Neutral dark-grey clear background so any cyan vs pink/warm channel shift is unambiguous.
        let clear = wgpu::Color {
            r: 0.10,
            g: 0.10,
            b: 0.10,
            a: 1.0,
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut pass = AngelVogPass::new(&device, &queue, format, Some(&assets));

        // Capture idle background reference.
        let mut idle_state = state.clone();
        idle_state.reset();
        let (_, idle_px) = render_and_readback(&device, &queue, &mut pass, &idle_state, format, clear);
        let px = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
            let i = (y * 256 + x) * 4;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };
        let bg_ref = px(&idle_px, 128, 31);

        // 1. Packed monitor atlas path: crisp cyan-blue face, zero foggy outer dot box!
        let (drew_atlas, atlas_px) =
            render_and_readback(&device, &queue, &mut pass, &state, format, clear);
        assert!(drew_atlas);

        // Outer quad margin well inside `Echo_Masks.g` (previously foggy box border at `x = 128 +/- 26`)
        // must remain byte-identical to background because the unpacked silhouette drops to alpha=0!
        assert_eq!(
            px(&atlas_px, 100, 31),
            bg_ref,
            "left outer quad region outside head silhouette must stay untouched (no foggy dot box)"
        );
        assert_eq!(
            px(&atlas_px, 156, 31),
            bg_ref,
            "right outer quad region outside head silhouette must stay untouched (no foggy dot box)"
        );
        assert_eq!(px(&atlas_px, 2, 2), bg_ref);
        assert_eq!(px(&atlas_px, 250, 140), bg_ref);

        // Lit pixels across Angel's face center (`x = 124..132, y = 27..35`) must be strictly
        // electric cyan-blue (`B > G > R`, zero pink/warm skin leak!).
        let mut lit_face_pixels = 0usize;
        for y in 27..=35 {
            for x in 124..=132 {
                let p = px(&atlas_px, x, y);
                if p != bg_ref {
                    lit_face_pixels += 1;
                    assert!(
                        p[2] > p[1] && p[1] > p[0],
                        "Angel hologram face pixel ({:?},{:?}) must be strictly cyan-blue (B > G > R), got {:?}",
                        x,
                        y,
                        p
                    );
                    assert!(
                        p[2].saturating_sub(p[0]) >= 35,
                        "Angel hologram must not wash out to pale grey-pink, got {:?}",
                        p
                    );
                }
            }
        }
        assert!(
            lit_face_pixels >= 25,
            "expected solid lit cyan face pixels at center, got {:?}",
            lit_face_pixels
        );

        // 2. Live RGBA video frame with dark background (`[10, 10, 10, 255]`) outside a bright
        // warm coral-pink inner disc (`[255, 110, 90, 255]`): dark background must cut cleanly to
        // alpha=0 AND warm pink input must still grade strictly to monochrome electric cyan-blue!
        let lw = 32usize;
        let lh = 24usize;
        let mut live_rgba = vec![0u8; lw * lh * 4];
        for y in 0..lh {
            for x in 0..lw {
                let i = (y * lw + x) * 4;
                let dx = (x as f64 - 16.0) / 5.5;
                let dy = (y as f64 - 12.0) / 5.5;
                if dx * dx + dy * dy <= 1.0 {
                    live_rgba[i..i + 4].copy_from_slice(&[255, 110, 90, 255]);
                } else {
                    live_rgba[i..i + 4].copy_from_slice(&[10, 10, 10, 255]);
                }
            }
        }
        assert!(state.push_video_frame(lw as u32, lh as u32, live_rgba));
        let (drew_live, live_px) =
            render_and_readback(&device, &queue, &mut pass, &state, format, clear);
        assert!(drew_live);

        // Dark live-video background inside the quad stays untouched (no foggy dot-grid box!).
        assert_eq!(
            px(&live_px, 104, 31),
            bg_ref,
            "dark background pixels in live video must drop cleanly to transparent"
        );
        assert_eq!(
            px(&live_px, 152, 31),
            bg_ref,
            "dark background pixels in live video must drop cleanly to transparent"
        );

        // Bright warm-pink live-video center grades strictly to electric cyan-blue (`B > G > R`).
        let live_center = px(&live_px, 128, 31);
        assert!(
            live_center[2] > live_center[1] && live_center[1] > live_center[0],
            "warm coral live video must grade strictly to cyan-blue (B > G > R), got {:?}",
            live_center
        );
        assert!(
            live_center[2].saturating_sub(live_center[0]) >= 35,
            "live video cyan grading must prevent pale grey-pink wash, got {:?}",
            live_center
        );

        let errs = gpu_errors.lock().unwrap();
        assert!(
            errs.is_empty(),
            "AngelVogPass must trigger zero wgpu validation errors, got {:?}",
            *errs
        );
    }

    #[test]
    fn angel_vog_shader_guards_every_wgsl_pow_and_resolves_live_overrides_safely() {
        // Every WGSL `pow(` call in executable shader code must guard its base with `max(..., 1e-6)`
        // to avoid NaN/Inf.
        let mut pow_count = 0usize;
        for line in ANGEL_VOG_SHADER.lines() {
            let code = line.split("//").next().unwrap_or("");
            let mut rest = code;
            while let Some(idx) = rest.find("pow(") {
                pow_count += 1;
                let after = &rest[idx + 4..];
                assert!(
                    after.starts_with("max(") && after.contains("1e-6"),
                    "unguarded WGSL pow() found in ANGEL_VOG_SHADER near {:?}",
                    &after[..after.len().min(48)]
                );
                rest = after;
            }
        }
        assert!(pow_count >= 1, "expected guarded pow() in lin_to_srgb_ch");

        // Default overrides match documented constants.
        let def = AngelVogLiveOverrides::default();
        assert_eq!(
            def.resolve(),
            (
                DEFAULT_VOG_BRIGHTNESS,
                DEFAULT_VOG_LED_GRID_COLS,
                DEFAULT_VOG_SQUARE_CELL_FILL,
                DEFAULT_VOG_CORE_WHITE_BOOST,
                DEFAULT_VOG_ALPHA_SCALE,
            )
        );

        // NaN / Inf / negative / extreme live overrides are strictly clamped/guarded.
        let bad = AngelVogLiveOverrides {
            brightness: Some(f32::NAN),
            dot_grid_cols: Some(f32::INFINITY),
            square_cell_fill: Some(-5.0),
            core_white_boost: Some(99.0),
            alpha_scale: Some(f32::NEG_INFINITY),
        };
        let (br, cols, fill, boost, alpha) = bad.resolve();
        assert_eq!(br, DEFAULT_VOG_BRIGHTNESS);
        assert_eq!(cols, DEFAULT_VOG_LED_GRID_COLS);
        assert!((fill - 0.25).abs() < 1e-6);
        assert!((boost - 1.5).abs() < 1e-6);
        assert_eq!(alpha, DEFAULT_VOG_ALPHA_SCALE);
    }

    #[test]
    fn wgpu_angel_vog_square_led_matrix_contrast_white_core_and_live_overrides() {
        let Some((device, queue, gpu_errors)) = request_test_device() else {
            return;
        };

        let mut assets = make_synthetic_assets();
        assets.static_angel_monitor = Some(make_synthetic_packed_monitor_atlas());
        let mut state = AngelVogState::from_assets(&assets);
        state.begin_call(VogCaller::Angel, Some("Happy"));
        state.tick(0.5);

        let clear = wgpu::Color {
            r: 0.05,
            g: 0.07,
            b: 0.12,
            a: 1.0,
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut pass = AngelVogPass::new(&device, &queue, format, Some(&assets));

        // Render a coarser 28-col square LED grid at 256x144 so both lit square LED centers and
        // dark-blue inter-pixel gaps resolve cleanly across multiple pixels in the 256x144 target.
        let grid_overrides = AngelVogLiveOverrides {
            brightness: Some(1.0),
            dot_grid_cols: Some(28.0),
            square_cell_fill: Some(0.60),
            core_white_boost: Some(0.45),
            alpha_scale: Some(1.0),
        };
        pass.set_live_overrides(grid_overrides);
        assert_eq!(pass.live_overrides(), grid_overrides);
        let (drew_grid, grid_px) =
            render_and_readback(&device, &queue, &mut pass, &state, format, clear);
        assert!(drew_grid);

        let px = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
            let i = (y * 256 + x) * 4;
            [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
        };

        // Measure green-channel contrast across the lit central face patch (`x = 120..136, y = 24..38`):
        // crisp square LED cells produce distinct bright cyan-white peaks separated by darker blue gaps.
        let mut min_g = 255u8;
        let mut max_g = 0u8;
        let mut max_r = 0u8;
        for y in 24..=38 {
            for x in 120..=136 {
                let p = px(&grid_px, x, y);
                min_g = min_g.min(p[1]);
                max_g = max_g.max(p[1]);
                max_r = max_r.max(p[0]);
            }
        }
        assert!(
            max_g.saturating_sub(min_g) >= 45,
            "square LED matrix must show crisp dark-blue gaps vs bright cyan-white cells (min_g={min_g}, max_g={max_g})"
        );
        assert!(
            max_g >= 200 && max_r >= 115,
            "central face LED peaks must glow luminous white-cyan (max_r={max_r}, max_g={max_g})"
        );

        // Live overrides: raising `core_white_boost` + `brightness` brightens the central face
        // core measurably, and `alpha_scale = 0.0` hides the quad cleanly.
        let mut boosted = grid_overrides;
        boosted.core_white_boost = Some(1.35);
        boosted.brightness = Some(1.35);
        pass.set_live_overrides(boosted);
        let (drew_boost, boost_px) =
            render_and_readback(&device, &queue, &mut pass, &state, format, clear);
        assert!(drew_boost);
        let mut sum_base = 0u64;
        let mut sum_boost = 0u64;
        for y in 26..=36 {
            for x in 122..=134 {
                let a = px(&grid_px, x, y);
                let b = px(&boost_px, x, y);
                sum_base += u64::from(a[0]) + u64::from(a[1]) + u64::from(a[2]);
                sum_boost += u64::from(b[0]) + u64::from(b[1]) + u64::from(b[2]);
            }
        }
        assert!(
            sum_boost > sum_base,
            "live overrides (brightness + core_white_boost) must brighten central face core ({sum_boost} vs {sum_base})"
        );

        pass.set_live_overrides(AngelVogLiveOverrides {
            alpha_scale: Some(0.0),
            ..AngelVogLiveOverrides::default()
        });
        let (_, hidden_px) = render_and_readback(&device, &queue, &mut pass, &state, format, clear);
        assert_eq!(
            px(&hidden_px, 128, 31),
            px(&hidden_px, 2, 2),
            "alpha_scale=0.0 override must leave target untouched"
        );

        let errs = gpu_errors.lock().unwrap();
        assert!(
            errs.is_empty(),
            "square LED / live override test must emit zero wgpu validation errors, got {:?}",
            *errs
        );
    }

    #[test]
    fn bink_video_hook_rejects_bink2_and_cleans_up_on_reset() {
        let dir = std::env::temp_dir().join(format!(
            "ow-angel-vog-bink-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let movies = dir.join("WillowGame").join("Movies");
        std::fs::create_dir_all(&movies).unwrap();

        let mut kb2 = [0u8; 40];
        kb2[0..4].copy_from_slice(b"KB2j");
        kb2[8..12].copy_from_slice(&120u32.to_le_bytes());
        kb2[20..24].copy_from_slice(&960u32.to_le_bytes());
        kb2[24..28].copy_from_slice(&540u32.to_le_bytes());
        kb2[28..32].copy_from_slice(&30u32.to_le_bytes());
        kb2[32..36].copy_from_slice(&1u32.to_le_bytes());
        let kb2_path = movies.join("VO_Synthetic_echo_Angel.bik");
        std::fs::write(&kb2_path, kb2).unwrap();

        let mut state = AngelVogState::new();
        state.set_movies_root(&dir);
        assert!(matches!(
            state.start_bink_movie(&kb2_path, true),
            Err(BinkOpenError::UnsupportedBink2 { .. })
        ));
        assert!(!state.has_live_bink_player());
        assert!(state.start_bink_movie_from_install(&dir, "VO_Synthetic_echo_Angel", true).is_err());

        // Starting a call with a KB2 movie degrades cleanly without panicking or leaking a player.
        state.begin_call_with_movie(VogCaller::Angel, None, "VO_Synthetic_echo_Angel");
        assert!(!state.has_live_bink_player());
        assert!(!state.poll_bink_frame());
        state.reset();
        assert!(!state.has_live_bink_player());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn derive_vog_movie_stem_strips_ak_play_prefix_and_bik_suffix() {
        assert_eq!(
            derive_vog_movie_stem(Some("Ak_Play_VO_Ep2_Pt1_01_echo_Angel")),
            Some("VO_Ep2_Pt1_01_echo_Angel".to_string())
        );
        assert_eq!(
            derive_vog_movie_stem(Some("ak_play_VO_Ep2_Pt1_45_Echo_Angel.bik")),
            Some("VO_Ep2_Pt1_45_Echo_Angel".to_string())
        );
        assert_eq!(
            derive_vog_movie_stem(Some("VO_Ep12_Pt1_02_echo_Angel.BIK")),
            Some("VO_Ep12_Pt1_02_echo_Angel".to_string())
        );
        // Non-ASCII multi-byte UTF-8 boundaries must never panic.
        assert_eq!(
            derive_vog_movie_stem(Some("abcdefgé")),
            Some("abcdefgé".to_string())
        );
        assert_eq!(
            derive_vog_movie_stem(Some("éabc")),
            Some("éabc".to_string())
        );
        assert_eq!(
            derive_vog_movie_stem(Some("Ak_Play_é.bik")),
            Some("é".to_string())
        );
        // Reject dot/parent path traversal leaves and empty strings.
        assert_eq!(derive_vog_movie_stem(Some(".")), None);
        assert_eq!(derive_vog_movie_stem(Some("..")), None);
        assert_eq!(derive_vog_movie_stem(Some("foo/..")), None);
        assert_eq!(derive_vog_movie_stem(Some("Ak_Play_..")), None);
        assert_eq!(derive_vog_movie_stem(Some("   ")), None);
        assert_eq!(derive_vog_movie_stem(None), None);
    }

    #[test]
    fn fallback_preserves_requested_movie_and_blocks_unrelated_dialog_hijack() {
        // B2: When an explicit movie falls back to a portrait-table movie, `requested_movie()`
        // stays equal to the explicit request so per-frame sync does not kill/respawn Bink.
        let mut state = AngelVogState::new();
        state.angel_portraits = Some(VogDialogPortraitTable {
            dialog_name_path: "DialogName_Angel".into(),
            caller_name: "Angel".into(),
            name_tag: "DialogName_Angel".into(),
            default_portrait_kind: ow_assets::vog_assets::VogPortraitKind::Video,
            default_video_movie: Some(ow_assets::vog_assets::VogVideoMovieRef {
                object_path: "GD_AngelBinks.Binks.Angel_Normal".into(),
                movie_name: "Angel_Normal.bik".into(),
                width: 960,
                height: 540,
                looping: true,
            }),
            default_scaleform_name: None,
            default_scaleform_movie_path: None,
            emote_portraits: Vec::new(),
        });
        state.begin_call_with_movie(VogCaller::Angel, None, "VO_Missing_echo_Angel");
        assert_eq!(state.requested_movie(), Some("VO_Missing_echo_Angel"));
        assert_eq!(state.active_caller(), Some(VogCaller::Angel));
        assert!(state.desired_visible());
        // Simulate fallback updating `active_movie` to the table movie: `requested_movie` still
        // matches the incoming snapshot stem so `movie_changed` remains false.
        state.active_movie = Some("Angel_Normal".into());
        assert_eq!(state.requested_movie(), Some("VO_Missing_echo_Angel"));
        assert_eq!(state.active_movie(), Some("Angel_Normal"));

        // B3: Claptrap's active Wwise dialog must NEVER hijack Angel's snapshot ECHO movie stem.
        assert_eq!(
            select_live_vog_movie_stem(
                VogCaller::Angel,
                Some("Claptrap"),
                Some("Ak_Play_VO_Ep1_Follow_Go"),
                Some("VO_Ep2_Pt1_01_echo_Angel"),
            ),
            Some("VO_Ep2_Pt1_01_echo_Angel".to_string())
        );
        // Lilith's active dialog must not hijack Angel either.
        assert_eq!(
            select_live_vog_movie_stem(
                VogCaller::Angel,
                Some("Lilith"),
                Some("Ak_Play_VO_Ep9_echo_Lilith"),
                Some("VO_Ep2_Pt1_01_echo_Angel"),
            ),
            Some("VO_Ep2_Pt1_01_echo_Angel".to_string())
        );
        // Angel's own active dialog DOES supply the live movie stem.
        assert_eq!(
            select_live_vog_movie_stem(
                VogCaller::Angel,
                Some("Angel"),
                Some("Ak_Play_VO_Ep2_Pt1_01_echo_Angel"),
                Some("VO_Fallback_Other"),
            ),
            Some("VO_Ep2_Pt1_01_echo_Angel".to_string())
        );
    }

    #[test]
    fn wgpu_angel_vog_pass_cooked_assets_override_procedural_and_dedup_warnings() {
        let Some((device, queue, gpu_errors)) = request_test_device() else {
            return;
        };

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut pass = AngelVogPass::new_for_map(&device, &queue, format, Some("Glacial_P"), None);
        let d0 = pass.binding_diagnostics();
        assert_eq!(d0.map_name.as_deref(), Some("Glacial_P"));
        assert_eq!(d0.echo_masks, VogMaskBindingMode::ProceduralFallback);
        assert_eq!(d0.electric_light, VogMaskBindingMode::ProceduralFallback);
        assert_eq!(d0.portrait_fallback, VogMaskBindingMode::ProceduralFallback);
        assert_eq!(d0.video_source, VogMaskBindingMode::ProceduralFallback);
        assert_eq!(d0.fallback_warning_count, 1);
        assert!(pass.last_fallback_warning().is_some());

        // Repeated idle sync on the same map must not emit additional fallback warnings.
        let idle_state = AngelVogState::new();
        for _ in 0..10 {
            pass.sync_video_frame(&device, &queue, &idle_state);
        }
        assert_eq!(pass.binding_diagnostics().fallback_warning_count, 1);

        // Uploading real cooked assets overrides all procedural fallback slots across all 4 maps.
        let full = make_synthetic_assets();
        let masks_only = VogEchoAssets {
            static_angel_monitor: None,
            ..full.clone()
        };
        for (i, map_name) in FIRST_HOUR_VOG_MAPS.iter().enumerate() {
            let src = if i == 1 { &masks_only } else { &full };
            pass.upload_cooked_assets_for_map(&device, &queue, Some(map_name), src);
            let d = pass.binding_diagnostics();
            assert_eq!(d.map_name.as_deref(), Some(*map_name));
            assert_eq!(d.echo_masks, VogMaskBindingMode::CookedAsset);
            assert_eq!(d.electric_light, VogMaskBindingMode::CookedAsset);
            assert_eq!(d.portrait_fallback, VogMaskBindingMode::CookedAsset);
            assert_eq!(d.video_source, VogMaskBindingMode::CookedAsset);
            assert!(!d.has_any_procedural_fallback());
            assert_eq!(d.cooked_override_count, 3);
            assert_eq!(d.fallback_warning_count, 1);
            assert!(pass.last_fallback_warning().is_none());
        }

        let errs = gpu_errors.lock().unwrap();
        assert!(errs.is_empty(), "unexpected wgpu errors: {:?}", *errs);
    }

    #[test]
    fn has_prekeyed_rgba_alpha_distinguishes_bink2_alpha_from_opaque_rgb() {
        assert!(!has_prekeyed_rgba_alpha(&[]));
        // Opaque RGB-only frame (all alpha == 255) uses luma-keyed video_mode 1.0.
        let opaque = vec![255u8; 32 * 32 * 4];
        assert!(!has_prekeyed_rgba_alpha(&opaque));
        // Transparent empty frame (all alpha == 0) is not pre-keyed foreground.
        let zero = vec![0u8; 32 * 32 * 4];
        assert!(!has_prekeyed_rgba_alpha(&zero));
        // Bink 2 RGBA frame (0 exterior, 213 interior) uses pre-baked video_mode 3.0.
        let mut bink2 = vec![0u8; 32 * 32 * 4];
        for px in bink2.chunks_exact_mut(4).skip(256).take(256) {
            px.copy_from_slice(&[30, 140, 255, 213]);
        }
        assert!(has_prekeyed_rgba_alpha(&bink2));
    }
}
