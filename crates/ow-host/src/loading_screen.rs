//! Owner: lane UX-ANIMATED-LOADING-SCREEN.
//! Instant-opening live animated Borderlands 2-inspired blue digistruct warp tunnel and HUD
//! progress overlay rendered while maps load asynchronously on a background thread.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **UNVERIFIED** host visual loading stand-in: the procedural WGSL warp tunnel, colour palette,
//! map title formatting table, and bottom-band HUD progress panel are host-authored stand-ins,
//! not extracted from Borderlands 2's Bink/Scaleform loading assets.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::overlay::{Overlay, OverlayRenderer, Rect};

/// Maximum animation step accepted per frame (seconds) so a window drag or stall does not leap the
/// warp tunnel phase abruptly.
const MAX_ANIM_DT_SEC: f32 = 0.25;

/// Wrap period for shader `time_sec` (seconds) so floating-point precision stays crisp even across
/// very long loads.
const SHADER_TIME_WRAP_SEC: f32 = 3600.0;

/// Bytes of `LoadingUniforms` (`2 x vec4<f32>` = 32 bytes).
const UNIFORMS_BYTES: u64 = 32;

const HUD_PANEL_BG: [u8; 4] = [7, 15, 28, 224];
const HUD_PANEL_INNER: [u8; 4] = [10, 22, 40, 180];
const HUD_BORDER_CYAN: [u8; 4] = [56, 212, 250, 240];
const HUD_BORDER_DIM: [u8; 4] = [28, 108, 156, 210];
const HUD_ACCENT_GOLD: [u8; 4] = [250, 198, 44, 255];
const HUD_TEXT_TITLE: [u8; 4] = [244, 248, 255, 255];
const HUD_TEXT_SUBTITLE: [u8; 4] = [122, 214, 248, 255];
const HUD_TEXT_STAGE: [u8; 4] = [212, 232, 248, 255];
const HUD_TEXT_SHADOW: [u8; 4] = [4, 8, 16, 220];
const HUD_BAR_TRACK: [u8; 4] = [14, 28, 46, 238];
const HUD_BAR_FILL_START: [u8; 4] = [34, 176, 244, 255];
const HUD_BAR_FILL_TIP: [u8; 4] = [132, 238, 255, 255];
const HUD_BAR_SHIMMER: [u8; 4] = [228, 250, 255, 175];

/// Self-contained procedural WGSL shader rendering an animated Borderlands 2-inspired blue/cyan
/// digistruct warp tunnel (**UNVERIFIED** host visual stand-in).
const DIGISTRUCT_TUNNEL_SHADER: &str = r#"
struct LoadingUniforms {
    // x = anim_time_sec, y = progress (0..1), z = width_px, w = height_px
    time_progress_size: vec4<f32>,
    // x = srgb_target (1.0 if sRGB surface else 0.0), y = aspect (w/h), z = 0.0, w = 0.0
    flags: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: LoadingUniforms;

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

    // Slight upward tunnel center offset so the bottom HUD band frames the vortex cleanly.
    var p = vec2<f32>((in.uv.x * 2.0 - 1.0) * aspect, (in.uv.y * 2.0 - 0.86));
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

    var color = mix(deep_navy, cobalt, clamp(inner_halo + 0.22 * wall_fade, 0.0, 1.0));
    color += cobalt * (0.48 * rings + 0.30 * ribs) * wall_fade;
    color += electric_cyan * (0.72 * rings + 0.28 * fine_rings + 0.44 * ribs + 0.22 * sub_ribs) * wall_fade * energy_boost;
    color += bright_core * (0.85 * packets * wall_fade + 0.95 * core);
    color += gold_spark * (0.14 * packets * smoothstep(0.35, 1.0, progress) * wall_fade);

    // Subtle CRT/ECHO horizontal scanline texture.
    let scan = 0.965 + 0.035 * sin(in.uv.y * u.time_progress_size.w * 1.5707963);
    color *= scan;

    // Soft outer vignette + darker bottom shelf for crisp HUD legibility.
    let radial_vig = 1.0 - smoothstep(0.65, 1.85, r) * 0.58;
    let bottom_band_shade = 1.0 - smoothstep(0.68, 0.98, in.uv.y) * 0.55;
    color *= radial_vig * bottom_band_shade;

    // Soft tone compression to keep bright core highlights smooth.
    color = color / (color + vec3<f32>(0.72, 0.72, 0.72)) * 1.38;
    color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));

    // Convert linear -> sRGB only on non-sRGB swapchains (sRGB swapchains encode automatically).
    if (u.flags.x < 0.5) {
        let inv_gamma = vec3<f32>(1.0 / 2.2);
        color = pow(max(color, vec3<f32>(0.0001)), inv_gamma);
    }

    return vec4<f32>(color, 1.0);
}
"#;

#[derive(Debug)]
struct LoadingState {
    map_title: String,
    subtitle: String,
    stage_text: String,
    fraction: f32,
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
/// render loop (`App`) during async map loads (lane UX-ANIMATED-LOADING-SCREEN; **UNVERIFIED**).
#[derive(Debug, Clone)]
pub struct LoadingProgress {
    state: Arc<Mutex<LoadingState>>,
    permille: Arc<AtomicU32>,
    cancelled: Arc<AtomicBool>,
}

impl LoadingProgress {
    /// Creates a new loading progress handle initialized at `0%`.
    pub fn new(map_title: impl Into<String>, subtitle: impl Into<String>) -> Self {
        Self {
            state: Arc::new(Mutex::new(LoadingState {
                map_title: map_title.into(),
                subtitle: subtitle.into(),
                stage_text: "Initializing...".to_string(),
                fraction: 0.0,
            })),
            permille: Arc::new(AtomicU32::new(0)),
            cancelled: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Creates a new loading progress handle initialized at `0%` from [`MapLoadingCard::for_map`]
    /// (**UNVERIFIED** host vertical-slice map metadata stand-in).
    pub fn for_map(map_name: &str) -> Self {
        let card = MapLoadingCard::for_map(map_name);
        Self::new(card.title, card.region_subtitle)
    }

    /// Updates the loading progress fraction (`0.0..=1.0`) and stage label.
    ///
    /// Non-finite values (`NaN`, `±inf`) clamp cleanly to `0.0`; finite values clamp to `0.0..=1.0`.
    pub fn set_stage(&self, fraction: f32, stage_text: impl Into<String>) {
        let clamped = clamp_unit_fraction(fraction);
        let permille = fraction_to_permille(clamped);
        self.permille.store(permille, Ordering::Relaxed);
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
        self.permille
            .store(fraction_to_permille(next), Ordering::Relaxed);
        next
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
        let guard = self
            .state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        LoadingSnapshot {
            map_title: guard.map_title.clone(),
            subtitle: guard.subtitle.clone(),
            stage_text: guard.stage_text.clone(),
            fraction: clamp_unit_fraction(guard.fraction),
        }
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
            ],
            accent_rgba: HUD_BORDER_CYAN,
        }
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
        let safe_elapsed = if elapsed_sec.is_finite() && elapsed_sec > 0.0 {
            elapsed_sec.min(86_400.0)
        } else {
            0.0
        };
        let period = if rotate_every_sec.is_finite() && rotate_every_sec >= 0.5 {
            rotate_every_sec
        } else {
            DEFAULT_LOADING_TIP_ROTATE_SEC
        };
        let slot = (safe_elapsed / period).floor() as usize;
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
    format!("{mins:02}:{secs:02}.{tenths}")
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
        '.' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100],
        '-' | '—' | '–' => [0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000],
        '_' => [0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b11111],
        '!' => [0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00000, 0b00100],
        '\'' => [0b00100, 0b00100, 0b00000, 0b00000, 0b00000, 0b00000, 0b00000],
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

fn fit_text(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    if max_chars >= 4 {
        let mut out: String = text.chars().take(max_chars - 3).collect();
        out.push_str("...");
        out
    } else {
        text.chars().take(max_chars).collect()
    }
}

fn push_bitmap_text(
    out: &mut OverlayRenderer,
    x0: f32,
    y0: f32,
    scale: f32,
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
            let py0 = y0 + (ry as f32) * scale;
            let py1 = py0 + scale;
            let mut col = 0u8;
            while col < 5 {
                let mask = 1u8 << (4 - col);
                if (bits & mask) != 0 {
                    let start = col;
                    while col < 5 && (bits & (1u8 << (4 - col))) != 0 {
                        col += 1;
                    }
                    out.push_rect(Rect::new(
                        cursor_x + f32::from(start) * scale,
                        py0,
                        cursor_x + f32::from(col) * scale,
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

fn push_shadowed_text(
    out: &mut OverlayRenderer,
    x0: f32,
    y0: f32,
    scale: f32,
    text: &str,
    color: [u8; 4],
) {
    let shadow = (scale * 0.7).clamp(1.0, 2.5);
    push_bitmap_text(out, x0 + shadow, y0 + shadow, scale, text, HUD_TEXT_SHADOW);
    push_bitmap_text(out, x0, y0, scale, text, color);
}

fn push_clamped_overlay(raw: OverlayRenderer, width: u32, height: u32) -> OverlayRenderer {
    let (w, h) = (width as f32, height as f32);
    let mut kept = Vec::with_capacity(raw.len());
    for mut r in raw.into_rects() {
        if !(r.x0.is_finite() && r.y0.is_finite() && r.x1.is_finite() && r.y1.is_finite()) {
            continue;
        }
        r.x0 = r.x0.clamp(0.0, w);
        r.x1 = r.x1.clamp(0.0, w);
        r.y0 = r.y0.clamp(0.0, h);
        r.y1 = r.y1.clamp(0.0, h);
        if r.x1 > r.x0 && r.y1 > r.y0 {
            kept.push(r);
        }
    }
    OverlayRenderer::from_rects(kept)
}

/// Builds the bottom-band Borderlands 2-inspired HUD progress panel rectangles inside
/// [`OverlayRenderer`] at native resolution (**UNVERIFIED** host visual stand-in).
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
    let (w, h) = (width as f32, height as f32);
    let ui_scale = (h / 720.0).clamp(0.65, 1.65);

    let margin_x = (w * 0.06).clamp(16.0, 96.0);
    let margin_bottom = (h * 0.055).clamp(12.0, 56.0);
    let panel_w = (w - margin_x * 2.0).max(1.0);
    let panel_h = (128.0 * ui_scale).clamp(74.0, (h * 0.34).max(74.0));
    let x0 = (w - panel_w) * 0.5;
    let x1 = x0 + panel_w;
    let y1 = (h - margin_bottom).max(panel_h);
    let y0 = (y1 - panel_h).max(4.0);

    let mut hud = OverlayRenderer::with_capacity(512);

    // Translucent dark slate panel with electric-cyan borders and Borderlands gold left accent.
    hud.push_rect(Rect::new(x0, y0, x1, y1, HUD_PANEL_BG));
    hud.push_rect(Rect::new(
        x0 + 4.0,
        y0 + 3.0,
        x1 - 3.0,
        y1 - 3.0,
        HUD_PANEL_INNER,
    ));
    hud.push_rect(Rect::new(x0, y0, x1, y0 + 2.0, HUD_BORDER_CYAN));
    hud.push_rect(Rect::new(x0, y1 - 2.0, x1, y1, HUD_BORDER_DIM));
    hud.push_rect(Rect::new(x0, y0, x0 + 5.0, y1, HUD_ACCENT_GOLD));
    hud.push_rect(Rect::new(x1 - 2.0, y0, x1, y1, HUD_BORDER_DIM));
    // Crisp top-right corner bracket accent.
    let corner_len = (24.0 * ui_scale).min(panel_w * 0.2);
    hud.push_rect(Rect::new(x1 - corner_len, y0, x1, y0 + 3.0, HUD_ACCENT_GOLD));

    let pad_x = (22.0 * ui_scale).min(panel_w * 0.08);
    let pad_y = (14.0 * ui_scale).min(panel_h * 0.14);
    let inner_x0 = x0 + pad_x;
    let inner_x1 = (x1 - pad_x).max(inner_x0 + 1.0);
    let inner_w = (inner_x1 - inner_x0).max(1.0);

    // Top row: Map title (left) + elapsed timer (right).
    let title_scale = (3.0 * ui_scale).clamp(1.6, 4.5);
    let sub_scale = (1.5 * ui_scale).clamp(1.0, 2.4);
    let stage_scale = (1.8 * ui_scale).clamp(1.1, 2.8);

    let timer_label = format!("ELAPSED {}", format_elapsed_timer(elapsed_sec));
    let timer_w = text_width_5x7(&timer_label, sub_scale);
    let title_max_w = (inner_w - timer_w - 16.0 * ui_scale).max(40.0);
    let title_max_chars = ((title_max_w + title_scale) / (6.0 * title_scale))
        .floor()
        .max(4.0) as usize;
    let title_raw = snapshot.map_title.trim();
    let title_text = if title_raw.is_empty() {
        "LOADING".to_string()
    } else {
        fit_text(title_raw, title_max_chars)
    };
    let title_y = y0 + pad_y;
    push_shadowed_text(
        &mut hud,
        inner_x0,
        title_y,
        title_scale,
        &title_text,
        HUD_TEXT_TITLE,
    );
    push_shadowed_text(
        &mut hud,
        (inner_x1 - timer_w).max(inner_x0),
        title_y + (7.0 * title_scale - 7.0 * sub_scale) * 0.5,
        sub_scale,
        &timer_label,
        HUD_ACCENT_GOLD,
    );

    // Subtitle directly beneath the map title.
    let sub_y = title_y + 7.0 * title_scale + (7.0 * ui_scale);
    let sub_raw = snapshot.subtitle.trim();
    if !sub_raw.is_empty() {
        let sub_max_chars = ((inner_w + sub_scale) / (6.0 * sub_scale))
            .floor()
            .max(4.0) as usize;
        let sub_fitted = fit_text(sub_raw, sub_max_chars);
        push_shadowed_text(
            &mut hud,
            inner_x0,
            sub_y,
            sub_scale,
            &sub_fitted,
            HUD_TEXT_SUBTITLE,
        );
    }

    // Bottom section: progress bar track + animated fill + stage label + percentage.
    let bar_h = (16.0 * ui_scale).clamp(8.0, 24.0);
    let bar_y1 = (y1 - pad_y).max(y0 + bar_h + 4.0);
    let bar_y0 = bar_y1 - bar_h;

    let frac = clamp_unit_fraction(snapshot.fraction);
    let pct = ((frac * 100.0) + 0.5).floor().clamp(0.0, 100.0) as u32;
    let pct_text = format!("{pct}%");
    let pct_w = text_width_5x7(&pct_text, stage_scale);

    let stage_y = (bar_y0 - 7.0 * stage_scale - 7.0 * ui_scale).max(sub_y + 7.0 * sub_scale + 4.0);
    let stage_max_w = (inner_w - pct_w - 14.0 * ui_scale).max(40.0);
    let stage_max_chars = ((stage_max_w + stage_scale) / (6.0 * stage_scale))
        .floor()
        .max(4.0) as usize;
    let stage_raw = snapshot.stage_text.trim();
    let stage_text = if stage_raw.is_empty() {
        "LOADING...".to_string()
    } else {
        fit_text(stage_raw, stage_max_chars)
    };
    push_shadowed_text(
        &mut hud,
        inner_x0,
        stage_y,
        stage_scale,
        &stage_text,
        HUD_TEXT_STAGE,
    );
    push_shadowed_text(
        &mut hud,
        (inner_x1 - pct_w).max(inner_x0),
        stage_y,
        stage_scale,
        &pct_text,
        HUD_TEXT_TITLE,
    );

    // Progress bar frame & recessed track.
    hud.push_rect(Rect::new(inner_x0, bar_y0, inner_x1, bar_y1, HUD_BAR_TRACK));
    hud.push_rect(Rect::new(
        inner_x0,
        bar_y0,
        inner_x1,
        bar_y0 + 1.5,
        HUD_BORDER_CYAN,
    ));
    hud.push_rect(Rect::new(
        inner_x0,
        bar_y1 - 1.5,
        inner_x1,
        bar_y1,
        HUD_BORDER_DIM,
    ));
    hud.push_rect(Rect::new(
        inner_x0,
        bar_y0,
        inner_x0 + 1.5,
        bar_y1,
        HUD_BORDER_CYAN,
    ));
    hud.push_rect(Rect::new(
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
        hud.push_rect(Rect::new(
            fill_x0,
            fill_y0,
            fill_x1,
            fill_y1,
            HUD_BAR_FILL_START,
        ));
        // Bright cyan leading tip on the progress bar.
        let tip_w = (10.0 * ui_scale).min(fill_w);
        hud.push_rect(Rect::new(
            fill_x1 - tip_w,
            fill_y0,
            fill_x1,
            fill_y1,
            HUD_BAR_FILL_TIP,
        ));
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
            hud.push_rect(Rect::new(
                clip_x0,
                fill_y0,
                clip_x1,
                fill_y1,
                HUD_BAR_SHIMMER,
            ));
        }
    }

    push_clamped_overlay(hud, width, height)
}

/// Builds the bottom-band HUD progress panel plus an optional own-words loading tip strip perched
/// cleanly above the panel (**UNVERIFIED** host visual stand-in).
///
/// Preserves [`build_hud_rects`] behaviour when `tip` is `None` or whitespace-only, and clamps all
/// emitted rectangles strictly inside `(0..width, 0..height)`.
pub fn build_hud_rects_with_tip(
    viewport: (u32, u32),
    snapshot: &LoadingSnapshot,
    elapsed_sec: f32,
    tip: Option<&str>,
) -> OverlayRenderer {
    let base = build_hud_rects(viewport, snapshot, elapsed_sec);
    let Some(tip_text) = tip.map(str::trim).filter(|s| !s.is_empty()) else {
        return base;
    };
    let (width, height) = viewport;
    if width == 0 || height == 0 {
        return base;
    }

    let (w, h) = (width as f32, height as f32);
    let ui_scale = (h / 720.0).clamp(0.65, 1.65);
    let margin_x = (w * 0.06).clamp(16.0, 96.0);
    let margin_bottom = (h * 0.055).clamp(12.0, 56.0);
    let panel_w = (w - margin_x * 2.0).max(1.0);
    let panel_h = (128.0 * ui_scale).clamp(74.0, (h * 0.34).max(74.0));
    let x0 = (w - panel_w) * 0.5;
    let x1 = x0 + panel_w;
    let panel_y1 = (h - margin_bottom).max(panel_h);
    let panel_y0 = (panel_y1 - panel_h).max(4.0);

    let tip_scale = (1.5 * ui_scale).clamp(1.0, 2.2);
    let tip_h = (28.0 * ui_scale).clamp(18.0, 42.0);
    let gap = (8.0 * ui_scale).clamp(4.0, 14.0);
    let tip_y1 = (panel_y0 - gap).max(tip_h + 4.0);
    let tip_y0 = (tip_y1 - tip_h).max(2.0);
    if tip_y1 <= tip_y0 + 4.0 || tip_y1 > panel_y0 {
        return base;
    }

    let mut rects = base.into_rects();
    let mut tip_hud = OverlayRenderer::with_capacity(128);
    tip_hud.push_rect(Rect::new(x0, tip_y0, x1, tip_y1, HUD_PANEL_BG));
    tip_hud.push_rect(Rect::new(x0, tip_y0, x0 + 4.0, tip_y1, HUD_BORDER_CYAN));
    tip_hud.push_rect(Rect::new(x0, tip_y0, x1, tip_y0 + 1.5, HUD_BORDER_DIM));

    let pad_x = (16.0 * ui_scale).min(panel_w * 0.06);
    let inner_w = (panel_w - pad_x * 2.0).max(24.0);
    let max_chars = ((inner_w + tip_scale) / (6.0 * tip_scale))
        .floor()
        .max(4.0) as usize;
    let formatted = fit_text(&format!("TIP: {tip_text}"), max_chars);
    let text_y = tip_y0 + ((tip_y1 - tip_y0) - 7.0 * tip_scale).max(0.0) * 0.5;
    push_shadowed_text(
        &mut tip_hud,
        x0 + pad_x,
        text_y,
        tip_scale,
        &formatted,
        HUD_TEXT_SUBTITLE,
    );

    let clamped_tip = push_clamped_overlay(tip_hud, width, height);
    rects.extend(clamped_tip.into_rects());
    OverlayRenderer::from_rects(rects)
}

/// GPU renderer for the live animated blue digistruct warp tunnel and bottom-band HUD progress
/// overlay (lane UX-ANIMATED-LOADING-SCREEN; **UNVERIFIED** host visual stand-in).
pub struct LoadingScreenRenderer {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    overlay: Overlay,
    srgb_target: bool,
    started_at: Instant,
    anim_time_sec: f32,
}

impl LoadingScreenRenderer {
    /// Compiles the self-contained WGSL warp tunnel shader and initializes the overlay renderer.
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("loading screen digistruct tunnel shader"),
            source: wgpu::ShaderSource::Wgsl(DIGISTRUCT_TUNNEL_SHADER.into()),
        });
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("loading screen uniforms layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(UNIFORMS_BYTES),
                },
                count: None,
            }],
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
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("loading screen bind group"),
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniforms.as_entire_binding(),
            }],
        });
        let overlay = Overlay::new(device, format);
        Self {
            pipeline,
            uniforms,
            bind_group,
            overlay,
            srgb_target: format.is_srgb(),
            started_at: Instant::now(),
            anim_time_sec: 0.0,
        }
    }

    /// Wall-clock seconds elapsed since this loading renderer was created.
    pub fn elapsed_sec(&self) -> f32 {
        self.started_at.elapsed().as_secs_f32()
    }

    /// Accumulated animation clock in seconds (bounded and NaN-safe).
    pub fn anim_time_sec(&self) -> f32 {
        self.anim_time_sec
    }

    /// Advances the internal animation timer safely, ignoring negative or non-finite steps.
    fn advance_anim(&mut self, dt_sec: f32) {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.anim_time_sec = (self.anim_time_sec + dt_sec.min(MAX_ANIM_DT_SEC)) % SHADER_TIME_WRAP_SEC;
        }
    }

    /// Encodes one loading screen frame (blue digistruct warp tunnel + HUD progress overlay) into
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
    /// negative deltas are clamped cleanly without panicking.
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
        let snapshot = progress.snapshot();
        let w = size.0 as f32;
        let h = size.1 as f32;
        let aspect = (w / h).max(0.1);
        let uniform_floats: [f32; 8] = [
            self.anim_time_sec,
            snapshot.fraction,
            w,
            h,
            if self.srgb_target { 1.0 } else { 0.0 },
            aspect,
            0.0,
            0.0,
        ];
        let mut uniform_bytes = [0u8; 32];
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

        let hud = build_hud_rects(size, &snapshot, self.elapsed_sec());
        self.overlay.encode(queue, encoder, target, size, hud.rects());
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
}
