//! Owner: lane UX-ANIMATED-LOADING-SCREEN / WC-6 / W6-1.
//! Instant-opening live animated Borderlands 2 loading screen with real BL2 `LT_<Map>_SF.upk` /
//! cooked backdrop texture extraction, runtime `Movies/<MapName>.txt` + `Loading_Generic.txt` +
//! `Subtitles.int` tip resolution, aspect-preserving full-bleed backdrop framing, authentic
//! bottom-left zone title & loading bar + bottom-right rotating Vault-symbol / weapon-card tip
//! frame, smooth progress progression, and an instant-bypass fast path (`< 150 ms`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Verification Status (`AGENTS.md` rules 1 & 7):**
//! - **Observed read-only from installed Borderlands 2 files:**
//!   - `WillowGame/Movies/<MapName>.txt` & `Loading_Generic.txt`: line 1 holds a format integer
//!     (`1`), followed by `<start_sec>,<end_sec>,<Key>` cue lines (`0,0,TIP_1`, `0,0,TIP_8`, ...),
//!     whose `TIP_*` keys resolve inside `[Subtitles]` of `WillowGame/Localization/INT/Subtitles.int`.
//!   - `WillowGame/CookedPCConsole/LT_<MapName>_SF.upk` & `LT_Generic_SF.upk` (and DLC `LT_*_SF.upk`):
//!     each holds an inline `NeverStream` `Texture2D` (`LT_<MapName>.Texture`, `2048x1024`, `PF_DXT1`,
//!     `TEXTUREGROUP_UI`) authored for `16:9` full-screen display.
//! - **UNVERIFIED in the running game:** the procedural WGSL digistruct tunnel fallback, host
//!   colour palette, comic-bordered bottom-left zone bar + bottom-right weapon-card tip frame,
//!   animated Vault-symbol geometric spinner, `< 150 ms` instant-bypass threshold, `.int` tip
//!   extraction heuristics, and own-words fallback hints are host-authored stand-ins until
//!   confirmed against a live `Borderlands2.exe` session. Zero verbatim game tips or payloads are
//!   embedded in this file (`AGENTS.md` rule 1).

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ow_assets::localization::{
    GameTextCatalog, IntFile, find_localization_int_dir, strip_bl2_text_markup, unquote_int_value,
};
use ow_assets::texture::read_texture;
use ow_core::install;
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;

use crate::overlay::{Overlay, OverlayRenderer, Rect};

/// Maximum animation step accepted per frame (seconds) so a window drag or stall does not leap the
/// warp tunnel or Vault spinner phase abruptly.
const MAX_ANIM_DT_SEC: f32 = 0.25;

/// Wrap period for shader `time_sec` (seconds) so floating-point precision stays crisp even across
/// very long loads.
const SHADER_TIME_WRAP_SEC: f32 = 3600.0;

/// Bytes of `LoadingUniforms` (`3 x vec4<f32>` = 48 bytes).
const UNIFORMS_BYTES: u64 = 48;

/// Default Borderlands 2 loading screen artwork aspect ratio (`16:9`; observed from
/// `LT_*_SF.upk` `2048x1024` Scaleform textures whose Vault emblem is circular at `16:9`).
pub const LOADING_ART_ASPECT_16_9: f32 = 16.0 / 9.0;

/// Instant-bypass load time ceiling in milliseconds (**UNVERIFIED** host UX fast path): when the
/// background loader finishes strictly faster than `150 ms` (e.g. warm OS disk cache), the host
/// can transition straight to playable gameplay with zero forced loading-screen hold or fade delay.
pub const INSTANT_LOAD_BYPASS_THRESHOLD_MS: u64 = 150;

/// Safety cap per `.int` localization file read (4 MiB).
const MAX_INT_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Safety cap per `Movies/<MapName>.txt` / `Loading_Generic.txt` file read (512 KiB).
const MAX_MOVIE_TXT_BYTES: u64 = 512 * 1024;
/// Safety cap on lines scanned in a single loading movie `.txt` script.
const MAX_MOVIE_TXT_LINES: usize = 2048;
/// Standard tagged-property byte offset on cooked UE3 `Texture2D` exports.
const COOKED_PROPERTY_OFFSET: usize = 4;
/// Safety cap on exports inspected when scanning a non-`LT_*` package for a loading backdrop.
const MAX_BACKDROP_SCAN_EXPORTS: usize = 65_536;
/// Maximum decoded loading backdrop texture dimension (width or height).
const MAX_BACKDROP_DIM: u32 = 8192;
/// Safety cap on `.int` files scanned inside a localization folder.
const MAX_INT_FILES_SCANNED: usize = 32;
/// Safety cap on localized loading tips retained in one [`LoadingTipCarousel`].
const MAX_LOCALIZED_TIPS: usize = 256;
/// Maximum character length accepted for an extracted loading tip string.
const MAX_TIP_CHARS: usize = 240;
/// Minimum character length accepted for an extracted loading tip string.
const MIN_TIP_CHARS: usize = 8;

/// Pre-allocated HUD rect scratch capacity on [`LoadingScreenRenderer`] so live frames perform
/// zero per-frame heap allocations (**UNVERIFIED** host tuning).
const HUD_SCRATCH_CAPACITY: usize = 6144;

/// Comic ink border & typography colors (**UNVERIFIED** host visual palette).
const HUD_COMIC_INK: [u8; 4] = [4, 6, 10, 248];
const HUD_PANEL_BG: [u8; 4] = [7, 14, 25, 236];
const HUD_PANEL_INNER: [u8; 4] = [11, 22, 38, 206];
const HUD_TIP_BG: [u8; 4] = [6, 12, 22, 232];
const HUD_BORDER_CYAN: [u8; 4] = [56, 212, 250, 244];
const HUD_BORDER_DIM: [u8; 4] = [28, 108, 156, 214];
const HUD_ACCENT_GOLD: [u8; 4] = [250, 198, 44, 255];
const HUD_TEXT_TITLE: [u8; 4] = [248, 251, 255, 255];
const HUD_TEXT_SUBTITLE: [u8; 4] = [126, 218, 252, 255];
const HUD_TEXT_STAGE: [u8; 4] = [218, 236, 250, 255];
const HUD_TEXT_TIP: [u8; 4] = [238, 245, 252, 255];
const HUD_TEXT_OUTLINE: [u8; 4] = [4, 7, 13, 246];
const HUD_TEXT_SHADOW: [u8; 4] = [3, 6, 12, 212];
const HUD_BADGE_TEXT: [u8; 4] = [10, 14, 20, 255];
const HUD_BAR_TRACK: [u8; 4] = [10, 20, 34, 244];
const HUD_BAR_TICK: [u8; 4] = [4, 8, 14, 150];
const HUD_BAR_FILL_START: [u8; 4] = [34, 176, 244, 255];
const HUD_BAR_FILL_HIGHLIGHT: [u8; 4] = [118, 228, 255, 145];
const HUD_BAR_FILL_TIP: [u8; 4] = [184, 246, 255, 255];
const HUD_BAR_SHIMMER: [u8; 4] = [234, 252, 255, 175];
const HUD_SPINNER_DISK: [u8; 4] = [6, 11, 20, 236];
const HUD_SPINNER_RING_DIM: [u8; 4] = [34, 118, 168, 215];
const HUD_SPINNER_ARC_BRIGHT: [u8; 4] = [132, 238, 255, 255];

/// Self-contained WGSL shader rendering either an aspect-preserving full-bleed map art backdrop
/// (when uploaded via [`LoadingScreenRenderer::set_backdrop_texture`]) or an animated Borderlands
/// 2-inspired blue/cyan digistruct warp tunnel (**UNVERIFIED** host visual stand-in).
const DIGISTRUCT_TUNNEL_SHADER: &str = r#"
struct LoadingUniforms {
    // x = anim_time_sec, y = progress (0..1), z = width_px, w = height_px
    time_progress_size: vec4<f32>,
    // x = srgb_target (1.0 if sRGB surface else 0.0), y = aspect (w/h), z = has_backdrop_tex (0/1), w = 0.0
    flags: vec4<f32>,
    // xy = uv_min, zw = uv_max (aspect-preserving full-bleed cover crop)
    backdrop_uv: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: LoadingUniforms;
@group(0) @binding(1) var backdrop_tex: texture_2d<f32>;
@group(0) @binding(2) var backdrop_sampler: sampler;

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
    let t = u.time_progress_size.x;
    let progress = clamp(u.time_progress_size.y, 0.0, 1.0);
    let aspect = max(u.flags.y, 0.1);

    // Always sample backdrop in uniform control flow using aspect-preserving cover UV crop.
    let art_uv = mix(u.backdrop_uv.xy, u.backdrop_uv.zw, in.uv);
    let art_sample = textureSample(backdrop_tex, backdrop_sampler, art_uv);

    // Slight upward tunnel center offset so the bottom HUD band frames the vortex cleanly.
    let p = vec2<f32>((in.uv.x * 2.0 - 1.0) * aspect, (in.uv.y * 2.0 - 0.84));
    let r = length(p);
    let safe_r = max(r, 0.0005);
    let raw_angle = select(atan2(p.y, p.x), 0.0, r < 0.0005);

    // Cylindrical tunnel projection rushing toward the camera.
    let depth = 1.0 / (safe_r + 0.085);
    let twist = raw_angle + 0.18 * sin(t * 0.55) + 0.075 * depth;
    let flow = depth * 1.45 - t * 2.45;

    // Concentric radial digistruct warp rings.
    let ring_wave = 0.5 + 0.5 * cos(flow * 3.8);
    let rings = pow(max(ring_wave, 0.0001), 7.0);
    let fine_ring_wave = 0.5 + 0.5 * cos(flow * 11.4 + 0.7);
    let fine_rings = pow(max(fine_ring_wave, 0.0001), 10.0);

    // Longitudinal angular digital grid lines and scrolling data ribs.
    let rib_wave = 0.5 + 0.5 * cos(twist * 14.0);
    let ribs = pow(max(rib_wave, 0.0001), 12.0);
    let sub_rib_wave = 0.5 + 0.5 * cos(twist * 28.0 - depth * 0.35);
    let sub_ribs = pow(max(sub_rib_wave, 0.0001), 18.0);

    // Flowing digital energy packets along tunnel lanes.
    let lane_id = floor((twist / 6.2831853 + 0.5) * 14.0);
    let lane_phase = sin(lane_id * 12.9898 + 4.1414) * 43758.5453;
    let lane_seed = fract(lane_phase);
    let packet_wave = 0.5 + 0.5 * sin(depth * 2.2 - t * (3.6 + lane_seed * 2.4) + lane_seed * 6.2831853);
    let packets = pow(max(packet_wave, 0.0001), 14.0) * (0.35 + 0.65 * ribs);

    // Depth attenuation: fade distant high-frequency aliasing in the core and intensify mid-wall glow.
    let wall_fade = smoothstep(0.04, 0.42, safe_r);
    let energy_boost = 0.88 + 0.24 * progress;

    // Core digistruct glow at the vanishing point.
    let core_pulse = 0.90 + 0.10 * sin(t * 3.2);
    let core = exp(-safe_r * 3.6) * core_pulse;
    let inner_halo = exp(-safe_r * 1.45) * 0.42;

    // Electric Borderlands blue/cyan digistruct palette (linear RGB).
    let deep_navy = vec3<f32>(0.006, 0.022, 0.072);
    let cobalt = vec3<f32>(0.015, 0.145, 0.460);
    let electric_cyan = vec3<f32>(0.055, 0.660, 0.980);
    let bright_core = vec3<f32>(0.680, 0.950, 1.000);
    let gold_spark = vec3<f32>(0.980, 0.720, 0.120);

    var tunnel = mix(deep_navy, cobalt, clamp(inner_halo + 0.22 * wall_fade, 0.0, 1.0));
    tunnel += cobalt * (0.48 * rings + 0.30 * ribs) * wall_fade;
    tunnel += electric_cyan * (0.72 * rings + 0.28 * fine_rings + 0.44 * ribs + 0.22 * sub_ribs) * wall_fade * energy_boost;
    tunnel += bright_core * (0.85 * packets * wall_fade + 0.95 * core);
    tunnel += gold_spark * (0.14 * packets * smoothstep(0.35, 1.0, progress) * wall_fade);

    // Subtle CRT/ECHO horizontal scanline texture.
    let scan = 0.97 + 0.03 * sin(in.uv.y * u.time_progress_size.w * 1.5707963);
    tunnel *= scan;

    // Soft outer vignette + darker lower-left/bottom shelf for crisp HUD legibility.
    let radial_vig = 1.0 - smoothstep(0.65, 1.85, r) * 0.56;
    let bottom_band_shade = 1.0 - smoothstep(0.58, 0.96, in.uv.y) * 0.58;
    tunnel *= radial_vig * bottom_band_shade;

    // Soft tone compression to keep bright core highlights smooth.
    tunnel = tunnel / (tunnel + vec3<f32>(0.72, 0.72, 0.72)) * 1.38;
    tunnel = clamp(tunnel, vec3<f32>(0.0), vec3<f32>(1.0));

    // When a map backdrop texture is bound, frame it full-bleed with a subtle lower contrast scrim
    // so bold comic typography stays sharp without dimming authentic `LT_*_SF.upk` map artwork.
    let art_vig = 1.0 - smoothstep(0.65, 1.55, length(in.uv * 2.0 - 1.0)) * 0.18;
    let art_scrim = 1.0 - smoothstep(0.64, 0.98, in.uv.y) * 0.28;
    let art_color = clamp(art_sample.rgb * art_vig * art_scrim, vec3<f32>(0.0), vec3<f32>(1.0));

    var color = mix(tunnel, art_color, clamp(u.flags.z, 0.0, 1.0));

    // Convert linear -> sRGB only on non-sRGB swapchains (sRGB swapchains encode automatically).
    if (u.flags.x < 0.5) {
        let inv_gamma = vec3<f32>(1.0 / 2.2);
        color = pow(max(color, vec3<f32>(0.000001)), inv_gamma);
    }

    return vec4<f32>(color, 1.0);
}
"#;

/// Returns `true` when the background map loader has finished inside the instant-bypass window
/// (`elapsed_ms < 150`, e.g. warm disk cache), letting the host transition straight to playable
/// gameplay with zero forced loading-screen hold or delay (**UNVERIFIED** host UX fast path).
pub const fn should_bypass_for_instant_load(elapsed_ms: u64, is_ready: bool) -> bool {
    is_ready && elapsed_ms < INSTANT_LOAD_BYPASS_THRESHOLD_MS
}

/// [`Duration`] convenience wrapper around [`should_bypass_for_instant_load`] (**UNVERIFIED**).
pub fn should_bypass_for_instant_load_duration(elapsed: Duration, is_ready: bool) -> bool {
    is_ready && elapsed < Duration::from_millis(INSTANT_LOAD_BYPASS_THRESHOLD_MS)
}

/// Named asynchronous map-loading phases with concise host phase captions and default progress
/// fractions (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LoadingPhase {
    Initializing,
    LoadingPackage,
    StreamingSublevels,
    BuildingWorld,
    PrewarmingShaders,
    UploadingGpu,
    Ready,
}

impl LoadingPhase {
    /// Human-readable phase caption displayed above the loading progress bar.
    pub const fn caption(self) -> &'static str {
        match self {
            Self::Initializing => "Initializing...",
            Self::LoadingPackage => "Loading package...",
            Self::StreamingSublevels => "Streaming sublevels...",
            Self::BuildingWorld => "Building world...",
            Self::PrewarmingShaders => "Prewarming shaders...",
            Self::UploadingGpu => "Uploading scene to GPU...",
            Self::Ready => "Ready",
        }
    }

    /// Suggested monotonic progress fraction (`0.0..=1.0`) associated with this phase.
    pub const fn default_fraction(self) -> f32 {
        match self {
            Self::Initializing => 0.02,
            Self::LoadingPackage => 0.20,
            Self::StreamingSublevels => 0.45,
            Self::BuildingWorld => 0.68,
            Self::PrewarmingShaders => 0.85,
            Self::UploadingGpu => 0.95,
            Self::Ready => 1.0,
        }
    }
}

/// Aspect-preserving full-bleed ("cover") backdrop destination rect and source UV crop bounds
/// (**UNVERIFIED** host layout calibration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropFraming {
    /// Destination screen rect in pixels (`[x0, y0, x1, y1]`), strictly inside `(0..vp_w, 0..vp_h)`.
    pub rect_px: [f32; 4],
    /// Normalized source texture UV crop (`[u0, v0, u1, v1]`), strictly clamped to `[0.0, 1.0]`.
    pub uv_rect: [f32; 4],
    /// Safe positive viewport aspect ratio (`vp_w / vp_h`).
    pub viewport_aspect: f32,
}

/// Computes aspect-preserving full-bleed ("cover") source UV crop bounds `[u0, v0, u1, v1]`
/// strictly clamped inside `[0.0, 1.0]` for `viewport` and `art_aspect` (`width / height`).
///
/// Guarantees zero stretching on `16:9`, `4:3`, `21:9` ultrawide, and arbitrary window sizes
/// (**UNVERIFIED** host framing). Non-finite/non-positive `art_aspect` defaults to `16:9`.
pub fn compute_backdrop_uv_rect(viewport: (u32, u32), art_aspect: f32) -> [f32; 4] {
    let (vp_w, vp_h) = viewport;
    if vp_w == 0 || vp_h == 0 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let vp_aspect = (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0);
    let src_aspect = if art_aspect.is_finite() && art_aspect > 0.01 {
        art_aspect.clamp(0.1, 10.0)
    } else {
        LOADING_ART_ASPECT_16_9
    };

    if (vp_aspect - src_aspect).abs() <= 1.0e-4 {
        return [0.0, 0.0, 1.0, 1.0];
    }

    if vp_aspect < src_aspect {
        // Viewport is narrower/taller than source art (e.g. 4:3 vs 16:9): fit full height, crop U symmetrically.
        let visible_u = (vp_aspect / src_aspect).clamp(0.01, 1.0);
        let pad_u = ((1.0 - visible_u) * 0.5).clamp(0.0, 0.495);
        [pad_u, 0.0, (1.0 - pad_u).clamp(pad_u + 0.005, 1.0), 1.0]
    } else {
        // Viewport is wider than source art (e.g. 21:9 ultrawide vs 16:9): fit full width, crop V symmetrically.
        let visible_v = (src_aspect / vp_aspect).clamp(0.01, 1.0);
        let pad_v = ((1.0 - visible_v) * 0.5).clamp(0.0, 0.495);
        [0.0, pad_v, 1.0, (1.0 - pad_v).clamp(pad_v + 0.005, 1.0)]
    }
}

/// Computes full-bleed aspect-preserving [`BackdropFraming`] for `viewport` and `art_size` pixels
/// (`None` for zero-sized viewports; non-positive `art_size` falls back to `16:9`; **UNVERIFIED**).
pub fn compute_backdrop_framing(
    viewport: (u32, u32),
    art_size: (u32, u32),
) -> Option<BackdropFraming> {
    let (vp_w, vp_h) = viewport;
    if vp_w == 0 || vp_h == 0 {
        return None;
    }
    let art_aspect = if art_size.0 > 0 && art_size.1 > 0 {
        art_size.0 as f32 / art_size.1 as f32
    } else {
        LOADING_ART_ASPECT_16_9
    };
    let uv_rect = compute_backdrop_uv_rect(viewport, art_aspect);
    Some(BackdropFraming {
        rect_px: [0.0, 0.0, vp_w as f32, vp_h as f32],
        uv_rect,
        viewport_aspect: (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0),
    })
}

/// Smoothly advances a displayed progress fraction toward `target` over `dt_sec` while clamping
/// non-finite/out-of-range values cleanly to `0.0..=1.0` (**UNVERIFIED** host UI easing).
pub fn smooth_progress_step(current: f32, target: f32, dt_sec: f32) -> f32 {
    let tgt = clamp_unit_fraction(target);
    let cur = clamp_unit_fraction(current);
    if tgt < cur {
        // Explicit reset or lower stage: follow immediately so the bar never stalls above target.
        return tgt;
    }
    if (tgt - cur) <= 0.0015 {
        return tgt;
    }
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return cur;
    }
    let dt = dt_sec.min(MAX_ANIM_DT_SEC);
    let blend = (dt * 6.0).clamp(0.0, 1.0);
    let next = cur + (tgt - cur) * blend;
    if (tgt - next) <= 0.0015 {
        tgt
    } else {
        next.clamp(0.0, 1.0)
    }
}

/// Deterministic rotating loading-tip carousel supporting dynamic extraction from cooked `.int`
/// localization files with clean fallback to short original own-words host hints (**UNVERIFIED**;
/// zero verbatim game tips embedded per `AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingTipCarousel {
    tips: Vec<String>,
    rotate_every_sec: f32,
    start_index: usize,
}

impl Default for LoadingTipCarousel {
    fn default() -> Self {
        Self {
            tips: vec![DEFAULT_LOADING_TIP.to_string()],
            rotate_every_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
            start_index: 0,
        }
    }
}

impl LoadingTipCarousel {
    /// Builds a deterministic starting tip offset from `map_key` and `load_seq` using FNV-1a.
    pub fn deterministic_load_seed(map_key: &str, load_seq: u64) -> usize {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        for b in map_key.trim().as_bytes() {
            hash ^= u64::from(b.to_ascii_lowercase());
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        for b in load_seq.to_le_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        (hash as usize) ^ ((hash >> 32) as usize)
    }

    /// Constructs a carousel from owned tip strings, filtering empty lines and falling back safely
    /// to [`DEFAULT_LOADING_TIP`] when empty.
    pub fn from_owned_tips(tips: Vec<String>) -> Self {
        let mut dedup = BTreeSet::new();
        let mut clean = Vec::new();
        for raw in tips {
            let norm = normalize_tip_whitespace(&raw);
            if norm.is_empty() {
                continue;
            }
            let key = norm.to_ascii_lowercase();
            if dedup.insert(key) {
                clean.push(norm);
                if clean.len() >= MAX_LOCALIZED_TIPS {
                    break;
                }
            }
        }
        if clean.is_empty() {
            clean.push(DEFAULT_LOADING_TIP.to_string());
        }
        Self {
            tips: clean,
            rotate_every_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
            start_index: 0,
        }
    }

    /// Constructs a carousel from a [`MapLoadingCard`]'s own-words fallback hints.
    pub fn from_map_card(card: &MapLoadingCard) -> Self {
        let tips = if card.tips.is_empty() {
            vec![DEFAULT_LOADING_TIP.to_string()]
        } else {
            card.tips.iter().map(|&s| s.to_string()).collect()
        };
        let seed = Self::deterministic_load_seed(&card.package_stem, 0);
        Self {
            tips,
            rotate_every_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
            start_index: seed,
        }
    }

    /// Extracts rotating loading tips from an already-parsed UE3 [`IntFile`], falling back to
    /// [`DEFAULT_LOADING_TIP`] if no hint/tip sections are present (**UNVERIFIED**).
    pub fn from_int_file(int_file: &IntFile) -> Self {
        let extracted = extract_tips_from_int_file(int_file);
        Self::from_owned_tips(extracted)
    }

    /// Extracts rotating loading tips from raw `.int` text, falling back cleanly when empty.
    pub fn from_int_str(text: &str) -> Self {
        let int_file = IntFile::parse_str(text);
        Self::from_int_file(&int_file)
    }

    /// Reads rotating loading tips from a cooked `.int` file or localization directory / install
    /// root, falling back cleanly when unavailable (**UNVERIFIED**).
    pub fn from_int_path(path: &Path) -> Self {
        let extracted = load_localized_tips_from_path(path);
        Self::from_owned_tips(extracted)
    }

    /// Builds a map loading tip carousel preferring dynamic cooked `.int` tips from
    /// `root_or_int_path` (when provided and non-empty), then falling back cleanly to short
    /// original own-words host hints for `map_name` (`catalog` accepted for optional future map
    /// text integration without embedding any game payload; **UNVERIFIED**).
    pub fn from_catalog_or_int(
        map_name: &str,
        _catalog: Option<&GameTextCatalog>,
        root_or_int_path: Option<&Path>,
    ) -> Self {
        let card = MapLoadingCard::for_map(map_name);
        let seed = Self::deterministic_load_seed(&card.package_stem, 0);
        if let Some(path) = root_or_int_path {
            let localized = load_localized_tips_from_path(path);
            if !localized.is_empty() {
                return Self::from_owned_tips(localized).with_start_index(seed);
            }
        }
        Self::from_map_card(&card).with_start_index(seed)
    }

    /// Builds a rotating tip carousel from a parsed [`LoadingMovieScript`] (`<MapName>.txt` or
    /// `Loading_Generic.txt`) resolved against an optional `Subtitles.int` [`IntFile`], falling
    /// back cleanly to [`DEFAULT_LOADING_TIP`] when empty (**UNVERIFIED**).
    pub fn from_movie_script_and_int(
        script: &LoadingMovieScript,
        subtitles_int: Option<&IntFile>,
    ) -> Self {
        let mut combined = Vec::new();
        if let Some(int_file) = subtitles_int {
            combined.extend(resolve_tip_keys_from_int_file(&script.tip_keys, int_file));
        }
        combined.extend(script.inline_tips.iter().cloned());
        Self::from_owned_tips(combined)
    }

    /// Builds a map-matched Borderlands 2 tip carousel dynamically from an install root using
    /// `WillowGame/Movies/<MapName>.txt` -> `Loading_Generic.txt` resolved via
    /// `WillowGame/Localization/INT/Subtitles.int`, falling back to general `.int` tips and then
    /// own-words host hints (**UNVERIFIED**; zero verbatim game tips embedded).
    pub fn from_bl2_install(install_root: &Path, map_name: &str) -> Self {
        let assets = load_bl2_loading_metadata(install_root, map_name);
        let seed = Self::deterministic_load_seed(&assets.map_stem, 0);
        Self::from_owned_tips(assets.tips).with_start_index(seed)
    }

    /// Sets an explicit starting tip index for deterministic rotation.
    pub fn with_start_index(mut self, start_index: usize) -> Self {
        self.start_index = start_index;
        self
    }

    /// Seeds the starting tip index deterministically from `(map_key, load_seq)`.
    pub fn with_load_seed(mut self, map_key: &str, load_seq: u64) -> Self {
        self.start_index = Self::deterministic_load_seed(map_key, load_seq);
        self
    }

    /// Configures the tip rotation interval in seconds (clamped to `>= 0.5 s`, defaulting to `6.0 s`
    /// for non-finite or too-small intervals).
    pub fn with_rotate_every_sec(mut self, rotate_every_sec: f32) -> Self {
        self.rotate_every_sec = sanitize_tip_period(rotate_every_sec);
        self
    }

    /// Returns all tips held by this carousel.
    pub fn tips(&self) -> &[String] {
        &self.tips
    }

    /// Number of tips in this carousel.
    pub fn len(&self) -> usize {
        self.tips.len()
    }

    /// Returns `true` if no tips are stored.
    pub fn is_empty(&self) -> bool {
        self.tips.is_empty()
    }

    /// Returns the active tip index for `elapsed_sec` (NaN/Inf/negative safe).
    pub fn tip_index_for_elapsed(&self, elapsed_sec: f32) -> usize {
        if self.tips.is_empty() {
            return 0;
        }
        let slot = elapsed_tip_slot(elapsed_sec, self.rotate_every_sec);
        (self.start_index.wrapping_add(slot)) % self.tips.len()
    }

    /// Returns the active rotating tip for `elapsed_sec` (NaN/Inf/negative safe).
    pub fn tip_for_elapsed(&self, elapsed_sec: f32) -> &str {
        if self.tips.is_empty() {
            DEFAULT_LOADING_TIP
        } else {
            let idx = self.tip_index_for_elapsed(elapsed_sec);
            self.tips[idx].as_str()
        }
    }
}

fn sanitize_tip_period(rotate_every_sec: f32) -> f32 {
    if rotate_every_sec.is_finite() && rotate_every_sec >= 0.5 {
        rotate_every_sec
    } else {
        DEFAULT_LOADING_TIP_ROTATE_SEC
    }
}

fn elapsed_tip_slot(elapsed_sec: f32, rotate_every_sec: f32) -> usize {
    let safe_elapsed = if elapsed_sec.is_finite() && elapsed_sec > 0.0 {
        elapsed_sec.min(86_400.0)
    } else {
        0.0
    };
    let period = sanitize_tip_period(rotate_every_sec);
    (safe_elapsed / period).floor() as usize
}

fn normalize_tip_whitespace(raw: &str) -> String {
    let stripped = strip_bl2_text_markup(raw);
    let mut out = String::with_capacity(stripped.len());
    let mut prev_space = true;
    for ch in stripped.chars() {
        if ch.is_whitespace() || ch.is_control() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn parse_struct_tip_field(raw: &str) -> Option<String> {
    let lower = raw.to_ascii_lowercase();
    for needle in ["hinttext=", "tiptext=", "text=", "hint=", "tip="] {
        let Some(pos) = lower.find(needle) else {
            continue;
        };
        let after = raw[pos + needle.len()..].trim_start();
        if !after.starts_with('"') {
            continue;
        }
        let mut out = String::new();
        let mut chars = after[1..].chars();
        let mut closed = false;
        while let Some(ch) = chars.next() {
            match ch {
                '\\' => match chars.next() {
                    Some('"') => out.push('"'),
                    Some('\'') => out.push('\''),
                    Some('n') | Some('t') => out.push(' '),
                    Some('r') => {}
                    Some('\\') => out.push('\\'),
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => break,
                },
                '"' => {
                    closed = true;
                    break;
                }
                _ => out.push(ch),
            }
        }
        if closed && !out.trim().is_empty() {
            return Some(out);
        }
    }
    None
}

fn parse_bracket_index(key: &str) -> Option<usize> {
    if let Some(open) = key.find('[')
        && let Some(close) = key[open + 1..].find(']')
        && let Ok(idx) = key[open + 1..open + 1 + close].parse::<usize>()
    {
        return Some(idx);
    }
    if let Some(rest) = key.strip_prefix("tip_")
        && let Ok(idx) = rest.parse::<usize>()
    {
        return Some(idx);
    }
    None
}

fn is_tip_section_name(sec_lower: &str) -> bool {
    sec_lower.contains("loadinghint")
        || sec_lower.contains("loadingtip")
        || sec_lower.contains("loadingscreen")
        || sec_lower.contains("loadingmovie")
        || sec_lower == "hints"
        || sec_lower == "tips"
        || sec_lower == "loading"
}

fn is_tip_key_in_section(sec_lower: &str, sec_is_tip: bool, key_lower: &str) -> bool {
    if key_lower.starts_with("loadinghint") || key_lower.starts_with("loadingtip") {
        return true;
    }
    // Observed in real Borderlands 2 `WillowGame/Localization/INT/Subtitles.int`:
    // `[Subtitles]` stores `TIP_1`, `TIP_2`, ..., `TIP_201` referenced by `Movies/<MapName>.txt`.
    if sec_lower == "subtitles"
        && let Some(suffix) = key_lower.strip_prefix("tip_")
        && !suffix.is_empty()
        && suffix.bytes().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    if !sec_is_tip {
        return false;
    }
    key_lower.starts_with("hints[")
        || key_lower.starts_with("tips[")
        || key_lower.starts_with("hint")
        || key_lower.starts_with("tip")
        || key_lower == "text"
        || key_lower == "body"
}

/// Extracts sanitized, deduplicated loading tip strings from a parsed UE3 `.int` localization
/// file (**UNVERIFIED** `.int` section/key heuristics; includes `[Subtitles]` `TIP_<N>` entries
/// observed in `Subtitles.int`).
pub fn extract_tips_from_int_file(int_file: &IntFile) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut tips = Vec::new();
    for (sec_lower, kv) in int_file.sections() {
        let sec_is_tip = is_tip_section_name(sec_lower);
        let mut matched: Vec<(Option<usize>, &str, &str)> = Vec::new();
        for (k, v) in kv {
            if is_tip_key_in_section(sec_lower, sec_is_tip, k) {
                matched.push((parse_bracket_index(k), k.as_str(), v.as_str()));
            }
        }
        matched.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
        for (_, _, raw_val) in matched {
            let trimmed = raw_val.trim();
            let decoded = if trimmed.starts_with('(') && trimmed.ends_with(')') {
                match parse_struct_tip_field(trimmed) {
                    Some(s) => s,
                    None => continue,
                }
            } else {
                unquote_int_value(trimmed)
            };
            let cleaned = normalize_tip_whitespace(&decoded);
            let char_len = cleaned.chars().count();
            if char_len < MIN_TIP_CHARS || char_len > MAX_TIP_CHARS {
                continue;
            }
            if !cleaned.chars().any(char::is_alphabetic) {
                continue;
            }
            if seen.insert(cleaned.to_ascii_lowercase()) {
                tips.push(cleaned);
                if tips.len() >= MAX_LOCALIZED_TIPS {
                    return tips;
                }
            }
        }
    }
    tips
}

/// Extracts sanitized loading tip strings directly from raw `.int` text (**UNVERIFIED**).
pub fn extract_tips_from_int_str(text: &str) -> Vec<String> {
    let int_file = IntFile::parse_str(text);
    extract_tips_from_int_file(&int_file)
}

fn read_int_file_bounded(path: &Path) -> Option<IntFile> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_INT_FILE_BYTES {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(IntFile::parse_bytes(&bytes))
}

fn resolve_int_dir_any_layout(root_or_dir: &Path) -> Option<PathBuf> {
    if let Ok(rd) = fs::read_dir(root_or_dir) {
        let has_direct_int = rd.flatten().any(|e| {
            e.path().is_file()
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".int"))
        });
        if has_direct_int {
            return Some(root_or_dir.to_path_buf());
        }
    }
    if let Some(dir) = find_localization_int_dir(root_or_dir) {
        return Some(dir);
    }
    if let Ok(content) = install::content_root(root_or_dir)
        && content != root_or_dir
        && let Some(dir) = find_localization_int_dir(&content)
    {
        return Some(dir);
    }
    None
}

/// Loads sanitized, deduplicated loading tip strings from either a single `.int` file or a
/// Borderlands 2 install / `CookedPCConsole` / `Localization/INT` directory (**UNVERIFIED**).
pub fn load_localized_tips_from_path(root_or_int_path: &Path) -> Vec<String> {
    if root_or_int_path.is_file() {
        return read_int_file_bounded(root_or_int_path)
            .map(|f| extract_tips_from_int_file(&f))
            .unwrap_or_default();
    }
    if !root_or_int_path.is_dir() {
        return Vec::new();
    }
    let Some(int_dir) = resolve_int_dir_any_layout(root_or_int_path) else {
        return Vec::new();
    };
    let Ok(rd) = fs::read_dir(&int_dir) else {
        return Vec::new();
    };
    let mut candidates: Vec<(u8, String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let lower = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !lower.ends_with(".int") {
            continue;
        }
        let priority = if lower.contains("loading") || lower.contains("hint") || lower.contains("tip")
        {
            0
        } else if lower == "willowgame.int" || lower == "willowui.int" || lower == "willowmenu.int"
        {
            1
        } else if lower == "subtitles.int" {
            2
        } else {
            continue;
        };
        candidates.push((priority, lower, path));
    }
    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut seen = BTreeSet::new();
    let mut tips = Vec::new();
    for (_, _, path) in candidates.into_iter().take(MAX_INT_FILES_SCANNED) {
        let Some(int_file) = read_int_file_bounded(&path) else {
            continue;
        };
        for tip in extract_tips_from_int_file(&int_file) {
            if seen.insert(tip.to_ascii_lowercase()) {
                tips.push(tip);
                if tips.len() >= MAX_LOCALIZED_TIPS {
                    return tips;
                }
            }
        }
    }
    tips
}

/// One timed cue entry (`start_sec,end_sec,Key`) from a Borderlands 2 `WillowGame/Movies/*.txt`
/// subtitle or movie cue script (observed read-only on `Attract.txt`, `VoG_Transition_Movie.txt`,
/// and `Loading_Generic.txt`).
#[derive(Debug, Clone, PartialEq)]
pub struct MovieCueEntry {
    pub start_sec: f32,
    pub end_sec: f32,
    pub key: String,
}

/// Parsed metadata and tip key list from `<BL2>/WillowGame/Movies/<MapName>.txt` or
/// `Loading_Generic.txt` (zero verbatim game tips embedded; `AGENTS.md` rule 1).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LoadingMovieScript {
    /// Leading integer format version header (observed as `1` in Borderlands 2 `.txt` cue scripts).
    pub format_version: Option<u32>,
    /// Optional explicit map display title override if supplied by a `.txt` script (`Title=...`).
    pub map_display_title: Option<String>,
    /// Optional loading movie filename hint if supplied by a `.txt` script (`Movie=...`).
    pub movie_hint: Option<String>,
    /// Optional loading backdrop texture/package hint if supplied (`Texture=...`).
    pub texture_hint: Option<String>,
    /// Ordered, deduplicated localization tip keys (`TIP_1`, `TIP_8`, ...) extracted from `0,0,TIP_*` rows.
    pub tip_keys: Vec<String>,
    /// Direct inline tip strings if a script supplies `Tip=...` or plain text lines.
    pub inline_tips: Vec<String>,
    /// Timed subtitle cues (`end_sec > start_sec`) for non-loading movie scripts such as `Attract.txt`.
    pub timed_cues: Vec<MovieCueEntry>,
    /// Filesystem source path when loaded from disk.
    pub source_path: Option<PathBuf>,
}

/// Dynamically discovered Borderlands 2 loading screen metadata and asset paths for one map
/// (read at runtime from the player's install; zero game payloads shipped).
#[derive(Debug, Clone, PartialEq)]
pub struct Bl2LoadingScreenAssets {
    pub map_stem: String,
    pub map_display_title: String,
    pub subtitle: String,
    pub tips: Vec<String>,
    pub tip_source_path: Option<PathBuf>,
    pub loading_movie_path: Option<PathBuf>,
    pub backdrop_package_path: Option<PathBuf>,
    pub movie_script: Option<LoadingMovieScript>,
}

/// Decoded RGBA8 map loading screen backdrop texture extracted from a cooked Borderlands 2
/// package (`LT_<MapName>_SF.upk`, `LT_Generic_SF.upk`, `<Map>.upk`, `Loader.upk`, or
/// `Startup.upk`) via `ow_assets::texture::read_texture`.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingBackdropTexture {
    pub width: u32,
    pub height: u32,
    /// Intended display aspect ratio (`16:9` for Scaleform `LT_*_SF.upk` `2048x1024` artworks,
    /// otherwise `width / height`).
    pub display_aspect: f32,
    pub rgba: Vec<u8>,
    pub source_package: PathBuf,
    pub export_path: String,
}

fn is_valid_metadata_key(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 32
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_nonneg_finite_f32(raw: &str) -> Option<f32> {
    let val = raw.trim().parse::<f32>().ok()?;
    if val.is_finite() && val >= 0.0 {
        Some(val)
    } else {
        None
    }
}

/// Parses a Borderlands 2 `WillowGame/Movies/<MapName>.txt` or `Loading_Generic.txt` loading
/// script into structured metadata, `TIP_*` keys, inline tips, and timed subtitle cues.
///
/// Observed real-install format:
/// - Line 1: format version integer (`1`)
/// - Subsequent lines: `<start_sec>,<end_sec>,<Key>` (e.g. `0,0,TIP_1` for loading screen tips
///   resolved in `[Subtitles]` of `Subtitles.int`, or `10,15,Wanted` for timed movie cues).
/// Also supports optional `Title=`, `Movie=`, `Texture=`, and `Tip=` metadata lines with strict
/// line count bounds.
pub fn parse_loading_movie_txt(text: &str) -> LoadingMovieScript {
    let mut script = LoadingMovieScript::default();
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    let mut seen_inline: BTreeSet<String> = BTreeSet::new();
    let mut saw_content = false;

    for raw_line in text.lines().take(MAX_MOVIE_TXT_LINES) {
        let line = raw_line.trim().trim_start_matches('\u{feff}').trim();
        if line.is_empty()
            || line.starts_with(';')
            || line.starts_with('#')
            || line.starts_with("//")
        {
            continue;
        }
        if !saw_content {
            saw_content = true;
            if line.bytes().all(|b| b.is_ascii_digit())
                && let Ok(ver) = line.parse::<u32>()
            {
                script.format_version = Some(ver);
                continue;
            }
        }

        // 1. Optional explicit `Key=Value` metadata hints.
        if let Some((k_raw, v_raw)) = line.split_once('=')
            && is_valid_metadata_key(k_raw.trim())
        {
            let k = k_raw.trim().to_ascii_lowercase();
            let v = normalize_tip_whitespace(&unquote_int_value(v_raw.trim()));
            if !v.is_empty() {
                match k.as_str() {
                    "title" | "maptitle" | "displayname" | "zonetitle" => {
                        script.map_display_title = Some(v);
                        continue;
                    }
                    "movie" | "bink" | "loadingmovie" | "video" => {
                        script.movie_hint = Some(v);
                        continue;
                    }
                    "texture" | "backdrop" | "loadingtexture" | "package" => {
                        script.texture_hint = Some(v);
                        continue;
                    }
                    "tip" | "hint" | "loadingtip" | "loadinghint" => {
                        let chars = v.chars().count();
                        if (MIN_TIP_CHARS..=MAX_TIP_CHARS).contains(&chars)
                            && v.chars().any(char::is_alphabetic)
                            && seen_inline.insert(v.to_ascii_lowercase())
                            && script.inline_tips.len() < MAX_LOCALIZED_TIPS
                        {
                            script.inline_tips.push(v);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
        }

        // 2. Observed BL2 cue format: `<start_sec>,<end_sec>,<LocalizationKey>`
        let mut parts = line.splitn(3, ',');
        if let (Some(p0), Some(p1), Some(p2)) = (parts.next(), parts.next(), parts.next())
            && let (Some(start_sec), Some(end_sec)) =
                (parse_nonneg_finite_f32(p0), parse_nonneg_finite_f32(p1))
        {
            let key = p2.trim();
            if !key.is_empty() {
                let is_tip_key = (start_sec == 0.0 && end_sec == 0.0)
                    || key.len() >= 4 && key[..4].eq_ignore_ascii_case("tip_");
                if is_tip_key {
                    let key_lower = key.to_ascii_lowercase();
                    if seen_keys.insert(key_lower) && script.tip_keys.len() < MAX_LOCALIZED_TIPS {
                        script.tip_keys.push(key.to_string());
                    }
                } else {
                    script.timed_cues.push(MovieCueEntry {
                        start_sec,
                        end_sec: end_sec.max(start_sec),
                        key: key.to_string(),
                    });
                }
                continue;
            }
        }

        // 3. Fallback plain-text tip line (only when clearly human prose).
        let cleaned = normalize_tip_whitespace(line);
        let char_len = cleaned.chars().count();
        if (MIN_TIP_CHARS..=MAX_TIP_CHARS).contains(&char_len)
            && cleaned.contains(' ')
            && cleaned.chars().any(char::is_alphabetic)
            && seen_inline.insert(cleaned.to_ascii_lowercase())
            && script.inline_tips.len() < MAX_LOCALIZED_TIPS
        {
            script.inline_tips.push(cleaned);
        }
    }

    script
}

fn read_text_file_bounded(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    Some(ow_assets::localization::decode_int_text(&bytes))
}

/// Resolves `<BL2>/WillowGame/Movies` (Windows or Aspyr Linux lowercase layout) from an install
/// root, `CookedPCConsole` directory, or direct `Movies` directory.
pub fn resolve_movies_dir(root_or_dir: &Path) -> Option<PathBuf> {
    if !root_or_dir.is_dir() {
        return None;
    }
    // Check if `root_or_dir` itself already holds movie scripts or `.bik` files.
    for probe in [
        "Loading_Generic.txt",
        "2K_logo_4K.bik",
        "2K_logo.bik",
        "Gearbox_logo_4K.bik",
        "Gearbox_logo.bik",
        "Loading_4K.bik",
        "Loading.bik",
    ] {
        if install::resolve_child(root_or_dir, probe)
            .ok()
            .flatten()
            .is_some_and(|p| p.is_file())
        {
            return Some(root_or_dir.to_path_buf());
        }
    }
    for rel in ["WillowGame/Movies", "steamassets/WillowGame/Movies"] {
        if let Ok(Some(dir)) = install::resolve(root_or_dir, rel)
            && dir.is_dir()
        {
            return Some(dir);
        }
    }
    if let Ok(content) = install::content_root(root_or_dir)
        && content != root_or_dir
        && let Ok(Some(dir)) = install::resolve(&content, "WillowGame/Movies")
        && dir.is_dir()
    {
        return Some(dir);
    }
    if let Some(parent) = root_or_dir.parent()
        && let Ok(Some(dir)) = install::resolve_child(parent, "Movies")
        && dir.is_dir()
    {
        return Some(dir);
    }
    None
}

fn map_txt_candidate_names(map_name: &str) -> Vec<String> {
    let stem = normalize_map_stem(map_name);
    let mut names: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push_name = |name: String| {
        let key = name.to_ascii_lowercase();
        if !name.is_empty() && seen.insert(key) {
            names.push(name);
        }
    };

    if !stem.is_empty() {
        push_name(format!("{stem}.txt"));
        let lower = stem.to_ascii_lowercase();
        if !lower.ends_with("_p") {
            push_name(format!("{stem}_P.txt"));
        }
        // Observed BL2 `WillowGame/Movies/*.txt` naming aliases.
        match lower.as_str() {
            "glacialintro_p" | "glacialintro" | "glacial" => {
                push_name("Glacial_P.txt".to_string());
            }
            "sanctuaryair_p" | "sanctuaryair" => {
                push_name("Sanctuary_Air_P.txt".to_string());
                push_name("Sanctuary_P.txt".to_string());
            }
            "sanctuary_hole_p" => {
                push_name("SanctuaryHole_P.txt".to_string());
            }
            "southernshelfboss_p" => {
                push_name("Cove_P.txt".to_string());
            }
            "boss_volcano_p" => {
                push_name("VolcanoBoss_P.txt".to_string());
            }
            "grass_lynchwood_p" => {
                push_name("Lynchwood_P.txt".to_string());
            }
            "wildlife_p" => {
                push_name("PandoraPark_P.txt".to_string());
            }
            "tundratrain_p" => {
                push_name("TundraTrain_P.txt".to_string());
                push_name("TundraExpress_P.txt".to_string());
            }
            _ => {}
        }
    }
    push_name("Loading_Generic.txt".to_string());
    names
}

/// Finds the map-specific `WillowGame/Movies/<MapName>.txt` loading tip script (or falls back to
/// `Loading_Generic.txt`) under `root_or_movies` using bounded file-size validation.
pub fn find_map_loading_txt(root_or_movies: &Path, map_name: &str) -> Option<PathBuf> {
    let movies_dir = resolve_movies_dir(root_or_movies)?;
    for candidate in map_txt_candidate_names(map_name) {
        if let Ok(Some(path)) = install::resolve_child(&movies_dir, &candidate)
            && let Ok(meta) = fs::metadata(&path)
            && meta.is_file()
            && meta.len() > 0
            && meta.len() <= MAX_MOVIE_TXT_BYTES
        {
            return Some(path);
        }
    }
    None
}

/// Reads and parses `<BL2>/WillowGame/Movies/<MapName>.txt` (falling back to `Loading_Generic.txt`)
/// with strict `512 KiB` file-size and line-count caps.
pub fn load_loading_movie_script(
    root_or_movies: &Path,
    map_name: &str,
) -> Option<LoadingMovieScript> {
    let path = find_map_loading_txt(root_or_movies, map_name)?;
    let text = read_text_file_bounded(&path, MAX_MOVIE_TXT_BYTES)?;
    let mut script = parse_loading_movie_txt(&text);
    script.source_path = Some(path);
    Some(script)
}

/// Resolves an ordered list of loading tip keys (such as `TIP_1`, `TIP_8` from `<MapName>.txt`)
/// against a parsed UE3 [`IntFile`] (`Subtitles.int` `[Subtitles]` first, then any other section).
pub fn resolve_tip_keys_from_int_file(keys: &[String], int_file: &IntFile) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for key in keys {
        let k = key.trim();
        if k.is_empty() {
            continue;
        }
        let raw_val = int_file.get("Subtitles", k).or_else(|| {
            let k_lower = k.to_ascii_lowercase();
            int_file
                .sections()
                .find_map(|(_, kv)| kv.get(&k_lower).map(String::as_str))
        });
        let Some(raw) = raw_val else {
            continue;
        };
        let cleaned = normalize_tip_whitespace(&unquote_int_value(raw));
        let char_len = cleaned.chars().count();
        if char_len < MIN_TIP_CHARS || char_len > MAX_TIP_CHARS {
            continue;
        }
        if !cleaned.chars().any(char::is_alphabetic) {
            continue;
        }
        if seen.insert(cleaned.to_ascii_lowercase()) {
            out.push(cleaned);
            if out.len() >= MAX_LOCALIZED_TIPS {
                break;
            }
        }
    }
    out
}

/// Discovers the installed Borderlands 2 loading loop movie (`Loading_4K.bik` preferred, fallback
/// `Loading.bik`, or an explicit `preferred_name` hint from `<MapName>.txt`).
pub fn find_loading_movie_path(
    root_or_movies: &Path,
    preferred_name: Option<&str>,
) -> Option<PathBuf> {
    let movies_dir = resolve_movies_dir(root_or_movies)?;
    let mut candidates: Vec<String> = Vec::new();
    if let Some(hint) = preferred_name.map(str::trim).filter(|s| !s.is_empty()) {
        let leaf = hint.rsplit(['/', '\\']).next().unwrap_or(hint);
        if leaf.to_ascii_lowercase().ends_with(".bik") {
            let stem = &leaf[..leaf.len() - 4];
            candidates.push(format!("{stem}_4K.bik"));
            candidates.push(leaf.to_string());
        } else {
            candidates.push(format!("{leaf}_4K.bik"));
            candidates.push(format!("{leaf}.bik"));
        }
    }
    candidates.push("Loading_4K.bik".to_string());
    candidates.push("Loading.bik".to_string());

    for name in candidates {
        if let Ok(Some(path)) = install::resolve_child(&movies_dir, &name)
            && path.is_file()
        {
            return Some(path);
        }
    }
    None
}

fn load_subtitles_int_from_root(root_or_dir: &Path) -> Option<IntFile> {
    let int_dir = resolve_int_dir_any_layout(root_or_dir)?;
    let sub_path = install::resolve_child(&int_dir, "Subtitles.int").ok()??;
    read_int_file_bounded(&sub_path)
}

/// Resolves either a Borderlands 2 install root or a direct `CookedPCConsole` folder to the
/// cooked package directory.
fn resolve_cooked_dir_for_loading(root_or_cooked: &Path) -> Option<PathBuf> {
    if !root_or_cooked.is_dir() {
        return None;
    }
    if let Ok(Some(cooked)) = install::cooked_folder(root_or_cooked) {
        return Some(cooked);
    }
    for probe in [
        "Core.upk",
        "Startup.upk",
        "Loader.upk",
        "LT_Generic_SF.upk",
    ] {
        if install::resolve_child(root_or_cooked, probe)
            .ok()
            .flatten()
            .is_some_and(|p| p.is_file())
        {
            return Some(root_or_cooked.to_path_buf());
        }
    }
    // Also accept synthetic test directories holding any `LT_*_SF.upk` or `*.upk`.
    if let Ok(rd) = fs::read_dir(root_or_cooked) {
        let has_upk = rd.flatten().any(|e| {
            e.path().is_file()
                && e.file_name()
                    .to_str()
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".upk"))
        });
        if has_upk {
            return Some(root_or_cooked.to_path_buf());
        }
    }
    None
}

fn map_lt_package_candidates(map_name: &str) -> Vec<String> {
    let stem = normalize_map_stem(map_name);
    let mut out: Vec<String> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut push = |name: String| {
        let key = name.to_ascii_lowercase();
        if !name.is_empty() && seen.insert(key) {
            out.push(name);
        }
    };

    if !stem.is_empty() {
        push(format!("LT_{stem}_SF.upk"));
        let lower = stem.to_ascii_lowercase();
        if !lower.ends_with("_p") {
            push(format!("LT_{stem}_P_SF.upk"));
        }
        // Observed BL2 `LT_<MapName>_SF.upk` naming aliases.
        match lower.as_str() {
            "glacialintro_p" | "glacialintro" | "glacial" => {
                push("LT_Glacial_P_SF.upk".to_string());
            }
            "southernshelf" => {
                push("LT_SouthernShelf_P_SF.upk".to_string());
            }
            "southernshelfboss_p" => {
                push("LT_Cove_P_SF.upk".to_string());
                push("LT_SouthernShelf_P_SF.upk".to_string());
            }
            "sanctuary" => {
                push("LT_Sanctuary_P_SF.upk".to_string());
            }
            "sanctuary_air_p" | "sanctuaryair" => {
                push("LT_SanctuaryAir_P_SF.upk".to_string());
                push("LT_Sanctuary_P_SF.upk".to_string());
            }
            "sanctuaryhole_p" => {
                push("LT_Sanctuary_Hole_P_SF.upk".to_string());
            }
            "ice" => {
                push("LT_Ice_P_SF.upk".to_string());
            }
            "lynchwood_p" | "lynchwood" => {
                push("LT_Grass_Lynchwood_P_SF.upk".to_string());
            }
            "volcanoboss_p" => {
                push("LT_Boss_Volcano_P_SF.upk".to_string());
            }
            "wildlife_p" => {
                push("LT_PandoraPark_P_SF.upk".to_string());
            }
            _ => {}
        }
        push(format!("{stem}.upk"));
    }
    push("LT_Generic_SF.upk".to_string());
    push("Loader.upk".to_string());
    push("Startup.upk".to_string());
    out
}

/// Returns the prioritized, deduplicated list of existing cooked packages to search for a map's
/// loading screen backdrop texture (`LT_<MapName>_SF.upk` in base + DLC content folders ->
/// `<Map>.upk` -> `LT_Generic_SF.upk` -> `Loader.upk` -> `Startup.upk`).
pub fn candidate_loading_backdrop_packages(root_or_cooked: &Path, map_name: &str) -> Vec<PathBuf> {
    let Some(cooked) = resolve_cooked_dir_for_loading(root_or_cooked) else {
        return Vec::new();
    };
    let mut search_dirs = vec![cooked.clone()];
    search_dirs.extend(install::dlc_content_roots(&cooked));

    let candidates = map_lt_package_candidates(map_name);
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();

    for name in &candidates {
        for dir in &search_dirs {
            if let Ok(Some(path)) = install::resolve_child(dir, name)
                && path.is_file()
            {
                let key = path.to_string_lossy().to_ascii_lowercase();
                if seen.insert(key) {
                    out.push(path);
                }
            }
        }
    }
    out
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let obj = pkg.object(exp).ok()?;
    if obj.class == 0 {
        return None;
    }
    let cls = pkg.path_of(obj.class).ok()?;
    Some(cls.rsplit('.').next().unwrap_or(&cls).to_string())
}

fn is_loading_backdrop_export_name(is_lt_package: bool, path_lower: &str) -> bool {
    if is_lt_package {
        return path_lower.ends_with(".texture")
            || path_lower.starts_with("lt_")
            || path_lower.contains("loading");
    }
    path_lower.contains("loadingscreen")
        || path_lower.contains("loading_screen")
        || path_lower.contains("ui_loading")
        || path_lower.contains("loadingbackdrop")
        || path_lower.starts_with("lt_")
}

/// Extracts and decodes the top resident mip of the best loading screen `Texture2D` export inside
/// `pkg_path` via `ow_assets::texture::read_texture`, returning `None` safely if no loading
/// backdrop export exists or decoding fails.
///
/// Observed real BL2 `LT_*_SF.upk` packages store a `2048x1024` inline `PF_DXT1` `Texture2D`
/// (`LT_<MapName>.Texture`, `NeverStream=true`, `TEXTUREGROUP_UI`) authored for `16:9` display;
/// `display_aspect` is set to [`LOADING_ART_ASPECT_16_9`] for those `2048x1024` `LT_*` textures
/// so the painted top-left title and circular Vault emblem render with zero crop or distortion.
pub fn extract_loading_backdrop_from_package(
    pkg_path: &Path,
    tfc_root: &Path,
) -> Option<LoadingBackdropTexture> {
    if !pkg_path.is_file() {
        return None;
    }
    let file_lower = pkg_path
        .file_name()
        .map(|n| n.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let is_lt_package = file_lower.starts_with("lt_");

    let pkg = Package::load(pkg_path).ok()?;
    let limit = pkg.exports.len().min(MAX_BACKDROP_SCAN_EXPORTS);

    // Pick the best matching `Texture2D` export (preferring larger serialized export payload).
    let mut best_exp: Option<(i32, usize, String)> = None;
    for idx in 1..=limit {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(&pkg, exp).as_deref() != Some("Texture2D") {
            continue;
        }
        let Ok(path) = pkg.path_of(exp) else { continue };
        let path_lower = path.to_ascii_lowercase();
        if !is_loading_backdrop_export_name(is_lt_package, &path_lower) {
            continue;
        }
        let size = pkg.object(exp).map_or(0, |o| o.size.max(0) as usize);
        let replace = match &best_exp {
            None => true,
            Some((_, prev_size, _)) => size > *prev_size,
        };
        if replace {
            best_exp = Some((exp, size, path));
        }
    }

    // For dedicated `LT_*_SF.upk` packages, fall back to any `Texture2D` export if named differently.
    if best_exp.is_none() && is_lt_package {
        for idx in 1..=limit {
            let Ok(exp) = i32::try_from(idx) else { break };
            if export_class_leaf(&pkg, exp).as_deref() != Some("Texture2D") {
                continue;
            }
            let Ok(path) = pkg.path_of(exp) else { continue };
            let size = pkg.object(exp).map_or(0, |o| o.size.max(0) as usize);
            let replace = match &best_exp {
                None => true,
                Some((_, prev_size, _)) => size > *prev_size,
            };
            if replace {
                best_exp = Some((exp, size, path));
            }
        }
    }

    let (exp, _, export_path) = best_exp?;
    let asset = read_texture(&pkg, exp, COOKED_PROPERTY_OFFSET, &NoArrayTypes, tfc_root).ok()?;
    let mip = asset
        .mips
        .into_iter()
        .filter(|m| m.width > 0 && m.height > 0 && m.width <= MAX_BACKDROP_DIM && m.height <= MAX_BACKDROP_DIM)
        .max_by_key(|m| u64::from(m.width) * u64::from(m.height))?;
    let expected = (mip.width as usize)
        .checked_mul(mip.height as usize)?
        .checked_mul(4)?;
    if mip.rgba.len() != expected {
        return None;
    }

    // Scaleform `LT_*_SF.upk` loading screen textures are 16:9 images packed into 2048x1024 PoT.
    let display_aspect = if is_lt_package && mip.width == 2048 && mip.height == 1024 {
        LOADING_ART_ASPECT_16_9
    } else {
        (mip.width as f32 / mip.height as f32).clamp(0.1, 10.0)
    };

    Some(LoadingBackdropTexture {
        width: mip.width,
        height: mip.height,
        display_aspect,
        rgba: mip.rgba,
        source_package: pkg_path.to_path_buf(),
        export_path,
    })
}

/// Dynamically extracts the cooked map loading screen backdrop texture for `map_name` from a
/// Borderlands 2 install (`LT_<MapName>_SF.upk` -> `<Map>.upk` -> `LT_Generic_SF.upk` ->
/// `Loader.upk` -> `Startup.upk`), returning `None` cleanly so callers fall back to the animated
/// blue/cyan digistruct warp tunnel.
pub fn load_map_loading_backdrop(
    root_or_cooked: &Path,
    map_name: &str,
) -> Option<LoadingBackdropTexture> {
    let cooked = resolve_cooked_dir_for_loading(root_or_cooked)?;
    for pkg_path in candidate_loading_backdrop_packages(&cooked, map_name) {
        let tfc_root = pkg_path.parent().unwrap_or(&cooked);
        if let Some(tex) = extract_loading_backdrop_from_package(&pkg_path, tfc_root) {
            return Some(tex);
        }
    }
    None
}

/// Dynamically loads Borderlands 2 loading screen metadata for `map_name` from `install_root`:
/// - Parses `WillowGame/Movies/<MapName>.txt` (fallback `Loading_Generic.txt`) with strict size caps.
/// - Resolves `TIP_*` cue keys through `WillowGame/Localization/INT/Subtitles.int`.
/// - Locates `Loading_4K.bik` / `Loading.bik` and the cooked `LT_<MapName>_SF.upk` backdrop package.
/// - Falls back cleanly to `.int` tips and short own-words host hints when install files are absent.
pub fn load_bl2_loading_metadata(install_root: &Path, map_name: &str) -> Bl2LoadingScreenAssets {
    let card = MapLoadingCard::for_map(map_name);
    let movie_script = load_loading_movie_script(install_root, map_name);
    let subtitles_int = load_subtitles_int_from_root(install_root);

    let mut tips = Vec::new();
    let mut tip_source_path = None;
    let mut seen: BTreeSet<String> = BTreeSet::new();

    if let Some(ref script) = movie_script {
        if let Some(ref sub_int) = subtitles_int {
            for tip in resolve_tip_keys_from_int_file(&script.tip_keys, sub_int) {
                if seen.insert(tip.to_ascii_lowercase()) {
                    tips.push(tip);
                }
            }
        }
        for tip in &script.inline_tips {
            if seen.insert(tip.to_ascii_lowercase()) {
                tips.push(tip.clone());
            }
        }
        if !tips.is_empty() {
            tip_source_path = script.source_path.clone();
        }
    }

    // If the map-specific `.txt` did not resolve tips (e.g. missing `Subtitles.int` match), try
    // `Loading_Generic.txt` explicitly, then general `.int` tips, then own-words fallback hints.
    if tips.is_empty()
        && let Some(movies_dir) = resolve_movies_dir(install_root)
        && let Ok(Some(generic_path)) = install::resolve_child(&movies_dir, "Loading_Generic.txt")
        && let Some(text) = read_text_file_bounded(&generic_path, MAX_MOVIE_TXT_BYTES)
    {
        let generic_script = parse_loading_movie_txt(&text);
        if let Some(ref sub_int) = subtitles_int {
            for tip in resolve_tip_keys_from_int_file(&generic_script.tip_keys, sub_int) {
                if seen.insert(tip.to_ascii_lowercase()) {
                    tips.push(tip);
                }
            }
        }
        for tip in generic_script.inline_tips {
            if seen.insert(tip.to_ascii_lowercase()) {
                tips.push(tip);
            }
        }
        if !tips.is_empty() {
            tip_source_path = Some(generic_path);
        }
    }

    if tips.is_empty() {
        let localized = load_localized_tips_from_path(install_root);
        if !localized.is_empty() {
            tips = localized;
        }
    }
    if tips.is_empty() {
        tips = card.tips.iter().map(|&s| s.to_string()).collect();
    }

    let map_display_title = movie_script
        .as_ref()
        .and_then(|s| s.map_display_title.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or(card.title);

    let movie_hint = movie_script.as_ref().and_then(|s| s.movie_hint.as_deref());
    let loading_movie_path = find_loading_movie_path(install_root, movie_hint);

    let mut backdrop_package_path = None;
    if let Some(tex_hint) = movie_script
        .as_ref()
        .and_then(|s| s.texture_hint.as_deref())
        && let Some(cooked) = resolve_cooked_dir_for_loading(install_root)
        && let Ok(Some(explicit)) = install::resolve_child(&cooked, tex_hint)
        && explicit.is_file()
    {
        backdrop_package_path = Some(explicit);
    }
    if backdrop_package_path.is_none() {
        backdrop_package_path = candidate_loading_backdrop_packages(install_root, map_name)
            .into_iter()
            .next();
    }

    Bl2LoadingScreenAssets {
        map_stem: card.package_stem,
        map_display_title,
        subtitle: card.region_subtitle,
        tips,
        tip_source_path,
        loading_movie_path,
        backdrop_package_path,
        movie_script,
    }
}

#[derive(Debug)]
struct LoadingState {
    map_title: String,
    subtitle: String,
    stage_text: String,
    fraction: f32,
    tips: Vec<String>,
    tip_start_index: usize,
    tip_rotate_sec: f32,
    accent_rgba: [u8; 4],
}

/// Immutable point-in-time snapshot of [`LoadingProgress`].
#[derive(Debug, Clone, PartialEq)]
pub struct LoadingSnapshot {
    pub map_title: String,
    pub subtitle: String,
    pub stage_text: String,
    pub fraction: f32,
}

/// Thread-safe progress handle shared between the background map loader thread and the main
/// render loop (`App`) during async map loads (lane UX-ANIMATED-LOADING-SCREEN / W6-1; **UNVERIFIED**).
#[derive(Debug, Clone)]
pub struct LoadingProgress {
    state: Arc<Mutex<LoadingState>>,
    permille: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
}

impl LoadingProgress {
    /// Creates a new loading progress handle initialized at `0%` with automatic map-matched
    /// own-words rotating fallback tips and accent color (**UNVERIFIED**).
    pub fn new(map_title: impl Into<String>, subtitle: impl Into<String>) -> Self {
        let map_title = map_title.into();
        let subtitle = subtitle.into();
        let card = MapLoadingCard::for_title_or_map(&map_title);
        let tips = card.tips.iter().map(|&s| s.to_string()).collect();
        let tip_start_index = LoadingTipCarousel::deterministic_load_seed(&card.package_stem, 0);
        Self {
            state: Arc::new(Mutex::new(LoadingState {
                map_title,
                subtitle,
                stage_text: "Initializing...".to_string(),
                fraction: 0.0,
                tips,
                tip_start_index,
                tip_rotate_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
                accent_rgba: card.accent_rgba,
            })),
            permille: Arc::new(AtomicU32::new(0)),
            cancelled: Arc::new(AtomicBool::new(false)),
            ready: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Creates a new loading progress handle initialized at `0%` from [`MapLoadingCard::for_map`]
    /// (**UNVERIFIED** host vertical-slice map metadata stand-in).
    pub fn for_map(map_name: &str) -> Self {
        let card = MapLoadingCard::for_map(map_name);
        let tips = card.tips.iter().map(|&s| s.to_string()).collect();
        let tip_start_index = LoadingTipCarousel::deterministic_load_seed(&card.package_stem, 0);
        Self {
            state: Arc::new(Mutex::new(LoadingState {
                map_title: card.title,
                subtitle: card.region_subtitle,
                stage_text: "Initializing...".to_string(),
                fraction: 0.0,
                tips,
                tip_start_index,
                tip_rotate_sec: DEFAULT_LOADING_TIP_ROTATE_SEC,
                accent_rgba: card.accent_rgba,
            })),
            permille: Arc::new(AtomicU32::new(0)),
            cancelled: Arc::new(AtomicBool::new(false)),
            ready: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Updates the loading progress fraction (`0.0..=1.0`) and stage label.
    ///
    /// Non-finite values (`NaN`, `±inf`) clamp cleanly to `0.0`; finite values clamp to `0.0..=1.0`.
    pub fn set_stage(&self, fraction: f32, stage_text: impl Into<String>) {
        let clamped = clamp_unit_fraction(fraction);
        let permille = fraction_to_permille(clamped);
        self.permille.store(permille, Ordering::Relaxed);
        self.ready.store(permille >= 1000, Ordering::Relaxed);
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.stage_text = stage_text.into();
        guard.fraction = clamped;
    }

    /// Advances the loading progress monotonically within `0.0..=1.0` and updates the stage label
    /// (**UNVERIFIED** host helper).
    ///
    /// Finite values are clamped to `0.0..=1.0` and never regress below the previously recorded
    /// fraction; non-finite values (`NaN`, `±inf`) leave the current fraction untouched while still
    /// updating `stage_text`. Returns the resulting clamped fraction.
    pub fn advance_stage_monotonic(&self, fraction: f32, stage_text: impl Into<String>) -> f32 {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let current = clamp_unit_fraction(guard.fraction);
        let next = if fraction.is_finite() {
            current.max(fraction.clamp(0.0, 1.0))
        } else {
            current
        };
        guard.stage_text = stage_text.into();
        guard.fraction = next;
        let permille = fraction_to_permille(next);
        self.permille.store(permille, Ordering::Relaxed);
        if permille >= 1000 {
            self.ready.store(true, Ordering::Relaxed);
        }
        next
    }

    /// Advances monotonically to a named [`LoadingPhase`] using its default fraction and caption.
    pub fn set_phase(&self, phase: LoadingPhase) -> f32 {
        let frac = self.advance_stage_monotonic(phase.default_fraction(), phase.caption());
        if phase == LoadingPhase::Ready {
            self.ready.store(true, Ordering::Relaxed);
        }
        frac
    }

    /// Advances monotonically to `fraction` while displaying `phase.caption()`.
    pub fn set_phase_with_fraction(&self, phase: LoadingPhase, fraction: f32) -> f32 {
        let frac = self.advance_stage_monotonic(fraction, phase.caption());
        if phase == LoadingPhase::Ready {
            self.ready.store(true, Ordering::Relaxed);
        }
        frac
    }

    /// Marks the background map load as ready (`100%` / [`LoadingPhase::Ready`]), enabling the
    /// instant-bypass fast path when completed within [`INSTANT_LOAD_BYPASS_THRESHOLD_MS`].
    pub fn mark_ready(&self) {
        self.set_phase(LoadingPhase::Ready);
        self.ready.store(true, Ordering::Relaxed);
    }

    /// Returns `true` once loading has completed (`mark_ready`, `LoadingPhase::Ready`, or `100%`).
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Relaxed) || self.permille() >= 1000
    }

    /// Evaluates [`should_bypass_for_instant_load`] using this progress handle's readiness state
    /// (**UNVERIFIED** host UX fast path).
    pub fn should_bypass_instant_load(&self, elapsed_ms: u64) -> bool {
        should_bypass_for_instant_load(elapsed_ms, self.is_ready())
    }

    /// Dynamically loads Borderlands 2 map loading metadata (`Movies/<MapName>.txt`,
    /// `Loading_Generic.txt`, `Subtitles.int`, and backdrop/movie paths) from `install_root` and
    /// applies the resolved tips and display title to this handle.
    pub fn load_bl2_assets(&self, install_root: &Path, map_name: &str) -> Bl2LoadingScreenAssets {
        let assets = load_bl2_loading_metadata(install_root, map_name);
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !assets.map_display_title.trim().is_empty() {
            guard.map_title = assets.map_display_title.clone();
        }
        if !assets.tips.is_empty() {
            guard.tips = assets.tips.clone();
        }
        assets
    }

    /// Replaces the rotating tips displayed on the loading screen (ignores empty inputs so a
    /// non-empty fallback tip always remains available).
    pub fn set_tips(&self, tips: Vec<String>) {
        let carousel = LoadingTipCarousel::from_owned_tips(tips);
        self.set_tip_carousel(&carousel);
    }

    /// Applies a configured [`LoadingTipCarousel`] to this loading progress handle.
    pub fn set_tip_carousel(&self, carousel: &LoadingTipCarousel) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.tips = carousel.tips.clone();
        guard.tip_start_index = carousel.start_index;
        guard.tip_rotate_sec = carousel.rotate_every_sec;
    }

    /// Dynamically loads rotating gameplay tips from a cooked `.int` file or localization folder
    /// into this handle, keeping the own-words fallback intact when zero `.int` tips are found.
    /// Returns the number of localized `.int` tips loaded.
    pub fn load_tips_from_int_path(&self, root_or_int_path: &Path) -> usize {
        let localized = load_localized_tips_from_path(root_or_int_path);
        let count = localized.len();
        if count > 0 {
            let mut guard = self
                .state
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.tips = localized;
        }
        count
    }

    /// Returns the active rotating tip for `elapsed_sec` (NaN/Inf/negative safe).
    pub fn active_tip(&self, elapsed_sec: f32) -> String {
        let mut out = String::new();
        self.active_tip_into(elapsed_sec, &mut out);
        out
    }

    /// Writes the active rotating tip for `elapsed_sec` into `dst` without allocating once `dst`
    /// has capacity (zero per-frame heap churn).
    pub fn active_tip_into(&self, elapsed_sec: f32, dst: &mut String) {
        dst.clear();
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if guard.tips.is_empty() {
            dst.push_str(DEFAULT_LOADING_TIP);
            return;
        }
        let slot = elapsed_tip_slot(elapsed_sec, guard.tip_rotate_sec);
        let idx = (guard.tip_start_index.wrapping_add(slot)) % guard.tips.len();
        dst.push_str(&guard.tips[idx]);
    }

    /// Returns the map accent color associated with this loading screen (`[r, g, b, a]`).
    pub fn accent_rgba(&self) -> [u8; 4] {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.accent_rgba
    }

    /// Fast lock-free progress permille (`0..=1000`).
    pub fn permille(&self) -> u32 {
        self.permille.load(Ordering::Relaxed).min(1000)
    }

    /// Fast lock-free progress fraction (`0.0..=1.0`).
    pub fn fraction(&self) -> f32 {
        (self.permille() as f32) / 1000.0
    }

    /// Returns a consistent snapshot of the map title, subtitle, stage text, and progress fraction.
    pub fn snapshot(&self) -> LoadingSnapshot {
        let mut snap = LoadingSnapshot {
            map_title: String::new(),
            subtitle: String::new(),
            stage_text: String::new(),
            fraction: 0.0,
        };
        self.snapshot_into(&mut snap);
        snap
    }

    /// Copies the current snapshot into `dst`, reusing existing `String` capacities to eliminate
    /// per-frame heap churn during loading frames.
    pub fn snapshot_into(&self, dst: &mut LoadingSnapshot) {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        dst.map_title.clear();
        dst.map_title.push_str(&guard.map_title);
        dst.subtitle.clear();
        dst.subtitle.push_str(&guard.subtitle);
        dst.stage_text.clear();
        dst.stage_text.push_str(&guard.stage_text);
        dst.fraction = clamp_unit_fraction(guard.fraction);
    }

    /// Signals the background loader that the user closed the loading window.
    pub fn request_cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Returns `true` if [`LoadingProgress::request_cancel`] has been called.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

fn clamp_unit_fraction(fraction: f32) -> f32 {
    if fraction.is_finite() {
        fraction.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn fraction_to_permille(clamped: f32) -> u32 {
    ((clamped * 1000.0) + 0.5).floor().clamp(0.0, 1000.0) as u32
}

/// Maps a Borderlands 2 map package name (e.g. `"Menumap"`, `"Sanctuary_P"`, `"SouthernShelf_P"`,
/// `"GlacialIntro_P"`) to an uppercase display title for the loading screen HUD.
///
/// **UNVERIFIED** host display helper (not read from Borderlands 2's localization tables).
pub fn friendly_map_title(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let stem = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let stem = stem
        .strip_suffix(".upk")
        .or_else(|| stem.strip_suffix(".UPK"))
        .unwrap_or(stem);
    let lower = stem.to_ascii_lowercase();
    match lower.as_str() {
        "menumap" | "menumap_p" => "BORDERLANDS 2 — MAIN MENU".to_string(),
        "sanctuary_p" | "sanctuary" | "sanctuaryair_p" => "SANCTUARY".to_string(),
        "southernshelf_p" | "southernshelf" => "SOUTHERN SHELF".to_string(),
        "southernshelfboss_p" => "SOUTHERN SHELF — BAY".to_string(),
        "glacialintro_p" | "glacialintro" | "glacial_p" | "glacial" => "WINDSHEAR WASTE".to_string(),
        "ice_p" | "ice" => "THREE HORNS - DIVIDE".to_string(),
        "icecanyon_p" | "icecanyon" => "FROSTBURN CANYON".to_string(),
        "tundratrain_p" | "tundratrain" => "TUNDRA EXPRESS".to_string(),
        "dam_p" | "dam" => "BLOODSHOT STRONGHOLD".to_string(),
        "damtop_p" | "damtop" => "BLOODSHOT RAMPART".to_string(),
        "interlude_p" | "interlude" => "THE DUST".to_string(),
        "grass_p" | "grass" => "THE HIGHLANDS".to_string(),
        "grass_cliffs_p" => "THOUSAND CUTS".to_string(),
        "caverns_p" | "caverns" => "CAUSTIC CAVERNS".to_string(),
        "fridge_p" | "fridge" => "THE FRIDGE".to_string(),
        "hyperioncity_p" => "OPPORTUNITY".to_string(),
        "wildlife_p" => "WILDLIFE EXPLOITATION PRESERVE".to_string(),
        "lynchwood_p" | "lynchwood" => "LYNCHWOOD".to_string(),
        "ash_p" => "ERIDIUM BLIGHT".to_string(),
        "craterlake_p" => "SAWTEETH CAULDRON".to_string(),
        "stockade_p" => "ARID NEXUS — BADLANDS".to_string(),
        "fyrestone_p" => "ARID NEXUS — BONEYARD".to_string(),
        "boss_cliffs_p" => "HERO'S PASS".to_string(),
        "boss_volcano_p" => "VAULT OF THE WARRIOR".to_string(),
        "banditslaughter_p" => "FINK'S SLAUGHTERHOUSE".to_string(),
        "cove_p" => "OASIS".to_string(),
        _ => {
            let stripped = stem
                .strip_suffix("_P")
                .or_else(|| stem.strip_suffix("_p"))
                .unwrap_or(stem);
            let mut out = String::with_capacity(stripped.len() + 8);
            let mut prev_lower = false;
            let mut prev_space = true;
            for ch in stripped.chars() {
                if ch == '_' || ch == '-' || ch.is_whitespace() {
                    if !prev_space {
                        out.push(' ');
                        prev_space = true;
                    }
                    prev_lower = false;
                    continue;
                }
                if ch.is_ascii_uppercase() && prev_lower && !prev_space {
                    out.push(' ');
                }
                out.push(ch.to_ascii_uppercase());
                prev_lower = ch.is_ascii_lowercase();
                prev_space = false;
            }
            let cleaned = out.trim().to_string();
            if cleaned.is_empty() {
                "PANDORA".to_string()
            } else {
                cleaned
            }
        }
    }
}

/// Default own-words loading tip fallback used if a caller passes an empty tip slice
/// (**UNVERIFIED** host stand-in; zero verbatim game payloads per `AGENTS.md` rule 1).
const DEFAULT_LOADING_TIP: &str =
    "Check your backpack regularly to equip stronger weapons and shields.";

/// Default interval in seconds between rotating loading tips (**UNVERIFIED** host stand-in).
pub const DEFAULT_LOADING_TIP_ROTATE_SEC: f32 = 6.0;

/// Known vertical-slice Borderlands 2 maps with dedicated loading card metadata
/// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VerticalSliceLoadingMap {
    /// `Glacial_P` / `GlacialIntro_P` (Windshear Waste).
    Glacial,
    /// `SouthernShelf_P` (Southern Shelf / Liar's Berg).
    SouthernShelf,
    /// `Sanctuary_P` / `SanctuaryAir_P` (Sanctuary).
    Sanctuary,
    /// `Ice_P` (Three Horns - Divide).
    ThreeHornsDivide,
}

impl VerticalSliceLoadingMap {
    /// Ordered list of the four vertical-slice loading card maps.
    pub const ALL: [Self; 4] = [
        Self::Glacial,
        Self::SouthernShelf,
        Self::Sanctuary,
        Self::ThreeHornsDivide,
    ];

    /// Canonical map package stem (without `.upk`).
    pub const fn package_stem(self) -> &'static str {
        match self {
            Self::Glacial => "Glacial_P",
            Self::SouthernShelf => "SouthernShelf_P",
            Self::Sanctuary => "Sanctuary_P",
            Self::ThreeHornsDivide => "Ice_P",
        }
    }

    /// Resolves a map name, path, or `.upk` filename to one of the four vertical-slice map cards.
    pub fn from_map_name(map_name: &str) -> Option<Self> {
        let stem = normalize_map_stem(map_name);
        match stem.to_ascii_lowercase().as_str() {
            "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" => Some(Self::Glacial),
            "southernshelf_p" | "southernshelf" => Some(Self::SouthernShelf),
            "sanctuary_p" | "sanctuary" | "sanctuaryair_p" => Some(Self::Sanctuary),
            "ice_p" | "ice" => Some(Self::ThreeHornsDivide),
            _ => None,
        }
    }

    /// Resolves either a map package stem or friendly display title to a vertical-slice map card.
    fn from_title_or_map(raw: &str) -> Option<Self> {
        if let Some(m) = Self::from_map_name(raw) {
            return Some(m);
        }
        match raw.trim().to_ascii_uppercase().as_str() {
            "WINDSHEAR WASTE" => Some(Self::Glacial),
            "SOUTHERN SHELF" | "SOUTHERN SHELF — BAY" | "SOUTHERN SHELF - BAY" => {
                Some(Self::SouthernShelf)
            }
            "SANCTUARY" => Some(Self::Sanctuary),
            "THREE HORNS - DIVIDE" | "THREE HORNS — DIVIDE" => Some(Self::ThreeHornsDivide),
            _ => None,
        }
    }
}

/// Map-aware loading screen metadata card with clean own-words loading tips
/// (**UNVERIFIED** host stand-in; zero verbatim game text per `AGENTS.md` rule 1;
/// AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapLoadingCard {
    pub package_stem: String,
    pub title: String,
    pub region_subtitle: String,
    pub tips: Vec<&'static str>,
    pub accent_rgba: [u8; 4],
}

impl MapLoadingCard {
    /// Builds the loading card for a known [`VerticalSliceLoadingMap`] (**UNVERIFIED**).
    pub fn for_vertical_slice(map: VerticalSliceLoadingMap) -> Self {
        match map {
            VerticalSliceLoadingMap::Glacial => Self {
                package_stem: "Glacial_P".to_string(),
                title: "WINDSHEAR WASTE".to_string(),
                region_subtitle: "FROZEN OUTPOST - CLAPTRAP'S PLACE".to_string(),
                tips: vec![
                    "Keep moving across the snowfields and watch for charging bullymongs.",
                    "Search nearby weapon chests and lockers before pushing through the glacier pass.",
                    "Aim for critical weak spots to drop armored targets much faster.",
                ],
                accent_rgba: [96, 224, 255, 255],
            },
            VerticalSliceLoadingMap::SouthernShelf => Self {
                package_stem: "SouthernShelf_P".to_string(),
                title: "SOUTHERN SHELF".to_string(),
                region_subtitle: "LIAR'S BERG - COASTAL STRONGHOLD".to_string(),
                tips: vec![
                    "Liar's Berg provides vending machines for ammo refills and shield upgrades.",
                    "Fire weapons deal bonus damage against unshielded raiders in close fights.",
                    "Clear elevated catwalks before advancing up the frozen ridge.",
                ],
                accent_rgba: [72, 198, 248, 255],
            },
            VerticalSliceLoadingMap::Sanctuary => Self {
                package_stem: "Sanctuary_P".to_string(),
                title: "SANCTUARY".to_string(),
                region_subtitle: "CRIMSON RAIDERS HEADQUARTERS".to_string(),
                tips: vec![
                    "Visit Sanctuary vendors to restock ammo, compare gear, and sell extra loot.",
                    "Use the central Fast Travel station to deploy to unlocked frontier zones.",
                    "Invest skill points in Motion, Harmony, or Cataclysm to tailor Maya's Phaselock.",
                ],
                accent_rgba: HUD_ACCENT_GOLD,
            },
            VerticalSliceLoadingMap::ThreeHornsDivide => Self {
                package_stem: "Ice_P".to_string(),
                title: "THREE HORNS - DIVIDE".to_string(),
                region_subtitle: "FROZEN BASIN - CATCH-A-RIDE CROSSING".to_string(),
                tips: vec![
                    "Wide snow flats reward steady mid-range aim and smart cover spacing.",
                    "Shock damage strips enemy shields quickly before switching to another weapon.",
                    "Watch the ridgelines around bandit outposts for ambushes and roaming patrols.",
                ],
                accent_rgba: [118, 212, 255, 255],
            },
        }
    }

    /// Returns all four vertical-slice loading cards in campaign progression order (**UNVERIFIED**).
    pub fn all_vertical_slice_cards() -> [Self; 4] {
        [
            Self::for_vertical_slice(VerticalSliceLoadingMap::Glacial),
            Self::for_vertical_slice(VerticalSliceLoadingMap::SouthernShelf),
            Self::for_vertical_slice(VerticalSliceLoadingMap::Sanctuary),
            Self::for_vertical_slice(VerticalSliceLoadingMap::ThreeHornsDivide),
        ]
    }

    /// Resolves map-aware loading card metadata for any map package name, returning a dedicated
    /// card for `Glacial_P`, `SouthernShelf_P`, `Sanctuary_P`, and `Ice_P` and a clean fallback
    /// card for any other map (**UNVERIFIED**).
    pub fn for_map(map_name: &str) -> Self {
        if let Some(known) = VerticalSliceLoadingMap::from_map_name(map_name) {
            return Self::for_vertical_slice(known);
        }
        let stem = normalize_map_stem(map_name);
        let package_stem = if stem.is_empty() {
            "PANDORA".to_string()
        } else {
            stem.to_string()
        };
        Self {
            package_stem,
            title: friendly_map_title(map_name),
            region_subtitle: "DIGISTRUCT FAST TRAVEL".to_string(),
            tips: vec![
                DEFAULT_LOADING_TIP,
                "Activate your action skill early in tough fights to control the battlefield.",
                "Match elemental weapons to shield, flesh, and armor defenses for faster kills.",
            ],
            accent_rgba: HUD_BORDER_CYAN,
        }
    }

    fn for_title_or_map(title_or_map: &str) -> Self {
        if let Some(known) = VerticalSliceLoadingMap::from_title_or_map(title_or_map) {
            return Self::for_vertical_slice(known);
        }
        Self::for_map(title_or_map)
    }

    /// Selects a loading tip by index with wraparound, falling back safely if `tips` is empty.
    pub fn tip_at(&self, index: usize) -> &'static str {
        if self.tips.is_empty() {
            DEFAULT_LOADING_TIP
        } else {
            self.tips[index % self.tips.len()]
        }
    }

    /// Selects the active rotating loading tip for `elapsed_sec` and `rotate_every_sec` with
    /// full NaN/Inf and non-positive guards (**UNVERIFIED**).
    pub fn tip_for_elapsed(&self, elapsed_sec: f32, rotate_every_sec: f32) -> &'static str {
        if self.tips.is_empty() {
            return DEFAULT_LOADING_TIP;
        }
        let slot = elapsed_tip_slot(elapsed_sec, rotate_every_sec);
        self.tip_at(slot)
    }
}

fn normalize_map_stem(map_name: &str) -> &str {
    let trimmed = map_name.trim();
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    stem.strip_suffix(".upk")
        .or_else(|| stem.strip_suffix(".UPK"))
        .unwrap_or(stem)
}

/// Formats elapsed loading time as `MM:SS.T` with NaN/Inf/negative clamping using pure integer
/// arithmetic (N6 compliant; **UNVERIFIED** host display helper).
pub fn format_loading_elapsed(elapsed_sec: f32) -> String {
    format_elapsed_timer(elapsed_sec)
}

/// Formats elapsed loading time as `MM:SS.T` using pure integer arithmetic (N6 compliant).
fn format_elapsed_timer(elapsed_sec: f32) -> String {
    let mut out = String::with_capacity(8);
    format_elapsed_timer_into(elapsed_sec, &mut out);
    out
}

fn format_elapsed_timer_into(elapsed_sec: f32, dst: &mut String) {
    let clamped = if elapsed_sec.is_finite() && elapsed_sec > 0.0 {
        elapsed_sec.min(5999.9)
    } else {
        0.0
    };
    let tenths_total = ((clamped * 10.0).floor() as u32).min(59_999);
    let tenths = tenths_total % 10;
    let total_secs = tenths_total / 10;
    let secs = total_secs % 60;
    let mins = total_secs / 60;
    let _ = write!(dst, "{mins:02}:{secs:02}.{tenths}");
}

/// Compact 5x7 ASCII bitmap glyph rows (bit 4 = leftmost pixel, bit 0 = rightmost pixel).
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
        '&' => [0b01100, 0b10010, 0b10100, 0b01000, 0b10101, 0b10010, 0b01101],
        '/' => [0b00001, 0b00010, 0b00010, 0b00100, 0b01000, 0b01000, 0b10000],
        ':' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b00000],
        ';' => [0b00000, 0b00100, 0b00100, 0b00000, 0b00100, 0b00100, 0b01000],
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '-' | '—' | '–' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '+' => [0b00000, 0b00100, 0b00100, 0b11111, 0b00100, 0b00100, 0b00000],
        '=' => [0b00000, 0b00000, 0b11111, 0b00000, 0b11111, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '?' => [0b01110, 0b10001, 0b00001, 0b00110, 0b00100, 0b00000, 0b00100],
        '\'' => [0b00100, 0b00100, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
        '"' => [0b01010, 0b01010, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
        '%' => [0b11001, 0b11010, 0b00010, 0b00100, 0b01000, 0b01011, 0b10011],
        ',' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00110, 0b00100, 0b01000],
        '[' => [0b01110, 0b01000, 0b01000, 0b01000, 0b01000, 0b01000, 0b01110],
        ']' => [0b01110, 0b00010, 0b00010, 0b00010, 0b00010, 0b00010, 0b01110],
        '(' => [0b00010, 0b00100, 0b01000, 0b01000, 0b01000, 0b00100, 0b00010],
        ')' => [0b01000, 0b00100, 0b00010, 0b00010, 0b00010, 0b00100, 0b01000],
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

fn fit_text_into(text: &str, max_chars: usize, dst: &mut String) {
    dst.clear();
    let count = text.chars().count();
    if count <= max_chars {
        dst.push_str(text);
        return;
    }
    if max_chars >= 4 {
        for ch in text.chars().take(max_chars - 3) {
            dst.push(ch);
        }
        dst.push_str("...");
    } else {
        for ch in text.chars().take(max_chars) {
            dst.push(ch);
        }
    }
}

/// Splits `text` into at most two clean word-wrapped slices fitting `max_chars` per line without
/// allocating on the heap.
fn wrap_two_lines(text: &str, max_chars: usize) -> (&str, Option<&str>) {
    let trimmed = text.trim();
    if trimmed.is_empty() || max_chars == 0 {
        return ("", None);
    }
    let total_chars = trimmed.chars().count();
    if total_chars <= max_chars {
        return (trimmed, None);
    }
    // Find the last ASCII space boundary at or before `max_chars`.
    let mut split_byte: Option<usize> = None;
    let mut hard_byte = trimmed.len();
    for (ci, (bi, ch)) in trimmed.char_indices().enumerate() {
        if ci == max_chars {
            hard_byte = bi;
            break;
        }
        if ch.is_whitespace() && ci > 0 {
            split_byte = Some(bi);
        }
    }
    let cut = split_byte.unwrap_or(hard_byte);
    let line1 = trimmed[..cut].trim_end();
    let rest = trimmed[cut..].trim_start();
    if rest.is_empty() {
        (line1, None)
    } else {
        (line1, Some(rest))
    }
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

/// Pushes high-contrast comic-outlined typography (8-way expanded ink outline + subtle drop shadow
/// + bold foreground pass) so loading screen labels remain crisp over bright snow or fiery art
/// (**UNVERIFIED** host rendering).
fn push_outlined_text(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    scale: f32,
    text: &str,
    color: [u8; 4],
) {
    if text.is_empty() {
        return;
    }
    let outline_pad = (scale * 0.42).clamp(0.85, 2.2);
    let shadow = (scale * 0.65).clamp(1.0, 2.6);
    push_bitmap_text_runs(
        out,
        x0 + shadow,
        y0 + shadow,
        scale,
        outline_pad * 0.4,
        text,
        HUD_TEXT_SHADOW,
    );
    push_bitmap_text_runs(out, x0, y0, scale, outline_pad, text, HUD_TEXT_OUTLINE);
    push_bitmap_text_runs(out, x0, y0, scale, 0.0, text, color);
}

/// Draws a dark comic-bordered diagonal/stepped left accent ribbon along `[x0, y0..y1]`
/// (**UNVERIFIED** BL2-inspired comic banner trim).
fn push_angled_comic_ribbon(
    out: &mut Vec<Rect>,
    x0: f32,
    y0: f32,
    y1: f32,
    ribbon_w: f32,
    slant_px: f32,
    accent: [u8; 4],
) {
    let steps = 6usize;
    let h = (y1 - y0).max(1.0);
    let slice_h = h / (steps as f32);
    for i in 0..steps {
        let t = (i as f32) / ((steps - 1) as f32);
        let dx = slant_px * (1.0 - t);
        let sy0 = y0 + (i as f32) * slice_h;
        let sy1 = if i + 1 == steps {
            y1
        } else {
            sy0 + slice_h + 0.5
        };
        let rx0 = x0 + dx;
        out.push(Rect::new(
            rx0 - 1.5,
            sy0,
            rx0 + ribbon_w + 1.5,
            sy1,
            HUD_COMIC_INK,
        ));
        out.push(Rect::new(rx0, sy0, rx0 + ribbon_w, sy1, accent));
    }
}

/// Draws a crisp line segment approximated by compact overlapping axis-aligned stamp quads
/// (pure `ow_core::num` math, N3 compliant; **UNVERIFIED** host UI geometry).
fn push_outlined_segment(
    out: &mut Vec<Rect>,
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    thickness: f32,
    ink_pad: f32,
    color: [u8; 4],
) {
    let dx = bx - ax;
    let dy = by - ay;
    let dist = sqrt_f64(f64::from(dx) * f64::from(dx) + f64::from(dy) * f64::from(dy)) as f32;
    let half = (thickness * 0.5).max(0.75);
    let step = (thickness * 0.55).max(1.0);
    let count = ((dist / step).ceil() as usize).clamp(1, 24);
    if ink_pad > 0.0 {
        let oh = half + ink_pad;
        for i in 0..=count {
            let t = (i as f32) / (count as f32);
            let px = ax + dx * t;
            let py = ay + dy * t;
            out.push(Rect::new(px - oh, py - oh, px + oh, py + oh, HUD_COMIC_INK));
        }
    }
    for i in 0..=count {
        let t = (i as f32) / (count as f32);
        let px = ax + dx * t;
        let py = ay + dy * t;
        out.push(Rect::new(px - half, py - half, px + half, py + half, color));
    }
}

/// Draws an iconic animated Vault-symbol geometric spinner (comic-inked circular disk, outer gold
/// Vault ring, inner inverted-V Vault arch, and smoothly orbiting digistruct arc driven by
/// `elapsed_sec`; **UNVERIFIED** host stand-in geometry).
fn push_vault_spinner(
    out: &mut Vec<Rect>,
    cx: f32,
    cy: f32,
    radius: f32,
    elapsed_sec: f32,
    accent: [u8; 4],
) {
    if !radius.is_finite() || radius < 8.0 {
        return;
    }
    let safe_t = if elapsed_sec.is_finite() && elapsed_sec >= 0.0 {
        elapsed_sec % SHADER_TIME_WRAP_SEC
    } else {
        0.0
    };

    // 1. Dark circular comic-ink backing disk (10 horizontal bands using sqrt_f64).
    let bands = 10usize;
    let outer_r = radius + 2.5;
    let band_h = (outer_r * 2.0) / (bands as f32);
    for i in 0..bands {
        let y0 = cy - outer_r + (i as f32) * band_h;
        let y1 = y0 + band_h + 0.5;
        let dy = ((y0 + y1) * 0.5) - cy;
        let r2 = f64::from(outer_r) * f64::from(outer_r) - f64::from(dy) * f64::from(dy);
        if r2 > 0.0 {
            let hw = sqrt_f64(r2) as f32;
            out.push(Rect::new(cx - hw, y0, cx + hw, y1, HUD_COMIC_INK));
            let inner_hw = (hw - 2.0).max(0.0);
            if inner_hw > 0.5 {
                out.push(Rect::new(
                    cx - inner_hw,
                    y0 + 0.5,
                    cx + inner_hw,
                    y1 - 0.5,
                    HUD_SPINNER_DISK,
                ));
            }
        }
    }

    // 2. Static outer Vault ring segments + animated orbiting energy arc.
    let ring_r = radius * 0.84;
    let seg_count = 20usize;
    let spin_angle = f64::from(safe_t) * 3.1;
    let dot_half = (radius * 0.11).clamp(1.5, 3.6);
    for i in 0..seg_count {
        let frac = (i as f64) / (seg_count as f64);
        let angle = frac * std::f64::consts::TAU;
        let px = cx + (cos_f64(angle) as f32) * ring_r;
        let py = cy + (sin_f64(angle) as f32) * ring_r;
        out.push(Rect::new(
            px - dot_half,
            py - dot_half,
            px + dot_half,
            py + dot_half,
            HUD_SPINNER_RING_DIM,
        ));
    }

    // Orbiting bright digistruct sweep (7 trailing pips rotating smoothly around the rim).
    let sweep_r = radius * 0.96;
    for k in 0..7usize {
        let trail = (k as f64) * 0.24;
        let angle = spin_angle - trail;
        let px = cx + (cos_f64(angle) as f32) * sweep_r;
        let py = cy + (sin_f64(angle) as f32) * sweep_r;
        let pip_half = (dot_half * (1.25 - (k as f32) * 0.11)).max(1.2);
        let col = if k <= 1 {
            HUD_SPINNER_ARC_BRIGHT
        } else if k <= 3 {
            HUD_BORDER_CYAN
        } else {
            accent
        };
        out.push(Rect::new(
            px - pip_half - 0.8,
            py - pip_half - 0.8,
            px + pip_half + 0.8,
            py + pip_half + 0.8,
            HUD_COMIC_INK,
        ));
        out.push(Rect::new(
            px - pip_half,
            py - pip_half,
            px + pip_half,
            py + pip_half,
            col,
        ));
    }

    // 3. Iconic Vault arch (`/\`) inside the ring in Borderlands gold with comic ink outline.
    let strut_w = (radius * 0.17).clamp(2.2, 5.2);
    let apex_x = cx;
    let apex_y = cy - radius * 0.66;
    let left_foot_x = cx - radius * 0.56;
    let right_foot_x = cx + radius * 0.56;
    let foot_y = cy + radius * 0.54;
    push_outlined_segment(
        out,
        left_foot_x,
        foot_y,
        apex_x,
        apex_y,
        strut_w,
        1.1,
        HUD_ACCENT_GOLD,
    );
    push_outlined_segment(
        out,
        right_foot_x,
        foot_y,
        apex_x,
        apex_y,
        strut_w,
        1.1,
        HUD_ACCENT_GOLD,
    );
    // Center Vault keystone chevron bar.
    let bar_y = cy + radius * 0.12;
    let bar_hw = radius * 0.24;
    let bar_hh = (strut_w * 0.42).max(1.2);
    out.push(Rect::new(
        cx - bar_hw - 1.0,
        bar_y - bar_hh - 1.0,
        cx + bar_hw + 1.0,
        bar_y + bar_hh + 1.0,
        HUD_COMIC_INK,
    ));
    out.push(Rect::new(
        cx - bar_hw,
        bar_y - bar_hh,
        cx + bar_hw,
        bar_y + bar_hh,
        accent,
    ));
}

fn clamp_rects_in_place(rects: &mut Vec<Rect>, width: u32, height: u32) {
    let (w, h) = (width as f32, height as f32);
    rects.retain_mut(|r| {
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

struct PanelMetrics {
    ui_scale: f32,
    margin_x: f32,
    split_two_col: bool,
    x0: f32,
    x1: f32,
    y0: f32,
    y1: f32,
    panel_w: f32,
    panel_h: f32,
}

fn compute_panel_metrics(width: u32, height: u32) -> PanelMetrics {
    let (w, h) = (width as f32, height as f32);
    let ui_scale = (h / 720.0).clamp(0.65, 1.65);
    let margin_x = (w * 0.045).clamp(14.0, 68.0);
    let margin_bottom = (h * 0.045).clamp(12.0, 48.0);
    let usable_w = (w - margin_x * 2.0).max(1.0);
    // Standard and widescreen viewports (`>= 720 px`) use Borderlands 2's authentic two-column
    // lower shelf: bottom-left zone title + loading bar paired with a bottom-right weapon-card /
    // Vault-symbol tip frame. Narrow viewports stack cleanly so nothing clips.
    let split_two_col = width >= 720 && height >= 420;
    let panel_w = if split_two_col {
        (usable_w * 0.54)
            .min(760.0 * ui_scale)
            .max(300.0_f32.min(usable_w))
            .min(usable_w)
    } else {
        usable_w.min(1280.0 * ui_scale).max(1.0)
    };
    let panel_h = (138.0 * ui_scale).clamp(78.0, (h * 0.34).max(78.0));
    let x0 = margin_x.min((w - panel_w).max(0.0));
    let x1 = (x0 + panel_w).min(w);
    let y1 = (h - margin_bottom).max(panel_h);
    let y0 = (y1 - panel_h).max(4.0);
    PanelMetrics {
        ui_scale,
        margin_x,
        split_two_col,
        x0,
        x1,
        y0,
        y1,
        panel_w,
        panel_h,
    }
}

fn build_hud_rects_into(
    out: &mut Vec<Rect>,
    text_scratch: &mut String,
    viewport: (u32, u32),
    snapshot: &LoadingSnapshot,
    elapsed_sec: f32,
    accent: [u8; 4],
) {
    out.clear();
    let (width, height) = viewport;
    if width == 0 || height == 0 {
        return;
    }
    let m = compute_panel_metrics(width, height);
    let ink = (2.5 * m.ui_scale).clamp(1.5, 4.0);

    // Outer heavy comic-book ink frame + dark high-contrast semi-transparent banner body.
    out.push(Rect::new(
        m.x0 - ink,
        m.y0 - ink,
        m.x1 + ink,
        m.y1 + ink,
        HUD_COMIC_INK,
    ));
    out.push(Rect::new(m.x0, m.y0, m.x1, m.y1, HUD_PANEL_BG));
    out.push(Rect::new(
        m.x0 + 5.0 * m.ui_scale,
        m.y0 + 3.0,
        m.x1 - 3.0,
        m.y1 - 3.0,
        HUD_PANEL_INNER,
    ));

    // Top cyan comic highlight, bottom dim rim, right rim, and top-right chamfered gold bracket.
    out.push(Rect::new(m.x0, m.y0, m.x1, m.y0 + 2.5, HUD_BORDER_CYAN));
    out.push(Rect::new(m.x0, m.y1 - 2.0, m.x1, m.y1, HUD_BORDER_DIM));
    out.push(Rect::new(m.x1 - 2.0, m.y0, m.x1, m.y1, HUD_BORDER_DIM));
    let corner_len = (34.0 * m.ui_scale).min(m.panel_w * 0.22);
    out.push(Rect::new(
        m.x1 - corner_len,
        m.y0,
        m.x1,
        m.y0 + 3.5,
        HUD_ACCENT_GOLD,
    ));

    // Angled stepped comic accent ribbon along the left edge of the banner.
    let ribbon_w = (6.0 * m.ui_scale).clamp(4.0, 9.0);
    let slant_px = (5.0 * m.ui_scale).clamp(2.0, 8.0);
    push_angled_comic_ribbon(out, m.x0, m.y0, m.y1, ribbon_w, slant_px, HUD_ACCENT_GOLD);

    let pad_x = (24.0 * m.ui_scale).min(m.panel_w * 0.08);
    let pad_y = (14.0 * m.ui_scale).min(m.panel_h * 0.13);
    let inner_x0 = m.x0 + pad_x;
    let inner_x1 = (m.x1 - pad_x).max(inner_x0 + 1.0);
    let inner_w = (inner_x1 - inner_x0).max(1.0);

    // Animated Vault-symbol geometric spinner inside the left emblem bay when space allows.
    let show_spinner = m.panel_w >= 260.0 && m.panel_h >= 72.0;
    let spinner_r = (21.0 * m.ui_scale).clamp(11.0, (m.panel_h * 0.22).max(11.0));
    let header_x0 = if show_spinner {
        let spinner_cx = inner_x0 + spinner_r + 2.0;
        let spinner_cy = m.y0 + pad_y + spinner_r + 1.0;
        push_vault_spinner(out, spinner_cx, spinner_cy, spinner_r, elapsed_sec, accent);
        inner_x0 + spinner_r * 2.0 + (16.0 * m.ui_scale)
    } else {
        inner_x0
    };
    let header_w = (inner_x1 - header_x0).max(32.0);

    // Top row: Bold comic-outlined Map Title (left) + Elapsed Timer (right).
    let title_scale = (3.1 * m.ui_scale).clamp(1.6, 4.6);
    let sub_scale = (1.55 * m.ui_scale).clamp(1.0, 2.4);
    let stage_scale = (1.8 * m.ui_scale).clamp(1.1, 2.8);

    text_scratch.clear();
    text_scratch.push_str("ELAPSED ");
    format_elapsed_timer_into(elapsed_sec, text_scratch);
    let timer_w = text_width_5x7(text_scratch, sub_scale);
    let title_y = m.y0 + pad_y;
    push_outlined_text(
        out,
        (inner_x1 - timer_w).max(header_x0),
        title_y + (7.0 * title_scale - 7.0 * sub_scale) * 0.5,
        sub_scale,
        text_scratch,
        HUD_ACCENT_GOLD,
    );

    let title_max_w = (header_w - timer_w - 16.0 * m.ui_scale).max(40.0);
    let title_max_chars = ((title_max_w + title_scale) / (6.0 * title_scale))
        .floor()
        .max(4.0) as usize;
    let title_raw = snapshot.map_title.trim();
    if title_raw.is_empty() {
        text_scratch.clear();
        text_scratch.push_str("LOADING");
    } else {
        fit_text_into(title_raw, title_max_chars, text_scratch);
    }
    push_outlined_text(out, header_x0, title_y, title_scale, text_scratch, HUD_TEXT_TITLE);

    // Region subtitle directly beneath the map title.
    let sub_y = title_y + 7.0 * title_scale + (7.5 * m.ui_scale);
    let sub_raw = snapshot.subtitle.trim();
    if !sub_raw.is_empty() {
        let sub_max_chars = ((header_w + sub_scale) / (6.0 * sub_scale))
            .floor()
            .max(4.0) as usize;
        fit_text_into(sub_raw, sub_max_chars, text_scratch);
        push_outlined_text(
            out,
            header_x0,
            sub_y,
            sub_scale,
            text_scratch,
            HUD_TEXT_SUBTITLE,
        );
    }

    // Bottom section: Phase caption + percentage + comic-bordered segmented progress bar.
    let bar_h = (17.0 * m.ui_scale).clamp(9.0, 26.0);
    let bar_y1 = (m.y1 - pad_y).max(m.y0 + bar_h + 4.0);
    let bar_y0 = bar_y1 - bar_h;

    let frac = clamp_unit_fraction(snapshot.fraction);
    let pct = ((frac * 100.0) + 0.5).floor().clamp(0.0, 100.0) as u32;

    text_scratch.clear();
    let _ = write!(text_scratch, "{pct}%");
    let pct_w = text_width_5x7(text_scratch, stage_scale);

    let stage_y = (bar_y0 - 7.0 * stage_scale - 7.0 * m.ui_scale)
        .max(sub_y + 7.0 * sub_scale + 4.0);
    push_outlined_text(
        out,
        (inner_x1 - pct_w).max(inner_x0),
        stage_y,
        stage_scale,
        text_scratch,
        HUD_TEXT_TITLE,
    );

    let stage_max_w = (inner_w - pct_w - 14.0 * m.ui_scale).max(40.0);
    let stage_max_chars = ((stage_max_w + stage_scale) / (6.0 * stage_scale))
        .floor()
        .max(4.0) as usize;
    let stage_raw = snapshot.stage_text.trim();
    if stage_raw.is_empty() {
        text_scratch.clear();
        text_scratch.push_str("LOADING...");
    } else {
        fit_text_into(stage_raw, stage_max_chars, text_scratch);
    }
    push_outlined_text(out, inner_x0, stage_y, stage_scale, text_scratch, HUD_TEXT_STAGE);

    // Comic ink outer frame + recessed progress bar track.
    out.push(Rect::new(
        inner_x0 - 1.5,
        bar_y0 - 1.5,
        inner_x1 + 1.5,
        bar_y1 + 1.5,
        HUD_COMIC_INK,
    ));
    out.push(Rect::new(inner_x0, bar_y0, inner_x1, bar_y1, HUD_BAR_TRACK));
    out.push(Rect::new(
        inner_x0,
        bar_y0,
        inner_x1,
        bar_y0 + 1.5,
        HUD_BORDER_CYAN,
    ));
    out.push(Rect::new(
        inner_x0,
        bar_y1 - 1.5,
        inner_x1,
        bar_y1,
        HUD_BORDER_DIM,
    ));
    out.push(Rect::new(
        inner_x0,
        bar_y0,
        inner_x0 + 1.5,
        bar_y1,
        HUD_BORDER_CYAN,
    ));
    out.push(Rect::new(
        inner_x1 - 1.5,
        bar_y0,
        inner_x1,
        bar_y1,
        HUD_BORDER_CYAN,
    ));

    let fill_pad = 2.0;
    let fill_x0 = inner_x0 + fill_pad;
    let fill_max_w = (inner_w - fill_pad * 2.0).max(0.0);
    let fill_y0 = bar_y0 + fill_pad;
    let fill_y1 = (bar_y1 - fill_pad).max(fill_y0 + 1.0);
    let fill_w = fill_max_w * frac;
    if fill_w > 0.5 {
        let fill_x1 = fill_x0 + fill_w;
        out.push(Rect::new(
            fill_x0,
            fill_y0,
            fill_x1,
            fill_y1,
            HUD_BAR_FILL_START,
        ));
        // Subtle glossy top bevel across filled progress bar.
        let hi_y1 = fill_y0 + ((fill_y1 - fill_y0) * 0.35).max(1.0);
        out.push(Rect::new(
            fill_x0,
            fill_y0,
            fill_x1,
            hi_y1,
            HUD_BAR_FILL_HIGHLIGHT,
        ));
        // Bright cyan leading tip on the progress bar.
        let tip_w = (10.0 * m.ui_scale).min(fill_w);
        out.push(Rect::new(
            fill_x1 - tip_w,
            fill_y0,
            fill_x1,
            fill_y1,
            HUD_BAR_FILL_TIP,
        ));
    }

    // Quartile tick dividers (`25%`, `50%`, `75%`) for crisp Borderlands HUD segmentation.
    if fill_max_w > 48.0 {
        for q in 1..4usize {
            let tx = fill_x0 + fill_max_w * ((q as f32) * 0.25);
            out.push(Rect::new(tx - 0.75, fill_y0, tx + 0.75, fill_y1, HUD_BAR_TICK));
        }
    }

    // Animated sweeping digistruct shimmer across the track so 60 FPS liveness is always visible.
    if fill_max_w > 8.0 {
        let safe_t = if elapsed_sec.is_finite() && elapsed_sec >= 0.0 {
            elapsed_sec
        } else {
            0.0
        };
        let sweep_phase = (safe_t * 0.55).fract();
        let shimmer_w = (fill_max_w * 0.14).clamp(18.0, 120.0);
        let shimmer_x0 = fill_x0 + sweep_phase * (fill_max_w + shimmer_w) - shimmer_w;
        let shimmer_x1 = shimmer_x0 + shimmer_w;
        let clip_x0 = shimmer_x0.max(fill_x0);
        let clip_x1 = shimmer_x1.min(fill_x0 + fill_max_w);
        if clip_x1 > clip_x0 + 1.0 {
            out.push(Rect::new(
                clip_x0,
                fill_y0,
                clip_x1,
                fill_y1,
                HUD_BAR_SHIMMER,
            ));
        }
    }

    clamp_rects_in_place(out, width, height);
}

/// Splits `text` into up to three clean word-wrapped slices fitting `max_chars` per line without
/// heap allocations (used by the right-side Borderlands weapon-card tip frame).
fn wrap_three_lines(text: &str, max_chars: usize) -> (&str, Option<&str>, Option<&str>) {
    let (l1, rest1) = wrap_two_lines(text, max_chars);
    match rest1 {
        None => (l1, None, None),
        Some(r1) => {
            let (l2, l3) = wrap_two_lines(r1, max_chars);
            (l1, Some(l2), l3)
        }
    }
}

fn append_tip_banner_into(
    out: &mut Vec<Rect>,
    text_scratch: &mut String,
    viewport: (u32, u32),
    tip: Option<&str>,
    elapsed_sec: f32,
    accent: [u8; 4],
) {
    let Some(tip_text) = tip.map(str::trim).filter(|s| !s.is_empty()) else {
        return;
    };
    let (width, height) = viewport;
    if width == 0 || height == 0 {
        return;
    }
    let m = compute_panel_metrics(width, height);
    let ink = (2.2 * m.ui_scale).clamp(1.5, 3.5);
    let start_len = out.len();

    if m.split_two_col {
        // Authentic Borderlands 2 right-side rotating Vault-symbol / weapon-card tip frame
        // anchored over the bottom-right ink-splatter zone (`UNVERIFIED` host layout stand-in).
        let w = width as f32;
        let h = height as f32;
        let card_gap = (22.0 * m.ui_scale).clamp(12.0, 36.0);
        let right_edge = (w - m.margin_x).min(w - 4.0);
        let avail_w = (right_edge - (m.x1 + card_gap)).max(0.0);
        if avail_w >= 210.0 {
            let card_w = avail_w.min(540.0 * m.ui_scale);
            let card_x1 = right_edge;
            let card_x0 = (card_x1 - card_w).max(m.x1 + card_gap);
            let card_h = (m.panel_h + 22.0 * m.ui_scale).clamp(112.0, (h * 0.36).max(112.0));
            let card_y1 = m.y1;
            let card_y0 = (card_y1 - card_h).max(4.0);

            // Outer heavy comic ink frame + dark weapon-card body + recessed inner card panel.
            out.push(Rect::new(
                card_x0 - ink,
                card_y0 - ink,
                card_x1 + ink,
                card_y1 + ink,
                HUD_COMIC_INK,
            ));
            out.push(Rect::new(card_x0, card_y0, card_x1, card_y1, HUD_TIP_BG));
            out.push(Rect::new(
                card_x0 + 5.0 * m.ui_scale,
                card_y0 + 3.0,
                card_x1 - 3.0,
                card_y1 - 3.0,
                HUD_PANEL_INNER,
            ));

            // Top manufacturer-card gold & cyan header strip + angled left comic stripe.
            out.push(Rect::new(
                card_x0,
                card_y0,
                card_x1,
                card_y0 + 2.5,
                HUD_ACCENT_GOLD,
            ));
            out.push(Rect::new(
                card_x0,
                card_y1 - 2.0,
                card_x1,
                card_y1,
                HUD_BORDER_DIM,
            ));
            out.push(Rect::new(
                card_x1 - 2.0,
                card_y0,
                card_x1,
                card_y1,
                HUD_BORDER_CYAN,
            ));
            push_angled_comic_ribbon(
                out,
                card_x0,
                card_y0,
                card_y1,
                (5.5 * m.ui_scale).clamp(3.5, 8.0),
                (4.0 * m.ui_scale).clamp(2.0, 6.5),
                HUD_BORDER_CYAN,
            );

            let pad_x = (16.0 * m.ui_scale).clamp(10.0, 26.0);
            let pad_y = (10.0 * m.ui_scale).clamp(6.0, 18.0);
            let header_h = (30.0 * m.ui_scale).clamp(22.0, 44.0);
            let header_y0 = card_y0 + pad_y * 0.65;
            let header_y1 = header_y0 + header_h;

            // High-contrast Borderlands gold `"VAULT TIP"` badge on top-left of card header.
            let tip_scale = (1.45 * m.ui_scale).clamp(1.0, 2.1);
            let badge_scale = (tip_scale * 0.92).clamp(0.95, 1.9);
            let badge_label = "VAULT TIP";
            let badge_text_w = text_width_5x7(badge_label, badge_scale);
            let badge_w = (badge_text_w + 14.0 * m.ui_scale).min(card_w * 0.62);
            let badge_h = (7.0 * badge_scale + 8.0 * m.ui_scale).min(header_h);
            let badge_x0 = card_x0 + pad_x;
            let badge_y0 = header_y0 + (header_h - badge_h).max(0.0) * 0.5;
            out.push(Rect::new(
                badge_x0 - 1.5,
                badge_y0 - 1.5,
                badge_x0 + badge_w + 1.5,
                badge_y0 + badge_h + 1.5,
                HUD_COMIC_INK,
            ));
            out.push(Rect::new(
                badge_x0,
                badge_y0,
                badge_x0 + badge_w,
                badge_y0 + badge_h,
                HUD_ACCENT_GOLD,
            ));
            push_bitmap_text_runs(
                out,
                badge_x0 + (badge_w - badge_text_w).max(0.0) * 0.5,
                badge_y0 + (badge_h - 7.0 * badge_scale).max(0.0) * 0.5,
                badge_scale,
                0.0,
                badge_label,
                HUD_BADGE_TEXT,
            );

            // Right-side rotating Vault-symbol emblem inside the card header corner.
            let card_spinner_r = (header_h * 0.46).clamp(9.0, 20.0);
            let card_spinner_cx = card_x1 - pad_x - card_spinner_r;
            let card_spinner_cy = header_y0 + header_h * 0.5;
            if card_spinner_cx - card_spinner_r > badge_x0 + badge_w + 8.0 {
                push_vault_spinner(
                    out,
                    card_spinner_cx,
                    card_spinner_cy,
                    card_spinner_r,
                    elapsed_sec * 1.15,
                    accent,
                );
            }

            // Weapon-card divider rule beneath header.
            let div_y = header_y1 + (5.0 * m.ui_scale);
            out.push(Rect::new(
                card_x0 + pad_x,
                div_y,
                card_x1 - pad_x,
                div_y + 1.5,
                HUD_BORDER_DIM,
            ));

            // Up to 3 clean word-wrapped lines of bold comic-outlined tip text.
            let body_x0 = card_x0 + pad_x;
            let body_w = (card_x1 - pad_x - body_x0).max(24.0);
            let max_chars = ((body_w + tip_scale) / (6.0 * tip_scale))
                .floor()
                .max(8.0) as usize;
            let (l1, l2_opt, l3_opt) = wrap_three_lines(tip_text, max_chars);
            let line_h = 7.0 * tip_scale;
            let line_gap = (6.0 * m.ui_scale).clamp(3.0, 9.0);
            let mut cur_y = div_y + (9.0 * m.ui_scale);

            for line in [Some(l1), l2_opt, l3_opt].into_iter().flatten() {
                if cur_y + line_h > card_y1 - pad_y * 0.5 {
                    break;
                }
                fit_text_into(line, max_chars, text_scratch);
                push_outlined_text(out, body_x0, cur_y, tip_scale, text_scratch, HUD_TEXT_TIP);
                cur_y += line_h + line_gap;
            }

            // Clamp newly appended weapon-card tip rects strictly inside the viewport.
            let mut write_idx = start_len;
            for read_idx in start_len..out.len() {
                let mut r = out[read_idx];
                if !(r.x0.is_finite()
                    && r.y0.is_finite()
                    && r.x1.is_finite()
                    && r.y1.is_finite())
                {
                    continue;
                }
                r.x0 = r.x0.clamp(0.0, w);
                r.x1 = r.x1.clamp(0.0, w);
                r.y0 = r.y0.clamp(0.0, h);
                r.y1 = r.y1.clamp(0.0, h);
                if r.x1 > r.x0 && r.y1 > r.y0 {
                    out[write_idx] = r;
                    write_idx += 1;
                }
            }
            out.truncate(write_idx);
            return;
        }
    }

    // Narrow-viewport fallback: comic-bordered tip banner stacked cleanly above the progress bar.
    let tip_scale = (1.55 * m.ui_scale).clamp(1.0, 2.2);
    let line_h = 7.0 * tip_scale;
    let line_gap = (5.0 * m.ui_scale).clamp(3.0, 8.0);
    let badge_w = (44.0 * m.ui_scale).clamp(30.0, 66.0);
    let pad_x = (14.0 * m.ui_scale).min(m.panel_w * 0.06);
    let body_x0 = m.x0 + pad_x + badge_w + (12.0 * m.ui_scale);
    let body_w = (m.x1 - pad_x - body_x0).max(24.0);
    let max_chars = ((body_w + tip_scale) / (6.0 * tip_scale))
        .floor()
        .max(6.0) as usize;

    let (line1, line2_opt) = wrap_two_lines(tip_text, max_chars);
    let num_lines = if line2_opt.is_some() { 2 } else { 1 };
    let pad_y = (8.0 * m.ui_scale).clamp(5.0, 14.0);
    let tip_h = if num_lines == 2 {
        (pad_y * 2.0 + line_h * 2.0 + line_gap).clamp(34.0, 68.0)
    } else {
        (pad_y * 2.0 + line_h).clamp(22.0, 44.0)
    };
    let gap = (9.0 * m.ui_scale).clamp(5.0, 15.0);
    let tip_y1 = (m.y0 - gap).max(tip_h + 4.0);
    let tip_y0 = (tip_y1 - tip_h).max(2.0);
    if tip_y1 <= tip_y0 + 4.0 || tip_y1 > m.y0 {
        return;
    }

    // Heavy comic ink outer frame + dark translucent tip strip + angled left accent.
    out.push(Rect::new(
        m.x0 - ink,
        tip_y0 - ink,
        m.x1 + ink,
        tip_y1 + ink,
        HUD_COMIC_INK,
    ));
    out.push(Rect::new(m.x0, tip_y0, m.x1, tip_y1, HUD_TIP_BG));
    out.push(Rect::new(m.x0, tip_y0, m.x1, tip_y0 + 1.8, HUD_BORDER_DIM));
    push_angled_comic_ribbon(
        out,
        m.x0,
        tip_y0,
        tip_y1,
        (5.0 * m.ui_scale).clamp(3.0, 7.0),
        (3.5 * m.ui_scale).clamp(1.5, 6.0),
        HUD_BORDER_CYAN,
    );

    // High-contrast gold `"TIP"` comic badge on the left.
    let badge_h = (line_h + 6.0 * m.ui_scale).min((tip_y1 - tip_y0 - 4.0).max(8.0));
    let badge_x0 = m.x0 + pad_x;
    let badge_y0 = tip_y0 + ((tip_y1 - tip_y0) - badge_h).max(0.0) * 0.5;
    out.push(Rect::new(
        badge_x0 - 1.5,
        badge_y0 - 1.5,
        badge_x0 + badge_w + 1.5,
        badge_y0 + badge_h + 1.5,
        HUD_COMIC_INK,
    ));
    out.push(Rect::new(
        badge_x0,
        badge_y0,
        badge_x0 + badge_w,
        badge_y0 + badge_h,
        HUD_ACCENT_GOLD,
    ));
    let badge_label = "TIP";
    let label_scale = (tip_scale * 0.92).clamp(0.95, 2.0);
    let label_w = text_width_5x7(badge_label, label_scale);
    let label_x = badge_x0 + (badge_w - label_w).max(0.0) * 0.5;
    let label_y = badge_y0 + (badge_h - 7.0 * label_scale).max(0.0) * 0.5;
    push_bitmap_text_runs(out, label_x, label_y, label_scale, 0.0, badge_label, HUD_BADGE_TEXT);

    // Bold comic-outlined tip body (1 or 2 word-wrapped lines).
    let block_h = if num_lines == 2 {
        line_h * 2.0 + line_gap
    } else {
        line_h
    };
    let line1_y = tip_y0 + ((tip_y1 - tip_y0) - block_h).max(0.0) * 0.5;
    fit_text_into(line1, max_chars, text_scratch);
    push_outlined_text(out, body_x0, line1_y, tip_scale, text_scratch, HUD_TEXT_TIP);

    if let Some(line2) = line2_opt {
        fit_text_into(line2, max_chars, text_scratch);
        push_outlined_text(
            out,
            body_x0,
            line1_y + line_h + line_gap,
            tip_scale,
            text_scratch,
            HUD_TEXT_TIP,
        );
    }

    // Clamp only the newly appended tip rects in-place without re-allocating.
    let (w, h) = (width as f32, height as f32);
    let mut write_idx = start_len;
    for read_idx in start_len..out.len() {
        let mut r = out[read_idx];
        if !(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()) {
            continue;
        }
        r.x0 = r.x0.clamp(0.0, w);
        r.x1 = r.x1.clamp(0.0, w);
        r.y0 = r.y0.clamp(0.0, h);
        r.y1 = r.y1.clamp(0.0, h);
        if r.x1 > r.x0 && r.y1 > r.y0 {
            out[write_idx] = r;
            write_idx += 1;
        }
    }
    out.truncate(write_idx);
}

/// Builds the bottom-band Borderlands 2-inspired comic HUD progress panel rectangles (angled
/// comic borders, animated Vault-symbol geometric spinner, bold outlined map title/subtitle/phase
/// caption, and segmented progress bar) inside [`OverlayRenderer`] at native resolution
/// (**UNVERIFIED** host visual stand-in).
///
/// Returns an empty [`OverlayRenderer`] for zero-sized viewports and clamps non-finite/out-of-range
/// progress and elapsed values safely.
pub fn build_hud_rects(
    viewport: (u32, u32),
    snapshot: &LoadingSnapshot,
    elapsed_sec: f32,
) -> OverlayRenderer {
    let (width, height) = viewport;
    if width == 0 || height == 0 {
        return OverlayRenderer::new();
    }
    let mut rects = Vec::with_capacity(1024);
    let mut text_scratch = String::with_capacity(128);
    build_hud_rects_into(
        &mut rects,
        &mut text_scratch,
        viewport,
        snapshot,
        elapsed_sec,
        HUD_BORDER_CYAN,
    );
    OverlayRenderer::from_rects(rects)
}

/// Builds the bottom-left HUD progress panel plus an optional comic-bordered right-side
/// rotating Vault-symbol / weapon-card tip frame (stacking above on narrow viewports) with
/// word-wrapped bold outlined typography (**UNVERIFIED**).
///
/// Preserves [`build_hud_rects`] behaviour when `tip` is `None` or whitespace-only, and clamps all
/// emitted rectangles strictly inside `(0..width, 0..height)`.
pub fn build_hud_rects_with_tip(
    viewport: (u32, u32),
    snapshot: &LoadingSnapshot,
    elapsed_sec: f32,
    tip: Option<&str>,
) -> OverlayRenderer {
    let (width, height) = viewport;
    if width == 0 || height == 0 {
        return OverlayRenderer::new();
    }
    let mut rects = Vec::with_capacity(1536);
    let mut text_scratch = String::with_capacity(256);
    build_hud_rects_into(
        &mut rects,
        &mut text_scratch,
        viewport,
        snapshot,
        elapsed_sec,
        HUD_BORDER_CYAN,
    );
    append_tip_banner_into(
        &mut rects,
        &mut text_scratch,
        viewport,
        tip,
        elapsed_sec,
        HUD_BORDER_CYAN,
    );
    OverlayRenderer::from_rects(rects)
}

/// GPU renderer for the live animated Borderlands 2 loading screen (aspect-preserving full-bleed
/// cooked `LT_*_SF.upk` map art or digistruct warp tunnel + comic-bordered lower-left zone title
/// & loading bar + right-side rotating Vault-symbol / weapon-card tip frame) with zero per-frame
/// heap or GPU churn (**UNVERIFIED** host visual stand-in).
pub struct LoadingScreenRenderer {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    _fallback_backdrop_tex: wgpu::Texture,
    fallback_backdrop_view: wgpu::TextureView,
    _backdrop_tex: Option<wgpu::Texture>,
    backdrop_size: (u32, u32),
    backdrop_display_aspect: Option<f32>,
    has_backdrop_tex: bool,
    bind_group: wgpu::BindGroup,
    overlay: Overlay,
    srgb_target: bool,
    started_at: Instant,
    anim_time_sec: f32,
    displayed_fraction: f32,
    has_rendered_frame: bool,
    tip_carousel_override: Option<LoadingTipCarousel>,
    // Reusable CPU scratch buffers keeping live loading frames strictly zero-allocation.
    snapshot_scratch: LoadingSnapshot,
    tip_scratch: String,
    hud_scratch: Vec<Rect>,
    text_scratch: String,
}

impl LoadingScreenRenderer {
    /// Compiles the self-contained WGSL backdrop shader and initializes persistent GPU/CPU buffers
    /// targeting `format` (handles both sRGB swapchains and linear offscreen test targets).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("loading screen digistruct tunnel shader"),
            source: wgpu::ShaderSource::Wgsl(DIGISTRUCT_TUNNEL_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loading screen uniforms layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(UNIFORMS_BYTES),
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
            label: Some("loading screen pipeline layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("loading screen digistruct tunnel"),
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
            label: Some("loading screen uniforms"),
            size: UNIFORMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("loading screen backdrop sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        // Zero-initialized 1x1 fallback texture bound when no custom map art is uploaded.
        let fallback_backdrop_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading screen fallback backdrop"),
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
        let fallback_backdrop_view =
            fallback_backdrop_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let bind_group = Self::create_bind_group(
            device,
            &bind_group_layout,
            &uniforms,
            &fallback_backdrop_view,
            &sampler,
        );
        let overlay = Overlay::new(device, format);
        Self {
            pipeline,
            bind_group_layout,
            uniforms,
            sampler,
            _fallback_backdrop_tex: fallback_backdrop_tex,
            fallback_backdrop_view,
            _backdrop_tex: None,
            backdrop_size: (16, 9),
            backdrop_display_aspect: None,
            has_backdrop_tex: false,
            bind_group,
            overlay,
            srgb_target: format.is_srgb(),
            started_at: Instant::now(),
            anim_time_sec: 0.0,
            displayed_fraction: 0.0,
            has_rendered_frame: false,
            tip_carousel_override: None,
            snapshot_scratch: LoadingSnapshot {
                map_title: String::with_capacity(96),
                subtitle: String::with_capacity(96),
                stage_text: String::with_capacity(96),
                fraction: 0.0,
            },
            tip_scratch: String::with_capacity(256),
            hud_scratch: Vec::with_capacity(HUD_SCRATCH_CAPACITY),
            text_scratch: String::with_capacity(256),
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
            label: Some("loading screen bind group"),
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

    /// Uploads an optional full-bleed sRGB RGBA8 map art texture rendered with aspect-preserving
    /// cover framing (`16:9` / `4:3` / `21:9` safe, zero stretching; **UNVERIFIED**). Returns
    /// `false` without altering state if dimensions are zero or `rgba.len() != width * height * 4`.
    pub fn set_backdrop_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> bool {
        self.set_backdrop_inner(device, queue, width, height, None, rgba)
    }

    /// Uploads a full-bleed sRGB RGBA8 map art texture with an explicit display aspect ratio
    /// override (used for cooked `LT_*_SF.upk` `2048x1024` Scaleform artworks authored for `16:9`).
    pub fn set_backdrop_with_aspect(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        display_aspect: f32,
        rgba: &[u8],
    ) -> bool {
        let override_aspect = if display_aspect.is_finite() && display_aspect > 0.01 {
            Some(display_aspect.clamp(0.1, 10.0))
        } else {
            None
        };
        self.set_backdrop_inner(device, queue, width, height, override_aspect, rgba)
    }

    fn set_backdrop_inner(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        display_aspect: Option<f32>,
        rgba: &[u8],
    ) -> bool {
        let Some(expected) = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
        else {
            return false;
        };
        if width == 0 || height == 0 || rgba.len() != expected {
            return false;
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading screen map backdrop"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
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
        self.bind_group = Self::create_bind_group(
            device,
            &self.bind_group_layout,
            &self.uniforms,
            &view,
            &self.sampler,
        );
        self._backdrop_tex = Some(tex);
        self.backdrop_size = (width, height);
        self.backdrop_display_aspect = display_aspect;
        self.has_backdrop_tex = true;
        true
    }

    /// Dynamically extracts and uploads the cooked map loading screen backdrop texture for
    /// `map_name` from `root_or_cooked` (`LT_<MapName>_SF.upk` -> `<Map>.upk` ->
    /// `LT_Generic_SF.upk` -> `Loader.upk` -> `Startup.upk`), returning `false` cleanly (leaving
    /// the animated blue/cyan digistruct warp tunnel active) when no backdrop texture is found.
    pub fn load_backdrop_from_install(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        root_or_cooked: &Path,
        map_name: &str,
    ) -> bool {
        let Some(tex) = load_map_loading_backdrop(root_or_cooked, map_name) else {
            return false;
        };
        self.set_backdrop_with_aspect(
            device,
            queue,
            tex.width,
            tex.height,
            tex.display_aspect,
            &tex.rgba,
        )
    }

    /// Clears any uploaded custom backdrop texture and reverts to the procedural digistruct tunnel.
    pub fn clear_backdrop_texture(&mut self, device: &wgpu::Device) {
        self._backdrop_tex = None;
        self.backdrop_size = (16, 9);
        self.backdrop_display_aspect = None;
        self.has_backdrop_tex = false;
        self.bind_group = Self::create_bind_group(
            device,
            &self.bind_group_layout,
            &self.uniforms,
            &self.fallback_backdrop_view,
            &self.sampler,
        );
    }

    /// Returns `true` when an uploaded map backdrop texture is active.
    pub fn has_backdrop_texture(&self) -> bool {
        self.has_backdrop_tex
    }

    /// Effective display aspect ratio of the bound backdrop texture (honoring the `16:9` override
    /// for cooked `2048x1024` `LT_*_SF.upk` textures).
    pub fn backdrop_display_aspect(&self) -> f32 {
        if let Some(aspect) = self.backdrop_display_aspect {
            aspect
        } else if self.backdrop_size.0 > 0 && self.backdrop_size.1 > 0 {
            (self.backdrop_size.0 as f32 / self.backdrop_size.1 as f32).clamp(0.1, 10.0)
        } else {
            LOADING_ART_ASPECT_16_9
        }
    }

    /// Returns `true` when `progress` is already ready within the `< 150 ms` instant-bypass
    /// window since this loading renderer started (**UNVERIFIED** host UX fast path).
    pub fn should_bypass_instant_load(&self, progress: &LoadingProgress) -> bool {
        should_bypass_for_instant_load_duration(self.started_at.elapsed(), progress.is_ready())
    }

    /// Installs an optional renderer-local tip carousel overriding `progress`'s rotating tips.
    pub fn set_tip_carousel(&mut self, carousel: Option<LoadingTipCarousel>) {
        self.tip_carousel_override = carousel;
    }

    /// Computes the active aspect-preserving full-bleed [`BackdropFraming`] for `viewport`.
    pub fn backdrop_framing(&self, viewport: (u32, u32)) -> Option<BackdropFraming> {
        let (vp_w, vp_h) = viewport;
        if vp_w == 0 || vp_h == 0 {
            return None;
        }
        let art_aspect = self.backdrop_display_aspect();
        Some(BackdropFraming {
            rect_px: [0.0, 0.0, vp_w as f32, vp_h as f32],
            uv_rect: compute_backdrop_uv_rect(viewport, art_aspect),
            viewport_aspect: (vp_w as f32 / vp_h as f32).clamp(0.1, 10.0),
        })
    }

    /// Wall-clock seconds elapsed since this loading renderer was created.
    pub fn elapsed_sec(&self) -> f32 {
        self.started_at.elapsed().as_secs_f32()
    }

    /// Accumulated animation clock in seconds (bounded and NaN-safe).
    pub fn anim_time_sec(&self) -> f32 {
        self.anim_time_sec
    }

    /// Current smoothed displayed progress fraction (`0.0..=1.0`).
    pub fn displayed_fraction(&self) -> f32 {
        self.displayed_fraction
    }

    /// Advances the internal animation timer safely, ignoring negative or non-finite steps.
    fn advance_anim(&mut self, dt_sec: f32) {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.anim_time_sec =
                (self.anim_time_sec + dt_sec.min(MAX_ANIM_DT_SEC)) % SHADER_TIME_WRAP_SEC;
        }
    }

    /// Encodes one loading screen frame (aspect-preserving full-bleed backdrop or digistruct warp
    /// tunnel + comic-bordered HUD progress overlay + Vault spinner + rotating tip banner) into
    /// `target`. Handles zero-sized viewports cleanly without encoding a pass.
    pub fn encode(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
        progress: &LoadingProgress,
    ) {
        self.encode_with_dt_sec(queue, encoder, target, size, dt.as_secs_f32(), progress);
    }

    /// Like [`LoadingScreenRenderer::encode`], accepting a raw `f32` frame delta so non-finite or
    /// negative deltas are clamped cleanly without panicking. Reuses all CPU scratch and GPU
    /// buffers across frames to keep per-frame heap/GPU churn at zero.
    pub fn encode_with_dt_sec(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt_sec: f32,
        progress: &LoadingProgress,
    ) {
        self.advance_anim(dt_sec);
        if size.0 == 0 || size.1 == 0 {
            return;
        }
        progress.snapshot_into(&mut self.snapshot_scratch);
        let target_frac = clamp_unit_fraction(self.snapshot_scratch.fraction);
        if !self.has_rendered_frame {
            self.displayed_fraction = target_frac;
            self.has_rendered_frame = true;
        } else {
            self.displayed_fraction =
                smooth_progress_step(self.displayed_fraction, target_frac, dt_sec);
        }
        self.snapshot_scratch.fraction = self.displayed_fraction;

        let framing = self.backdrop_framing(size).unwrap_or(BackdropFraming {
            rect_px: [0.0, 0.0, size.0 as f32, size.1 as f32],
            uv_rect: [0.0, 0.0, 1.0, 1.0],
            viewport_aspect: LOADING_ART_ASPECT_16_9,
        });
        let w = size.0 as f32;
        let h = size.1 as f32;
        let uniform_floats: [f32; 12] = [
            self.anim_time_sec,
            self.displayed_fraction,
            w,
            h,
            if self.srgb_target { 1.0 } else { 0.0 },
            framing.viewport_aspect,
            if self.has_backdrop_tex { 1.0 } else { 0.0 },
            0.0,
            framing.uv_rect[0],
            framing.uv_rect[1],
            framing.uv_rect[2],
            framing.uv_rect[3],
        ];
        let mut uniform_bytes = [0u8; 48];
        for (idx, val) in uniform_floats.iter().enumerate() {
            uniform_bytes[idx * 4..(idx + 1) * 4].copy_from_slice(&val.to_le_bytes());
        }
        queue.write_buffer(&self.uniforms, 0, &uniform_bytes);

        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("loading screen tunnel pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.006,
                            g: 0.022,
                            b: 0.072,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        let elapsed = self.elapsed_sec();
        self.tip_scratch.clear();
        if let Some(ref carousel) = self.tip_carousel_override {
            self.tip_scratch.push_str(carousel.tip_for_elapsed(elapsed));
        } else {
            progress.active_tip_into(elapsed, &mut self.tip_scratch);
        }
        let accent = progress.accent_rgba();
        build_hud_rects_into(
            &mut self.hud_scratch,
            &mut self.text_scratch,
            size,
            &self.snapshot_scratch,
            elapsed,
            accent,
        );
        let tip_opt = if self.tip_scratch.trim().is_empty() {
            None
        } else {
            Some(self.tip_scratch.as_str())
        };
        append_tip_banner_into(
            &mut self.hud_scratch,
            &mut self.text_scratch,
            size,
            tip_opt,
            elapsed,
            accent,
        );
        self.overlay
            .encode(queue, encoder, target, size, &self.hud_scratch);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::block_on;

    #[test]
    fn loading_progress_clamps_out_of_range_and_non_finite_values() {
        let progress = LoadingProgress::new("SANCTUARY", "DIGISTRUCT FAST TRAVEL");
        let initial = progress.snapshot();
        assert_eq!(initial.map_title, "SANCTUARY");
        assert_eq!(initial.subtitle, "DIGISTRUCT FAST TRAVEL");
        assert_eq!(initial.fraction, 0.0);
        assert_eq!(progress.permille(), 0);
        assert!(!progress.is_cancelled());

        progress.set_stage(0.35, "Building lighting & materials...");
        let mid = progress.snapshot();
        assert_eq!(mid.stage_text, "Building lighting & materials...");
        assert_eq!(progress.permille(), 350);
        assert!((mid.fraction - 0.35).abs() < 1e-6);

        // Out-of-bounds high clamps to 1.0 / 1000 permille.
        progress.set_stage(1.75, "Overflow");
        assert_eq!(progress.permille(), 1000);
        assert_eq!(progress.snapshot().fraction, 1.0);

        // Out-of-bounds negative clamps to 0.0.
        progress.set_stage(-0.4, "Negative");
        assert_eq!(progress.permille(), 0);
        assert_eq!(progress.snapshot().fraction, 0.0);

        // Non-finite values clamp safely to 0.0 without panicking.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            progress.set_stage(bad, "Non-finite");
            assert_eq!(progress.permille(), 0);
            assert_eq!(progress.snapshot().fraction, 0.0);
        }

        progress.request_cancel();
        assert!(progress.is_cancelled());
    }

    #[test]
    fn friendly_map_title_formats_known_and_custom_maps() {
        assert_eq!(friendly_map_title("Menumap"), "BORDERLANDS 2 — MAIN MENU");
        assert_eq!(friendly_map_title("menumap.upk"), "BORDERLANDS 2 — MAIN MENU");
        assert_eq!(friendly_map_title("Sanctuary_P"), "SANCTUARY");
        assert_eq!(friendly_map_title("SanctuaryAir_P"), "SANCTUARY");
        assert_eq!(friendly_map_title("SouthernShelf_P"), "SOUTHERN SHELF");
        assert_eq!(friendly_map_title("GlacialIntro_P"), "WINDSHEAR WASTE");
        assert_eq!(friendly_map_title("Glacial_P"), "WINDSHEAR WASTE");
        assert_eq!(friendly_map_title("ThreeHorns_P"), "THREE HORNS");
        assert_eq!(friendly_map_title("custom_test_arena_p"), "CUSTOM TEST ARENA");
        assert_eq!(friendly_map_title("   "), "PANDORA");
    }

    #[test]
    fn format_elapsed_timer_handles_bounds_and_non_finite() {
        assert_eq!(format_elapsed_timer(0.0), "00:00.0");
        assert_eq!(format_elapsed_timer(4.26), "00:04.2");
        assert_eq!(format_elapsed_timer(65.9), "01:05.9");
        assert_eq!(format_elapsed_timer(-5.0), "00:00.0");
        assert_eq!(format_elapsed_timer(f32::NAN), "00:00.0");
        assert_eq!(format_elapsed_timer(f32::INFINITY), "00:00.0");
    }

    #[test]
    fn build_hud_rects_handles_zero_size_and_non_finite_elapsed_cleanly() {
        let snap = LoadingSnapshot {
            map_title: "SANCTUARY".to_string(),
            subtitle: "DIGISTRUCT FAST TRAVEL".to_string(),
            stage_text: "Loading level geometry...".to_string(),
            fraction: 0.65,
        };
        assert!(build_hud_rects((0, 0), &snap, 1.2).is_empty());
        assert!(build_hud_rects((1280, 0), &snap, 1.2).is_empty());
        assert!(build_hud_rects((0, 720), &snap, 1.2).is_empty());

        let hud = build_hud_rects((1280, 720), &snap, f32::NAN);
        assert!(!hud.is_empty());
        for rect in hud.rects() {
            assert!(rect.x0 >= 0.0 && rect.x1 <= 1280.0 && rect.x1 > rect.x0);
            assert!(rect.y0 >= 0.0 && rect.y1 <= 720.0 && rect.y1 > rect.y0);
        }

        let hud_neg = build_hud_rects((640, 360), &snap, -10.0);
        assert!(!hud_neg.is_empty());
        for rect in hud_neg.rects() {
            assert!(rect.x0 >= 0.0 && rect.x1 <= 640.0 && rect.x1 > rect.x0);
            assert!(rect.y0 >= 0.0 && rect.y1 <= 360.0 && rect.y1 > rect.y0);
        }
    }

    #[test]
    fn loading_screen_wgpu_pipeline_compiles_and_renders_with_zero_validation_errors() {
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

        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut renderer = LoadingScreenRenderer::new(&device, format);
        let progress = LoadingProgress::new(
            friendly_map_title("Sanctuary_P"),
            "DIGISTRUCT FAST TRAVEL",
        );
        progress.set_stage(0.45, "Building lighting & materials...");

        let target_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("loading screen test target"),
            size: wgpu::Extent3d {
                width: 256,
                height: 144,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let target_view = target_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("loading screen test encoder"),
        });
        // Zero-size window, negative dt, and NaN dt must not panic or emit validation errors.
        renderer.encode_with_dt_sec(&queue, &mut encoder, &target_view, (0, 0), 0.016, &progress);
        renderer.encode_with_dt_sec(&queue, &mut encoder, &target_view, (256, 144), -1.0, &progress);
        renderer.encode_with_dt_sec(
            &queue,
            &mut encoder,
            &target_view,
            (256, 144),
            f32::NAN,
            &progress,
        );
        renderer.encode(
            &queue,
            &mut encoder,
            &target_view,
            (256, 144),
            Duration::from_millis(16),
            &progress,
        );

        // Also exercise uploading and rendering a synthetic full-bleed backdrop texture.
        let mut synth_art = vec![0u8; 32 * 18 * 4];
        for px in synth_art.chunks_exact_mut(4) {
            px.copy_from_slice(&[220, 232, 244, 255]);
        }
        assert!(renderer.set_backdrop_texture(&device, &queue, 32, 18, &synth_art));
        assert!(renderer.has_backdrop_texture());
        renderer.encode(
            &queue,
            &mut encoder,
            &target_view,
            (256, 144),
            Duration::from_millis(16),
            &progress,
        );
        renderer.clear_backdrop_texture(&device);
        assert!(!renderer.has_backdrop_texture());

        queue.submit(std::iter::once(encoder.finish()));
        let _ = device.poll(wgpu::PollType::wait_indefinitely());

        assert!(renderer.anim_time_sec() > 0.0);
        let captured = errors.lock().unwrap();
        assert!(
            captured.is_empty(),
            "expected 0 wgpu validation errors, got: {:?}",
            *captured
        );
    }

    #[test]
    fn vertical_slice_map_loading_cards_cover_glacial_shelf_sanctuary_and_ice() {
        let cards = MapLoadingCard::all_vertical_slice_cards();
        assert_eq!(cards.len(), 4);

        let glacial = MapLoadingCard::for_map("maps/Glacial_P.upk");
        assert_eq!(glacial.package_stem, "Glacial_P");
        assert_eq!(glacial.title, "WINDSHEAR WASTE");
        assert!(glacial.region_subtitle.contains("CLAPTRAP"));
        assert!(!glacial.tips.is_empty());

        let shelf = MapLoadingCard::for_map("SouthernShelf_P");
        assert_eq!(shelf.package_stem, "SouthernShelf_P");
        assert_eq!(shelf.title, "SOUTHERN SHELF");
        assert!(shelf.region_subtitle.contains("LIAR'S BERG"));
        assert!(!shelf.tips.is_empty());

        let sanctuary = MapLoadingCard::for_map("Sanctuary_P");
        assert_eq!(sanctuary.package_stem, "Sanctuary_P");
        assert_eq!(sanctuary.title, "SANCTUARY");
        assert!(!sanctuary.tips.is_empty());

        let ice = MapLoadingCard::for_map("Ice_P.UPK");
        assert_eq!(ice.package_stem, "Ice_P");
        assert_eq!(ice.title, "THREE HORNS - DIVIDE");
        assert_eq!(friendly_map_title("Ice_P"), "THREE HORNS - DIVIDE");
        assert!(!ice.tips.is_empty());

        // Unknown custom map falls back cleanly without panicking.
        let custom = MapLoadingCard::for_map("synthetic_arena_p");
        assert_eq!(custom.title, "SYNTHETIC ARENA");
        assert_eq!(custom.region_subtitle, "DIGISTRUCT FAST TRAVEL");
        assert!(!custom.tips.is_empty());

        // Tip rotation handles NaN/Inf/negative/zero periods cleanly.
        assert_eq!(sanctuary.tip_for_elapsed(f32::NAN, 6.0), sanctuary.tips[0]);
        assert_eq!(sanctuary.tip_for_elapsed(-5.0, 0.0), sanctuary.tips[0]);
        assert_eq!(sanctuary.tip_for_elapsed(6.5, 6.0), sanctuary.tips[1]);
        assert_eq!(
            sanctuary.tip_for_elapsed(12.5, 6.0),
            sanctuary.tips[2 % sanctuary.tips.len()]
        );
        assert_eq!(
            sanctuary.tip_for_elapsed(f32::INFINITY, f32::NAN),
            sanctuary.tips[0]
        );
    }

    #[test]
    fn monotonic_loading_progress_clamps_and_never_regresses_on_bad_inputs() {
        let progress = LoadingProgress::for_map("SouthernShelf_P");
        let initial = progress.snapshot();
        assert_eq!(initial.map_title, "SOUTHERN SHELF");
        assert!(initial.subtitle.contains("LIAR'S BERG"));
        assert_eq!(initial.fraction, 0.0);

        let f1 = progress.advance_stage_monotonic(0.42, "Streaming terrain...");
        assert!((f1 - 0.42).abs() < 1e-6);
        assert_eq!(progress.permille(), 420);

        // Lower or negative values do not regress monotonic progress.
        let f2 = progress.advance_stage_monotonic(0.15, "Refining shaders...");
        assert!((f2 - 0.42).abs() < 1e-6);
        assert_eq!(progress.snapshot().stage_text, "Refining shaders...");

        let f3 = progress.advance_stage_monotonic(-1.0, "Negative ignored");
        assert!((f3 - 0.42).abs() < 1e-6);

        // Non-finite inputs keep current progress intact rather than resetting or jumping.
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let f_bad = progress.advance_stage_monotonic(bad, "Non-finite");
            assert!((f_bad - 0.42).abs() < 1e-6);
        }

        // Values above 1.0 clamp cleanly to 1.0.
        let f_done = progress.advance_stage_monotonic(2.5, "Ready");
        assert_eq!(f_done, 1.0);
        assert_eq!(progress.permille(), 1000);
    }

    #[test]
    fn public_elapsed_timer_and_hud_with_tip_handle_edge_cases() {
        assert_eq!(format_loading_elapsed(0.0), "00:00.0");
        assert_eq!(format_loading_elapsed(125.49), "02:05.4");
        assert_eq!(format_loading_elapsed(f32::NAN), "00:00.0");
        assert_eq!(format_loading_elapsed(f32::INFINITY), "00:00.0");
        assert_eq!(format_loading_elapsed(f32::NEG_INFINITY), "00:00.0");
        assert_eq!(format_loading_elapsed(99999.0), "99:59.9");

        let card = MapLoadingCard::for_map("Ice_P");
        let snap = LoadingSnapshot {
            map_title: card.title.clone(),
            subtitle: card.region_subtitle.clone(),
            stage_text: "Loading actors...".to_string(),
            fraction: 0.5,
        };
        let without_tip = build_hud_rects((1280, 720), &snap, 3.2);
        let with_none_tip = build_hud_rects_with_tip((1280, 720), &snap, 3.2, None);
        assert_eq!(without_tip.len(), with_none_tip.len());

        let with_tip = build_hud_rects_with_tip(
            (1280, 720),
            &snap,
            3.2,
            Some(card.tip_for_elapsed(3.2, DEFAULT_LOADING_TIP_ROTATE_SEC)),
        );
        assert!(with_tip.len() > without_tip.len());
        for rect in with_tip.rects() {
            assert!(rect.x0 >= 0.0 && rect.x1 <= 1280.0 && rect.x1 > rect.x0);
            assert!(rect.y0 >= 0.0 && rect.y1 <= 720.0 && rect.y1 > rect.y0);
        }
        assert!(build_hud_rects_with_tip((0, 0), &snap, 3.2, Some("Tip")).is_empty());
    }

    #[test]
    fn loading_tip_carousel_parses_synthetic_int_rotates_deterministically_and_falls_back() {
        // Synthetic `.int` payload (zero game-derived text; AGENTS.md rule 1 & 9).
        let synthetic_int = "\
[LoadingHints]
Hints[0]=\"Synthetic hint alpha using [skill]Phaselock[-skill] safely.\"
Hints[2]=\"Synthetic hint gamma for testing numeric key sorting.\"
Hints[1]=(HintText=\"Synthetic hint beta with [place]Test Ridge[-place] tag.\",Weight=1)
Hints[3]=\"Synthetic hint alpha using Phaselock safely.\"
Hints[4]=\"Short\"

[OtherSection]
LoadingHint0=\"Synthetic cross-section hint delta for loading screen.\"
UnrelatedKey=\"Should not be extracted as a loading tip.\"
";
        let extracted = extract_tips_from_int_str(synthetic_int);
        assert_eq!(
            extracted,
            vec![
                "Synthetic hint alpha using Phaselock safely.",
                "Synthetic hint beta with Test Ridge tag.",
                "Synthetic hint gamma for testing numeric key sorting.",
                "Synthetic cross-section hint delta for loading screen.",
            ]
        );

        let carousel = LoadingTipCarousel::from_int_str(synthetic_int)
            .with_start_index(0)
            .with_rotate_every_sec(6.0);
        assert_eq!(carousel.len(), 4);
        assert!(!carousel.is_empty());
        assert_eq!(carousel.tip_for_elapsed(0.0), extracted[0]);
        assert_eq!(carousel.tip_for_elapsed(5.99), extracted[0]);
        assert_eq!(carousel.tip_for_elapsed(6.0), extracted[1]);
        assert_eq!(carousel.tip_for_elapsed(12.5), extracted[2]);
        assert_eq!(carousel.tip_for_elapsed(18.1), extracted[3]);
        // Wraps cleanly after all tips.
        assert_eq!(carousel.tip_for_elapsed(24.2), extracted[0]);
        // Non-finite and negative times clamp safely to slot 0.
        assert_eq!(carousel.tip_for_elapsed(f32::NAN), extracted[0]);
        assert_eq!(carousel.tip_for_elapsed(f32::INFINITY), extracted[0]);
        assert_eq!(carousel.tip_for_elapsed(-12.0), extracted[0]);

        // Deterministic per-load seed varies cleanly across load sequences.
        let s0 = LoadingTipCarousel::deterministic_load_seed("Sanctuary_P", 0);
        let s1 = LoadingTipCarousel::deterministic_load_seed("Sanctuary_P", 1);
        let s0_repeat = LoadingTipCarousel::deterministic_load_seed("sanctuary_p", 0);
        assert_eq!(s0, s0_repeat, "load seed must be deterministic and case-insensitive");
        assert_ne!(s0, s1, "subsequent load sequence should advance seed");

        // Write a temporary UTF-16LE BOM synthetic `.int` file to verify path & catalog loading.
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow_loading_tips_test_{}",
            std::process::id()
        ));
        let int_dir = tmp_dir.join("WillowGame").join("Localization").join("INT");
        let _ = fs::create_dir_all(&int_dir);
        let int_path = int_dir.join("WillowGame.int");
        let mut utf16le_bytes = vec![0xFFu8, 0xFEu8];
        for unit in synthetic_int.encode_utf16() {
            utf16le_bytes.extend_from_slice(&unit.to_le_bytes());
        }
        fs::write(&int_path, &utf16le_bytes).expect("write synthetic .int");

        let from_root = LoadingTipCarousel::from_catalog_or_int(
            "Sanctuary_P",
            Some(&GameTextCatalog::default()),
            Some(&tmp_dir),
        )
        .with_start_index(0);
        assert_eq!(from_root.tips(), extracted.as_slice());

        // `LoadingProgress::load_tips_from_int_path` updates tips live from `.int`.
        let progress = LoadingProgress::for_map("Sanctuary_P");
        assert_eq!(progress.load_tips_from_int_path(&int_path), 4);
        assert!(extracted.contains(&progress.active_tip(0.0)));

        // Missing path or empty `.int` falls back cleanly to original own-words host hints.
        let fallback = LoadingTipCarousel::from_catalog_or_int(
            "Glacial_P",
            None,
            Some(&tmp_dir.join("nonexistent_dir")),
        );
        assert!(!fallback.is_empty());
        assert_eq!(fallback.len(), MapLoadingCard::for_map("Glacial_P").tips.len());
        let empty_int = LoadingTipCarousel::from_int_str("[EmptySection]\nFoo=Bar\n");
        assert_eq!(empty_int.tip_for_elapsed(0.0), DEFAULT_LOADING_TIP);

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn aspect_preserving_backdrop_framing_clamps_uvs_and_rects_for_16_9_4_3_and_21_9() {
        // Zero viewports return `None` framing and identity `[0, 0, 1, 1]` UV bounds.
        assert!(compute_backdrop_framing((0, 0), (1920, 1080)).is_none());
        assert!(compute_backdrop_framing((1280, 0), (1920, 1080)).is_none());
        assert!(compute_backdrop_framing((0, 720), (1920, 1080)).is_none());
        assert_eq!(compute_backdrop_uv_rect((0, 0), LOADING_ART_ASPECT_16_9), [0.0, 0.0, 1.0, 1.0]);

        // 16:9 viewport with 16:9 art: full [0, 0, 1, 1] UV coverage, zero crop, zero stretch.
        let f_16_9 = compute_backdrop_framing((1280, 720), (1920, 1080)).unwrap();
        assert_eq!(f_16_9.rect_px, [0.0, 0.0, 1280.0, 720.0]);
        assert!((f_16_9.uv_rect[0] - 0.0).abs() < 1e-5);
        assert!((f_16_9.uv_rect[1] - 0.0).abs() < 1e-5);
        assert!((f_16_9.uv_rect[2] - 1.0).abs() < 1e-5);
        assert!((f_16_9.uv_rect[3] - 1.0).abs() < 1e-5);

        // 4:3 viewport (`1024x768`) with 16:9 art: full height (`v = 0..1`), symmetric U crop `0.125..0.875`.
        let f_4_3 = compute_backdrop_framing((1024, 768), (1920, 1080)).unwrap();
        assert_eq!(f_4_3.rect_px, [0.0, 0.0, 1024.0, 768.0]);
        assert!((f_4_3.uv_rect[0] - 0.125).abs() < 1e-4, "4:3 u0={:?}", f_4_3.uv_rect[0]);
        assert!((f_4_3.uv_rect[2] - 0.875).abs() < 1e-4, "4:3 u1={:?}", f_4_3.uv_rect[2]);
        assert_eq!(f_4_3.uv_rect[1], 0.0);
        assert_eq!(f_4_3.uv_rect[3], 1.0);
        let eff_4_3_aspect =
            ((f_4_3.uv_rect[2] - f_4_3.uv_rect[0]) * LOADING_ART_ASPECT_16_9)
                / (f_4_3.uv_rect[3] - f_4_3.uv_rect[1]);
        assert!(
            (eff_4_3_aspect - (4.0 / 3.0)).abs() < 1e-4,
            "4:3 framing must preserve aspect ratio without stretching, got {:?}",
            eff_4_3_aspect
        );

        // 21:9 ultrawide viewport (`2560x1080`) with 16:9 art: full width (`u = 0..1`), symmetric V crop `0.125..0.875`.
        let f_21_9 = compute_backdrop_framing((2560, 1080), (1920, 1080)).unwrap();
        assert_eq!(f_21_9.rect_px, [0.0, 0.0, 2560.0, 1080.0]);
        assert_eq!(f_21_9.uv_rect[0], 0.0);
        assert_eq!(f_21_9.uv_rect[2], 1.0);
        assert!((f_21_9.uv_rect[1] - 0.125).abs() < 1e-4, "21:9 v0={:?}", f_21_9.uv_rect[1]);
        assert!((f_21_9.uv_rect[3] - 0.875).abs() < 1e-4, "21:9 v1={:?}", f_21_9.uv_rect[3]);
        let eff_21_9_aspect =
            ((f_21_9.uv_rect[2] - f_21_9.uv_rect[0]) * LOADING_ART_ASPECT_16_9)
                / (f_21_9.uv_rect[3] - f_21_9.uv_rect[1]);
        assert!(
            (eff_21_9_aspect - (2560.0 / 1080.0)).abs() < 1e-3,
            "21:9 framing must preserve aspect ratio without stretching, got {:?}",
            eff_21_9_aspect
        );

        // Non-finite/invalid art aspect and extreme viewports stay strictly clamped in `[0, 1]`.
        for bad_aspect in [f32::NAN, f32::INFINITY, -2.0, 0.0] {
            let uv = compute_backdrop_uv_rect((1280, 720), bad_aspect);
            assert!(uv[0] >= 0.0 && uv[2] <= 1.0 && uv[0] < uv[2]);
            assert!(uv[1] >= 0.0 && uv[3] <= 1.0 && uv[1] < uv[3]);
        }
        let extreme = compute_backdrop_framing((200, 2000), (1920, 1080)).unwrap();
        assert!(extreme.uv_rect[0] >= 0.0 && extreme.uv_rect[2] <= 1.0 && extreme.uv_rect[0] < extreme.uv_rect[2]);
        assert!(extreme.uv_rect[1] >= 0.0 && extreme.uv_rect[3] <= 1.0 && extreme.uv_rect[1] < extreme.uv_rect[3]);
    }

    #[test]
    fn progress_phases_smooth_step_and_zero_churn_scratch_reuse_are_nan_safe() {
        let progress = LoadingProgress::for_map("Glacial_P");
        assert!((progress.set_phase(LoadingPhase::LoadingPackage) - 0.20).abs() < 1e-5);
        assert_eq!(progress.snapshot().stage_text, "Loading package...");
        assert!((progress.set_phase(LoadingPhase::BuildingWorld) - 0.68).abs() < 1e-5);
        assert_eq!(progress.snapshot().stage_text, "Building world...");
        assert!((progress.set_phase(LoadingPhase::PrewarmingShaders) - 0.85).abs() < 1e-5);
        assert_eq!(progress.snapshot().stage_text, "Prewarming shaders...");
        assert!((progress.set_phase_with_fraction(LoadingPhase::Ready, 1.5) - 1.0).abs() < 1e-5);
        assert_eq!(progress.permille(), 1000);

        // `smooth_progress_step` advances smoothly without overshooting and guards NaN/Inf.
        let mut cur = 0.0_f32;
        for _ in 0..8 {
            let next = smooth_progress_step(cur, 0.80, 1.0 / 60.0);
            assert!(next > cur && next <= 0.80, "step {:?} -> {:?}", cur, next);
            cur = next;
        }
        assert_eq!(smooth_progress_step(0.5, f32::NAN, 0.016), 0.0);
        assert_eq!(smooth_progress_step(f32::NAN, 0.5, 0.016), smooth_progress_step(0.0, 0.5, 0.016));
        assert_eq!(smooth_progress_step(0.4, 0.8, f32::NAN), 0.4);
        assert_eq!(smooth_progress_step(0.4, 0.8, -1.0), 0.4);
        assert_eq!(smooth_progress_step(0.8, 0.2, 0.016), 0.2);

        // Reusable scratch methods keep allocations flat across repeated frames.
        let mut snap = LoadingSnapshot {
            map_title: String::with_capacity(96),
            subtitle: String::with_capacity(96),
            stage_text: String::with_capacity(96),
            fraction: 0.0,
        };
        let mut tip = String::with_capacity(256);
        let cap_title = snap.map_title.capacity();
        let cap_tip = tip.capacity();
        for frame in 0..30 {
            progress.snapshot_into(&mut snap);
            progress.active_tip_into((frame as f32) * 0.5, &mut tip);
            assert!(!tip.is_empty());
        }
        assert_eq!(snap.map_title.capacity(), cap_title);
        assert_eq!(tip.capacity(), cap_tip);
    }

    #[test]
    fn outlined_comic_hud_and_vault_spinner_emit_clamped_quads_across_aspects() {
        let snap = LoadingSnapshot {
            map_title: "WINDSHEAR WASTE".to_string(),
            subtitle: "FROZEN OUTPOST - CLAPTRAP'S PLACE".to_string(),
            stage_text: LoadingPhase::PrewarmingShaders.caption().to_string(),
            fraction: 0.62,
        };
        let long_tip = "Synthetic tip body designed to verify clean two-line word wrapping and bold comic outline legibility over bright snow.";

        for &(vp_w, vp_h) in &[(1280u32, 720u32), (1024, 768), (2560, 1080), (640, 360)] {
            let hud_t0 = build_hud_rects_with_tip((vp_w, vp_h), &snap, 0.0, Some(long_tip));
            let hud_t1 = build_hud_rects_with_tip((vp_w, vp_h), &snap, 1.25, Some(long_tip));
            assert!(
                hud_t0.len() > 200,
                "expected rich outlined comic layout + Vault spinner quads at {vp_w}x{vp_h}, got {}",
                hud_t0.len()
            );
            // Comic ink frame, bold text outline, and gold Vault/TIP accents must all be present.
            assert!(
                hud_t0.rects().iter().any(|r| r.srgb == HUD_COMIC_INK),
                "missing comic ink border quads at {vp_w}x{vp_h}"
            );
            assert!(
                hud_t0.rects().iter().any(|r| r.srgb == HUD_TEXT_OUTLINE),
                "missing bold typography outline quads at {vp_w}x{vp_h}"
            );
            assert!(
                hud_t0.rects().iter().any(|r| r.srgb == HUD_ACCENT_GOLD),
                "missing Borderlands gold accent / Vault emblem quads at {vp_w}x{vp_h}"
            );
            assert!(
                hud_t0.rects().iter().any(|r| r.srgb == HUD_SPINNER_ARC_BRIGHT),
                "missing animated Vault spinner arc quads at {vp_w}x{vp_h}"
            );
            // Vault spinner + shimmer animation must advance quad positions over time.
            assert_ne!(
                hud_t0.rects(),
                hud_t1.rects(),
                "animated Vault spinner / shimmer quads should advance between t=0.0 and t=1.25"
            );

            for rect in hud_t0.rects() {
                assert!(
                    rect.x0.is_finite()
                        && rect.x1.is_finite()
                        && rect.y0.is_finite()
                        && rect.y1.is_finite()
                        && rect.x0 >= 0.0
                        && rect.x1 <= vp_w as f32
                        && rect.x1 > rect.x0
                        && rect.y0 >= 0.0
                        && rect.y1 <= vp_h as f32
                        && rect.y1 > rect.y0,
                    "quad out of bounds for {vp_w}x{vp_h}: {:?}",
                    rect
                );
            }
        }

        // Verify 21:9 ultrawide keeps the banner lower-left framed (bounded width, not stretched across 2560px).
        let ultrawide_hud = build_hud_rects((2560, 1080), &snap, 1.0);
        let max_x1 = ultrawide_hud
            .rects()
            .iter()
            .map(|r| r.x1)
            .fold(0.0_f32, f32::max);
        assert!(
            max_x1 < 2200.0,
            "21:9 ultrawide banner should stay lower-left framed rather than stretching full width, got max_x1={:?}",
            max_x1
        );

        // Verify clean word-boundary two-line wrapping.
        let (l1, l2) = wrap_two_lines("Alpha beta gamma delta epsilon zeta", 18);
        assert_eq!(l1, "Alpha beta gamma");
        assert_eq!(l2, Some("delta epsilon zeta"));
        let (short_l1, short_l2) = wrap_two_lines("Short tip", 32);
        assert_eq!(short_l1, "Short tip");
        assert_eq!(short_l2, None);
    }

    #[test]
    fn loading_movie_txt_parser_and_subtitles_resolution_handle_real_bl2_format_and_caps() {
        // Synthetic BL2 Movies/<MapName>.txt + Subtitles.int fixture (AGENTS.md rules 1 & 9).
        let synthetic_txt = "\u{feff}1\r\n\
; synthetic comment\r\n\
Title=SYNTHETIC OUTPOST\r\n\
Movie=Loading.bik\r\n\
Texture=LT_Synthetic_P_SF.upk\r\n\
0,0,TIP_1\r\n\
0,0,TIP_8\r\n\
0,0,TIP_1\r\n\
10,15,IntroCallout_Alpha\r\n\
Tip=Synthetic inline loading tip for direct fallback verification.\r\n";

        let script = parse_loading_movie_txt(synthetic_txt);
        assert_eq!(script.format_version, Some(1));
        assert_eq!(script.map_display_title.as_deref(), Some("SYNTHETIC OUTPOST"));
        assert_eq!(script.movie_hint.as_deref(), Some("Loading.bik"));
        assert_eq!(script.texture_hint.as_deref(), Some("LT_Synthetic_P_SF.upk"));
        assert_eq!(script.tip_keys, vec!["TIP_1", "TIP_8"]);
        assert_eq!(
            script.inline_tips,
            vec!["Synthetic inline loading tip for direct fallback verification."]
        );
        assert_eq!(script.timed_cues.len(), 1);
        assert_eq!(script.timed_cues[0].key, "IntroCallout_Alpha");
        assert!((script.timed_cues[0].start_sec - 10.0).abs() < 1e-5);
        assert!((script.timed_cues[0].end_sec - 15.0).abs() < 1e-5);

        let synthetic_subtitles_int = "\
[Subtitles]
TIP_8=Synthetic tip eight resolved from the Subtitles section.
TIP_1=Synthetic tip one using [skill]ActionSkill[-skill] safely.
TIP_20=Synthetic tip twenty sorted numerically after tip eight.
IntroCallout_Alpha=Synthetic intro subtitle cue.
";
        let int_file = IntFile::parse_str(synthetic_subtitles_int);
        let resolved = resolve_tip_keys_from_int_file(&script.tip_keys, &int_file);
        assert_eq!(
            resolved,
            vec![
                "Synthetic tip one using ActionSkill safely.",
                "Synthetic tip eight resolved from the Subtitles section.",
            ]
        );

        // `extract_tips_from_int_file` also discovers `[Subtitles]` `TIP_*` keys in numeric order.
        let extracted_sub = extract_tips_from_int_file(&int_file);
        assert_eq!(
            extracted_sub,
            vec![
                "Synthetic tip one using ActionSkill safely.",
                "Synthetic tip eight resolved from the Subtitles section.",
                "Synthetic tip twenty sorted numerically after tip eight.",
            ]
        );

        // End-to-end synthetic install tree verifying map `.txt`, `Loading_Generic.txt` fallback,
        // `Loading_4K.bik` preference, and oversized `.txt` rejection.
        let tmp = std::env::temp_dir().join(format!(
            "ow_loading_movie_txt_test_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&tmp);
        let movies = tmp.join("WillowGame").join("Movies");
        let loc = tmp.join("WillowGame").join("Localization").join("INT");
        let cooked = tmp.join("WillowGame").join("CookedPCConsole");
        fs::create_dir_all(&movies).unwrap();
        fs::create_dir_all(&loc).unwrap();
        fs::create_dir_all(&cooked).unwrap();

        fs::write(loc.join("Subtitles.int"), synthetic_subtitles_int).unwrap();
        fs::write(movies.join("Glacial_P.txt"), "1\n0,0,TIP_1\n0,0,TIP_8\n").unwrap();
        fs::write(movies.join("Loading_Generic.txt"), "1\n0,0,TIP_20\n").unwrap();
        fs::write(movies.join("Loading.bik"), b"BIKi").unwrap();
        fs::write(movies.join("Loading_4K.bik"), b"KB2j").unwrap();

        let glacial = load_bl2_loading_metadata(&tmp, "Glacial_P");
        assert_eq!(glacial.tips.len(), 2);
        assert_eq!(glacial.tips[0], "Synthetic tip one using ActionSkill safely.");
        assert!(
            glacial
                .loading_movie_path
                .as_ref()
                .is_some_and(|p| p.file_name().unwrap().to_string_lossy().eq_ignore_ascii_case("Loading_4K.bik")),
            "expected Loading_4K.bik preference, got {:?}",
            glacial.loading_movie_path
        );

        // Missing map-specific `.txt` falls back cleanly to `Loading_Generic.txt`.
        let unknown_map = load_bl2_loading_metadata(&tmp, "SouthernShelf_P");
        assert_eq!(
            unknown_map.tips,
            vec!["Synthetic tip twenty sorted numerically after tip eight."]
        );

        // Oversized `.txt` (`> MAX_MOVIE_TXT_BYTES`) is refused safely without OOM or panic.
        let oversized_path = movies.join("Oversized_P.txt");
        fs::write(&oversized_path, vec![b'1'; (MAX_MOVIE_TXT_BYTES as usize) + 16]).unwrap();
        let found_oversized = find_map_loading_txt(&tmp, "Oversized_P").unwrap();
        assert!(
            found_oversized
                .file_name()
                .unwrap()
                .to_string_lossy()
                .eq_ignore_ascii_case("Loading_Generic.txt"),
            "oversized map .txt must be skipped in favor of Loading_Generic.txt, got {:?}",
            found_oversized
        );

        // `LoadingProgress::load_bl2_assets` applies resolved tips cleanly.
        let progress = LoadingProgress::for_map("Glacial_P");
        let applied = progress.load_bl2_assets(&tmp, "Glacial_P");
        assert_eq!(applied.tips.len(), 2);
        assert!(applied.tips.contains(&progress.active_tip(0.0)));

        // Non-UPK / corrupt file in cooked dir fails backdrop extraction safely (no panic).
        let bogus_upk = cooked.join("LT_Glacial_P_SF.upk");
        fs::write(&bogus_upk, b"not a valid upk").unwrap();
        assert!(load_map_loading_backdrop(&tmp, "Glacial_P").is_none());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn instant_load_bypass_fast_path_respects_150ms_threshold_and_readiness() {
        assert_eq!(INSTANT_LOAD_BYPASS_THRESHOLD_MS, 150);
        // Ready within `< 150 ms` bypasses immediately with zero forced hold.
        assert!(should_bypass_for_instant_load(0, true));
        assert!(should_bypass_for_instant_load(42, true));
        assert!(should_bypass_for_instant_load(149, true));
        // Exactly 150 ms or slower does NOT bypass.
        assert!(!should_bypass_for_instant_load(150, true));
        assert!(!should_bypass_for_instant_load(320, true));
        // Never bypasses while still loading (`is_ready == false`).
        assert!(!should_bypass_for_instant_load(0, false));
        assert!(!should_bypass_for_instant_load(50, false));
        assert!(!should_bypass_for_instant_load(149, false));

        // Duration wrapper checks sub-millisecond boundary cleanly.
        assert!(should_bypass_for_instant_load_duration(
            Duration::from_millis(149),
            true
        ));
        assert!(!should_bypass_for_instant_load_duration(
            Duration::from_millis(150),
            true
        ));
        assert!(!should_bypass_for_instant_load_duration(
            Duration::from_millis(20),
            false
        ));

        // Progress handle integration.
        let progress = LoadingProgress::for_map("Sanctuary_P");
        assert!(!progress.is_ready());
        assert!(!progress.should_bypass_instant_load(25));
        progress.set_phase(LoadingPhase::BuildingWorld);
        assert!(!progress.is_ready());
        progress.mark_ready();
        assert!(progress.is_ready());
        assert!(progress.should_bypass_instant_load(80));
        assert!(!progress.should_bypass_instant_load(150));
    }

    #[test]
    fn authentic_two_column_bl2_layout_separates_bottom_left_bar_and_right_tip_card() {
        let snap = LoadingSnapshot {
            map_title: "SANCTUARY".to_string(),
            subtitle: "CRIMSON RAIDERS HEADQUARTERS".to_string(),
            stage_text: "Uploading scene to GPU...".to_string(),
            fraction: 0.78,
        };
        let tip = "Synthetic tip testing the right-side Borderlands weapon-card tip frame with rotating Vault emblem.";
        let left_only = build_hud_rects((1280, 720), &snap, 1.5);
        let with_card = build_hud_rects_with_tip((1280, 720), &snap, 1.5, Some(tip));
        let left_max_x1 = left_only
            .rects()
            .iter()
            .map(|r| r.x1)
            .fold(0.0_f32, f32::max);
        let right_rects = &with_card.rects()[left_only.len()..];
        assert!(
            !right_rects.is_empty(),
            "right-side tip weapon card must emit quads"
        );
        let right_min_x0 = right_rects
            .iter()
            .map(|r| r.x0)
            .fold(f32::INFINITY, f32::min);
        assert!(
            right_min_x0 > left_max_x1,
            "right-side tip weapon card ({:?}) must not overlap bottom-left zone bar ({:?})",
            right_min_x0,
            left_max_x1
        );
    }

    #[test]
    fn loading_screen_headless_wgpu_pixel_readback_verifies_srgb_and_linear_targets() {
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

        let (w, h) = (768u32, 432u32);
        let bytes_per_row = w * 4;
        for format in [
            wgpu::TextureFormat::Rgba8UnormSrgb,
            wgpu::TextureFormat::Rgba8Unorm,
        ] {
            let mut renderer = LoadingScreenRenderer::new(&device, format);
            let progress = LoadingProgress::for_map("Sanctuary_P");
            progress.set_stage(0.55, "Building world...");

            let target_tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("loading screen readback target"),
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
                label: Some("loading screen readback buffer"),
                size: u64::from(bytes_per_row * h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });

            // 1. Render animated digistruct warp tunnel + HUD and read back pixels.
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("loading screen readback encoder"),
            });
            renderer.encode_with_dt_sec(&queue, &mut encoder, &target_view, (w, h), 0.25, &progress);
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
            let tunnel_pixels = slice.get_mapped_range().expect("mapped tunnel readback").to_vec();
            readback.unmap();

            let non_black_tunnel = tunnel_pixels
                .chunks_exact(4)
                .filter(|px| px[0] > 8 || px[1] > 12 || px[2] > 24)
                .count();
            assert!(
                non_black_tunnel > (w * h / 4) as usize,
                "digistruct tunnel must render vivid non-black pixels on {:?}, got {}",
                format,
                non_black_tunnel
            );

            // 2. Upload bright warm synthetic backdrop with 16:9 override and confirm pixels change.
            let mut warm_art = vec![0u8; 32 * 16 * 4];
            for px in warm_art.chunks_exact_mut(4) {
                px.copy_from_slice(&[240, 140, 40, 255]);
            }
            assert!(renderer.set_backdrop_with_aspect(
                &device,
                &queue,
                32,
                16,
                LOADING_ART_ASPECT_16_9,
                &warm_art,
            ));
            assert!((renderer.backdrop_display_aspect() - LOADING_ART_ASPECT_16_9).abs() < 1e-4);

            let mut encoder2 = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("loading screen backdrop readback encoder"),
            });
            renderer.encode_with_dt_sec(&queue, &mut encoder2, &target_view, (w, h), 0.016, &progress);
            encoder2.copy_texture_to_buffer(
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
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit(std::iter::once(encoder2.finish()));

            let slice2 = readback.slice(..);
            let (tx2, rx2) = std::sync::mpsc::channel();
            slice2.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx2.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx2.recv().unwrap().unwrap();
            let art_pixels = slice2.get_mapped_range().expect("mapped backdrop readback").to_vec();
            readback.unmap();

            // Upper-center region (`y = 40..160`, unobstructed above the bottom-left bar &
            // bottom-right weapon-card tip frame) must be warm amber (R > B) when warm backdrop is bound.
            let mut warm_count = 0usize;
            for y in 40..160usize {
                for x in 192..576usize {
                    let off = (y * (w as usize) + x) * 4;
                    if art_pixels[off] > art_pixels[off + 2].saturating_add(40) {
                        warm_count += 1;
                    }
                }
            }
            assert!(
                warm_count > 30_000,
                "uploaded warm backdrop must dominate upper frame on {:?}, got {} warm pixels",
                format,
                warm_count
            );
        }

        let captured = errors.lock().unwrap();
        assert!(
            captured.is_empty(),
            "expected 0 wgpu validation errors during readback test, got: {:?}",
            *captured
        );
    }

    #[test]
    #[ignore = "reads the installed Borderlands 2 Movies/*.txt, Subtitles.int, and LT_*_SF.upk"]
    fn real_install_loading_assets_discover_txt_tips_and_decode_lt_backdrops() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(
            root.is_dir(),
            "BL2 install folder not found at {:?}",
            root
        );

        let generic_txt = find_map_loading_txt(&root, "NonexistentMap_P")
            .expect("Loading_Generic.txt must exist");
        let generic_script = load_loading_movie_script(&root, "NonexistentMap_P")
            .expect("Loading_Generic.txt must parse");
        assert!(
            generic_script.tip_keys.len() >= 100,
            "expected >= 100 TIP_* keys in Loading_Generic.txt, got {}",
            generic_script.tip_keys.len()
        );

        for map_name in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
            let assets = load_bl2_loading_metadata(&root, map_name);
            assert!(
                !assets.tips.is_empty(),
                "{map_name}: expected resolved tips from real BL2 install"
            );
            assert!(
                assets.loading_movie_path.is_some(),
                "{map_name}: expected Loading[_4K].bik discovery"
            );
            assert!(
                assets.backdrop_package_path.is_some(),
                "{map_name}: expected LT_<Map>_SF.upk discovery"
            );

            let tex = load_map_loading_backdrop(&root, map_name)
                .expect("LT_<Map>_SF.upk Texture2D must decode cleanly");
            assert_eq!(tex.width, 2048);
            assert_eq!(tex.height, 1024);
            assert!((tex.display_aspect - LOADING_ART_ASPECT_16_9).abs() < 1e-4);
            assert_eq!(tex.rgba.len(), 2048 * 1024 * 4);
            let non_black = tex
                .rgba
                .chunks_exact(4)
                .filter(|px| px[0] > 8 || px[1] > 8 || px[2] > 8)
                .count();
            assert!(
                non_black > 500_000,
                "{map_name}: decoded LT backdrop looks empty ({non_black} non-black px)"
            );
            eprintln!(
                "[real-install loading] map={} tips={} movie={:?} backdrop={:?} ({}x{} aspect={:?} non_black={})",
                map_name,
                assets.tips.len(),
                assets.loading_movie_path.as_ref().and_then(|p| p.file_name()),
                tex.source_package.file_name(),
                tex.width,
                tex.height,
                tex.display_aspect,
                non_black,
            );
        }

        // Also verify `LT_Generic_SF.upk` decodes cleanly as the generic Borderlands 2 splash fallback.
        let generic_backdrop = load_map_loading_backdrop(&root, "SyntheticUnknownMap_P")
            .expect("LT_Generic_SF.upk fallback must decode");
        assert_eq!(generic_backdrop.width, 2048);
        assert_eq!(generic_backdrop.height, 1024);
        eprintln!(
            "[real-install loading] generic_txt={:?} generic_keys={} generic_fallback={:?}",
            generic_txt.file_name(),
            generic_script.tip_keys.len(),
            generic_backdrop.source_package.file_name(),
        );
    }
}
