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
//!   - `Prop_Electronics.Textures.Tex_StaticAngelMonitor` (`Glacial_Dynamic.upk`, `256x256`) serves
//!     as the real cooked photographic Angel portrait fallback when live Bink 2 video frames are
//!     unavailable; [`AngelVogState::push_video_frame`] accepts live RGBA8 frames from a future
//!     Bink 2 decoder bridge.
//! - **UNVERIFIED in the running game:** the host WGSL shader calibration (exact `VOG_Echo_Master`
//!   material node blending weights, scanline frequency/contrast, scrolling `electric_light` UV
//!   speeds, horizontal chromatic aberration fringe, subtle flicker curve, `ESPSM_FitToVertical`
//!   upper-center screen scale/anchor, Lilith violet fallback tint, and synthetic procedural
//!   fallback textures when cooked assets are absent) remains **`UNVERIFIED`** until visually
//!   confirmed against a live `ref_angel_live.png` capture from `Borderlands2.exe`.

use std::num::NonZeroU64;

use ow_assets::vog_assets::{
    DEFAULT_ECHO_PSC_FADE_TIME_SEC, DecodedVogTexture, VogDialogPortraitTable, VogEchoAssets,
    VogMaterialParams, VogScalingMode, VogScreenParticleSpec,
};
use ow_core::num::{sin_f64, sqrt_f64};

/// Wrap period for shader `time_sec` (seconds) so floating-point precision stays crisp across long
/// play sessions.
const SHADER_TIME_WRAP_SEC: f32 = 3600.0;

/// Maximum per-tick phase advance (seconds) so a huge `dt` spike cannot jump shader animation phase
/// wildly while still permitting finite fade steps.
const MAX_PHASE_STEP_SEC: f32 = 10.0;

/// Hard dimension cap on pushed live RGBA video frames (`4096x4096`) to keep GPU uploads bounded.
pub const MAX_VIDEO_FRAME_DIM: u32 = 4096;

/// Bytes of `AngelVogUniform` (`4 x vec4<f32>` = 64 bytes).
const VOG_UNIFORM_BYTES: u64 = 64;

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
#[derive(Debug, Clone)]
pub struct AngelVogState {
    active_caller: Option<VogCaller>,
    active_emote: Option<String>,
    active_movie: Option<String>,
    desired_visible: bool,
    opacity: f32,
    fade_time_sec: f32,
    phase_sec: f32,
    material: VogMaterialParams,
    particle: VogScreenParticleSpec,
    angel_portraits: Option<VogDialogPortraitTable>,
    lilith_portraits: Option<VogDialogPortraitTable>,
    live_video_frame: Option<VogLiveVideoFrame>,
    next_video_generation: u64,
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
            desired_visible: false,
            opacity: 0.0,
            fade_time_sec: DEFAULT_ECHO_PSC_FADE_TIME_SEC,
            phase_sec: 0.0,
            material: VogMaterialParams::default(),
            particle: VogScreenParticleSpec::default(),
            angel_portraits: None,
            lilith_portraits: None,
            live_video_frame: None,
            next_video_generation: 1,
        }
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
        let clean_emote = emote
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let table = match caller {
            VogCaller::Angel => self.angel_portraits.as_ref(),
            VogCaller::Lilith => self.lilith_portraits.as_ref(),
        };
        let resolved_movie = table
            .and_then(|t| t.resolve_video_movie(clean_emote.as_deref()))
            .map(|m| m.movie_name.clone());

        self.active_caller = Some(caller);
        self.active_emote = clean_emote;
        self.active_movie = resolved_movie;
        self.desired_visible = true;
    }

    /// Starts a VoG hologram transmission with an explicit `.bik` movie override (for story lines
    /// whose specific `VO_Ep*_echo_Angel.bik` differs from the generic emote portrait).
    pub fn begin_call_with_movie(
        &mut self,
        caller: VogCaller,
        emote: Option<&str>,
        movie_name: impl Into<String>,
    ) {
        self.begin_call(caller, emote);
        let movie = movie_name.into();
        let trimmed = movie.trim();
        if !trimmed.is_empty() {
            self.active_movie = Some(trimmed.to_string());
        }
    }

    /// Begins the `EchoPSCFadeTime` fade-out of the active VoG hologram call.
    pub fn end_call(&mut self) {
        self.desired_visible = false;
    }

    /// Immediately clears active call state, opacity, and any pushed live RGBA video frame.
    pub fn reset(&mut self) {
        self.active_caller = None;
        self.active_emote = None;
        self.active_movie = None;
        self.desired_visible = false;
        self.opacity = 0.0;
        self.phase_sec = 0.0;
        self.live_video_frame = None;
    }

    /// Advances the fade-in/out state machine and animated scanline/static clock by `dt_sec`.
    ///
    /// Strictly ignores non-finite (`NaN`, `+Inf`, `-Inf`) or non-positive (`<= 0.0`) time deltas.
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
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
        }

        if !self.desired_visible && self.opacity <= 0.0 {
            self.opacity = 0.0;
            self.active_caller = None;
            self.active_emote = None;
            self.active_movie = None;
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
        let raw = 0.97 + 0.025 * slow + (0.015 + 0.06 * transition_boost) * fast;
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
        let quad_aspect = if let Some(frame) = self.live_video_frame.as_ref() {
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
        Some(VogScreenRect {
            center_px: [center_x, center_y],
            half_size_px: [(quad_w * 0.5).max(1.0), (quad_h * 0.5).max(1.0)],
        })
    }
}

// ------------------------------------------------------------------------------------------------ WGSL Shader

/// Screen-space `Part_VoG_Echo` translucent cyan-blue hologram WGSL shader.
///
/// Combines:
/// - `video_tex`: live RGBA8 video frame (`VOG_Movie`) or cooked `Tex_StaticAngelMonitor` fallback
/// - `mask_tex`: cooked `FX_ENV_VOG.Textures.Echo_Masks` (`R` = inner oval portrait mask, `G` =
///   softer outer cyan halo mask, `B` = unused)
/// - `static_tex`: cooked `FX_ENV_VOG.Textures.electric_light` (`R` = horizontal phase wave, `G` =
///   ethereal plasma wisps, `B` = high-frequency electric static/scanline noise)
///
/// **UNVERIFIED** host shader calibration until visually confirmed against live `ref_angel_live.png`.
const ANGEL_VOG_SHADER: &str = r#"
struct AngelVogUniform {
    // xy = center_px, zw = half_size_px
    rect: vec4<f32>,
    // xy = inv_viewport, z = effective_opacity (0..1), w = time_sec
    view_time: vec4<f32>,
    // xyz = linear HDR Hue (cooked Angel_Echo_INST: 1.5, 1.8, 3.0), w = flicker
    hue: vec4<f32>,
    // x = static_amount (0.3), y = scan_lines_amount (0.1), z = chroma_shift_uv, w = is_live_video
    fx_params: vec4<f32>,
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
    return 1.055 * pow(v, 1.0 / 2.4) - 0.055;
}

fn eval_angel_vog(uv: vec2<f32>) -> vec4<f32> {
    let t = u.view_time.w;
    let static_amt = clamp(u.fx_params.x, 0.0, 2.0);
    let scan_amt = clamp(u.fx_params.y, 0.0, 2.0);
    let chroma_uv = clamp(u.fx_params.z, 0.0, 0.04);

    // 1. Sample cooked `Echo_Masks` (`R` = inner oval portrait, `G` = wider soft halo, `B` = unused).
    // Apply a tiny DXT1 floor smoothstep so near-zero outer edges drop cleanly to 0.0 (no box border).
    let mask_sample = textureSample(mask_tex, clamp_sampler, uv);
    let inner_mask = smoothstep(0.03, 0.96, mask_sample.r);
    let outer_mask = smoothstep(0.04, 0.94, mask_sample.g);

    // 2. Dual-scrolling `electric_light` (`VOG_static` / `Lilith_Ethereal`) layers.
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

    // Subtle horizontal holographic jitter driven by `electric_light` static surges.
    let jitter_pulse = smoothstep(0.76, 0.98, s1.b * s2.b);
    let jitter_x = (s1.r - 0.5) * 0.016 * static_amt * jitter_pulse;
    let base_uv = clamp(vec2<f32>(uv.x + jitter_x, uv.y), vec2<f32>(0.0), vec2<f32>(1.0));

    // 3. Portrait / live video sample with subtle RGB chromatic aberration fringe (stronger near rim).
    let edge_fringe = chroma_uv * (0.65 + 0.85 * (1.0 - inner_mask));
    let uv_r = clamp(base_uv + vec2<f32>(edge_fringe, 0.0), vec2<f32>(0.0), vec2<f32>(1.0));
    let uv_b = clamp(base_uv - vec2<f32>(edge_fringe, 0.0), vec2<f32>(0.0), vec2<f32>(1.0));
    let vid_r = textureSample(video_tex, clamp_sampler, uv_r).r;
    let vid_g = textureSample(video_tex, clamp_sampler, base_uv).g;
    let vid_b = textureSample(video_tex, clamp_sampler, uv_b).b;
    let vid_rgb = vec3<f32>(vid_r, vid_g, vid_b);

    // Holographic projection colorization: preserve facial contrast while shifting cleanly into
    // `Angel_Echo_INST.Hue` (`[1.5, 1.8, 3.0]` cyan-blue) + subtle chromatic edge separation.
    let luma = dot(vid_rgb, vec3<f32>(0.299, 0.587, 0.114));
    let desat_portrait = mix(vec3<f32>(luma), vid_rgb, 0.34);
    let hue_norm = u.hue.rgb * 0.42;
    let portrait_lit = desat_portrait * hue_norm;

    // 4. Fine horizontal ECHO scanlines + slow vertical refresh wave (`ScanLinesAmount`) +
    // BL2 halftone dot-matrix projection grid (observed in live `ref_angel_live.png`, host
    // dot-grid density/contrast UNVERIFIED against compiled D3D9 shader bytecode).
    let scan_phase = uv.y * 190.0 + t * 14.0;
    let scan_wave = 0.5 + 0.5 * sin(scan_phase);
    let scan_bar_d = fract(uv.y - t * 0.28) - 0.5;
    let scan_bar = exp(-(scan_bar_d * scan_bar_d) * 48.0);
    let scan_mod = 1.0 - scan_amt * 0.55 * (1.0 - scan_wave) + scan_amt * 0.45 * scan_bar;

    let dot_cell = fract(base_uv * vec2<f32>(64.0, 48.0)) - vec2<f32>(0.5, 0.5);
    let dot_r = length(dot_cell);
    let dot_disc = 1.0 - smoothstep(0.26, 0.46, dot_r);
    let dot_rgb_mod = mix(0.68, 1.24, dot_disc);
    let dot_alpha_mod = mix(0.76, 1.0, dot_disc);

    // 5. Electric static speckles + ethereal outer cyan plasma glow (`StaticAmount`).
    let electric_static = (s1.b * 0.60 + s2.b * 0.40) * static_amt;
    let ethereal_cloud = (s1.g * s2.g) * (0.45 + 0.55 * static_amt);
    let halo_ring = clamp(outer_mask - inner_mask * 0.55, 0.0, 1.0);

    var rgb = portrait_lit * scan_mod * dot_rgb_mod;
    rgb += u.hue.rgb * (0.18 * electric_static + 0.24 * ethereal_cloud * halo_ring + 0.10 * scan_bar * outer_mask);
    // Crisp cyan-white holographic highlight edge along chromatic fringe delta.
    let chroma_delta = abs(vid_r - vid_b);
    rgb += vec3<f32>(0.18, 0.55, 0.85) * chroma_delta * 0.35 * inner_mask;

    // Soft HDR tone compression to prevent clipping bright cyan highlights into flat white.
    rgb = (rgb / (rgb + vec3<f32>(0.68))) * 1.32;
    rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0));

    // 6. Translucent vignette alpha composition (zero rectangular border!).
    let mask_alpha = clamp(max(inner_mask * 0.90, outer_mask * 0.52), 0.0, 1.0);
    let static_alpha_mod = 0.90 + 0.10 * (s1.b * 0.5 + s2.g * 0.5);
    let alpha = clamp(mask_alpha * static_alpha_mod * dot_alpha_mod * u.view_time.z * u.hue.w, 0.0, 0.94);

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

fn pack_uniforms(vecs: [[f32; 4]; 4]) -> [u8; 64] {
    let mut out = [0u8; 64];
    let mut off = 0usize;
    for v in vecs {
        for c in v {
            out[off..off + 4].copy_from_slice(&c.to_le_bytes());
            off += 4;
        }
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

/// Procedural radial oval fallback mask matching the channel layout of `Echo_Masks` (`R` = inner
/// oval portrait mask, `G` = broader soft halo, `B` = 0) when cooked assets are not yet bound
/// (**UNVERIFIED** stand-in).
fn build_procedural_mask_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        let ny = ((y as f64 + 0.5) / height as f64) * 2.0 - 1.0;
        for x in 0..width {
            let nx = ((x as f64 + 0.5) / width as f64) * 2.0 - 1.0;
            // Slightly horizontally elongated ellipse matching `Echo_Masks`.
            let d_inner = sqrt_f64((nx / 0.78) * (nx / 0.78) + (ny / 0.62) * (ny / 0.62));
            let d_outer = sqrt_f64((nx / 0.94) * (nx / 0.94) + (ny / 0.84) * (ny / 0.84));
            let r = (1.0 - d_inner).clamp(0.0, 1.0);
            let g = (1.0 - d_outer).clamp(0.0, 1.0);
            let r_smooth = r * r * (3.0 - 2.0 * r);
            let g_smooth = g * g * (3.0 - 2.0 * g);
            let i = ((y * width + x) * 4) as usize;
            out[i] = (r_smooth * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            out[i + 1] = (g_smooth * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
            out[i + 2] = 0;
            out[i + 3] = 255;
        }
    }
    out
}

/// Procedural fallback static texture matching `electric_light`'s channel structure (`R` = wave,
/// `G` = soft cloud, `B` = scanline static) when cooked assets are not yet bound (**UNVERIFIED**).
fn build_procedural_static_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        let v = (y as f64 + 0.5) / height as f64;
        for x in 0..width {
            let u = (x as f64 + 0.5) / width as f64;
            let wave = (u * 255.0).clamp(0.0, 255.0) as u8;
            let cloud = ((0.5 + 0.5 * sin_f64(u * 12.566 + v * 6.283)) * 210.0)
                .clamp(0.0, 255.0) as u8;
            let scan = (((x.wrapping_mul(37) ^ y.wrapping_mul(91)) & 0xFF) as u8)
                .saturating_add(48);
            let i = ((y * width + x) * 4) as usize;
            out[i] = wave;
            out[i + 1] = cloud;
            out[i + 2] = scan;
            out[i + 3] = 255;
        }
    }
    out
}

/// Procedural neutral silver-cyan portrait fallback when neither a live video frame nor cooked
/// `Tex_StaticAngelMonitor` has been uploaded (**UNVERIFIED** stand-in).
fn build_procedural_portrait_rgba(width: u32, height: u32) -> Vec<u8> {
    let mut out = vec![0u8; (width * height * 4) as usize];
    for y in 0..height {
        let ny = ((y as f64 + 0.5) / height as f64) * 2.0 - 1.0;
        for x in 0..width {
            let nx = ((x as f64 + 0.5) / width as f64) * 2.0 - 1.0;
            let radial = (1.0 - sqrt_f64(nx * nx + ny * ny) * 0.65).clamp(0.25, 1.0);
            let i = ((y * width + x) * 4) as usize;
            out[i] = (145.0 * radial).clamp(0.0, 255.0) as u8;
            out[i + 1] = (195.0 * radial).clamp(0.0, 255.0) as u8;
            out[i + 2] = (235.0 * radial).clamp(0.0, 255.0) as u8;
            out[i + 3] = 255;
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
    _mask_tex: wgpu::Texture,
    mask_view: wgpu::TextureView,
    _static_tex: wgpu::Texture,
    static_view: wgpu::TextureView,
    has_cooked_monitor_fallback: bool,
}

impl AngelVogPass {
    /// Creates the `AngelVogPass` pipeline and uploads cooked `Echo_Masks`, `electric_light`, and
    /// `Tex_StaticAngelMonitor` textures when `assets` is provided (falling back cleanly to
    /// procedural stand-ins when `assets` is `None`).
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        target_format: wgpu::TextureFormat,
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

        let (fallback_video_tex, fallback_video_view, has_cooked_monitor_fallback) =
            if let Some(mon) = assets.and_then(|a| a.static_angel_monitor.as_ref()) {
                let (t, v) = upload_decoded_tex(
                    device,
                    queue,
                    "ow-host angel vog static monitor",
                    mon,
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                );
                (t, v, true)
            } else {
                let rgba = build_procedural_portrait_rgba(32, 32);
                let (t, v) = upload_rgba_texture(
                    device,
                    queue,
                    "ow-host angel vog fallback portrait",
                    32,
                    32,
                    &rgba,
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                );
                (t, v, false)
            };

        let (mask_tex, mask_view) = if let Some(a) = assets {
            upload_decoded_tex(
                device,
                queue,
                "ow-host angel vog echo masks",
                &a.echo_masks,
                wgpu::TextureFormat::Rgba8Unorm,
            )
        } else {
            let rgba = build_procedural_mask_rgba(64, 64);
            upload_rgba_texture(
                device,
                queue,
                "ow-host angel vog fallback mask",
                64,
                64,
                &rgba,
                wgpu::TextureFormat::Rgba8Unorm,
            )
        };

        let (static_tex, static_view) = if let Some(a) = assets {
            upload_decoded_tex(
                device,
                queue,
                "ow-host angel vog electric light",
                &a.electric_light,
                wgpu::TextureFormat::Rgba8Unorm,
            )
        } else {
            let rgba = build_procedural_static_rgba(64, 64);
            upload_rgba_texture(
                device,
                queue,
                "ow-host angel vog fallback static",
                64,
                64,
                &rgba,
                wgpu::TextureFormat::Rgba8Unorm,
            )
        };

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
            _mask_tex: mask_tex,
            mask_view,
            _static_tex: static_tex,
            static_view,
            has_cooked_monitor_fallback,
        }
    }

    /// Uploads (or replaces) cooked `Echo_Masks`, `electric_light`, and optional
    /// `Tex_StaticAngelMonitor` textures on an existing pass.
    pub fn upload_cooked_assets(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        assets: &VogEchoAssets,
    ) {
        let (mask_tex, mask_view) = upload_decoded_tex(
            device,
            queue,
            "ow-host angel vog echo masks",
            &assets.echo_masks,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        self._mask_tex = mask_tex;
        self.mask_view = mask_view;

        let (static_tex, static_view) = upload_decoded_tex(
            device,
            queue,
            "ow-host angel vog electric light",
            &assets.electric_light,
            wgpu::TextureFormat::Rgba8Unorm,
        );
        self._static_tex = static_tex;
        self.static_view = static_view;

        if let Some(mon) = assets.static_angel_monitor.as_ref() {
            let (tex, view) = upload_decoded_tex(
                device,
                queue,
                "ow-host angel vog static monitor",
                mon,
                wgpu::TextureFormat::Rgba8UnormSrgb,
            );
            self._fallback_video_tex = tex;
            self.fallback_video_view = view;
            self.has_cooked_monitor_fallback = true;
        }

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
                    return;
                }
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
            }
            None => {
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
                if state.has_live_video_frame() { 1.0 } else { 0.0 },
            ],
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
}
