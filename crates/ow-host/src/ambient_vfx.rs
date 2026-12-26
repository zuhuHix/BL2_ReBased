//! Owner: lane VP5 (Ambient Sanctuary Particles), extended by lane PARITY-B (Snow/Blizzard Weather & World Emitters).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-09-13-ambient-sanctuary-particles.md`.
//!
//! Clean-room discovery of placed `Engine.Emitter` actors from loaded `.upk` level packages plus deterministic
//! ambient atmospheric particles (steam vents, chimney smoke, electrical sparks, hologram projector wisps,
//! sunlit Pandora dust motes, arctic snowfall/blowing snow spindrift, and furnace/barrel flames) rendered
//! inside `ow-host`'s HDR `Rgba16Float` VFX pass.
//!
//! **Status: Partial cooked-data extraction + UNVERIFIED host approximations.** Emitter placements,
//! template names (`TheWorld.PersistentLevel.Emitter_*` and `ParticleSystemComponent.Template`), and
//! [`CookedCascadeProfile`] parameters (`ParticleModuleColor` / `ParticleModuleColorOverLife`,
//! `ParticleModuleSize`, `ParticleModuleLifetime`, `ParticleModuleSpawn` via `RawDistribution*`
//! lookup tables and `Distribution*` subobjects) are extracted dynamically from the installed game's
//! already-loaded `.upk` packages. Emitter-to-kind classification, weather-mode defaults, visual
//! safety clamp/blend budgets, trajectories, and procedural quad shaders remain clean-room host
//! approximations not verified against `Borderlands2.exe` (AGENTS.md rules 4 & 7).

use std::path::Path;

use ow_assets::scene::Scene;
use ow_assets::texture::read_texture;
use ow_core::num::{atan2_f64, cos_f64, pow_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_core::{DetMap, DetSet};
use ow_defs::DefStore;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropEntry, PropValue};
use ow_package::schema::SchemaTyper;

use crate::lighting::{DynamicLight, MAX_TRANSIENT_LIGHTS};

/// Cooked `Glacial_P.upk` 4×4 random SubUV snowflake sprite atlas path.
pub const COOKED_SNOW_FLAKES_TEX_PATH: &str = "FX_ENV_Weather.Textures.Snow_Flakes_Dif";
/// Cooked `Glacial_P.upk` 8×4 linear-blended SubUV blowing snow gust atlas path (`Mat_SnowGusts`).
pub const COOKED_SNOW_PANNER_TEX_PATH: &str = "FX_ENV_Weather.Textures.Snow_Panner_Dif";
/// Cooked `Glacial_P.upk` 4×4 SubUV camera-lens melting snow splat atlas path (`Part_Snow_Screen`).
pub const COOKED_SNOW_SCREEN_TEX_PATH: &str = "FX_ENV_Weather.Textures.Snow_FlakesScreen_Dif";
/// Cooked `Glacial_P.upk` lens-splat melt/dissipation mask texture path (`Part_Snow_Screen`).
pub const COOKED_SNOW_DISSIPATE_MASK_PATH: &str = "FX_ENV_Weather.Textures.Snow_Dissipate_Mask";

/// Strict upper bound on decoded cooked weather texture width/height (pixels).
pub const MAX_COOKED_WEATHER_TEX_DIM: u32 = 2048;

/// Velocity-inheritance weight (`VelocityInheritParent`) applied when stretching `PSA_Velocity`
/// weather sprites against player sprint/strafe motion (**UNVERIFIED** host calibration).
pub const WEATHER_VELOCITY_INHERIT_PARENT: f32 = 0.55;

/// Maximum anisotropic length-to-width stretch multiplier for `PSA_Velocity` snow streaks (**UNVERIFIED**).
pub const WEATHER_PSA_MAX_STRETCH: f32 = 3.2;

/// Minimum `outdoor_density` (`weather_exposure`) required for `Part_Snow_Screen` camera-lens snow
/// splats to spawn (below this threshold—such as indoors in Claptrap's Place—spawning stops and
/// active lens splats melt away cleanly; **UNVERIFIED** host calibration).
pub const SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD: f32 = 0.25;

/// Maximum frame delta-time step (seconds, `UNVERIFIED` dt-spike clamp) accepted by
/// [`AmbientVfxState::step`] and [`AmbientVfxState::update_weather_exposure`] (`0.25 s`, preserving
/// the `play::tests` stall-clamp contract so pause hitches never teleport weather pools or lens splats).
pub const MAX_AMBIENT_STEP_DT_S: f32 = 0.25;

/// Exponential smoothing time constant (seconds) for [`AmbientVfxState::update_shelter`]
/// doorway transitions (**UNVERIFIED** host calibration).
pub const SHELTER_SMOOTH_TAU_SEC: f32 = 0.22;

/// Bounded count of subtle indoor floating dust motes / hearth embers enabled when sheltered
/// indoors (`shelter_01 > 0.0` and `indoor_motes_enabled == true`; **UNVERIFIED** host calibration).
pub const INDOOR_DUST_EMBER_COUNT: usize = 28;

/// Fixed inline slot cap for `Part_Snow_Screen` camera-lens melting snow splats (**UNVERIFIED**).
pub const MAX_SCREEN_SNOW_SPLATS: usize = 16;

/// Default soft-particle feathering depth range (uu) recommended for outdoor weather wisps and
/// ambient smoke plumes (**UNVERIFIED** host approximation; `0.0` disables).
pub const DEFAULT_WEATHER_SOFT_PARTICLE_RANGE_UU: f32 = 48.0;

/// Default near-camera soft-particle fade start distance (uu) recommended for outdoor weather
/// sprites so approaching snow/smoke billboards feather cleanly before reaching the near plane
/// and never bloat into giant blurry flakes on the lens (**UNVERIFIED** host approximation;
/// `0.0` disables).
pub const DEFAULT_WEATHER_NEAR_FADE_START_UU: f32 = 120.0;

/// Computes recommended `(soft_range_uu, near_fade_start_uu)` soft-particle feathering parameters
/// for [`AmbientWeatherMode`] scaled by `outdoor_density` in `[0.0, 1.0]` (**UNVERIFIED** host
/// approximation; returns `(0.0, 0.0)` when `outdoor_density <= 0.0` or non-finite).
pub fn recommended_weather_soft_particle_params(
    mode: AmbientWeatherMode,
    outdoor_density: f32,
) -> (f32, f32) {
    if !outdoor_density.is_finite() || outdoor_density <= 0.0 {
        return (0.0, 0.0);
    }
    let scale = outdoor_density.clamp(0.0, 1.0);
    let (base_range, base_near) = match mode {
        AmbientWeatherMode::SnowBlizzard => (
            DEFAULT_WEATHER_SOFT_PARTICLE_RANGE_UU,
            DEFAULT_WEATHER_NEAR_FADE_START_UU,
        ),
        AmbientWeatherMode::AshEmber => (36.0, 48.0),
        AmbientWeatherMode::SunlitDust => (28.0, 40.0),
    };
    (base_range * scale, base_near * scale)
}

/// Normalized NDC half-extent of the center crosshair keepout region (`[-0.78..=0.78]`) that
/// `Part_Snow_Screen` lens splats strictly never overlap, keeping frost specks strictly along
/// the outer viewport rim (**UNVERIFIED** host comfort).
pub const SCREEN_SPLAT_CENTER_KEEPOUT_NDC: f32 = 0.78;

/// One decoded cooked weather `Texture2D` asset extracted from `Glacial_P.upk` (RGBA8, top-down).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CookedWeatherTexture {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub subuv_cols: u32,
    pub subuv_rows: u32,
    pub rgba: Vec<u8>,
}

impl CookedWeatherTexture {
    /// Returns `true` when dimensions, SubUV grid counts, and RGBA byte count are valid and bounded.
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && self.width <= MAX_COOKED_WEATHER_TEX_DIM
            && self.height <= MAX_COOKED_WEATHER_TEX_DIM
            && self.subuv_cols >= 1
            && self.subuv_rows >= 1
            && self.rgba.len() == (self.width as usize).saturating_mul(self.height as usize).saturating_mul(4)
    }
}

/// The 4 cooked Cascade weather `Texture2D` assets from `Glacial_P.upk`, with automatic procedural
/// fallback whenever any entry is `None` (e.g. headless/synthetic environments).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CookedGlacialWeatherTextures {
    /// `FX_ENV_Weather.Textures.Snow_Flakes_Dif` (4×4 random SubUV flake atlas).
    pub snow_flakes: Option<CookedWeatherTexture>,
    /// `FX_ENV_Weather.Textures.Snow_Panner_Dif` (8×4 linear-blended SubUV blowing gust atlas).
    pub snow_panner: Option<CookedWeatherTexture>,
    /// `FX_ENV_Weather.Textures.Snow_FlakesScreen_Dif` (4×4 SubUV camera-lens splat atlas).
    pub snow_screen: Option<CookedWeatherTexture>,
    /// `FX_ENV_Weather.Textures.Snow_Dissipate_Mask` (1×1 melt/dissipation mask for lens splats).
    pub snow_dissipate_mask: Option<CookedWeatherTexture>,
}

impl CookedGlacialWeatherTextures {
    pub fn loaded_count(&self) -> usize {
        usize::from(self.snow_flakes.as_ref().is_some_and(CookedWeatherTexture::is_valid))
            + usize::from(self.snow_panner.as_ref().is_some_and(CookedWeatherTexture::is_valid))
            + usize::from(self.snow_screen.as_ref().is_some_and(CookedWeatherTexture::is_valid))
            + usize::from(
                self.snow_dissipate_mask
                    .as_ref()
                    .is_some_and(CookedWeatherTexture::is_valid),
            )
    }

    pub fn is_complete(&self) -> bool {
        self.loaded_count() == 4
    }

    pub fn has_any(&self) -> bool {
        self.loaded_count() > 0
    }
}

fn normalize_map_upk_name(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let stem = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    if stem.is_empty() {
        return "Glacial_P.upk".to_string();
    }
    if stem.len() > 4 && stem[stem.len() - 4..].eq_ignore_ascii_case(".upk") {
        stem.to_string()
    } else {
        format!("{stem}.upk")
    }
}

fn fill_weather_textures_from_upk(
    cooked_dir: &Path,
    upk_filename: &str,
    result: &mut CookedGlacialWeatherTextures,
    warn_missing_slots: bool,
) {
    let targets: [(&str, u32, u32, usize); 4] = [
        (COOKED_SNOW_FLAKES_TEX_PATH, 4, 4, 0),
        (COOKED_SNOW_PANNER_TEX_PATH, 8, 4, 1),
        (COOKED_SNOW_SCREEN_TEX_PATH, 4, 4, 2),
        (COOKED_SNOW_DISSIPATE_MASK_PATH, 1, 1, 3),
    ];

    let needed = [
        result.snow_flakes.is_none(),
        result.snow_panner.is_none(),
        result.snow_screen.is_none(),
        result.snow_dissipate_mask.is_none(),
    ];
    if !needed.iter().any(|&b| b) {
        return;
    }

    let upk_path = match ow_core::install::resolve(cooked_dir, upk_filename) {
        Ok(Some(p)) if p.is_file() => p,
        Ok(_) => return,
        Err(err) => {
            eprintln!(
                "ow-host ambient_vfx WARNING: failed to resolve {upk_filename} under {}: {err}",
                cooked_dir.display()
            );
            return;
        }
    };
    let pkg = match Package::load(&upk_path) {
        Ok(p) => p,
        Err(err) => {
            eprintln!(
                "ow-host ambient_vfx WARNING: failed to open {}: {err}",
                upk_path.display()
            );
            return;
        }
    };

    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut found_slots = [None::<i32>; 4];
    for index in 1..=export_count {
        let Ok(entry) = pkg.object(index) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(path) = pkg.path_of(index) else {
            continue;
        };
        for &(target_path, _, _, slot) in &targets {
            if needed[slot]
                && found_slots[slot].is_none()
                && path.eq_ignore_ascii_case(target_path)
            {
                found_slots[slot] = Some(index);
            }
        }
        if (0..4).all(|s| !needed[s] || found_slots[s].is_some()) {
            break;
        }
    }

    for &(target_path, cols, rows, slot) in &targets {
        if !needed[slot] {
            continue;
        }
        let Some(export_index) = found_slots[slot] else {
            if warn_missing_slots {
                eprintln!(
                    "ow-host ambient_vfx WARNING: weather texture {target_path} not found in {}",
                    upk_path.display()
                );
            }
            continue;
        };
        match read_texture(
            &pkg,
            export_index,
            PropertyPrefix::Ordinary.bytes(),
            &NoArrayTypes,
            cooked_dir,
        ) {
            Ok(asset) => {
                let best_mip = asset
                    .mips
                    .into_iter()
                    .filter(|m| {
                        m.width > 0
                            && m.height > 0
                            && m.width <= MAX_COOKED_WEATHER_TEX_DIM
                            && m.height <= MAX_COOKED_WEATHER_TEX_DIM
                            && m.rgba.len()
                                == (m.width as usize)
                                    .saturating_mul(m.height as usize)
                                    .saturating_mul(4)
                    })
                    .max_by_key(|m| (m.width as u64).saturating_mul(m.height as u64));
                let Some(mip) = best_mip else {
                    eprintln!(
                        "ow-host ambient_vfx WARNING: weather texture {target_path} had no valid resident mip"
                    );
                    continue;
                };
                let tex = CookedWeatherTexture {
                    path: asset.path,
                    width: mip.width,
                    height: mip.height,
                    subuv_cols: cols,
                    subuv_rows: rows,
                    rgba: mip.rgba,
                };
                if tex.is_valid() {
                    match slot {
                        0 => result.snow_flakes = Some(tex),
                        1 => result.snow_panner = Some(tex),
                        2 => result.snow_screen = Some(tex),
                        3 => result.snow_dissipate_mask = Some(tex),
                        _ => {}
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "ow-host ambient_vfx WARNING: failed to decode weather texture {target_path} from {}: {err}",
                    upk_path.display()
                );
            }
        }
    }
}

/// Map-aware loader for the 4 cooked Cascade weather `Texture2D` assets (`Snow_Flakes_Dif`,
/// `Snow_Panner_Dif`, `Snow_FlakesScreen_Dif`, `Snow_Dissipate_Mask`).
///
/// Probes `map_name`'s own `.upk` first (for example `Glacial_P.upk`, `SouthernShelf_P.upk`,
/// `Ice_P.upk`), and for arctic/snow maps falls back cleanly to `Glacial_P.upk` for any texture
/// slot omitted by that map. Non-arctic maps (such as `Sanctuary_P`) do not fall back to
/// `Glacial_P.upk`. Returns an empty/partial [`CookedGlacialWeatherTextures`] when packages are
/// absent so the GPU renderer degrades cleanly to procedural quads.
pub fn load_cooked_map_weather_textures(
    cooked_dir: &Path,
    map_name: &str,
) -> CookedGlacialWeatherTextures {
    let mut result = CookedGlacialWeatherTextures::default();
    let primary_upk = normalize_map_upk_name(map_name);
    let is_arctic = AmbientWeatherPreset::for_map(map_name) == AmbientWeatherPreset::ArcticBlizzard;
    let is_glacial = primary_upk.eq_ignore_ascii_case("Glacial_P.upk");

    if !is_arctic && !is_glacial {
        return result;
    }

    fill_weather_textures_from_upk(cooked_dir, &primary_upk, &mut result, is_glacial);
    if !result.is_complete() && !is_glacial {
        fill_weather_textures_from_upk(cooked_dir, "Glacial_P.upk", &mut result, true);
    }
    result
}

/// Extracts and decodes the 4 real cooked weather `Texture2D` assets (`Snow_Flakes_Dif`,
/// `Snow_Panner_Dif`, `Snow_FlakesScreen_Dif`, `Snow_Dissipate_Mask`) from `Glacial_P.upk` under
/// `cooked_dir` with strict bounds checks.
///
/// Thin backwards-compatible wrapper around [`load_cooked_map_weather_textures`].
pub fn load_cooked_glacial_weather_textures(cooked_dir: &Path) -> CookedGlacialWeatherTextures {
    load_cooked_map_weather_textures(cooked_dir, "Glacial_P")
}

/// Screen perimeter zone matching `Part_Snow_Screen`'s edge emitters (`Splat_Top`, `Splat_Bottom`,
/// `Splat_L`, `Splat_R`) so lens snow splats frame the viewport without obscuring the crosshair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenSplatEdge {
    Top,
    Bottom,
    Left,
    Right,
}

/// Default viewport aspect ratio (`width / height`) used when positioning and projecting
/// `Part_Snow_Screen` camera-lens snow splats so rotated sprites remain strictly rectangular in
/// pixel space (**UNVERIFIED** host calibration).
pub const DEFAULT_SCREEN_SPLAT_VIEWPORT_ASPECT: f32 = 16.0 / 9.0;

/// One active `Part_Snow_Screen` camera-lens melting snow splat ready for screen-space GPU rendering
/// (**UNVERIFIED** host presentation calibration).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScreenSnowSplat {
    pub edge: ScreenSplatEdge,
    /// Viewport NDC center `(x, y)` in `[-0.96..=0.96]`, positioned so ALL 4 rotated quad corners
    /// stay strictly outside [`SCREEN_SPLAT_CENTER_KEEPOUT_NDC`].
    pub ndc_pos: [f32; 2],
    /// Isotropic sprite half-extents `(half_w, half_h)` in NDC-Y units (rotated rigidly BEFORE
    /// dividing X by `viewport_aspect` so rotated splats stay strictly rectangular with zero shear).
    pub half_extent_ndc: [f32; 2],
    /// Viewport aspect ratio (`width / height`, strictly `> 0.0`) used for NDC-X projection.
    pub viewport_aspect: f32,
    /// Sprite roll angle (radians).
    pub roll_rad: f32,
    /// Random 4×4 SubUV tile index (`0..16`) into `Snow_FlakesScreen_Dif`.
    pub subuv_tile: u8,
    /// Melting erosion progress in `[0.0, 1.0]` driven against `Snow_Dissipate_Mask`.
    pub melt: f32,
    /// Subtle opacity in `[0.0, 0.14]` (**UNVERIFIED** host calibration).
    pub alpha: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ScreenSnowSplatSlot {
    edge: ScreenSplatEdge,
    ndc_pos: [f32; 2],
    half_extent_ndc: [f32; 2],
    viewport_aspect: f32,
    roll_rad: f32,
    subuv_tile: u8,
    age: f32,
    lifetime: f32,
    peak_alpha: f32,
}

#[derive(Debug, Clone)]
struct ScreenSnowSplatPool {
    slots: [Option<ScreenSnowSplatSlot>; MAX_SCREEN_SNOW_SPLATS],
    spawn_accum: f32,
    spawn_seq: u32,
    viewport_aspect: f32,
}

impl Default for ScreenSnowSplatPool {
    fn default() -> Self {
        Self {
            slots: [None; MAX_SCREEN_SNOW_SPLATS],
            spawn_accum: 0.0,
            spawn_seq: 0,
            viewport_aspect: DEFAULT_SCREEN_SPLAT_VIEWPORT_ASPECT,
        }
    }
}

impl ScreenSnowSplatPool {
    fn set_viewport_aspect(&mut self, aspect: f32) {
        if aspect.is_finite() && aspect > 0.25 {
            self.viewport_aspect = aspect.clamp(0.5, 4.0);
        }
    }

    fn active_count(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    fn step(&mut self, dt: f32, snowfall_intensity: f32, outdoor_density: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let dt = dt.min(MAX_AMBIENT_STEP_DT_S);
        let snowfall = if snowfall_intensity.is_finite() { snowfall_intensity.clamp(0.0, 1.0) } else { 0.0 };
        let outdoor = if outdoor_density.is_finite() { outdoor_density.clamp(0.0, 1.0) } else { 0.0 };
        let exposed = snowfall > 0.0 && outdoor > SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD;
        let melt_rate = if exposed { 1.0 } else { 3.8 };
        for slot in &mut self.slots {
            if let Some(s) = slot.as_mut() {
                s.age += dt * melt_rate;
                if !s.age.is_finite() || !s.lifetime.is_finite() || s.lifetime <= 0.0 || s.age >= s.lifetime {
                    *slot = None;
                }
            }
        }
        if !exposed {
            self.spawn_accum = 0.0;
            return;
        }
        let intensity = snowfall;
        let exposure_scale = ((outdoor - SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD)
            / (1.0 - SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD))
            .clamp(0.0, 1.0);
        // Subtle outer-rim frost speck budget (`1..=3`; **UNVERIFIED** host calibration).
        let target_max = (1.0 + 2.0 * intensity * exposure_scale).round() as usize;
        let spawn_rate = (0.75 + 1.15 * intensity) * exposure_scale;
        if !self.spawn_accum.is_finite() || self.spawn_accum < 0.0 {
            self.spawn_accum = 0.0;
        }
        self.spawn_accum = (self.spawn_accum + dt * spawn_rate).min(MAX_SCREEN_SNOW_SPLATS as f32);
        let aspect = if self.viewport_aspect.is_finite() {
            self.viewport_aspect.clamp(0.5, 4.0)
        } else {
            DEFAULT_SCREEN_SPLAT_VIEWPORT_ASPECT
        };
        let mut spawned_this_step = 0usize;
        while self.spawn_accum >= 1.0 && spawned_this_step < MAX_SCREEN_SNOW_SPLATS {
            spawned_this_step += 1;
            self.spawn_accum -= 1.0;
            if self.active_count() >= target_max.min(MAX_SCREEN_SNOW_SPLATS) {
                break;
            }
            let Some(empty_slot) = self.slots.iter_mut().find(|s| s.is_none()) else {
                break;
            };
            let seq = self.spawn_seq;
            self.spawn_seq = self.spawn_seq.wrapping_add(1);
            let seed = 0x5C3E_1001_u32.wrapping_add(seq.wrapping_mul(0x9E37_79B9));
            let edge = match seq % 4 {
                0 => ScreenSplatEdge::Top,
                1 => ScreenSplatEdge::Right,
                2 => ScreenSplatEdge::Bottom,
                _ => ScreenSplatEdge::Left,
            };
            let roll_rad = (hash_unit(seed, 5) * std::f64::consts::TAU) as f32;
            let abs_c = cos_f64(f64::from(roll_rad)).abs() as f32;
            let abs_s = sin_f64(f64::from(roll_rad)).abs() as f32;

            // Compact isotropic lens-edge snow speck half-extents in NDC-Y units (`<= 0.05`),
            // clamped so the exact rotated bounding half-extent always stays strictly outside
            // SCREEN_SPLAT_CENTER_KEEPOUT_NDC (**UNVERIFIED** host calibration).
            let mut local_w = 0.026 + (hash_unit(seed, 3) as f32) * 0.018;
            let mut local_h = (local_w * (0.88 + (hash_unit(seed, 4) as f32) * 0.24)).min(0.05);
            let max_allowed_x = (0.96 - SCREEN_SPLAT_CENTER_KEEPOUT_NDC - 0.025).max(0.05);
            let max_allowed_y = (0.96 - SCREEN_SPLAT_CENTER_KEEPOUT_NDC - 0.025).max(0.05);
            let raw_bound_x = (local_w * abs_c + local_h * abs_s) / aspect;
            let raw_bound_y = local_w * abs_s + local_h * abs_c;
            let scale_x = if raw_bound_x > max_allowed_x {
                max_allowed_x / raw_bound_x
            } else {
                1.0
            };
            let scale_y = if raw_bound_y > max_allowed_y {
                max_allowed_y / raw_bound_y
            } else {
                1.0
            };
            let fit_scale = scale_x.min(scale_y);
            local_w *= fit_scale;
            local_h *= fit_scale;

            // Exact rotated NDC half-extents of the 4 transformed quad corners.
            let bound_x = (local_w * abs_c + local_h * abs_s) / aspect;
            let bound_y = local_w * abs_s + local_h * abs_c;

            let min_center_x = SCREEN_SPLAT_CENTER_KEEPOUT_NDC + bound_x + 0.02;
            let min_center_y = SCREEN_SPLAT_CENTER_KEEPOUT_NDC + bound_y + 0.02;
            let max_center = 0.96_f32;
            let t_depth = hash_unit(seed, 2) as f32;
            let depth_x = min_center_x + (max_center - min_center_x).max(0.0) * t_depth;
            let depth_y = min_center_y + (max_center - min_center_y).max(0.0) * t_depth;
            let u_along = (hash_unit(seed, 1) as f32) * 1.72 - 0.86;
            let ndc_pos = match edge {
                ScreenSplatEdge::Top => [u_along, depth_y.min(max_center)],
                ScreenSplatEdge::Bottom => [u_along, -(depth_y.min(max_center))],
                ScreenSplatEdge::Left => [-(depth_x.min(max_center)), u_along],
                ScreenSplatEdge::Right => [depth_x.min(max_center), u_along],
            };
            let subuv_tile = (seed.wrapping_mul(17) % 16) as u8;
            let lifetime = 2.4 + (hash_unit(seed, 6) as f32) * 2.2;
            // Delicate translucent frost mist ceiling (`0.05..=0.13`; **UNVERIFIED** host calibration).
            let peak_alpha = (0.05 + 0.08 * intensity * exposure_scale).clamp(0.05, 0.13);
            *empty_slot = Some(ScreenSnowSplatSlot {
                edge,
                ndc_pos,
                half_extent_ndc: [local_w, local_h],
                viewport_aspect: aspect,
                roll_rad,
                subuv_tile,
                age: 0.0,
                lifetime,
                peak_alpha,
            });
        }
    }

    fn collect_into(&self, outdoor_density: f32, out: &mut Vec<ScreenSnowSplat>) {
        out.clear();
        let exposure_fade = if outdoor_density > SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD {
            1.0_f32
        } else if outdoor_density.is_finite() {
            (outdoor_density / SCREEN_SNOW_SPLAT_EXPOSURE_THRESHOLD).clamp(0.0, 1.0)
        } else {
            0.0
        };
        for slot in self.slots.iter().flatten() {
            let u = (slot.age / slot.lifetime).clamp(0.0, 1.0);
            let fade_in = (u / 0.12).clamp(0.0, 1.0);
            let melt = ((u - 0.18) / 0.82).clamp(0.0, 1.0);
            let alpha = (slot.peak_alpha * fade_in * (1.0 - melt * 0.85) * (0.25 + 0.75 * exposure_fade))
                .clamp(0.0, 0.14);
            if alpha <= 0.005 {
                continue;
            }
            out.push(ScreenSnowSplat {
                edge: slot.edge,
                ndc_pos: slot.ndc_pos,
                half_extent_ndc: slot.half_extent_ndc,
                viewport_aspect: slot.viewport_aspect,
                roll_rad: slot.roll_rad,
                subuv_tile: slot.subuv_tile,
                melt,
                alpha,
            });
        }
    }
}

const LEVEL_PREFIX: &str = "TheWorld.PersistentLevel.";

/// Hard cap on simultaneously tracked world emitters (raised to 256 so all ~148 Sanctuary emitters stay
/// retained for camera-distance prioritization instead of alphabetical truncation; **UNVERIFIED**).
pub const MAX_AMBIENT_EMITTERS: usize = 256;
/// Hard cap on nearest world emitters evaluated per frame after camera-distance sorting so CPU particle
/// evaluation stays strictly bounded (< 0.1 ms) while always prioritizing emitters around the player.
pub const MAX_ACTIVE_EMITTERS_PER_FRAME: usize = 64;
/// Hard cap on simultaneously rendered ambient particle quads across alpha-blended and additive pipelines
/// (must stay `<= crate::vfx::MAX_VFX_QUADS`).
pub const MAX_AMBIENT_QUADS: usize = 768;
/// Bounded count of camera-local sunlit Pandora dust motes floating in `[150..900]` uu around the player eye.
pub const AMBIENT_DUST_MOTE_COUNT: usize = 48;
/// Bounded count of camera-local volcanic / industrial ash & ember motes when [`AmbientWeatherPreset::AshEmber`]
/// is active (36 drifting ash flakes + 28 rising glowing embers; **UNVERIFIED** host approximation).
pub const AMBIENT_ASH_EMBER_COUNT: usize = 64;
/// Fixed inline ring-buffer slot capacity for transient ambient gusts/sparks/ash bursts stepped in-place
/// with zero heap allocations (**UNVERIFIED** host calibration).
pub const AMBIENT_TRANSIENT_RING_CAP: usize = 64;

/// Cooked `Mati_Snow_Flakes` start colour observed in `Glacial_P.upk` (`WeatherSystem_Blizzard_GlacialP` &
/// `WeatherSystem_Snow_IceP`) and `Glacial_FX.upk` (`Part_Snow_Slow_Large`); host shader mapping remains
/// **UNVERIFIED**.
pub const COOKED_GLACIAL_SNOW_FLAKE_RGB: [f32; 3] = [0.75, 0.90, 1.00];
/// Cooked `Part_AmbientDust` `Color` parameter default observed in `Sanctuary_FX.upk`; host HDR shimmer
/// scaling remains **UNVERIFIED**.
pub const COOKED_SANCTUARY_DUST_RGB: [f32; 3] = [0.50, 0.40, 0.30];

/// Near-camera forward clear-zone depth (uu) in hip-fire inside which camera-local weather particles fade
/// away from the crosshair ray so snowfall never obscures the aiming reticle (**UNVERIFIED** host comfort).
pub const CROSSHAIR_CLEAR_DIST_HIP_UU: f32 = 220.0;
/// Expanded near-camera forward clear-zone depth (uu) at full Aim Down Sights (`ads_blend == 1.0`) so snow
/// crystals and gusts never white-out ADS iron sights or scopes (**UNVERIFIED** host comfort).
pub const CROSSHAIR_CLEAR_DIST_ADS_UU: f32 = 420.0;
/// Inner hard-clear cone cosine (~10 deg half-angle) around the camera forward ray in hip-fire (**UNVERIFIED**).
pub const CROSSHAIR_CLEAR_INNER_COS_HIP: f32 = 0.985;
/// Outer smooth-feather cone cosine (~20 deg half-angle) around the camera forward ray in hip-fire (**UNVERIFIED**).
pub const CROSSHAIR_CLEAR_OUTER_COS_HIP: f32 = 0.940;
/// Inner hard-clear cone cosine (~20 deg half-angle) around the camera forward ray in full ADS (**UNVERIFIED**).
pub const CROSSHAIR_CLEAR_INNER_COS_ADS: f32 = 0.940;
/// Outer smooth-feather cone cosine (~33 deg half-angle) around the camera forward ray in full ADS (**UNVERIFIED**).
pub const CROSSHAIR_CLEAR_OUTER_COS_ADS: f32 = 0.840;
/// Default view-frustum half-cone cosine (~80 deg half-angle / 160 deg full cone) providing generous
/// mouse-turn margin for 16:9 FOV (~110 deg horizontal) while culling behind-camera ambient particles
/// (**UNVERIFIED** host budget tuning).
pub const DEFAULT_VIEW_FRUSTUM_COS_HALF_FOV: f32 = 0.17;

/// Default camera-local snowfall intensity auto-enabled when a scene contains cooked snow emitters
/// or matches an arctic map preset (`Glacial_P`, `SouthernShelf_P`, `Ice_P`; **UNVERIFIED** host approximation).
pub const DEFAULT_SNOWFALL_INTENSITY: f32 = 0.90;
/// Minimum camera-local falling snow crystal count when `snowfall_intensity > 0.0` (**UNVERIFIED** host approximation).
pub const SNOWFLAKE_MIN_COUNT: usize = 72;
/// Maximum camera-local falling snow crystal count at `snowfall_intensity == 1.0`
/// (split into crisp foreground crystals + softer mid-field crystals; **UNVERIFIED** host approximation).
pub const SNOWFLAKE_MAX_COUNT: usize = 180;
/// Minimum camera-local wind-slanted falling snow streak count when `snowfall_intensity > 0.0`
/// (**UNVERIFIED** host approximation).
pub const SNOW_STREAK_MIN_COUNT: usize = 44;
/// Maximum camera-local wind-slanted falling snow streak count at `snowfall_intensity == 1.0`
/// (**UNVERIFIED** host approximation).
pub const SNOW_STREAK_MAX_COUNT: usize = 96;
/// Minimum camera-local low-altitude blowing snow gust count when `snowfall_intensity > 0.0` (**UNVERIFIED**).
pub const SNOW_GUST_MIN_COUNT: usize = 16;
/// Maximum camera-local low-altitude blowing snow gust count at `snowfall_intensity == 1.0`
/// (**UNVERIFIED** host calibration).
pub const SNOW_GUST_MAX_COUNT: usize = 32;
/// Fixed pre-allocated foreground snow crystal slot capacity inside [`AmbientVfxState`].
const BLIZZARD_NEAR_CRYSTAL_CAP: usize = 72;
/// Fixed pre-allocated mid-field snow crystal slot capacity inside [`AmbientVfxState`].
const BLIZZARD_MID_CRYSTAL_CAP: usize = SNOWFLAKE_MAX_COUNT - BLIZZARD_NEAR_CRYSTAL_CAP;
/// Total fixed pre-allocated camera-local arctic blizzard particle slots reused in-place during `step(...)`.
pub const BLIZZARD_POOL_CAPACITY: usize =
    SNOWFLAKE_MAX_COUNT + SNOW_STREAK_MAX_COUNT + SNOW_GUST_MAX_COUNT;

/// Inner radius (uu) inside which camera-local dust motes are completely faded out so they never obstruct vision.
pub const DUST_MOTE_MIN_DIST: f32 = 150.0;
/// Distance (uu) where camera-local dust motes reach full soft opacity.
pub const DUST_MOTE_FADE_IN_DIST: f32 = 260.0;
/// Distance (uu) where camera-local dust motes begin fading out toward the outer shell.
pub const DUST_MOTE_FADE_OUT_DIST: f32 = 720.0;
/// Outer radius (uu) beyond which camera-local dust motes fade completely to zero.
pub const DUST_MOTE_MAX_DIST: f32 = 900.0;

/// Horizontal camera near-keepout cylinder radius (uu) strictly honored by all camera-local arctic blizzard
/// crystals, wind-slanted snow streaks, and blowing gusts so particles never clip the crosshair or viewmodel
/// (**UNVERIFIED** host calibration).
pub const SNOW_NEAR_KEEPOUT_XY: f32 = 70.0;
/// Inner 3D radius (uu) inside which camera-local falling snowflakes fade out cleanly (`== SNOW_NEAR_KEEPOUT_XY`).
pub const SNOWFLAKE_MIN_DIST: f32 = SNOW_NEAR_KEEPOUT_XY;
/// Near-camera 3D exclusion radius (uu) for `NearCrystal` flakes so close crystals stay small,
/// crisp windblown flecks instead of huge blurry lens stars (**UNVERIFIED** host calibration).
const SNOWFLAKE_NEAR_MIN_DIST: f32 = 120.0;
/// Distance (uu) where camera-local foreground snow crystals reach full crisp opacity (**UNVERIFIED**).
pub const SNOWFLAKE_FADE_IN_DIST: f32 = 220.0;
/// Distance (uu) where mid-field falling snowflakes begin fading out toward the outer shell.
pub const SNOWFLAKE_FADE_OUT_DIST: f32 = 860.0;
/// Outer radius (uu) beyond which camera-local falling snowflakes fade completely to zero.
pub const SNOWFLAKE_MAX_DIST: f32 = 1100.0;
/// Outer radius (uu) for the fast foreground snow crystal parallax stratum (**UNVERIFIED**).
const SNOWFLAKE_NEAR_FADE_OUT_DIST: f32 = 315.0;
const SNOWFLAKE_NEAR_MAX_DIST: f32 = 420.0;
/// Inner/fade distances (uu) for the mid-field snow crystal stratum (**UNVERIFIED**).
const SNOWFLAKE_MID_MIN_DIST: f32 = 160.0;
const SNOWFLAKE_MID_FADE_IN_DIST: f32 = 270.0;

/// Inner radius (uu) for wind-slanted diagonal falling snow streaks (`AmbientQuadShape::SnowGust`; **UNVERIFIED**).
pub const SNOW_STREAK_MIN_DIST: f32 = 110.0;
/// Distance (uu) where wind-slanted snow streaks reach full opacity (**UNVERIFIED**).
pub const SNOW_STREAK_FADE_IN_DIST: f32 = 185.0;
/// Distance (uu) where wind-slanted snow streaks begin fading out (**UNVERIFIED**).
pub const SNOW_STREAK_FADE_OUT_DIST: f32 = 620.0;
/// Outer radius (uu) beyond which wind-slanted snow streaks fade completely to zero (**UNVERIFIED**).
pub const SNOW_STREAK_MAX_DIST: f32 = 820.0;

/// Inner radius (uu) for any `AmbientQuadShape::SnowGust`-rendered camera blizzard quad (streaks start at
/// `110 uu`; wide low-altitude spindrift wisps start further out at `SNOW_SPINDRIFT_MIN_DIST`; **UNVERIFIED**).
pub const SNOW_GUST_MIN_DIST: f32 = SNOW_STREAK_MIN_DIST;
/// Inner radius (uu) inside which wide low-altitude blowing snow spindrift gusts fade out cleanly
/// (**UNVERIFIED** host calibration).
pub const SNOW_SPINDRIFT_MIN_DIST: f32 = 240.0;
/// Distance (uu) where camera-local blowing snow spindrift gusts reach full translucent opacity
/// (**UNVERIFIED** host calibration).
pub const SNOW_GUST_FADE_IN_DIST: f32 = 380.0;
/// Distance (uu) where camera-local blowing snow gusts begin fading out toward the horizon.
pub const SNOW_GUST_FADE_OUT_DIST: f32 = 1080.0;
/// Outer radius (uu) beyond which camera-local blowing snow gusts fade completely to zero.
pub const SNOW_GUST_MAX_DIST: f32 = 1380.0;

/// Toroidal world-space wrap box spans (uu) for parallax-accurate camera-local dust motes
/// (`>= 2.0 * DUST_MOTE_MAX_DIST` on every axis so wrapping always occurs where `far_fade == 0.0`).
const DUST_BOX_XY: f64 = 1800.0;
const DUST_BOX_Z: f64 = 1800.0;

/// Toroidal world-space wrap box spans (uu) for crisp foreground falling snow crystals
/// (`>= 2.0 * SNOWFLAKE_NEAR_MAX_DIST` on every axis so wraps occur strictly where `far_fade == 0.0`).
const SNOWFLAKE_NEAR_BOX_XY: f64 = 900.0;
const SNOWFLAKE_NEAR_BOX_Z: f64 = 900.0;

/// Toroidal world-space wrap box spans (uu) for parallax-accurate mid-field falling snowflakes
/// (`>= 2.0 * SNOWFLAKE_MAX_DIST` on every axis so wrapping always occurs where `far_fade == 0.0`).
const SNOWFLAKE_BOX_XY: f64 = 2300.0;
const SNOWFLAKE_BOX_Z: f64 = 2300.0;

/// Toroidal world-space wrap box spans (uu) for wind-slanted diagonal falling snow streaks
/// (`>= 2.0 * SNOW_STREAK_MAX_DIST` on every axis so wrapping always occurs where `far_fade == 0.0`).
const SNOW_STREAK_BOX_XY: f64 = 1700.0;
const SNOW_STREAK_BOX_Z: f64 = 1700.0;

/// Toroidal horizontal wrap box span (uu) for ground-level blowing snow gusts
/// (`>= 2.0 * SNOW_GUST_MAX_DIST` so X/Y wrapping always occurs where `far_fade == 0.0`).
const SNOW_GUST_BOX_XY: f64 = 2800.0;

/// Maximum camera distance (uu) at which short-range emitters (steam, sparks, local dust, drips) emit quads.
const LOCAL_EMITTER_MAX_DIST: f64 = 3200.0;
/// Maximum camera distance (uu) at which burning wreckage / fire barrel flames emit quads so distant
/// burning wreckage (~3,300 uu from spawn in `Glacial_P`) stays clearly visible (**UNVERIFIED**).
const FIRE_EMITTER_MAX_DIST: f64 = 5500.0;
/// Vertical offset (uu) above a placed `WillowInteractiveObject` fire barrel's origin for its live flame emitter.
const FIRE_BARREL_Z_OFFSET: f32 = 55.0;
/// Vertical offset (uu) below Roland HQ's ceiling-mounted `IO_RolandHQProjector` origin for its cyan
/// holographic beam volume (`UNVERIFIED` clean-room calibration matching observed `Part_Ep10_Objects` /
/// `Part_Gen_RaidersRotating` child offsets).
const ROLAND_PROJECTOR_Z_OFFSET: f32 = -90.0;
/// Vertical offset (uu) above a placed `CharacterCustomizationMachine` (Quick Change) origin for its cyan
/// holographic projector shimmer (`UNVERIFIED` clean-room calibration matching observed `Master_CMHolo` /
/// `Part_HyperionEyeProjector` child offsets).
const QUICK_CHANGE_HOLO_Z_OFFSET: f32 = 140.0;
/// Maximum camera distance (uu) at which tall/wide emitters (chimney smoke, hologram beams, snow weather) emit quads.
const SKYLINE_EMITTER_MAX_DIST: f64 = 6500.0;

/// Strict cap on simultaneously emitted real-time flickering ambient point lights (`FireFlame`,
/// `ElectricSpark`, `HologramBeam`) so ambient fire barrels/furnaces/sparks never crowd out
/// combat muzzle flashes, Phaselock orbs, or static map lamps (**UNVERIFIED** host budget).
pub const MAX_AMBIENT_FLICKER_LIGHTS: usize = 8;
/// Maximum camera distance (uu) at which `FireFlame` emitters (`Part_Claptrap_Furnace_Fire`,
/// `fire_barrel`, torches) synthesize flickering warm dynamic point lights (**UNVERIFIED**).
pub const AMBIENT_FIRE_LIGHT_CULL_DIST_UU: f32 = 2400.0;
/// Maximum camera distance (uu) at which `ElectricSpark` / `HologramBeam` emitters
/// (`Part_HyperionAccessScan`, `Part_Loader_EyeGlow`) synthesize intermittent cyan-blue dynamic
/// micro-pulse point lights (**UNVERIFIED**).
pub const AMBIENT_SPARK_LIGHT_CULL_DIST_UU: f32 = 1600.0;
/// Base linear RGB for flickering warm orange-amber `FireFlame` point lights (**UNVERIFIED**).
pub const AMBIENT_FIRE_LIGHT_BASE_RGB: [f32; 3] = [1.0, 0.44, 0.11];
/// Base linear RGB for intermittent crisp cyan-blue `ElectricSpark` point lights (**UNVERIFIED**).
pub const AMBIENT_SPARK_LIGHT_BASE_RGB: [f32; 3] = [0.24, 0.78, 1.0];
/// Base linear RGB for pulsing cyan-blue `HologramBeam` scanner/eye-glow point lights (**UNVERIFIED**).
pub const AMBIENT_HOLO_LIGHT_BASE_RGB: [f32; 3] = [0.20, 0.74, 1.0];
/// Distance attenuation falloff exponent for flickering `FireFlame` point lights (**UNVERIFIED**).
const AMBIENT_FIRE_LIGHT_FALLOFF: f32 = 1.8;
/// Distance attenuation falloff exponent for `ElectricSpark` / `HologramBeam` micro-pulses (**UNVERIFIED**).
const AMBIENT_SPARK_LIGHT_FALLOFF: f32 = 2.0;
/// Pre-allocated scratch capacity for combined combat-transient + ambient-flicker dynamic lights.
const AMBIENT_FLICKER_SCRATCH_CAP: usize = MAX_TRANSIENT_LIGHTS + MAX_AMBIENT_FLICKER_LIGHTS;

/// Clean-room ambient classification for placed `Engine.Emitter` actors (**UNVERIFIED** host approximation).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AmbientEmitterKind {
    SteamVent,
    ChimneySmoke,
    ElectricSpark,
    HologramBeam,
    AmbientDust,
    Snowfall,
    BlowingSnow,
    FireFlame,
    Drip,
    /// Falling waterfall mist sheet and rising base splash/spray puffs (**UNVERIFIED**).
    WaterfallMist,
    /// Slow elevated orbital flight silhouettes for distant circling Rakks (**UNVERIFIED**).
    DistantRakks,
    /// Soft drifting glowbug fireflies and subtle dusty flying insects (**UNVERIFIED**).
    AmbientInsects,
    /// Gentle wind-swirling orbiting paper/trash eddies (**UNVERIFIED**).
    BlowingTrash,
}

/// Camera-local atmospheric weather mode active on [`AmbientVfxState`] (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AmbientWeatherMode {
    /// Warm sunlit Pandora dust motes (Sanctuary and arid/indoor maps).
    #[default]
    SunlitDust,
    /// Arctic falling snowflakes + wind-slanted snow streaks + blowing snow spindrift gusts
    /// (`Glacial_P` / `SouthernShelf_P` / `Ice_P`).
    SnowBlizzard,
    /// Volcanic / industrial ash flakes + rising warm ember motes (`Ash_P`, `Boss_Volcano_P`,
    /// `CraterLake_P`, `EridiumBlight_P`, `Sanctuary_Hole_P`; **UNVERIFIED** host approximation).
    AshEmber,
}

/// High-level weather preset selector for biome-distinct camera-local ambient VFX (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AmbientWeatherPreset {
    /// Warm sunlit Pandora dust motes (`Sanctuary_P` and temperate/arid maps).
    #[default]
    SunlitDust,
    /// Visible arctic blizzard: wind-slanted falling snow streaks, fluttering foreground/mid crystals,
    /// and sweeping icy wind gusts (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `TundraExpress_P`).
    ArcticBlizzard,
    /// Volcanic / industrial ash flakes and rising embers (`Ash_P`, `Boss_Volcano_P`, `CraterLake_P`,
    /// `Fyrestone_P`, `EridiumBlight_P`, `Sanctuary_Hole_P`; **UNVERIFIED**).
    AshEmber,
}

fn normalize_map_stem(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let stem = if leaf.len() >= 4 && leaf.as_bytes()[leaf.len() - 4..].eq_ignore_ascii_case(b".upk") {
        &leaf[..leaf.len() - 4]
    } else {
        leaf
    };
    stem.to_ascii_lowercase()
}

impl AmbientWeatherPreset {
    /// Selects the host weather preset for a persistent map stem (`UNVERIFIED` host biome mapping).
    pub fn for_map(map_name: &str) -> Self {
        let stem = normalize_map_stem(map_name);
        if stem == "glacial_p"
            || stem.starts_with("glacial_")
            || stem == "southernshelf_p"
            || stem.starts_with("southernshelf_")
            || stem == "ice_p"
            || stem.starts_with("ice_")
            || stem == "tundraexpress_p"
            || stem.starts_with("tundraexpress_")
            || stem == "frost_p"
            || stem.starts_with("frost_")
        {
            Self::ArcticBlizzard
        } else if stem == "ash_p"
            || stem.starts_with("ash_")
            || stem == "boss_volcano_p"
            || stem.starts_with("boss_volcano")
            || stem == "craterlake_p"
            || stem.starts_with("craterlake_")
            || stem == "fyrestone_p"
            || stem.starts_with("fyrestone_")
            || stem == "eridiumblight_p"
            || stem.starts_with("eridiumblight_")
            || stem == "sanctuary_hole_p"
            || stem.starts_with("sanctuary_hole")
        {
            Self::AshEmber
        } else {
            Self::SunlitDust
        }
    }
}

/// Map-matched ambient palette & wind tuning derived from cooked level emitter colors
/// (`Glacial_P.upk` `[0.75, 0.90, 1.00]`, `Sanctuary_FX.upk` `[0.50, 0.40, 0.30]`) with **UNVERIFIED**
/// host visual presentation scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmbientBiomePalette {
    /// Weather preset paired with this biome.
    pub preset: AmbientWeatherPreset,
    /// Snow crystal base linear RGB (`<= 1.0`, sub-bloom; cooked `Glacial_P` reference `[0.75, 0.90, 1.00]`).
    pub snow_rgb: [f32; 3],
    /// Low-altitude spindrift wind-gust linear RGB (`<= 1.0`; **UNVERIFIED**).
    pub wind_gust_rgb: [f32; 3],
    /// Prevailing wind velocity multiplier (`1.0` for `Glacial_P` blizzard vs `0.62` for calmer `Ice_P`;
    /// reflects cooked `WeatherSystem_Blizzard_GlacialP` vs `WeatherSystem_Snow_IceP`, **UNVERIFIED**).
    pub wind_speed_scale: f32,
    /// Warm sunlit Pandora dust mote linear HDR tint (**UNVERIFIED**).
    pub dust_rgb: [f32; 3],
    /// Drifting ash flake linear RGB (`>= 0.14` non-black floor; **UNVERIFIED**).
    pub ash_rgb: [f32; 3],
    /// Rising ember spark linear HDR tint (**UNVERIFIED**).
    pub ember_rgb: [f32; 3],
}

impl Default for AmbientBiomePalette {
    fn default() -> Self {
        Self::sanctuary_sunlit()
    }
}

impl AmbientBiomePalette {
    /// Warm sunlit Sanctuary dust & industrial smoke palette (informed by cooked `Sanctuary_FX.upk`
    /// `Part_AmbientDust` `[0.50, 0.40, 0.30]`; HDR shimmer scaling **UNVERIFIED**).
    pub const fn sanctuary_sunlit() -> Self {
        Self {
            preset: AmbientWeatherPreset::SunlitDust,
            snow_rgb: COOKED_GLACIAL_SNOW_FLAKE_RGB,
            wind_gust_rgb: [0.46, 0.63, 0.87],
            wind_speed_scale: 1.0,
            dust_rgb: [1.48, 1.14, 0.68],
            ash_rgb: [0.28, 0.25, 0.23],
            ember_rgb: [3.10, 1.25, 0.26],
        }
    }

    /// High-wind Windshear Waste / Southern Shelf arctic blizzard palette (cooked `Glacial_P.upk`
    /// `Mati_Snow_Flakes` `[0.75, 0.90, 1.00]` + twilight spindrift; **UNVERIFIED** host calibration).
    pub const fn glacial_blizzard() -> Self {
        Self {
            preset: AmbientWeatherPreset::ArcticBlizzard,
            snow_rgb: COOKED_GLACIAL_SNOW_FLAKE_RGB,
            wind_gust_rgb: [0.46, 0.63, 0.87],
            wind_speed_scale: 1.0,
            dust_rgb: [1.48, 1.14, 0.68],
            ash_rgb: [0.30, 0.32, 0.36],
            ember_rgb: [3.15, 1.35, 0.28],
        }
    }

    /// Calmer Three Horns / Tundra snowfall palette (cooked `WeatherSystem_Snow_IceP` vertical fall with
    /// lower horizontal wind vs `WeatherSystem_Blizzard_GlacialP`; **UNVERIFIED** host calibration).
    pub const fn alpine_snowfall() -> Self {
        Self {
            preset: AmbientWeatherPreset::ArcticBlizzard,
            snow_rgb: COOKED_GLACIAL_SNOW_FLAKE_RGB,
            wind_gust_rgb: [0.48, 0.64, 0.88],
            wind_speed_scale: 0.62,
            dust_rgb: [1.48, 1.14, 0.68],
            ash_rgb: [0.30, 0.32, 0.36],
            ember_rgb: [3.10, 1.30, 0.28],
        }
    }

    /// Volcanic / industrial ash and rising glowing ember palette (**UNVERIFIED** host approximation).
    pub const fn volcanic_ash_ember() -> Self {
        Self {
            preset: AmbientWeatherPreset::AshEmber,
            snow_rgb: COOKED_GLACIAL_SNOW_FLAKE_RGB,
            wind_gust_rgb: [0.44, 0.40, 0.38],
            wind_speed_scale: 0.85,
            dust_rgb: [1.65, 1.05, 0.52],
            ash_rgb: [0.28, 0.24, 0.22],
            ember_rgb: [3.35, 1.18, 0.22],
        }
    }

    /// Returns a copy with all numeric fields clamped to finite, non-negative bounds (**UNVERIFIED**).
    pub fn sanitized(self) -> Self {
        let clean_rgb = |rgb: [f32; 3], fallback: [f32; 3], hi: f32| -> [f32; 3] {
            [
                if rgb[0].is_finite() { rgb[0].clamp(0.0, hi) } else { fallback[0] },
                if rgb[1].is_finite() { rgb[1].clamp(0.0, hi) } else { fallback[1] },
                if rgb[2].is_finite() { rgb[2].clamp(0.0, hi) } else { fallback[2] },
            ]
        };
        let fallback = match self.preset {
            AmbientWeatherPreset::ArcticBlizzard => Self::glacial_blizzard(),
            AmbientWeatherPreset::AshEmber => Self::volcanic_ash_ember(),
            AmbientWeatherPreset::SunlitDust => Self::sanctuary_sunlit(),
        };
        Self {
            preset: self.preset,
            snow_rgb: clean_rgb(self.snow_rgb, fallback.snow_rgb, 2.0),
            wind_gust_rgb: clean_rgb(self.wind_gust_rgb, fallback.wind_gust_rgb, 2.0),
            wind_speed_scale: if self.wind_speed_scale.is_finite() {
                self.wind_speed_scale.clamp(0.25, 2.0)
            } else {
                fallback.wind_speed_scale
            },
            dust_rgb: clean_rgb(self.dust_rgb, fallback.dust_rgb, 8.0),
            ash_rgb: clean_rgb(self.ash_rgb, fallback.ash_rgb, 2.0),
            ember_rgb: clean_rgb(self.ember_rgb, fallback.ember_rgb, 12.0),
        }
    }

    /// Resolves the map-matched [`AmbientBiomePalette`] for a persistent map name (**UNVERIFIED**).
    pub fn for_map(map_name: &str) -> Self {
        let stem = normalize_map_stem(map_name);
        match AmbientWeatherPreset::for_map(map_name) {
            AmbientWeatherPreset::ArcticBlizzard => {
                if stem == "ice_p"
                    || stem.starts_with("ice_")
                    || stem == "tundraexpress_p"
                    || stem.starts_with("tundraexpress_")
                {
                    Self::alpine_snowfall()
                } else {
                    Self::glacial_blizzard()
                }
            }
            AmbientWeatherPreset::AshEmber => Self::volcanic_ash_ember(),
            AmbientWeatherPreset::SunlitDust => Self::sanctuary_sunlit(),
        }
    }
}

/// Camera pose, view-frustum cone, and ADS state used to budget ambient particles around the active view
/// and clear the near-camera crosshair cone so snow never white-outs hip or ADS sights (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraViewFilter {
    /// Camera eye position in world space (uu).
    pub position: [f32; 3],
    /// Unit camera look direction in world space (`+X` forward at yaw 0, pitch 0).
    pub forward: [f32; 3],
    /// Cosine of the view-frustum half-cone angle (default [`DEFAULT_VIEW_FRUSTUM_COS_HALF_FOV`]).
    pub cos_half_fov: f32,
    /// Aim Down Sights blend in `[0.0, 1.0]` (`0.0` = hip-fire, `1.0` = full ADS sight/scope).
    pub ads_blend: f32,
}

impl CameraViewFilter {
    /// Creates a validated view filter from `position` and `forward` (normalized; falls back to `[1, 0, 0]`).
    pub fn new(position: [f32; 3], forward: [f32; 3]) -> Self {
        let fwd = normalize_vec3_or(forward, [1.0, 0.0, 0.0]);
        Self {
            position,
            forward: fwd,
            cos_half_fov: DEFAULT_VIEW_FRUSTUM_COS_HALF_FOV,
            ads_blend: 0.0,
        }
    }

    /// Derives a view filter from UE3 left-handed camera `right` and `up` basis vectors (`forward = right x up`).
    pub fn from_camera_basis(position: [f32; 3], right: [f32; 3], up: [f32; 3]) -> Self {
        let r = [f64::from(right[0]), f64::from(right[1]), f64::from(right[2])];
        let u = [f64::from(up[0]), f64::from(up[1]), f64::from(up[2])];
        let fwd = [
            (r[1] * u[2] - r[2] * u[1]) as f32,
            (r[2] * u[0] - r[0] * u[2]) as f32,
            (r[0] * u[1] - r[1] * u[0]) as f32,
        ];
        Self::new(position, fwd)
    }

    /// Sets Aim Down Sights blend in `[0.0, 1.0]` (widening & deepening the crosshair clear-zone during ADS).
    pub fn with_ads_blend(mut self, ads_blend: f32) -> Self {
        self.ads_blend = if ads_blend.is_finite() {
            ads_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self
    }

    /// Overrides the frustum half-cone cosine (clamped to `[-1.0, 0.98]`; `-1.0` disables frustum culling).
    pub fn with_cos_half_fov(mut self, cos_half_fov: f32) -> Self {
        if cos_half_fov.is_finite() {
            self.cos_half_fov = cos_half_fov.clamp(-1.0, 0.98);
        }
        self
    }
}

fn normalize_vec3_or(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !v.iter().all(|c| c.is_finite()) {
        return fallback;
    }
    let x = f64::from(v[0]);
    let y = f64::from(v[1]);
    let z = f64::from(v[2]);
    let len_sq = x * x + y * y + z * z;
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return fallback;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    [(x * inv) as f32, (y * inv) as f32, (z * inv) as f32]
}

/// Evaluates whether a world-space sphere `(pos, bound_radius_uu)` intersects the camera's forward
/// view-frustum cone (`view.cos_half_fov` with radius slack so large wisps never pop on camera turns;
/// **UNVERIFIED** host culling budget).
pub fn is_in_view_frustum(pos: [f32; 3], bound_radius_uu: f32, view: &CameraViewFilter) -> bool {
    if !pos.iter().all(|c| c.is_finite()) || !view.position.iter().all(|c| c.is_finite()) {
        return false;
    }
    let dx = f64::from(pos[0]) - f64::from(view.position[0]);
    let dy = f64::from(pos[1]) - f64::from(view.position[1]);
    let dz = f64::from(pos[2]) - f64::from(view.position[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() {
        return false;
    }
    let r = if bound_radius_uu.is_finite() && bound_radius_uu > 0.0 {
        f64::from(bound_radius_uu)
    } else {
        0.0
    };
    let dist = sqrt_f64(dist_sq);
    if dist <= r + 1e-3 {
        return true;
    }
    let fwd = [
        f64::from(view.forward[0]),
        f64::from(view.forward[1]),
        f64::from(view.forward[2]),
    ];
    let along = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
    along + r >= f64::from(view.cos_half_fov) * dist
}

/// Computes the smooth opacity multiplier in `[0.0, 1.0]` for a camera-local weather particle at `pos`
/// relative to the near-camera crosshair clear-zone cone.
///
/// Returns `0.0` directly in front of the crosshair/ADS optic inside the clear cone (so falling snow and
/// gusts never white-out hip reticles or ADS iron sights/scopes), smoothly feathering to `1.0` toward the
/// cone edge and beyond `clear_dist` (**UNVERIFIED** host comfort calibration).
pub fn evaluate_crosshair_clear_factor(pos: [f32; 3], view: &CameraViewFilter) -> f32 {
    if !pos.iter().all(|c| c.is_finite()) || !view.position.iter().all(|c| c.is_finite()) {
        return 0.0;
    }
    let ads = f64::from(view.ads_blend.clamp(0.0, 1.0));
    let clear_dist = f64::from(CROSSHAIR_CLEAR_DIST_HIP_UU)
        + (f64::from(CROSSHAIR_CLEAR_DIST_ADS_UU) - f64::from(CROSSHAIR_CLEAR_DIST_HIP_UU)) * ads;
    let dx = f64::from(pos[0]) - f64::from(view.position[0]);
    let dy = f64::from(pos[1]) - f64::from(view.position[1]);
    let dz = f64::from(pos[2]) - f64::from(view.position[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() || dist_sq <= 1e-6 {
        return 0.0;
    }
    let dist = sqrt_f64(dist_sq);
    if dist >= clear_dist {
        return 1.0;
    }
    let fwd = [
        f64::from(view.forward[0]),
        f64::from(view.forward[1]),
        f64::from(view.forward[2]),
    ];
    let cos_ang = ((dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist).clamp(-1.0, 1.0);
    let inner_cos = f64::from(CROSSHAIR_CLEAR_INNER_COS_HIP)
        + (f64::from(CROSSHAIR_CLEAR_INNER_COS_ADS) - f64::from(CROSSHAIR_CLEAR_INNER_COS_HIP))
            * ads;
    let outer_cos = f64::from(CROSSHAIR_CLEAR_OUTER_COS_HIP)
        + (f64::from(CROSSHAIR_CLEAR_OUTER_COS_ADS) - f64::from(CROSSHAIR_CLEAR_OUTER_COS_HIP))
            * ads;
    if cos_ang <= outer_cos {
        return 1.0;
    }
    // Smoothly clear inside the cone and depth envelope (strict 0.0 inside inner cone & inner 72% depth).
    let ang_clear = smoothstep_f64(outer_cos, inner_cos, cos_ang);
    let depth_clear = 1.0 - smoothstep_f64(clear_dist * 0.72, clear_dist, dist);
    (1.0 - ang_clear * depth_clear).clamp(0.0, 1.0) as f32
}

/// Pre-allocated camera-local sunlit dust mote particle stepped in-place with zero heap allocations
/// (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
struct DustMoteParticle {
    seed: u32,
    offset: [f64; 3],
    base_vel: [f64; 3],
    sway_amp: [f64; 3],
    sway_freq: [f64; 3],
    phase_offset: f64,
    twinkle_freq: f64,
    half_size: f32,
    warmth: f32,
}

/// Pre-allocated camera-local ash flake or rising ember mote stepped in-place with zero heap allocations
/// (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
struct AshEmberParticle {
    is_ember: bool,
    seed: u32,
    offset: [f64; 3],
    base_vel: [f64; 3],
    sway_amp: f64,
    sway_freq: f64,
    phase_offset: f64,
    half_size: f32,
    tint_var: f32,
}

/// Transient ambient particle stored inline in [`AmbientTransientRing`] with zero per-frame allocations
/// (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmbientRingParticle {
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub half_size: f32,
    pub roll_rad: f32,
    pub angular_vel: f32,
    pub color: [f32; 4],
    pub shape: AmbientQuadShape,
    pub blend: AmbientBlend,
    pub age: f32,
    pub duration: f32,
}

impl AmbientRingParticle {
    fn is_valid(&self) -> bool {
        self.position.iter().all(|v| v.is_finite())
            && self.velocity.iter().all(|v| v.is_finite())
            && self.half_size.is_finite()
            && self.half_size > 0.0
            && self.roll_rad.is_finite()
            && self.angular_vel.is_finite()
            && self.color.iter().all(|v| v.is_finite())
            && self.color[0] >= 0.0
            && self.color[1] >= 0.0
            && self.color[2] >= 0.0
            && self.color[3] > 0.0
            && self.age.is_finite()
            && self.age >= 0.0
            && self.duration.is_finite()
            && self.duration > 0.0
    }
}

/// Inline fixed-capacity ring buffer (`AMBIENT_TRANSIENT_RING_CAP` slots) stepped and pushed in-place
/// with zero heap allocations (**UNVERIFIED**).
#[derive(Debug, Clone)]
struct AmbientTransientRing {
    slots: [Option<AmbientRingParticle>; AMBIENT_TRANSIENT_RING_CAP],
    cursor: usize,
}

impl Default for AmbientTransientRing {
    fn default() -> Self {
        Self {
            slots: [None; AMBIENT_TRANSIENT_RING_CAP],
            cursor: 0,
        }
    }
}

impl AmbientTransientRing {
    fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    fn push(&mut self, p: AmbientRingParticle) -> bool {
        if !p.is_valid() {
            return false;
        }
        self.slots[self.cursor] = Some(p);
        self.cursor = (self.cursor + 1) % AMBIENT_TRANSIENT_RING_CAP;
        true
    }

    fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        for slot in &mut self.slots {
            if let Some(p) = slot.as_mut() {
                p.age += dt;
                if !p.age.is_finite()
                    || !p.duration.is_finite()
                    || p.duration <= 0.0
                    || p.age >= p.duration
                {
                    *slot = None;
                    continue;
                }
                p.position[0] += p.velocity[0] * dt;
                p.position[1] += p.velocity[1] * dt;
                p.position[2] += p.velocity[2] * dt;
                p.roll_rad += p.angular_vel * dt;
                if !p.position.iter().all(|v| v.is_finite()) || !p.roll_rad.is_finite() {
                    *slot = None;
                }
            }
        }
    }

    fn iter_oldest_first(&self) -> impl Iterator<Item = &AmbientRingParticle> {
        let start = self.cursor;
        (0..AMBIENT_TRANSIENT_RING_CAP)
            .filter_map(move |off| self.slots[(start + off) % AMBIENT_TRANSIENT_RING_CAP].as_ref())
    }
}

/// Smoothly time-modulated arctic blizzard wind gust state (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BlizzardWindState {
    /// Smooth multi-harmonic wind gust surge in `[0.0, 1.0]`.
    pub gust_surge: f32,
    /// Horizontal prevailing crosswind velocity `(vx, vy)` in uu/s.
    pub wind_velocity_xy: [f32; 2],
    /// Diagonal viewport-plane roll angle (radians) aligning snow streaks with the wind-slanted fall vector.
    pub streak_roll_rad: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BlizzardLayer {
    NearCrystal,
    MidCrystal,
    WindStreak,
    WindGust,
}

impl BlizzardLayer {
    const fn wrap_spans(self) -> (f64, f64) {
        match self {
            Self::NearCrystal => (SNOWFLAKE_NEAR_BOX_XY, SNOWFLAKE_NEAR_BOX_Z),
            Self::MidCrystal => (SNOWFLAKE_BOX_XY, SNOWFLAKE_BOX_Z),
            Self::WindStreak => (SNOW_STREAK_BOX_XY, SNOW_STREAK_BOX_Z),
            Self::WindGust => (SNOW_GUST_BOX_XY, 0.0),
        }
    }
}

/// One pre-allocated fixed-capacity camera-local blizzard particle slot stepped in-place with zero heap
/// allocations during [`AmbientVfxState::step`] (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
struct BlizzardParticle {
    layer: BlizzardLayer,
    seed: u32,
    /// Toroidal world-space offset wrapped inside `[0, span)` on every active axis.
    offset: [f64; 3],
    /// Baseline velocity (uu/s) prior to intensity & wind-gust surge modulation.
    base_vel: [f64; 3],
    flutter_amp: f64,
    flutter_freq: f64,
    phase_offset: f64,
    base_half_size: f32,
    tint_var: f32,
}

/// Blend mode for an emitted ambient atmospheric quad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbientBlend {
    /// Alpha-blended soft volumetric steam/smoke/snow wisp.
    Alpha,
    /// HDR additive glowing spark, dust mote, hologram projector wisp, or flame plume.
    Additive,
}

/// Procedural quad shape selector shared with `crate::vfx` (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbientQuadShape {
    /// Soft volumetric radial cloud/billow wisp (alpha-blended).
    SmokeWisp,
    /// Crisp glowing electrical spark or rising fire ember (additive).
    Spark,
    /// Soft warm-gold sunlit dust mote (additive).
    DustMote,
    /// Soft holographic projector shimmer wisp (additive).
    HoloWisp,
    /// Crisp soft circular snowflake crystal (alpha-blended; **UNVERIFIED**).
    Snowflake,
    /// Elongated soft wind-swept translucent snow gust / spindrift wisp (alpha-blended; **UNVERIFIED**).
    SnowGust,
    /// Warm flickering HDR flame plume for furnaces and fire barrels (additive; **UNVERIFIED**).
    FlameWisp,
    /// Falling icicle-melt water or oil droplet (alpha-blended; **UNVERIFIED**).
    Drip,
}

/// One ready-to-upload ambient particle quad in world space (uu).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AmbientQuad {
    pub position: [f32; 3],
    pub half_size: f32,
    pub roll_rad: f32,
    /// Linear HDR RGB + opacity alpha in `[0, 1]`.
    pub color: [f32; 4],
    pub shape: AmbientQuadShape,
    pub blend: AmbientBlend,
    /// Animation phase / shader scroll parameter.
    pub phase: f32,
    /// World-space apparent velocity (uu/s) for `PSA_Velocity` sprite alignment (`[0.0; 3]` when isotropic).
    pub velocity: [f32; 3],
    /// Anisotropic length-to-width stretch factor along velocity/roll (`1.0` = square billboard).
    pub stretch: f32,
    /// Cascade SubUV frame index (`0..16` for 4×4 `Snow_Flakes_Dif`, continuous `0..32` for 8×4 `Snow_Panner_Dif`).
    pub subuv_frame: f32,
    /// Squared world-space distance to camera (used for deterministic back-to-front sorting of alpha wisps).
    pub dist_sq: f64,
}

/// Visual safety clamping bounds for cooked Cascade particle module values (**UNVERIFIED** host budgets).
pub const CASCADE_COLOR_MIN: f32 = 0.05;
pub const CASCADE_COLOR_MAX: f32 = 4.0;
pub const CASCADE_ALPHA_MIN: f32 = 0.05;
pub const CASCADE_ALPHA_MAX: f32 = 1.0;
pub const CASCADE_SIZE_MIN_UU: f32 = 2.0;
pub const CASCADE_SIZE_MAX_UU: f32 = 240.0;
pub const CASCADE_LIFETIME_MIN_SEC: f32 = 0.25;
pub const CASCADE_LIFETIME_MAX_SEC: f32 = 12.0;
pub const CASCADE_SPAWN_RATE_MIN: f32 = 0.5;
pub const CASCADE_SPAWN_RATE_MAX: f32 = 60.0;

/// Real cooked Cascade particle module parameters extracted dynamically from child exports of a
/// `ParticleSystem` template in already-loaded `.upk` level packages.
///
/// Any field missing, non-finite, or non-positive stays `None` so quad emission falls back cleanly
/// to the host's proven per-kind defaults.
///
/// **Status:** Extracted from cooked `.upk` `RawDistribution*` lookup tables and `Distribution*`
/// subobjects; visual clamping and host blending budgets remain **UNVERIFIED** against
/// `Borderlands2.exe` (AGENTS.md rules 4 & 7).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CookedCascadeProfile {
    /// Linear RGB from `ParticleModuleColor.StartColor` / `ParticleModuleColorOverLife.ColorOverLife`,
    /// finite and clamped to `[0.05..=4.0]`.
    pub color_rgb: Option<[f32; 3]>,
    /// Opacity from `ParticleModuleColor.StartAlpha` / `ParticleModuleColorOverLife.AlphaOverLife`,
    /// finite and clamped to `[0.05..=1.0]`.
    pub alpha: Option<f32>,
    /// Average particle half-size (uu) from `ParticleModuleSize.StartSize`, finite and clamped to `[2.0..=240.0]`.
    pub size_uu: Option<f32>,
    /// Particle lifetime (seconds) from `ParticleModuleLifetime.Lifetime`, finite and clamped to `[0.25..=12.0]`.
    pub lifetime_sec: Option<f32>,
    /// Spawn rate (particles/sec) from `ParticleModuleSpawn.Rate`, finite and clamped to `[0.5..=60.0]`.
    pub spawn_rate: Option<f32>,
}

impl CookedCascadeProfile {
    /// Returns `true` when at least one cooked Cascade parameter was extracted.
    pub fn has_any(&self) -> bool {
        self.color_rgb.is_some()
            || self.alpha.is_some()
            || self.size_uu.is_some()
            || self.lifetime_sec.is_some()
            || self.spawn_rate.is_some()
    }

    /// Fills any `None` fields in `self` from `other` without overwriting already-extracted values.
    pub fn fill_from(&mut self, other: &Self) {
        if self.color_rgb.is_none() {
            self.color_rgb = other.color_rgb;
        }
        if self.alpha.is_none() {
            self.alpha = other.alpha;
        }
        if self.size_uu.is_none() {
            self.size_uu = other.size_uu;
        }
        if self.lifetime_sec.is_none() {
            self.lifetime_sec = other.lifetime_sec;
        }
        if self.spawn_rate.is_none() {
            self.spawn_rate = other.spawn_rate;
        }
    }

    /// Sanitizes and clamps every present field to its safe visual budget (non-finite / non-positive -> `None`).
    pub fn sanitized(self) -> Self {
        Self {
            color_rgb: self.color_rgb.and_then(sanitize_cascade_color),
            alpha: self.alpha.and_then(sanitize_cascade_alpha),
            size_uu: self.size_uu.and_then(sanitize_cascade_size_half),
            lifetime_sec: self.lifetime_sec.and_then(sanitize_cascade_lifetime),
            spawn_rate: self.spawn_rate.and_then(sanitize_cascade_spawn_rate),
        }
    }
}

/// One discovered and classified `Engine.Emitter` placement from a loaded `.upk` level package.
#[derive(Debug, Clone, PartialEq)]
pub struct AmbientEmitter {
    pub level: String,
    pub path: String,
    pub template: String,
    pub kind: AmbientEmitterKind,
    pub location: [f32; 3],
    pub rotation: Rotator,
    /// Clamped visual scale multiplier derived from `DrawScale` / `DrawScale3D` / component `Scale`.
    pub scale: f32,
    /// Deterministic seed hashed from `(level, path, template)`.
    pub seed: u32,
}

/// Per-kind emitter counts tracked by [`AmbientVfxState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AmbientEmitterCounts {
    pub total_discovered: usize,
    pub inactive_skipped: usize,
    pub hidden_skipped: usize,
    pub unclassified_skipped: usize,
    pub steam: usize,
    pub smoke: usize,
    pub spark: usize,
    pub holo: usize,
    pub dust: usize,
    pub snow: usize,
    pub blowing_snow: usize,
    pub fire: usize,
    pub drip: usize,
    pub waterfall: usize,
    pub rakks: usize,
    pub insects: usize,
    pub blowing_trash: usize,
}

impl AmbientEmitterCounts {
    pub fn active_emitters(&self) -> usize {
        self.steam
            + self.smoke
            + self.spark
            + self.holo
            + self.dust
            + self.snow
            + self.blowing_snow
            + self.fire
            + self.drip
            + self.waterfall
            + self.rakks
            + self.insects
            + self.blowing_trash
    }
}

/// Deterministic CPU simulation state for ambient world emitters + biome-aware camera-local weather
/// (sunlit Pandora dust motes, arctic blizzard wind-slanted snow streaks/crystals/spindrift gusts, or
/// volcanic/industrial ash & rising embers).
///
/// Pre-allocates fixed-capacity weather particle pools and an inline fixed-capacity transient ring buffer
/// once on configuration so per-frame [`Self::step`], [`Self::collect_quads_into`], and
/// [`Self::collect_quads_for_view_into`] perform zero heap allocations.
///
/// Stepped strictly outside `PlayWorld` simulation ticks so `--walk` and `--slice-gate` stay bit-identical.
#[derive(Debug, Clone)]
pub struct AmbientVfxState {
    emitters: Vec<AmbientEmitter>,
    /// Extracted cooked Cascade profiles keyed by ASCII-lowercased `ParticleSystem` template path.
    cascade_profiles: DetMap<String, CookedCascadeProfile>,
    counts: AmbientEmitterCounts,
    elapsed: f32,
    dust_motes_enabled: bool,
    snowfall_intensity: f32,
    /// Camera-local volcanic / industrial ash & ember intensity in `[0.0, 1.0]` (active when `snowfall_intensity == 0.0`).
    ash_ember_intensity: f32,
    /// Indoor/outdoor camera-local weather density scalar in `[0.0, 1.0]` (`1.0` = full outdoor exposure).
    outdoor_density: f32,
    /// Smooth indoor shelter factor in `[0.0, 1.0]` (`0.0` = fully outdoors, `1.0` = fully sheltered
    /// indoors inside Claptrap's Place, Liar's Berg interiors, or Sanctuary shops; **UNVERIFIED**).
    shelter_01: f32,
    /// When `true`, subtle indoor floating dust motes / hearth embers fade in proportionally to
    /// `shelter_01` (defaults to `false` to preserve existing `outdoor_density(0.0)` contracts).
    indoor_motes_enabled: bool,
    /// Pre-allocated pool of subtle indoor floating dust motes / hearth embers.
    indoor_motes_pool: Vec<DustMoteParticle>,
    /// Aim Down Sights blend in `[0.0, 1.0]` widening the near-camera crosshair clear-zone during ADS (**UNVERIFIED**).
    ads_blend: f32,
    /// Map-matched biome palette & wind tuning (**UNVERIFIED** host calibration informed by cooked UPK colors).
    biome_palette: AmbientBiomePalette,
    /// Smoothly time-modulated arctic wind gust & streak-slant state updated in-place during [`Self::step`].
    wind_state: BlizzardWindState,
    /// Pre-allocated fixed-capacity camera-local blizzard particles reused in-place with zero allocs in `step`.
    blizzard_pool: Vec<BlizzardParticle>,
    /// Pre-allocated fixed-capacity camera-local sunlit dust motes stepped in-place with zero allocs in `step`.
    dust_pool: Vec<DustMoteParticle>,
    /// Pre-allocated fixed-capacity camera-local ash & ember particles stepped in-place with zero allocs in `step`.
    ash_ember_pool: Vec<AshEmberParticle>,
    /// Inline fixed-capacity ring buffer for transient ambient bursts stepped in-place with zero heap allocations.
    transient_ring: AmbientTransientRing,
    /// Camera / player world-space velocity (uu/s) used for `PSA_Velocity` + `VelocityInheritParent` flake stretching.
    camera_velocity: [f32; 3],
    /// Pre-allocated fixed-capacity `Part_Snow_Screen` camera-lens melting snow splats.
    screen_splats: ScreenSnowSplatPool,
    /// Pre-allocated scratch buffer for per-frame flickering fire/spark/hologram dynamic point
    /// lights (zero per-frame heap allocations during `PlayDrawer::sync_frame_dynamic_lights`).
    flicker_lights_scratch: Vec<DynamicLight>,
}

impl Default for AmbientVfxState {
    fn default() -> Self {
        Self::empty()
    }
}

fn auto_snowfall_intensity_for_counts(counts: &AmbientEmitterCounts) -> f32 {
    if counts.snow > 0 || counts.blowing_snow > 0 {
        DEFAULT_SNOWFALL_INTENSITY
    } else {
        0.0
    }
}

fn auto_snowfall_intensity_for_scene(map_name: &str, counts: &AmbientEmitterCounts) -> f32 {
    if counts.snow > 0
        || counts.blowing_snow > 0
        || AmbientWeatherPreset::for_map(map_name) == AmbientWeatherPreset::ArcticBlizzard
    {
        DEFAULT_SNOWFALL_INTENSITY
    } else {
        0.0
    }
}

/// Evaluates the smooth time-varying arctic blizzard wind gust surge and diagonal streak slant angle
/// using `ow_core::num::{sin_f64, cos_f64, atan2_f64, sqrt_f64}` (**UNVERIFIED** host approximation).
fn evaluate_blizzard_wind(elapsed: f32, snowfall_intensity: f32, speed_scale: f32) -> BlizzardWindState {
    let intensity = if snowfall_intensity.is_finite() {
        f64::from(snowfall_intensity.clamp(0.0, 1.0))
    } else {
        0.0
    };
    if intensity <= 0.0 {
        return BlizzardWindState::default();
    }
    let t = if elapsed.is_finite() {
        f64::from(elapsed)
    } else {
        0.0
    };
    let s_mul = if speed_scale.is_finite() && speed_scale > 0.0 {
        f64::from(speed_scale.clamp(0.25, 2.0))
    } else {
        1.0
    };
    let wave_a = 0.5 + 0.5 * sin_f64(t * 0.43 + 0.40);
    let wave_b = 0.5 + 0.5 * sin_f64(t * 0.97 + 1.85);
    let wave_c = 0.5 + 0.5 * cos_f64(t * 0.21 - 0.70);
    let gust_surge = (0.52 * wave_a + 0.28 * wave_b + 0.20 * wave_c).clamp(0.0, 1.0);

    let wind_scale = (0.72 + 0.58 * intensity) * (0.78 + 0.52 * gust_surge) * s_mul;
    let vx = 190.0 * wind_scale;
    let vy = 92.0 * wind_scale;
    let horiz_speed = sqrt_f64(vx * vx + vy * vy);
    let ref_fall_speed = (165.0 + 55.0 * intensity) * (0.95 + 0.15 * gust_surge);
    let streak_roll_rad = atan2_f64(-ref_fall_speed, horiz_speed) as f32;
    BlizzardWindState {
        gust_surge: gust_surge as f32,
        wind_velocity_xy: [vx as f32, vy as f32],
        streak_roll_rad,
    }
}

/// Builds the fixed-capacity pre-allocated camera-local sunlit dust mote pool once on configuration
/// so per-frame [`AmbientVfxState::step`] updates all motes in-place with zero heap allocations.
fn build_dust_pool() -> Vec<DustMoteParticle> {
    let mut pool = Vec::with_capacity(AMBIENT_DUST_MOTE_COUNT);
    for i in 0..AMBIENT_DUST_MOTE_COUNT {
        let seed = 0x5A4C_7001_u32.wrapping_add((i as u32).wrapping_mul(0x9E37_79B9));
        pool.push(DustMoteParticle {
            seed,
            offset: [
                hash_unit(seed, 1) * DUST_BOX_XY,
                hash_unit(seed, 2) * DUST_BOX_XY,
                hash_unit(seed, 3) * DUST_BOX_Z,
            ],
            base_vel: [
                8.0 + hash_unit(seed, 4) * 10.0,
                3.5 + (hash_unit(seed, 7) - 0.5) * 9.0,
                4.0 + hash_unit(seed, 10) * 6.0,
            ],
            sway_amp: [18.0, 16.0, 12.0],
            sway_freq: [
                0.45 + hash_unit(seed, 5) * 0.35,
                0.40 + hash_unit(seed, 8) * 0.35,
                0.55,
            ],
            phase_offset: hash_unit(seed, 6) * std::f64::consts::TAU,
            twinkle_freq: 1.2 + hash_unit(seed, 12) * 1.6,
            half_size: (1.35 + hash_unit(seed, 14) * 1.45) as f32,
            warmth: hash_unit(seed, 15) as f32,
        });
    }
    pool
}

/// Builds the fixed-capacity pre-allocated camera-local ash & ember particle pool once on configuration
/// (36 drifting volcanic ash flakes + 28 rising glowing ember sparks; **UNVERIFIED** host approximation).
fn build_ash_ember_pool() -> Vec<AshEmberParticle> {
    let mut pool = Vec::with_capacity(AMBIENT_ASH_EMBER_COUNT);
    for i in 0..AMBIENT_ASH_EMBER_COUNT {
        let is_ember = i >= 36;
        let seed = 0xA54E_0001_u32.wrapping_add((i as u32).wrapping_mul(0x85EB_CA6B));
        let (vz, half_size) = if is_ember {
            (28.0 + hash_unit(seed, 6) * 44.0, (1.45 + hash_unit(seed, 10) * 1.35) as f32)
        } else {
            (-(18.0 + hash_unit(seed, 6) * 26.0), (2.4 + hash_unit(seed, 10) * 2.2) as f32)
        };
        pool.push(AshEmberParticle {
            is_ember,
            seed,
            offset: [
                hash_unit(seed, 1) * DUST_BOX_XY,
                hash_unit(seed, 2) * DUST_BOX_XY,
                hash_unit(seed, 3) * DUST_BOX_Z,
            ],
            base_vel: [
                26.0 + hash_unit(seed, 4) * 34.0,
                10.0 + (hash_unit(seed, 5) - 0.5) * 26.0,
                vz,
            ],
            sway_amp: 14.0 + hash_unit(seed, 7) * 16.0,
            sway_freq: 0.7 + hash_unit(seed, 8) * 0.85,
            phase_offset: hash_unit(seed, 9) * std::f64::consts::TAU,
            half_size,
            tint_var: (hash_unit(seed, 11) - 0.5) as f32,
        });
    }
    pool
}

/// Builds the fixed-capacity pre-allocated camera-local arctic blizzard particle pool once on configuration
/// so per-frame [`AmbientVfxState::step`] updates all particles in-place with zero heap allocations.
fn build_blizzard_pool() -> Vec<BlizzardParticle> {
    let mut pool = Vec::with_capacity(BLIZZARD_POOL_CAPACITY);

    // 1. Crisp near/foreground fluttering snow crystals (faster depth-parallax layer).
    for i in 0..BLIZZARD_NEAR_CRYSTAL_CAP {
        let seed = 0x50F1_C101_u32.wrapping_add((i as u32).wrapping_mul(0x9E37_79B9));
        let (span_xy, span_z) = BlizzardLayer::NearCrystal.wrap_spans();
        pool.push(BlizzardParticle {
            layer: BlizzardLayer::NearCrystal,
            seed,
            offset: [
                hash_unit(seed, 1) * span_xy,
                hash_unit(seed, 2) * span_xy,
                hash_unit(seed, 3) * span_z,
            ],
            base_vel: [
                165.0 + hash_unit(seed, 4) * 80.0,
                75.0 + (hash_unit(seed, 5) - 0.30) * 65.0,
                -(175.0 + hash_unit(seed, 6) * 75.0),
            ],
            flutter_amp: 12.0 + hash_unit(seed, 7) * 14.0,
            flutter_freq: 1.5 + hash_unit(seed, 8) * 1.4,
            phase_offset: hash_unit(seed, 9) * std::f64::consts::TAU,
            // Compact foreground snow flecks (1.15..2.30 uu; **UNVERIFIED** host calibration).
            base_half_size: (1.15 + hash_unit(seed, 10) * 1.15) as f32,
            tint_var: (hash_unit(seed, 11) - 0.5) as f32,
        });
    }

    // 2. Softer, denser mid-field snowfall crystals.
    for i in 0..BLIZZARD_MID_CRYSTAL_CAP {
        let seed = 0x50F1_A401_u32.wrapping_add((i as u32).wrapping_mul(0x9E37_79B9));
        let (span_xy, span_z) = BlizzardLayer::MidCrystal.wrap_spans();
        pool.push(BlizzardParticle {
            layer: BlizzardLayer::MidCrystal,
            seed,
            offset: [
                hash_unit(seed, 1) * span_xy,
                hash_unit(seed, 2) * span_xy,
                hash_unit(seed, 3) * span_z,
            ],
            base_vel: [
                100.0 + hash_unit(seed, 4) * 55.0,
                45.0 + (hash_unit(seed, 5) - 0.35) * 45.0,
                -(105.0 + hash_unit(seed, 6) * 55.0),
            ],
            flutter_amp: 16.0 + hash_unit(seed, 7) * 16.0,
            flutter_freq: 1.0 + hash_unit(seed, 8) * 0.9,
            phase_offset: hash_unit(seed, 9) * std::f64::consts::TAU,
            // Compact mid-field snow flecks (1.65..3.40 uu; **UNVERIFIED** host calibration).
            base_half_size: (1.65 + hash_unit(seed, 10) * 1.75) as f32,
            tint_var: (hash_unit(seed, 11) - 0.5) as f32,
        });
    }

    // 3. Wind-slanted diagonal falling snow streaks (elongated SHAPE_SNOW_GUST rolled to wind slant).
    for i in 0..SNOW_STREAK_MAX_COUNT {
        let seed = 0x5057_3E01_u32.wrapping_add((i as u32).wrapping_mul(0x7FEB_352D));
        let (span_xy, span_z) = BlizzardLayer::WindStreak.wrap_spans();
        pool.push(BlizzardParticle {
            layer: BlizzardLayer::WindStreak,
            seed,
            offset: [
                hash_unit(seed, 1) * span_xy,
                hash_unit(seed, 2) * span_xy,
                hash_unit(seed, 3) * span_z,
            ],
            base_vel: [
                220.0 + hash_unit(seed, 4) * 110.0,
                105.0 + (hash_unit(seed, 5) - 0.30) * 80.0,
                -(210.0 + hash_unit(seed, 6) * 100.0),
            ],
            flutter_amp: 9.0 + hash_unit(seed, 7) * 11.0,
            flutter_freq: 1.3 + hash_unit(seed, 8) * 1.1,
            phase_offset: hash_unit(seed, 9) * std::f64::consts::TAU,
            base_half_size: (9.5 + hash_unit(seed, 10) * 10.0) as f32,
            tint_var: (hash_unit(seed, 11) - 0.5) as f32,
        });
    }

    // 4. Sweeping low-altitude icy wind gusts / spindrift wisps.
    for i in 0..SNOW_GUST_MAX_COUNT {
        let seed = 0x5067_5701_u32.wrapping_add((i as u32).wrapping_mul(0x85EB_CA6B));
        let (span_xy, _) = BlizzardLayer::WindGust.wrap_spans();
        pool.push(BlizzardParticle {
            layer: BlizzardLayer::WindGust,
            seed,
            offset: [
                hash_unit(seed, 1) * span_xy,
                hash_unit(seed, 2) * span_xy,
                hash_unit(seed, 3),
            ],
            base_vel: [
                210.0 + hash_unit(seed, 4) * 130.0,
                95.0 + (hash_unit(seed, 5) - 0.35) * 85.0,
                0.0,
            ],
            flutter_amp: 20.0 + hash_unit(seed, 6) * 18.0,
            flutter_freq: 0.75 + hash_unit(seed, 7) * 0.55,
            phase_offset: hash_unit(seed, 8) * std::f64::consts::TAU,
            base_half_size: (46.0 + hash_unit(seed, 9) * 50.0) as f32,
            tint_var: (hash_unit(seed, 10) - 0.5) as f32,
        });
    }

    pool
}

/// Returns the bounded camera-local falling snow crystal count for `snowfall_intensity` in `0.0..=1.0`
/// (`0` when `<= 0.0`, otherwise `SNOWFLAKE_MIN_COUNT..=SNOWFLAKE_MAX_COUNT`; **UNVERIFIED** host approximation).
pub fn camera_snowflake_count(snowfall_intensity: f32) -> usize {
    if !snowfall_intensity.is_finite() || snowfall_intensity <= 0.0 {
        return 0;
    }
    let t = snowfall_intensity.clamp(0.0, 1.0);
    let span = (SNOWFLAKE_MAX_COUNT - SNOWFLAKE_MIN_COUNT) as f32;
    SNOWFLAKE_MIN_COUNT + (span * t).round() as usize
}

/// Returns the bounded camera-local wind-slanted falling snow streak count for `snowfall_intensity` in `0.0..=1.0`
/// (`0` when `<= 0.0`, otherwise `SNOW_STREAK_MIN_COUNT..=SNOW_STREAK_MAX_COUNT`; **UNVERIFIED** host approximation).
pub fn camera_snow_streak_count(snowfall_intensity: f32) -> usize {
    if !snowfall_intensity.is_finite() || snowfall_intensity <= 0.0 {
        return 0;
    }
    let t = snowfall_intensity.clamp(0.0, 1.0);
    let span = (SNOW_STREAK_MAX_COUNT - SNOW_STREAK_MIN_COUNT) as f32;
    SNOW_STREAK_MIN_COUNT + (span * t).round() as usize
}

/// Returns the bounded camera-local low-altitude blowing snow gust count for `snowfall_intensity` in `0.0..=1.0`
/// (`0` when `<= 0.0`, otherwise `SNOW_GUST_MIN_COUNT..=SNOW_GUST_MAX_COUNT`; **UNVERIFIED** host approximation).
pub fn camera_snow_gust_count(snowfall_intensity: f32) -> usize {
    if !snowfall_intensity.is_finite() || snowfall_intensity <= 0.0 {
        return 0;
    }
    let t = snowfall_intensity.clamp(0.0, 1.0);
    let span = (SNOW_GUST_MAX_COUNT - SNOW_GUST_MIN_COUNT) as f32;
    SNOW_GUST_MIN_COUNT + (span * t).round() as usize
}

impl AmbientVfxState {
    /// Empty ambient state with no world emitters and sunlit dust motes enabled (`snowfall_intensity == 0.0`).
    pub fn empty() -> Self {
        Self {
            emitters: Vec::new(),
            cascade_profiles: DetMap::new(),
            counts: AmbientEmitterCounts::default(),
            elapsed: 0.0,
            dust_motes_enabled: true,
            snowfall_intensity: 0.0,
            ash_ember_intensity: 0.0,
            outdoor_density: 1.0,
            shelter_01: 0.0,
            indoor_motes_enabled: false,
            indoor_motes_pool: Vec::new(),
            ads_blend: 0.0,
            biome_palette: AmbientBiomePalette::sanctuary_sunlit(),
            wind_state: BlizzardWindState::default(),
            blizzard_pool: Vec::new(),
            dust_pool: build_dust_pool(),
            ash_ember_pool: Vec::new(),
            transient_ring: AmbientTransientRing::default(),
            camera_velocity: [0.0; 3],
            screen_splats: ScreenSnowSplatPool::default(),
            flicker_lights_scratch: Vec::with_capacity(AMBIENT_FLICKER_SCRATCH_CAP),
        }
    }

    /// Convenience constructor for the `ArcticBlizzard` camera-local weather preset (`Glacial_P`,
    /// `SouthernShelf_P`, `Ice_P`; **UNVERIFIED** host approximation).
    pub fn arctic_blizzard(intensity: f32) -> Self {
        Self::empty()
            .with_biome_palette(AmbientBiomePalette::glacial_blizzard())
            .with_snowfall_intensity(intensity)
    }

    /// Convenience constructor for the `AshEmber` volcanic/industrial weather preset (`Ash_P`,
    /// `Boss_Volcano_P`, `CraterLake_P`, `Sanctuary_Hole_P`; **UNVERIFIED** host approximation).
    pub fn ash_ember(intensity: f32) -> Self {
        Self::empty()
            .with_biome_palette(AmbientBiomePalette::volcanic_ash_ember())
            .with_ash_ember_intensity(intensity)
    }

    /// Ensures the pre-allocated fixed-capacity weather pools are initialized whenever their mode is active.
    fn sync_blizzard_pool(&mut self) {
        if self.snowfall_intensity > 0.0 {
            if self.blizzard_pool.is_empty() {
                self.blizzard_pool = build_blizzard_pool();
            }
            self.wind_state = evaluate_blizzard_wind(
                self.elapsed,
                self.snowfall_intensity,
                self.biome_palette.wind_speed_scale,
            );
        } else {
            self.wind_state = BlizzardWindState::default();
        }
        if self.ash_ember_intensity > 0.0 && self.ash_ember_pool.is_empty() {
            self.ash_ember_pool = build_ash_ember_pool();
        }
        if self.dust_motes_enabled && self.dust_pool.is_empty() {
            self.dust_pool = build_dust_pool();
        }
    }

    /// Builds an ambient VFX state from explicit synthetic emitters (for deterministic unit/GPU tests).
    ///
    /// Automatically enables [`DEFAULT_SNOWFALL_INTENSITY`] when `dust_motes_enabled` is true and
    /// `emitters` contains any [`AmbientEmitterKind::Snowfall`] or [`AmbientEmitterKind::BlowingSnow`] emitter;
    /// callers may override via [`Self::with_snowfall_intensity`].
    pub fn from_emitters(emitters: Vec<AmbientEmitter>, dust_motes_enabled: bool) -> Self {
        let mut counts = AmbientEmitterCounts {
            total_discovered: emitters.len(),
            ..AmbientEmitterCounts::default()
        };
        let mut bounded: Vec<AmbientEmitter> = emitters
            .into_iter()
            .filter(|e| e.location.iter().all(|v| v.is_finite()) && e.scale.is_finite() && e.scale > 0.0)
            .collect();
        bounded.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));
        bounded.truncate(MAX_AMBIENT_EMITTERS);
        for em in &bounded {
            match em.kind {
                AmbientEmitterKind::SteamVent => counts.steam += 1,
                AmbientEmitterKind::ChimneySmoke => counts.smoke += 1,
                AmbientEmitterKind::ElectricSpark => counts.spark += 1,
                AmbientEmitterKind::HologramBeam => counts.holo += 1,
                AmbientEmitterKind::AmbientDust => counts.dust += 1,
                AmbientEmitterKind::Snowfall => counts.snow += 1,
                AmbientEmitterKind::BlowingSnow => counts.blowing_snow += 1,
                AmbientEmitterKind::FireFlame => counts.fire += 1,
                AmbientEmitterKind::Drip => counts.drip += 1,
                AmbientEmitterKind::WaterfallMist => counts.waterfall += 1,
                AmbientEmitterKind::DistantRakks => counts.rakks += 1,
                AmbientEmitterKind::AmbientInsects => counts.insects += 1,
                AmbientEmitterKind::BlowingTrash => counts.blowing_trash += 1,
            }
        }
        let snowfall_intensity = if dust_motes_enabled {
            auto_snowfall_intensity_for_counts(&counts)
        } else {
            0.0
        };
        let biome_palette = if snowfall_intensity > 0.0 {
            AmbientBiomePalette::glacial_blizzard()
        } else {
            AmbientBiomePalette::sanctuary_sunlit()
        };
        let mut state = Self {
            emitters: bounded,
            cascade_profiles: DetMap::new(),
            counts,
            elapsed: 0.0,
            dust_motes_enabled,
            snowfall_intensity,
            ash_ember_intensity: 0.0,
            outdoor_density: 1.0,
            shelter_01: 0.0,
            indoor_motes_enabled: false,
            indoor_motes_pool: Vec::new(),
            ads_blend: 0.0,
            biome_palette,
            wind_state: BlizzardWindState::default(),
            blizzard_pool: Vec::new(),
            dust_pool: if dust_motes_enabled {
                build_dust_pool()
            } else {
                Vec::new()
            },
            ash_ember_pool: Vec::new(),
            transient_ring: AmbientTransientRing::default(),
            camera_velocity: [0.0; 3],
            screen_splats: ScreenSnowSplatPool::default(),
            flicker_lights_scratch: Vec::with_capacity(AMBIENT_FLICKER_SCRATCH_CAP),
        };
        state.sync_blizzard_pool();
        state
    }

    /// Discovers placed `Engine.Emitter` actors across all levels in `scene` using read-only package access
    /// (same read-only path as `lighting.rs`; leaves `ow_assets::scene` untouched).
    pub fn from_scene(defs: &DefStore, scene: &Scene) -> Self {
        Self::from_scene_excluding(defs, scene, &[])
    }

    /// Like [`Self::from_scene`], skipping any streamed sublevel listed in `excluded_levels`
    /// (e.g. `Sanctuary_Outer` when Sanctuary is in its landed state).
    ///
    /// Automatically enables arctic snow weather ([`DEFAULT_SNOWFALL_INTENSITY`]) when the scene
    /// contains any cooked [`AmbientEmitterKind::Snowfall`] or [`AmbientEmitterKind::BlowingSnow`] emitter
    /// or matches an arctic blizzard map preset (`Glacial_P`, `SouthernShelf_P`, `Ice_P`), and volcanic
    /// ash/ember weather for ash biome maps; callers may still override via [`Self::with_snowfall_intensity`]
    /// or [`Self::with_weather_preset`].
    pub fn from_scene_excluding(defs: &DefStore, scene: &Scene, excluded_levels: &[String]) -> Self {
        let mut counts = AmbientEmitterCounts::default();
        let mut emitters = Vec::new();

        for level in &scene.levels {
            if excluded_levels
                .iter()
                .any(|ex| ex.eq_ignore_ascii_case(&level.name))
            {
                continue;
            }
            let pkg = defs.packages().get(level.package);
            let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            for index in 1..=export_count {
                let Ok(entry) = pkg.object(index) else {
                    continue;
                };
                if entry.class == 0 {
                    continue;
                }
                let Ok(class) = pkg.path_of(entry.class) else {
                    continue;
                };
                let is_emitter = class == "Engine.Emitter";
                let is_interactive =
                    class.rsplit('.').next() == Some("WillowInteractiveObject");
                if !is_emitter && !is_interactive {
                    continue;
                }
                let Ok(path) = pkg.path_of(index) else {
                    continue;
                };
                if !path.starts_with(LEVEL_PREFIX) {
                    continue;
                }
                if is_interactive {
                    if let Some(em) =
                        read_interactive_vfx_export(pkg, &level.name, index, &path)
                    {
                        counts.total_discovered += 1;
                        emitters.push(em);
                    }
                    continue;
                }
                counts.total_discovered += 1;
                match read_emitter_export(pkg, &level.name, index, &path) {
                    EmitterRead::Active(em) => emitters.push(em),
                    EmitterRead::Hidden => counts.hidden_skipped += 1,
                    EmitterRead::Inactive => counts.inactive_skipped += 1,
                    EmitterRead::Unclassified => counts.unclassified_skipped += 1,
                    EmitterRead::Invalid => {}
                }
            }
        }

        emitters.sort_by(|a, b| a.level.cmp(&b.level).then_with(|| a.path.cmp(&b.path)));
        emitters.truncate(MAX_AMBIENT_EMITTERS);

        for em in &emitters {
            match em.kind {
                AmbientEmitterKind::SteamVent => counts.steam += 1,
                AmbientEmitterKind::ChimneySmoke => counts.smoke += 1,
                AmbientEmitterKind::ElectricSpark => counts.spark += 1,
                AmbientEmitterKind::HologramBeam => counts.holo += 1,
                AmbientEmitterKind::AmbientDust => counts.dust += 1,
                AmbientEmitterKind::Snowfall => counts.snow += 1,
                AmbientEmitterKind::BlowingSnow => counts.blowing_snow += 1,
                AmbientEmitterKind::FireFlame => counts.fire += 1,
                AmbientEmitterKind::Drip => counts.drip += 1,
                AmbientEmitterKind::WaterfallMist => counts.waterfall += 1,
                AmbientEmitterKind::DistantRakks => counts.rakks += 1,
                AmbientEmitterKind::AmbientInsects => counts.insects += 1,
                AmbientEmitterKind::BlowingTrash => counts.blowing_trash += 1,
            }
        }

        let cascade_profiles =
            extract_cooked_cascade_profiles(defs, scene, excluded_levels, &emitters);
        let snowfall_intensity = auto_snowfall_intensity_for_scene(&scene.map, &counts);
        let biome_palette = AmbientBiomePalette::for_map(&scene.map);
        let ash_ember_intensity = if snowfall_intensity <= 0.0
            && biome_palette.preset == AmbientWeatherPreset::AshEmber
        {
            0.85
        } else {
            0.0
        };

        let mut state = Self {
            emitters,
            cascade_profiles,
            counts,
            elapsed: 0.0,
            dust_motes_enabled: true,
            snowfall_intensity,
            ash_ember_intensity,
            outdoor_density: 1.0,
            shelter_01: 0.0,
            indoor_motes_enabled: false,
            indoor_motes_pool: Vec::new(),
            ads_blend: 0.0,
            biome_palette,
            wind_state: BlizzardWindState::default(),
            blizzard_pool: Vec::new(),
            dust_pool: build_dust_pool(),
            ash_ember_pool: Vec::new(),
            transient_ring: AmbientTransientRing::default(),
            camera_velocity: [0.0; 3],
            screen_splats: ScreenSnowSplatPool::default(),
            flicker_lights_scratch: Vec::with_capacity(AMBIENT_FLICKER_SCRATCH_CAP),
        };
        state.sync_blizzard_pool();
        state
    }

    /// Returns `true` when this state tracks at least one `FireFlame`, `ElectricSpark`, or
    /// `HologramBeam` emitter capable of emitting real-time flickering dynamic point lights.
    pub fn has_flickering_light_emitters(&self) -> bool {
        self.counts.fire > 0 || self.counts.spark > 0 || self.counts.holo > 0
    }

    /// Returns `true` when at least one `FireFlame`, `ElectricSpark`, or `HologramBeam` emitter
    /// lies within its dynamic-light cull distance of `camera_eye` (zero allocations, NaN/Inf-safe).
    pub fn has_flickering_light_emitters_near(&self, camera_eye: [f32; 3]) -> bool {
        if !self.has_flickering_light_emitters() || !camera_eye.iter().all(|c| c.is_finite()) {
            return false;
        }
        let cam = [
            f64::from(camera_eye[0]),
            f64::from(camera_eye[1]),
            f64::from(camera_eye[2]),
        ];
        for em in &self.emitters {
            let Some(max_dist) = flicker_light_cull_dist_uu(em.kind) else {
                continue;
            };
            let d2 = dist_sq_3(em.location, cam);
            if d2.is_finite() && d2 <= max_dist * max_dist {
                return true;
            }
        }
        false
    }

    /// Synthesizes up to [`MAX_AMBIENT_FLICKER_LIGHTS`] (`8`) deterministic real-time flickering
    /// dynamic point lights for nearby `FireFlame` (`Part_Claptrap_Furnace_Fire`, `fire_barrel`,
    /// torches) and `ElectricSpark` / `HologramBeam` (`Part_HyperionAccessScan`,
    /// `Part_Loader_EyeGlow`) emitters, ordered closest-first to `camera_eye`.
    ///
    /// Performs zero heap allocations when `out` already has capacity `>= MAX_AMBIENT_FLICKER_LIGHTS`.
    /// Non-finite `camera_eye` clears `out` and returns cleanly; non-finite `elapsed_sec` degrades
    /// deterministically to `0.0`. All flicker amplitudes, radii, and colours are **UNVERIFIED**
    /// against `Borderlands2.exe`.
    pub fn emit_flickering_dynamic_lights(
        &self,
        camera_eye: [f32; 3],
        elapsed_sec: f32,
        out: &mut Vec<DynamicLight>,
    ) {
        out.clear();
        self.append_flickering_dynamic_lights(camera_eye, elapsed_sec, out);
    }

    /// Appends up to [`MAX_AMBIENT_FLICKER_LIGHTS`] (`8`) closest-first flickering dynamic point
    /// lights into `out` without clearing existing prefix lights (such as combat muzzle flashes
    /// or Phaselock orbs). Zero heap allocations when `out` has sufficient spare capacity.
    pub fn append_flickering_dynamic_lights(
        &self,
        camera_eye: [f32; 3],
        elapsed_sec: f32,
        out: &mut Vec<DynamicLight>,
    ) {
        if !self.has_flickering_light_emitters() || !camera_eye.iter().all(|c| c.is_finite()) {
            return;
        }
        let cam = [
            f64::from(camera_eye[0]),
            f64::from(camera_eye[1]),
            f64::from(camera_eye[2]),
        ];
        let t = if elapsed_sec.is_finite() { f64::from(elapsed_sec) } else { 0.0 };

        let mut candidates = [(0.0_f64, 0_usize); MAX_AMBIENT_EMITTERS];
        let mut count = 0usize;
        for (idx, em) in self.emitters.iter().enumerate() {
            if count >= MAX_AMBIENT_EMITTERS {
                break;
            }
            let Some(max_dist) = flicker_light_cull_dist_uu(em.kind) else {
                continue;
            };
            let d2 = dist_sq_3(em.location, cam);
            if !d2.is_finite() || d2 > max_dist * max_dist {
                continue;
            }
            candidates[count] = (d2, idx);
            count += 1;
        }
        if count == 0 {
            return;
        }
        candidates[..count]
            .sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

        let mut emitted = 0usize;
        for &(d2, idx) in &candidates[..count] {
            if emitted >= MAX_AMBIENT_FLICKER_LIGHTS {
                break;
            }
            let Some(em) = self.emitters.get(idx) else {
                continue;
            };
            if let Some(light) = synthesize_flickering_emitter_light(em, d2, t)
                && light.is_valid()
            {
                out.push(light);
                emitted += 1;
            }
        }
    }

    /// Populates the internal pre-allocated scratch buffer with `prefix` (e.g. active combat
    /// transient lights) followed by up to [`MAX_AMBIENT_FLICKER_LIGHTS`] nearby flickering
    /// fire/spark/hologram point lights at `self.elapsed`, returning the merged slice with zero
    /// per-frame heap allocations for the ambient flicker pass.
    pub(crate) fn flicker_lights_scratch_with_prefix(
        &mut self,
        camera_eye: [f32; 3],
        prefix: &[DynamicLight],
    ) -> &[DynamicLight] {
        let mut scratch = std::mem::take(&mut self.flicker_lights_scratch);
        scratch.clear();
        if !prefix.is_empty() {
            scratch.extend_from_slice(prefix);
        }
        self.append_flickering_dynamic_lights(camera_eye, self.elapsed, &mut scratch);
        self.flicker_lights_scratch = scratch;
        &self.flicker_lights_scratch
    }

    /// Attaches or replaces a sanitized [`CookedCascadeProfile`] for `template` (matched ASCII case-insensitively).
    pub fn with_cascade_profile(
        mut self,
        template: impl AsRef<str>,
        profile: CookedCascadeProfile,
    ) -> Self {
        let key = template.as_ref().to_ascii_lowercase();
        let clean = profile.sanitized();
        if clean.has_any() {
            self.cascade_profiles.insert(key, clean);
        } else {
            self.cascade_profiles.remove(&key);
        }
        self
    }

    /// Looks up the extracted [`CookedCascadeProfile`] for a `ParticleSystem` template path, if any.
    pub fn cascade_profile(&self, template: &str) -> Option<&CookedCascadeProfile> {
        self.cascade_profiles.get(&template.to_ascii_lowercase())
    }

    /// Looks up the extracted [`CookedCascadeProfile`] for a specific [`AmbientEmitter`], if any.
    pub fn emitter_cascade_profile(&self, emitter: &AmbientEmitter) -> Option<&CookedCascadeProfile> {
        self.cascade_profile(&emitter.template)
    }

    /// Returns how many active emitters in [`Self::emitters`] matched real cooked Cascade modules.
    pub fn cooked_cascade_matched_count(&self) -> usize {
        self.emitters
            .iter()
            .filter(|em| {
                self.emitter_cascade_profile(em)
                    .is_some_and(CookedCascadeProfile::has_any)
            })
            .count()
    }

    /// Enables or disables the camera-local sunlit Pandora dust mote field (when `snowfall_intensity == 0.0`).
    pub fn with_dust_motes(mut self, enabled: bool) -> Self {
        self.dust_motes_enabled = enabled;
        self.sync_blizzard_pool();
        self
    }

    /// Sets the map-matched [`AmbientBiomePalette`] (**UNVERIFIED** host calibration).
    pub fn with_biome_palette(mut self, palette: AmbientBiomePalette) -> Self {
        self.biome_palette = palette.sanitized();
        self.sync_blizzard_pool();
        self
    }

    pub fn biome_palette(&self) -> AmbientBiomePalette {
        self.biome_palette
    }

    /// Applies an [`AmbientWeatherPreset`] (`SunlitDust`, `ArcticBlizzard`, or `AshEmber`; **UNVERIFIED**).
    pub fn with_weather_preset(mut self, preset: AmbientWeatherPreset) -> Self {
        match preset {
            AmbientWeatherPreset::SunlitDust => {
                self.ash_ember_intensity = 0.0;
                self.biome_palette = AmbientBiomePalette::sanctuary_sunlit();
                self.with_snowfall_intensity(0.0)
            }
            AmbientWeatherPreset::ArcticBlizzard => {
                self.ash_ember_intensity = 0.0;
                self.biome_palette = AmbientBiomePalette::glacial_blizzard();
                self.with_snowfall_intensity(DEFAULT_SNOWFALL_INTENSITY)
            }
            AmbientWeatherPreset::AshEmber => {
                self.snowfall_intensity = 0.0;
                self.biome_palette = AmbientBiomePalette::volcanic_ash_ember();
                self.with_ash_ember_intensity(0.85)
            }
        }
    }

    /// Sets camera-local arctic snowfall, wind-slanted snow streak, & blowing snow gust intensity in `0.0..=1.0`
    /// (non-finite inputs clamp to `0.0`).
    ///
    /// When `intensity > 0.0`, warm sunlit Pandora dust motes are replaced by pre-allocated toroidal falling
    /// snow crystals, wind-slanted diagonal snow streaks, and low-altitude blowing snow gusts (**UNVERIFIED**).
    pub fn with_snowfall_intensity(mut self, intensity: f32) -> Self {
        self.snowfall_intensity = if intensity.is_finite() {
            intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.snowfall_intensity > 0.0 {
            self.ash_ember_intensity = 0.0;
        }
        self.sync_blizzard_pool();
        self
    }

    /// Sets camera-local volcanic / industrial ash & ember intensity in `0.0..=1.0` (active when
    /// `snowfall_intensity == 0.0`; non-finite inputs clamp to `0.0`; **UNVERIFIED**).
    pub fn with_ash_ember_intensity(mut self, intensity: f32) -> Self {
        self.ash_ember_intensity = if intensity.is_finite() {
            intensity.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if self.ash_ember_intensity > 0.0 {
            self.snowfall_intensity = 0.0;
        }
        self.sync_blizzard_pool();
        self
    }

    pub fn ash_ember_intensity(&self) -> f32 {
        self.ash_ember_intensity
    }

    /// Sets indoor/outdoor camera-local weather density modulation in `0.0..=1.0` (`1.0` = full outdoor,
    /// `0.0` = fully sheltered indoors; non-finite inputs keep `1.0`; **UNVERIFIED**).
    pub fn with_outdoor_density(mut self, density: f32) -> Self {
        self.set_outdoor_density(density);
        self
    }

    /// Updates indoor/outdoor camera-local weather density modulation in-place with zero allocations.
    pub fn set_outdoor_density(&mut self, density: f32) {
        if density.is_finite() {
            self.outdoor_density = density.clamp(0.0, 1.0);
        }
    }

    /// Smoothly eases [`Self::outdoor_density`] toward `target_exposure` (`0.0` = fully sheltered
    /// indoors, `1.0` = full outdoor exposure) over `dt_sec` with zero allocations so walking
    /// indoors (e.g. Claptrap's Place) cleanly stops camera-local snowfall (**UNVERIFIED**).
    pub fn update_weather_exposure(&mut self, dt_sec: f32, target_exposure: f32) {
        if !target_exposure.is_finite() {
            return;
        }
        let target = target_exposure.clamp(0.0, 1.0);
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            self.outdoor_density = target;
            return;
        }
        let dt = dt_sec.min(MAX_AMBIENT_STEP_DT_S);
        // Smooth ~0.22 s exponential ramp so doorway transitions feel natural without popping.
        const WEATHER_EXPOSURE_TAU_SEC: f32 = 0.22;
        let alpha = (dt / (WEATHER_EXPOSURE_TAU_SEC + dt)).clamp(0.0, 1.0);
        let next = self.outdoor_density + (target - self.outdoor_density) * alpha;
        self.outdoor_density = if (next - target).abs() <= 1e-3 {
            target
        } else {
            next.clamp(0.0, 1.0)
        };
    }

    pub fn outdoor_density(&self) -> f32 {
        self.outdoor_density
    }

    /// Current smoothed indoor shelter factor in `0.0..=1.0` (`0.0` = outdoors, `1.0` = indoors;
    /// **UNVERIFIED**).
    pub fn shelter_01(&self) -> f32 {
        self.shelter_01
    }

    /// Builder setting [`Self::shelter_01`] directly (clamped to `0.0..=1.0`, ignoring non-finite).
    pub fn with_shelter(mut self, shelter: f32) -> Self {
        self.set_shelter(shelter);
        self
    }

    /// Sets [`Self::shelter_01`] in-place (clamped to `0.0..=1.0`, ignoring non-finite).
    pub fn set_shelter(&mut self, shelter: f32) {
        if shelter.is_finite() {
            self.shelter_01 = shelter.clamp(0.0, 1.0);
        }
    }

    /// Exponentially smooths [`Self::shelter_01`] toward `target_shelter` (`0.0` = outdoors,
    /// `1.0` = sheltered indoors) with NaN/Inf/dt-spike guards (**UNVERIFIED** host calibration).
    pub fn update_shelter(&mut self, dt_sec: f32, target_shelter: f32) {
        if !target_shelter.is_finite() {
            return;
        }
        let target = target_shelter.clamp(0.0, 1.0);
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            self.shelter_01 = target;
            return;
        }
        let dt = dt_sec.min(MAX_AMBIENT_STEP_DT_S);
        let alpha = (dt / (SHELTER_SMOOTH_TAU_SEC + dt)).clamp(0.0, 1.0);
        let next = self.shelter_01 + (target - self.shelter_01) * alpha;
        self.shelter_01 = if !next.is_finite() || (next - target).abs() <= 1e-3 {
            target
        } else {
            next.clamp(0.0, 1.0)
        };
    }

    /// Combined effective outdoor weather exposure `outdoor_density * (1.0 - shelter_01)` in
    /// `0.0..=1.0`, attenuating exterior blizzard particles and `Part_Snow_Screen` lens splats
    /// as the player enters interiors (**UNVERIFIED**).
    pub fn effective_outdoor_exposure(&self) -> f32 {
        let d = if self.outdoor_density.is_finite() { self.outdoor_density.clamp(0.0, 1.0) } else { 1.0 };
        let s = if self.shelter_01.is_finite() { self.shelter_01.clamp(0.0, 1.0) } else { 0.0 };
        (d * (1.0 - s)).clamp(0.0, 1.0)
    }

    /// Builder enabling or disabling subtle indoor floating dust motes / hearth embers that fade
    /// in proportionally to [`Self::shelter_01`] (**UNVERIFIED**).
    pub fn with_indoor_motes(mut self, enabled: bool) -> Self {
        self.set_indoor_motes(enabled);
        self
    }

    /// Enables or disables subtle indoor floating dust motes / hearth embers, lazily populating
    /// the fixed pool once so `step` remains allocation-free (**UNVERIFIED**).
    pub fn set_indoor_motes(&mut self, enabled: bool) {
        self.indoor_motes_enabled = enabled;
        if enabled && self.indoor_motes_pool.is_empty() {
            let mut pool = build_dust_pool();
            pool.truncate(INDOOR_DUST_EMBER_COUNT);
            self.indoor_motes_pool = pool;
        }
    }

    /// Returns `true` when subtle indoor dust motes / hearth embers are enabled.
    pub fn indoor_motes_enabled(&self) -> bool {
        self.indoor_motes_enabled
    }

    /// Evaluates a Sanctuary neon/hologram sign flicker sample at this state's current `elapsed`
    /// time (**UNVERIFIED** host atmosphere calibration).
    pub fn evaluate_sanctuary_sign_flicker(
        &self,
        kind: SanctuarySignKind,
    ) -> SanctuarySignFlickerSample {
        SanctuarySignFlickerProfile::for_sign(kind).evaluate(self.elapsed)
    }

    /// Evaluates all 5 canonical Sanctuary neon/hologram signs at this state's current `elapsed`
    /// time (**UNVERIFIED** host atmosphere calibration).
    pub fn evaluate_all_sanctuary_signs(&self) -> [SanctuarySignFlickerSample; 5] {
        let profiles = SanctuarySignFlickerProfile::all_sanctuary_signs();
        [
            profiles[0].evaluate(self.elapsed),
            profiles[1].evaluate(self.elapsed),
            profiles[2].evaluate(self.elapsed),
            profiles[3].evaluate(self.elapsed),
            profiles[4].evaluate(self.elapsed),
        ]
    }

    /// Evaluates a Southern Shelf burning-ship ember or Liar's Berg chimney-smoke plume at this
    /// state's current `elapsed` time and `shelter_01` indoor attenuation (**UNVERIFIED**).
    pub fn evaluate_coastal_plume(
        &self,
        profile: &CoastalEmberSmokeProfile,
    ) -> CoastalEmberSmokeSample {
        profile.evaluate(self.elapsed, self.shelter_01)
    }

    /// Evaluates a Three Horns (`Ice_P`) ground-level crosswind snow-drift sheet at this state's
    /// current `elapsed` time and `shelter_01` indoor attenuation (**UNVERIFIED**).
    pub fn evaluate_wind_drift_snow(
        &self,
        profile: &WindDriftSnowProfile,
    ) -> WindDriftSnowSample {
        profile.evaluate(self.elapsed, self.shelter_01)
    }

    /// Sets Aim Down Sights blend in `[0.0, 1.0]` so view-filtered ambient collection widens and deepens
    /// the near-camera crosshair clear-zone during ADS (**UNVERIFIED** host comfort calibration).
    pub fn with_ads_blend(mut self, ads_blend: f32) -> Self {
        self.set_ads_blend(ads_blend);
        self
    }

    /// Updates Aim Down Sights blend in-place with zero heap allocations.
    pub fn set_ads_blend(&mut self, ads_blend: f32) {
        if ads_blend.is_finite() {
            self.ads_blend = ads_blend.clamp(0.0, 1.0);
        }
    }

    pub fn ads_blend(&self) -> f32 {
        self.ads_blend
    }

    /// Updates camera/player velocity in uu/s for `PSA_Velocity` + `VelocityInheritParent` weather
    /// sprite stretching (zero heap allocations; non-finite inputs clamp to zero).
    pub fn set_camera_velocity(&mut self, vel_uu_per_sec: [f32; 3]) {
        if vel_uu_per_sec.iter().all(|v| v.is_finite()) {
            self.camera_velocity = [
                vel_uu_per_sec[0].clamp(-4_000.0, 4_000.0),
                vel_uu_per_sec[1].clamp(-4_000.0, 4_000.0),
                vel_uu_per_sec[2].clamp(-4_000.0, 4_000.0),
            ];
        } else {
            self.camera_velocity = [0.0; 3];
        }
    }

    pub fn camera_velocity(&self) -> [f32; 3] {
        self.camera_velocity
    }

    /// Steps ambient VFX simulation while supplying current camera/player velocity (uu/s) so
    /// `PSA_Velocity` flakes streak smoothly when sprinting or turning into the blizzard.
    pub fn step_with_camera_velocity(&mut self, dt: f32, camera_vel_uu_per_sec: [f32; 3]) {
        self.set_camera_velocity(camera_vel_uu_per_sec);
        self.step(dt);
    }

    /// Collects active `Part_Snow_Screen` camera-lens melting snow splats into `out` with zero heap
    /// allocations once `out` has capacity [`MAX_SCREEN_SNOW_SPLATS`].
    pub fn collect_screen_snow_splats_into(&self, out: &mut Vec<ScreenSnowSplat>) {
        self.screen_splats
            .collect_into(self.effective_outdoor_exposure(), out);
    }

    /// Returns active `Part_Snow_Screen` camera-lens melting snow splats.
    pub fn collect_screen_snow_splats(&self) -> Vec<ScreenSnowSplat> {
        let mut out = Vec::with_capacity(MAX_SCREEN_SNOW_SPLATS);
        self.collect_screen_snow_splats_into(&mut out);
        out
    }

    /// Number of currently active `Part_Snow_Screen` camera-lens snow splats.
    pub fn active_screen_splat_count(&self) -> usize {
        self.screen_splats.active_count()
    }

    /// Updates the viewport aspect ratio (`width / height`) used for `Part_Snow_Screen` splat
    /// placement and orthogonal pixel-space rotation.
    pub fn set_screen_splat_viewport_aspect(&mut self, aspect: f32) {
        self.screen_splats.set_viewport_aspect(aspect);
    }

    pub fn snowfall_intensity(&self) -> f32 {
        self.snowfall_intensity
    }

    pub fn weather_mode(&self) -> AmbientWeatherMode {
        if self.snowfall_intensity > 0.0 {
            AmbientWeatherMode::SnowBlizzard
        } else if self.ash_ember_intensity > 0.0 {
            AmbientWeatherMode::AshEmber
        } else {
            AmbientWeatherMode::SunlitDust
        }
    }

    pub fn weather_preset(&self) -> AmbientWeatherPreset {
        if self.snowfall_intensity > 0.0 {
            AmbientWeatherPreset::ArcticBlizzard
        } else if self.ash_ember_intensity > 0.0 {
            AmbientWeatherPreset::AshEmber
        } else {
            AmbientWeatherPreset::SunlitDust
        }
    }

    /// Returns the current smoothly modulated arctic wind gust & diagonal streak slant state.
    pub fn wind_state(&self) -> BlizzardWindState {
        self.wind_state
    }

    /// Allocated fixed capacity of the internal camera-local blizzard particle buffer.
    pub fn blizzard_pool_capacity(&self) -> usize {
        self.blizzard_pool.capacity()
    }

    /// Active slot count of the internal camera-local blizzard particle buffer.
    pub fn blizzard_pool_len(&self) -> usize {
        self.blizzard_pool.len()
    }

    /// Allocated fixed capacity of the pre-allocated sunlit dust mote buffer.
    pub fn dust_pool_capacity(&self) -> usize {
        self.dust_pool.capacity()
    }

    /// Allocated fixed capacity of the pre-allocated volcanic ash/ember buffer.
    pub fn ash_ember_pool_capacity(&self) -> usize {
        self.ash_ember_pool.capacity()
    }

    /// Pushes a transient ambient particle into the inline fixed-capacity ring buffer with zero heap
    /// allocations (overwrites the oldest slot on wrap; rejects invalid/non-finite entries cleanly).
    pub fn push_transient_particle(&mut self, particle: AmbientRingParticle) -> bool {
        self.transient_ring.push(particle)
    }

    /// Number of live transient particles currently in the inline zero-allocation ring buffer.
    pub fn transient_ring_len(&self) -> usize {
        self.transient_ring.len()
    }

    /// Fixed inline slot capacity of the transient ambient ring buffer (`AMBIENT_TRANSIENT_RING_CAP`).
    pub const fn transient_ring_capacity(&self) -> usize {
        AMBIENT_TRANSIENT_RING_CAP
    }

    pub fn emitters(&self) -> &[AmbientEmitter] {
        &self.emitters
    }

    pub fn counts(&self) -> AmbientEmitterCounts {
        self.counts
    }

    pub fn elapsed(&self) -> f32 {
        self.elapsed
    }

    pub fn dust_motes_enabled(&self) -> bool {
        self.dust_motes_enabled
    }

    pub fn is_empty(&self) -> bool {
        self.emitters.is_empty()
            && !self.dust_motes_enabled
            && self.snowfall_intensity <= 0.0
            && self.ash_ember_intensity <= 0.0
            && self.transient_ring.is_empty()
            && self.screen_splats.active_count() == 0
    }

    /// Concise one-line startup log summary for `--play`.
    pub fn summary(&self) -> String {
        let c = self.counts;
        let active = c.active_emitters();
        let mut parts = vec![
            format!("{} steam", c.steam),
            format!("{} smoke", c.smoke),
            format!("{} sparks", c.spark),
            format!("{} holo", c.holo),
        ];
        if c.dust > 0 {
            parts.push(format!("{} dust", c.dust));
        }
        if c.snow > 0 {
            parts.push(format!("{} snow", c.snow));
        }
        if c.blowing_snow > 0 {
            parts.push(format!("{} blowing_snow", c.blowing_snow));
        }
        if c.fire > 0 {
            parts.push(format!("{} fire", c.fire));
        }
        if c.drip > 0 {
            parts.push(format!("{} drip", c.drip));
        }
        if c.waterfall > 0 {
            parts.push(format!("{} waterfall", c.waterfall));
        }
        if c.rakks > 0 {
            parts.push(format!("{} rakks", c.rakks));
        }
        if c.insects > 0 {
            parts.push(format!("{} insects", c.insects));
        }
        if c.blowing_trash > 0 {
            parts.push(format!("{} trash", c.blowing_trash));
        }
        let breakdown = parts.join(", ");
        let cooked_matched = self.cooked_cascade_matched_count();
        let detail = if cooked_matched > 0 {
            format!("{breakdown}; {cooked_matched} cooked cascade")
        } else {
            breakdown
        };
        if self.snowfall_intensity > 0.0 {
            let flakes = camera_snowflake_count(self.snowfall_intensity);
            let streaks = camera_snow_streak_count(self.snowfall_intensity);
            let gusts = camera_snow_gust_count(self.snowfall_intensity);
            let pct = (self.snowfall_intensity * 100.0).round() as u32;
            format!(
                "ambient vfx: {active} emitters ({detail}) + snow weather ({pct}%: {flakes} flakes, {streaks} streaks, {gusts} gusts)",
            )
        } else if self.ash_ember_intensity > 0.0 {
            let pct = (self.ash_ember_intensity * 100.0).round() as u32;
            format!(
                "ambient vfx: {active} emitters ({detail}) + ash/ember weather ({pct}%: {AMBIENT_ASH_EMBER_COUNT} motes)",
            )
        } else {
            format!(
                "ambient vfx: {active} emitters ({detail}) + {} dust motes",
                if self.dust_motes_enabled { AMBIENT_DUST_MOTE_COUNT } else { 0 },
            )
        }
    }

    /// Deterministically advances ambient animation time, pre-allocated weather pools, and inline
    /// transient ring buffer in-place by `dt` seconds with **zero heap allocations** (clamped to
    /// [`MAX_AMBIENT_STEP_DT_S`] = `0.25 s`, `UNVERIFIED`, and finite-guarded).
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let clamped_dt = dt.min(MAX_AMBIENT_STEP_DT_S);
        let next = self.elapsed + clamped_dt;
        self.elapsed = if next.is_finite() {
            next.rem_euclid(1_000_000.0)
        } else {
            0.0
        };
        let dt_f64 = f64::from(clamped_dt);

        self.transient_ring.step(clamped_dt);
        self.screen_splats.step(
            clamped_dt,
            self.snowfall_intensity,
            self.effective_outdoor_exposure(),
        );
        if self.indoor_motes_enabled && !self.indoor_motes_pool.is_empty() {
            let drift_xy = 0.45 * dt_f64;
            let drift_z = 0.35 * dt_f64;
            let rise_z = 4.5 * dt_f64;
            for p in &mut self.indoor_motes_pool {
                let nx = p.offset[0] + p.base_vel[0] * drift_xy;
                let ny = p.offset[1] + p.base_vel[1] * drift_xy;
                let nz = p.offset[2] + p.base_vel[2] * drift_z + rise_z;
                p.offset[0] = if nx.is_finite() { nx.rem_euclid(DUST_BOX_XY) } else { 0.0 };
                p.offset[1] = if ny.is_finite() { ny.rem_euclid(DUST_BOX_XY) } else { 0.0 };
                p.offset[2] = if nz.is_finite() { nz.rem_euclid(DUST_BOX_Z) } else { 0.0 };
            }
        }

        if self.snowfall_intensity > 0.0 && !self.blizzard_pool.is_empty() {
            self.wind_state = evaluate_blizzard_wind(
                self.elapsed,
                self.snowfall_intensity,
                self.biome_palette.wind_speed_scale,
            );
            let intensity = f64::from(self.snowfall_intensity.clamp(0.0, 1.0));
            let gust_mult = 0.78 + 0.52 * f64::from(self.wind_state.gust_surge);
            let raw_speed_scale = self.biome_palette.wind_speed_scale;
            let speed_scale = f64::from(if raw_speed_scale.is_finite() { raw_speed_scale.clamp(0.25, 2.0) } else { 1.0 });
            let wind_scale = (0.72 + 0.58 * intensity) * gust_mult * speed_scale;
            let fall_scale = 0.88 + 0.30 * intensity;

            for p in &mut self.blizzard_pool {
                let (span_xy, span_z) = p.layer.wrap_spans();
                let next_x = p.offset[0] + p.base_vel[0] * wind_scale * dt_f64;
                let next_y = p.offset[1] + p.base_vel[1] * wind_scale * dt_f64;
                p.offset[0] = if next_x.is_finite() {
                    next_x.rem_euclid(span_xy)
                } else {
                    0.0
                };
                p.offset[1] = if next_y.is_finite() {
                    next_y.rem_euclid(span_xy)
                } else {
                    0.0
                };
                if span_z > 0.0 {
                    let next_z = p.offset[2] + p.base_vel[2] * fall_scale * dt_f64;
                    p.offset[2] = if next_z.is_finite() {
                        next_z.rem_euclid(span_z)
                    } else {
                        0.0
                    };
                }
            }
        } else {
            self.wind_state = BlizzardWindState::default();
            if self.ash_ember_intensity > 0.0 && !self.ash_ember_pool.is_empty() {
                let ash_scale = 0.65 + 0.55 * f64::from(self.ash_ember_intensity.clamp(0.0, 1.0));
                for p in &mut self.ash_ember_pool {
                    let nx = p.offset[0] + p.base_vel[0] * ash_scale * dt_f64;
                    let ny = p.offset[1] + p.base_vel[1] * ash_scale * dt_f64;
                    let nz = p.offset[2] + p.base_vel[2] * ash_scale * dt_f64;
                    p.offset[0] = if nx.is_finite() { nx.rem_euclid(DUST_BOX_XY) } else { 0.0 };
                    p.offset[1] = if ny.is_finite() { ny.rem_euclid(DUST_BOX_XY) } else { 0.0 };
                    p.offset[2] = if nz.is_finite() { nz.rem_euclid(DUST_BOX_Z) } else { 0.0 };
                }
            } else if self.dust_motes_enabled && !self.dust_pool.is_empty() {
                for p in &mut self.dust_pool {
                    let nx = p.offset[0] + p.base_vel[0] * dt_f64;
                    let ny = p.offset[1] + p.base_vel[1] * dt_f64;
                    let nz = p.offset[2] + p.base_vel[2] * dt_f64;
                    p.offset[0] = if nx.is_finite() { nx.rem_euclid(DUST_BOX_XY) } else { 0.0 };
                    p.offset[1] = if ny.is_finite() { ny.rem_euclid(DUST_BOX_XY) } else { 0.0 };
                    p.offset[2] = if nz.is_finite() { nz.rem_euclid(DUST_BOX_Z) } else { 0.0 };
                }
            }
        }
    }

    /// Zero-allocation stack-buffered emitter distance & optional frustum prioritization.
    fn prioritize_emitters_stack(
        &self,
        cam: [f64; 3],
        view: Option<&CameraViewFilter>,
        limit: usize,
        out_indices: &mut [usize; MAX_AMBIENT_EMITTERS],
    ) -> usize {
        if self.emitters.is_empty() || limit == 0 {
            return 0;
        }
        let mut pairs = [(0.0_f64, 0_usize); MAX_AMBIENT_EMITTERS];
        let mut count = 0usize;
        for (idx, em) in self.emitters.iter().enumerate() {
            if count >= MAX_AMBIENT_EMITTERS {
                break;
            }
            let dx = f64::from(em.location[0]) - cam[0];
            let dy = f64::from(em.location[1]) - cam[1];
            let dz = f64::from(em.location[2]) - cam[2];
            let d2 = dx * dx + dy * dy + dz * dz;
            if !d2.is_finite() {
                continue;
            }
            let (max_d, bound_r) = match em.kind {
                AmbientEmitterKind::ChimneySmoke
                | AmbientEmitterKind::HologramBeam
                | AmbientEmitterKind::Snowfall
                | AmbientEmitterKind::BlowingSnow => (SKYLINE_EMITTER_MAX_DIST, 380.0_f32),
                AmbientEmitterKind::WaterfallMist
                | AmbientEmitterKind::DistantRakks => (SKYLINE_EMITTER_MAX_DIST, 420.0_f32),
                AmbientEmitterKind::FireFlame => (FIRE_EMITTER_MAX_DIST, 240.0_f32),
                AmbientEmitterKind::SteamVent
                | AmbientEmitterKind::ElectricSpark
                | AmbientEmitterKind::AmbientDust
                | AmbientEmitterKind::Drip
                | AmbientEmitterKind::AmbientInsects
                | AmbientEmitterKind::BlowingTrash => (LOCAL_EMITTER_MAX_DIST, 220.0_f32),
            };
            if d2 > max_d * max_d {
                continue;
            }
            if let Some(vf) = view
                && !is_in_view_frustum(em.location, bound_r * em.scale.max(1.0), vf)
            {
                continue;
            }
            pairs[count] = (d2, idx);
            count += 1;
        }
        pairs[..count].sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        let take_n = count.min(limit);
        for i in 0..take_n {
            out_indices[i] = pairs[i].1;
        }
        take_n
    }

    /// Returns indices of up to `limit` in-range active world emitters sorted closest-first to `camera_pos`
    /// (deterministic tie-break on index), so all retained Sanctuary emitters dynamically activate near the
    /// player within the per-frame CPU and GPU quad budgets.
    pub fn prioritized_emitters_near(&self, camera_pos: [f32; 3], limit: usize) -> Vec<usize> {
        if !camera_pos.iter().all(|v| v.is_finite()) || self.emitters.is_empty() || limit == 0 {
            return Vec::new();
        }
        let cam = [
            f64::from(camera_pos[0]),
            f64::from(camera_pos[1]),
            f64::from(camera_pos[2]),
        ];
        let mut stack_buf = [0usize; MAX_AMBIENT_EMITTERS];
        let n = self.prioritize_emitters_stack(cam, None, limit, &mut stack_buf);
        stack_buf[..n].to_vec()
    }

    fn collect_quads_internal(
        &self,
        camera_pos: [f32; 3],
        view: Option<&CameraViewFilter>,
        alpha_quads: &mut Vec<AmbientQuad>,
        additive_quads: &mut Vec<AmbientQuad>,
    ) {
        alpha_quads.clear();
        additive_quads.clear();
        if !camera_pos.iter().all(|v| v.is_finite()) || self.is_empty() {
            return;
        }
        let cam = [
            f64::from(camera_pos[0]),
            f64::from(camera_pos[1]),
            f64::from(camera_pos[2]),
        ];

        let effective_exposure = self.effective_outdoor_exposure();
        // 1. Biome-aware camera-local weather (strictly obeying crosshair clear-zone + view frustum
        //    when `view` is supplied so snow never white-outs hip or ADS sights).
        if self.snowfall_intensity > 0.0 {
            let rem = MAX_AMBIENT_QUADS.saturating_sub(alpha_quads.len() + additive_quads.len());
            emit_camera_blizzard(
                &self.blizzard_pool,
                &self.wind_state,
                &self.biome_palette,
                cam,
                self.camera_velocity,
                view,
                self.elapsed,
                self.snowfall_intensity,
                effective_exposure,
                rem,
                alpha_quads,
            );
        } else if self.ash_ember_intensity > 0.0 {
            let rem = MAX_AMBIENT_QUADS.saturating_sub(alpha_quads.len() + additive_quads.len());
            emit_camera_ash_embers(
                &self.ash_ember_pool,
                &self.biome_palette,
                cam,
                view,
                self.elapsed,
                self.ash_ember_intensity,
                effective_exposure,
                rem,
                alpha_quads,
                additive_quads,
            );
        } else if self.dust_motes_enabled {
            emit_sunlit_dust_motes(
                &self.dust_pool,
                &self.biome_palette,
                cam,
                view,
                self.elapsed,
                effective_exposure,
                additive_quads,
            );
        }

        // 1b. Subtle indoor floating dust motes / hearth embers faded in by `shelter_01`
        //     (only when explicitly enabled via `with_indoor_motes(true)`).
        if self.indoor_motes_enabled && self.shelter_01 > 0.01 && !self.indoor_motes_pool.is_empty()
        {
            let warm_palette = AmbientBiomePalette::sanctuary_sunlit();
            emit_sunlit_dust_motes(
                &self.indoor_motes_pool,
                &warm_palette,
                cam,
                view,
                self.elapsed,
                (self.shelter_01 * 0.72).clamp(0.0, 1.0),
                additive_quads,
            );
        }

        // 2. Inline fixed-capacity transient ambient ring buffer (zero heap allocations).
        if !self.transient_ring.is_empty() {
            let rem = MAX_AMBIENT_QUADS.saturating_sub(alpha_quads.len() + additive_quads.len());
            emit_transient_ring(&self.transient_ring, cam, view, rem, alpha_quads, additive_quads);
        }

        // 3. Zero-allocation stack-sorted world emitters prioritized closest-first (and frustum-filtered
        //    when `view` is provided) so camera turns never allocate or stutter.
        let mut near_stack = [0usize; MAX_AMBIENT_EMITTERS];
        let near_count =
            self.prioritize_emitters_stack(cam, view, MAX_ACTIVE_EMITTERS_PER_FRAME, &mut near_stack);

        for &idx in &near_stack[..near_count] {
            let total_now = alpha_quads.len() + additive_quads.len();
            if total_now >= MAX_AMBIENT_QUADS {
                break;
            }
            let remaining = MAX_AMBIENT_QUADS - total_now;
            let em = &self.emitters[idx];
            let profile = self.emitter_cascade_profile(em);
            match em.kind {
                AmbientEmitterKind::SteamVent => {
                    emit_steam_vent(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
                AmbientEmitterKind::ChimneySmoke => {
                    emit_chimney_smoke(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
                AmbientEmitterKind::ElectricSpark => {
                    emit_electric_sparks(em, profile, cam, self.elapsed, remaining, additive_quads);
                }
                AmbientEmitterKind::HologramBeam => {
                    emit_hologram_beam(em, profile, cam, self.elapsed, remaining, additive_quads);
                }
                AmbientEmitterKind::AmbientDust => {
                    emit_ambient_dust_emitter(em, profile, cam, self.elapsed, remaining, additive_quads);
                }
                AmbientEmitterKind::Snowfall => {
                    emit_snowfall_emitter(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
                AmbientEmitterKind::BlowingSnow => {
                    emit_blowing_snow_emitter(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
                AmbientEmitterKind::FireFlame => {
                    emit_fire_flame_emitter(
                        em,
                        profile,
                        cam,
                        self.elapsed,
                        remaining,
                        additive_quads,
                        alpha_quads,
                    );
                }
                AmbientEmitterKind::Drip => {
                    emit_drip_emitter(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
                AmbientEmitterKind::WaterfallMist => {
                    emit_waterfall_mist(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
                AmbientEmitterKind::DistantRakks => {
                    emit_distant_rakks(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
                AmbientEmitterKind::AmbientInsects => {
                    emit_ambient_insects(
                        em,
                        profile,
                        cam,
                        self.elapsed,
                        remaining,
                        additive_quads,
                        alpha_quads,
                    );
                }
                AmbientEmitterKind::BlowingTrash => {
                    emit_blowing_trash(em, profile, cam, self.elapsed, remaining, alpha_quads);
                }
            }
        }

        // Back-to-front deterministic sort for alpha-blended steam/smoke/snow wisps.
        let total = alpha_quads.len().saturating_add(additive_quads.len());
        if total > MAX_AMBIENT_QUADS {
            let excess = total - MAX_AMBIENT_QUADS;
            let new_add_len = additive_quads.len().saturating_sub(excess);
            additive_quads.truncate(new_add_len);
            let rem_cap = MAX_AMBIENT_QUADS.saturating_sub(additive_quads.len());
            alpha_quads.truncate(rem_cap);
        }
        alpha_quads.sort_by(|a, b| {
            b.dist_sq
                .total_cmp(&a.dist_sq)
                .then_with(|| a.phase.total_cmp(&b.phase))
        });
    }

    /// Evaluates active ambient particles around `camera_pos` (uu) into caller-supplied reusable buffers
    /// `alpha_quads` and `additive_quads`, strictly bounded by `MAX_AMBIENT_QUADS`, with **zero heap
    /// allocations** when caller buffers hold sufficient capacity.
    ///
    /// Clears both destination vectors without shrinking their capacity, and sorts `alpha_quads`
    /// deterministically back-to-front by distance from `camera_pos`.
    pub fn collect_quads_into(
        &self,
        camera_pos: [f32; 3],
        alpha_quads: &mut Vec<AmbientQuad>,
        additive_quads: &mut Vec<AmbientQuad>,
    ) {
        self.collect_quads_internal(camera_pos, None, alpha_quads, additive_quads);
    }

    /// View-frustum & crosshair-clear-zone filtered variant of [`Self::collect_quads_into`] with **zero
    /// heap allocations** when caller buffers hold sufficient capacity.
    ///
    /// Culls behind-camera ambient particles and smoothly clears camera-local snow/dust/ash away from the
    /// near-camera crosshair cone (widened & deepened when `view.ads_blend > 0.0`) so snow never white-outs
    /// hip reticles or ADS sights (**UNVERIFIED** host comfort & budget calibration).
    pub fn collect_quads_for_view_into(
        &self,
        view: &CameraViewFilter,
        alpha_quads: &mut Vec<AmbientQuad>,
        additive_quads: &mut Vec<AmbientQuad>,
    ) {
        self.collect_quads_internal(view.position, Some(view), alpha_quads, additive_quads);
    }

    /// View-frustum & crosshair-clear-zone filtered variant of [`Self::collect_quads`].
    pub fn collect_quads_for_view(
        &self,
        view: &CameraViewFilter,
    ) -> (Vec<AmbientQuad>, Vec<AmbientQuad>) {
        if !view.position.iter().all(|v| v.is_finite()) || self.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut alpha_quads: Vec<AmbientQuad> = Vec::with_capacity(320);
        let mut additive_quads: Vec<AmbientQuad> = Vec::with_capacity(192);
        self.collect_quads_for_view_into(view, &mut alpha_quads, &mut additive_quads);
        (alpha_quads, additive_quads)
    }

    /// Evaluates active ambient particles around `camera_pos` (uu) into strictly bounded
    /// `(alpha_quads, additive_quads)` lists with `alpha_quads.len() + additive_quads.len() <= MAX_AMBIENT_QUADS`.
    ///
    /// Alpha-blended smoke/steam/snow quads are sorted deterministically back-to-front by distance from `camera_pos`.
    pub fn collect_quads(&self, camera_pos: [f32; 3]) -> (Vec<AmbientQuad>, Vec<AmbientQuad>) {
        if !camera_pos.iter().all(|v| v.is_finite()) || self.is_empty() {
            return (Vec::new(), Vec::new());
        }
        let mut alpha_quads: Vec<AmbientQuad> = Vec::with_capacity(320);
        let mut additive_quads: Vec<AmbientQuad> = Vec::with_capacity(192);
        self.collect_quads_into(camera_pos, &mut alpha_quads, &mut additive_quads);
        (alpha_quads, additive_quads)
    }
}

/// Deterministically classifies a `ParticleSystemComponent.Template` path into a clean-room ambient emitter kind.
///
/// Rejects one-shot combat/story/gore/explosion/liftoff templates cleanly (`None`).
///
/// **Status: UNVERIFIED** clean-room host classification (matched against real `Sanctuary_P` template paths).
pub fn classify_emitter_template(template: &str) -> Option<AmbientEmitterKind> {
    let lower = template.to_ascii_lowercase();

    // Explicitly exclude one-shot explosions, gore, combat impacts, debris chunks, and scripted Sanctuary liftoff/skybox fire.
    const EXCLUDED_TOKENS: [&str; 22] = [
        "explosion",
        "blood",
        "gib",
        "impact",
        "muzzleflash",
        "liftoff",
        "moonshot",
        "phasewalk",
        "phase_blast",
        "phaseoutter",
        "shockwave",
        "fallingrocks",
        "falling_chunks",
        "sky_fire",
        "skybox_fire",
        "shield_hit",
        "dirtkickup",
        "debris",
        "flamethrower",
        "muzzle_flame",
        "projectile",
        "fire_dot",
    ];
    if EXCLUDED_TOKENS.iter().any(|tok| lower.contains(tok)) {
        return None;
    }

    if lower.contains("waterfall")
        || lower.contains("water_jump_splash")
        || lower.contains("waterjumpsplash")
        || lower.contains("watersplash")
        || lower.contains("water_splash")
    {
        return Some(AmbientEmitterKind::WaterfallMist);
    }
    if lower.contains("steam") {
        return Some(AmbientEmitterKind::SteamVent);
    }
    if lower.contains("smokestack")
        || lower.contains("crater_smoke")
        || lower.contains("exhaust_smoke")
        || lower.contains("chimney")
        || (lower.contains("smoke") && !lower.contains("dust") && !lower.contains("nosmoke"))
    {
        return Some(AmbientEmitterKind::ChimneySmoke);
    }
    if lower.contains("spark")
        || lower.contains("electricfence")
        || lower.contains("claptrapshort")
    {
        return Some(AmbientEmitterKind::ElectricSpark);
    }
    if lower.contains("hologram")
        || lower.contains("projector")
        || lower.contains("dometop")
        || lower.contains("pylonbeam")
        || lower.contains("shield_generator")
        || lower.contains("holovid")
        || lower.contains("raidersrotating")
        || lower.contains("angelrotating")
        || lower.contains("charactercustomizationmachine")
        || lower.contains("quickchange")
        || lower.contains("cmholo")
        || lower.contains("holo")
        || lower.contains("part_welcome")
        || lower.contains("hyperionaccessscan")
        || lower.contains("accessscan")
        || lower.contains("loader_eyeglow")
        || lower.contains("eyeglow")
    {
        return Some(AmbientEmitterKind::HologramBeam);
    }
    if lower.contains("blowing_snow")
        || lower.contains("snowblowing")
        || lower.contains("snowgust")
        || lower.contains("snow_gust")
        || lower.contains("snow_swirl")
        || lower.contains("snowswirl")
        || lower.contains("snowroad")
        || lower.contains("snowridge")
        || lower.contains("snowsplash")
        || lower.contains("snow_drift")
        || lower.contains("icecracks")
        || lower.contains("ice_cracks")
    {
        return Some(AmbientEmitterKind::BlowingSnow);
    }
    if lower.contains("weathersystem_snow")
        || lower.contains("weathersystem_blizzard")
        || lower.contains("blizzard")
        || lower.contains("fallingsnow")
        || lower.contains("falling_snow")
        || lower.contains("world_snow_trap")
        || lower.contains("part_snow_slow")
        || lower.contains("part_snow_cover")
        || lower.contains("part_icep_snow")
        || lower.contains("snowfall")
    {
        return Some(AmbientEmitterKind::Snowfall);
    }
    if lower.contains("oildrip")
        || lower.contains("oil_drip")
        || lower.contains("iciclemelt")
        || lower.contains("icicle_melt")
    {
        return Some(AmbientEmitterKind::Drip);
    }
    if lower.contains("distant_rakk") || lower.contains("distantrakk") {
        return Some(AmbientEmitterKind::DistantRakks);
    }
    if lower.contains("glowbug") || lower.contains("part_insects") {
        return Some(AmbientEmitterKind::AmbientInsects);
    }
    if lower.contains("blowing_trash") || lower.contains("trash_orbit") {
        return Some(AmbientEmitterKind::BlowingTrash);
    }
    if lower.contains("furnace_fire")
        || lower.contains("fire_barrel")
        || lower.contains("firebarrel")
        || lower.contains("part_fire_body_eyes")
        || lower.contains("fire_body")
        || lower.contains("fire_small")
        || lower.contains("fire_medium")
        || lower.contains("fire_large")
        || lower.contains("part_fire")
        || lower.contains("campfire")
        || lower.contains("brazier")
        || lower.contains("bonfire")
        || lower.contains("fire_pit")
        || lower.contains("firepit")
        || lower.contains("torch_fire")
        || lower.contains("torch")
        || lower.contains("fireplace")
        || lower.contains("hearth")
        || lower.contains("flame")
        || lower.contains("burning")
    {
        return Some(AmbientEmitterKind::FireFlame);
    }
    if lower.contains("ambientdust")
        || lower.contains("dustfalling")
        || lower.contains("crusherdust")
        || lower.contains("dust_linger")
        || lower.contains("ash")
    {
        return Some(AmbientEmitterKind::AmbientDust);
    }

    None
}

enum EmitterRead {
    Active(AmbientEmitter),
    Hidden,
    Inactive,
    Unclassified,
    Invalid,
}

fn prop_vec3(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let f = |axis: &str| match fields.iter().find(|e| e.name == axis).map(|e| &e.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    };
    Some([f("X")?, f("Y")?, f("Z")?])
}

fn prop_rotator(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let i = |axis: &str| match fields.iter().find(|e| e.name == axis).map(|e| &e.value) {
        Some(PropValue::Int(v)) => Some(*v),
        _ => None,
    };
    Some(Rotator::new(i("Pitch")?, i("Yaw")?, i("Roll")?))
}

fn prop_float(entries: &[PropEntry], name: &str) -> Option<f32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(*v),
        _ => None,
    }
}

fn prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

fn prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn prop_byte(entries: &[PropEntry], name: &str) -> Option<u8> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Byte(v)) => Some(*v),
        _ => None,
    }
}

fn prop_float_array(entries: &[PropEntry], name: &str) -> Option<Vec<f32>> {
    let PropValue::Array(items) = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item {
            PropValue::Float(v) if v.is_finite() => out.push(*v),
            _ => return None,
        }
    }
    Some(out)
}

fn prop_struct_fields<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a [PropEntry]> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Struct { fields, .. }) => Some(fields.as_slice()),
        _ => None,
    }
}

fn sanitize_cascade_color(rgb: [f32; 3]) -> Option<[f32; 3]> {
    if !rgb.iter().all(|v| v.is_finite()) || rgb.iter().all(|&v| v <= 0.0) {
        return None;
    }
    Some([
        rgb[0].clamp(CASCADE_COLOR_MIN, CASCADE_COLOR_MAX),
        rgb[1].clamp(CASCADE_COLOR_MIN, CASCADE_COLOR_MAX),
        rgb[2].clamp(CASCADE_COLOR_MIN, CASCADE_COLOR_MAX),
    ])
}

fn sanitize_cascade_alpha(alpha: f32) -> Option<f32> {
    (alpha.is_finite() && alpha > 0.0).then(|| alpha.clamp(CASCADE_ALPHA_MIN, CASCADE_ALPHA_MAX))
}

fn sanitize_cascade_size_half(half_uu: f32) -> Option<f32> {
    (half_uu.is_finite() && half_uu > 0.0)
        .then(|| half_uu.clamp(CASCADE_SIZE_MIN_UU, CASCADE_SIZE_MAX_UU))
}

fn sanitize_cascade_size_from_vec(vec: [f32; 3]) -> Option<f32> {
    if !vec.iter().all(|v| v.is_finite()) {
        return None;
    }
    let sx = if vec[0] > 0.0 { vec[0] } else { 0.0 };
    let sy = if vec[1] > 0.0 { vec[1] } else { 0.0 };
    let sz = if vec[2] > 0.0 { vec[2] } else { 0.0 };
    let full_size = if sx > 0.0 && sy > 0.0 {
        0.5 * (sx + sy)
    } else if sx > 0.0 {
        sx
    } else if sy > 0.0 {
        sy
    } else if sz > 0.0 {
        sz
    } else {
        return None;
    };
    sanitize_cascade_size_half(full_size * 0.5)
}

fn sanitize_cascade_lifetime(sec: f32) -> Option<f32> {
    (sec.is_finite() && sec > 0.0)
        .then(|| sec.clamp(CASCADE_LIFETIME_MIN_SEC, CASCADE_LIFETIME_MAX_SEC))
}

fn sanitize_cascade_spawn_rate(rate: f32) -> Option<f32> {
    (rate.is_finite() && rate > 0.0)
        .then(|| rate.clamp(CASCADE_SPAWN_RATE_MIN, CASCADE_SPAWN_RATE_MAX))
}

/// Reads a `DistributionFloat*` subobject export (`DistributionFloatConstant`, `DistributionFloatUniform`,
/// `DistributionFloatParticleParameter`), trying `PropertyPrefix::Component` (8 bytes, observed on all
/// cooked UE3 distributions) before falling back to `PropertyPrefix::Ordinary` (4 bytes).
fn read_distribution_float_export(pkg: &Package, dist_ref: i32) -> Option<f32> {
    if dist_ref <= 0 {
        return None;
    }
    let tagged = props::read_tagged(pkg, dist_ref, PropertyPrefix::Component.bytes(), &NoArrayTypes)
        .or_else(|_| {
            props::read_tagged(pkg, dist_ref, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
        })
        .ok()?;
    if let (Some(min_v), Some(max_v)) = (
        prop_float(&tagged.entries, "Min"),
        prop_float(&tagged.entries, "Max"),
    ) {
        let avg = 0.5 * (min_v + max_v);
        if avg.is_finite() {
            return Some(avg);
        }
    }
    if let Some(c) = prop_float(&tagged.entries, "Constant") {
        return Some(c);
    }
    match (
        prop_float(&tagged.entries, "MinOutput"),
        prop_float(&tagged.entries, "MaxOutput"),
    ) {
        (Some(lo), Some(hi)) => {
            let avg = 0.5 * (lo + hi);
            avg.is_finite().then_some(avg)
        }
        (None, Some(hi)) => Some(hi),
        (Some(lo), None) => Some(lo),
        (None, None) => None,
    }
}

/// Reads a `DistributionVector*` subobject export (`DistributionVectorConstant`, `DistributionVectorUniform`,
/// `DistributionVectorParticleParameter`), trying `PropertyPrefix::Component` (8 bytes) then `Ordinary` (4 bytes).
fn read_distribution_vec3_export(pkg: &Package, dist_ref: i32) -> Option<[f32; 3]> {
    if dist_ref <= 0 {
        return None;
    }
    let tagged = props::read_tagged(pkg, dist_ref, PropertyPrefix::Component.bytes(), &NoArrayTypes)
        .or_else(|_| {
            props::read_tagged(pkg, dist_ref, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
        })
        .ok()?;
    if let (Some(min_v), Some(max_v)) = (
        prop_vec3(&tagged.entries, "Min"),
        prop_vec3(&tagged.entries, "Max"),
    ) {
        let avg = [
            0.5 * (min_v[0] + max_v[0]),
            0.5 * (min_v[1] + max_v[1]),
            0.5 * (min_v[2] + max_v[2]),
        ];
        if avg.iter().all(|v| v.is_finite()) {
            return Some(avg);
        }
    }
    if let Some(c) = prop_vec3(&tagged.entries, "Constant") {
        return Some(c);
    }
    match (
        prop_vec3(&tagged.entries, "MinOutput"),
        prop_vec3(&tagged.entries, "MaxOutput"),
    ) {
        (Some(lo), Some(hi)) => {
            let avg = [
                0.5 * (lo[0] + hi[0]),
                0.5 * (lo[1] + hi[1]),
                0.5 * (lo[2] + hi[2]),
            ];
            avg.iter().all(|v| v.is_finite()).then_some(avg)
        }
        (None, Some(hi)) => Some(hi),
        (Some(lo), None) => Some(lo),
        (None, None) => None,
    }
}

/// Evaluates a cooked UE3 `RawDistributionFloat` struct: prefers its live `Distribution` subobject when
/// present and decodable, otherwise samples its baked `LookupTable` (`[min_out, max_out, samples...]`).
fn eval_raw_distribution_float(pkg: &Package, fields: &[PropEntry]) -> Option<f32> {
    if let Some(dist_ref) = prop_object(fields, "Distribution").filter(|&r| r > 0)
        && let Some(val) = read_distribution_float_export(pkg, dist_ref)
    {
        return Some(val);
    }
    let table = prop_float_array(fields, "LookupTable")?;
    if table.len() < 2 {
        return None;
    }
    let op = prop_byte(fields, "Op").unwrap_or(1);
    let num_elem = usize::from(
        prop_byte(fields, "LookupTableNumElements").unwrap_or(if op == 2 { 2 } else { 1 }),
    )
    .max(1);
    let chunk = usize::from(prop_byte(fields, "LookupTableChunkSize").unwrap_or(num_elem as u8))
        .max(1);
    if table.len() < 2 + chunk {
        let fallback = 0.5 * (table[0] + table[1]);
        return fallback.is_finite().then_some(fallback);
    }
    let samples = &table[2..];
    let steps = samples.len() / chunk;
    if steps == 0 {
        return None;
    }
    let eval_chunk = |c: &[f32]| -> f32 {
        if chunk >= 2 {
            0.5 * (c[0] + c[1])
        } else {
            c[0]
        }
    };
    let mid_step = if steps <= 2 { 0 } else { steps / 2 };
    let mut val = eval_chunk(&samples[mid_step * chunk..(mid_step + 1) * chunk]);
    if val <= 0.0 && steps > 2 {
        for s in 0..steps {
            let candidate = eval_chunk(&samples[s * chunk..(s + 1) * chunk]);
            if candidate.is_finite() && candidate > val {
                val = candidate;
            }
        }
    }
    val.is_finite().then_some(val)
}

/// Evaluates a cooked UE3 `RawDistributionVector` struct: prefers its live `Distribution` subobject when
/// present and decodable, otherwise samples its baked `LookupTable` (`[min_out, max_out, samples...]`).
fn eval_raw_distribution_vec3(pkg: &Package, fields: &[PropEntry]) -> Option<[f32; 3]> {
    if let Some(dist_ref) = prop_object(fields, "Distribution").filter(|&r| r > 0)
        && let Some(val) = read_distribution_vec3_export(pkg, dist_ref)
    {
        return Some(val);
    }
    let table = prop_float_array(fields, "LookupTable")?;
    if table.len() < 5 {
        return None;
    }
    let op = prop_byte(fields, "Op").unwrap_or(1);
    let num_elem = usize::from(
        prop_byte(fields, "LookupTableNumElements").unwrap_or(if op == 2 { 2 } else { 1 }),
    )
    .max(1);
    let default_chunk = if num_elem >= 2 { 6u8 } else { 3u8 };
    let chunk = usize::from(prop_byte(fields, "LookupTableChunkSize").unwrap_or(default_chunk))
        .max(3);
    if table.len() < 2 + chunk {
        return None;
    }
    let samples = &table[2..];
    let steps = samples.len() / chunk;
    if steps == 0 {
        return None;
    }
    let eval_chunk = |c: &[f32]| -> [f32; 3] {
        if chunk >= 6 {
            [
                0.5 * (c[0] + c[3]),
                0.5 * (c[1] + c[4]),
                0.5 * (c[2] + c[5]),
            ]
        } else {
            [c[0], c[1], c[2]]
        }
    };
    let mid_step = if steps <= 2 { 0 } else { steps / 2 };
    let mut val = eval_chunk(&samples[mid_step * chunk..(mid_step + 1) * chunk]);
    if val.iter().all(|&c| c <= 0.0) && steps > 2 {
        let mut best_sum = 0.0f32;
        for s in 0..steps {
            let candidate = eval_chunk(&samples[s * chunk..(s + 1) * chunk]);
            let sum = candidate[0].max(0.0) + candidate[1].max(0.0) + candidate[2].max(0.0);
            if sum.is_finite() && sum > best_sum {
                best_sum = sum;
                val = candidate;
            }
        }
    }
    val.iter().all(|v| v.is_finite()).then_some(val)
}

/// Deterministically extracts [`CookedCascadeProfile`] records for all active `emitters` from the
/// already-loaded level packages in `scene` (zero extra disk I/O, bounded linear export scans).
fn extract_cooked_cascade_profiles(
    defs: &DefStore,
    scene: &Scene,
    excluded_levels: &[String],
    emitters: &[AmbientEmitter],
) -> DetMap<String, CookedCascadeProfile> {
    let mut needed: DetSet<String> = DetSet::new();
    for em in emitters {
        if !em.template.is_empty() {
            needed.insert(em.template.to_ascii_lowercase());
        }
    }
    if needed.is_empty() {
        return DetMap::new();
    }

    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text("LookupTable=FloatProperty\n");

    let mut profiles: DetMap<String, CookedCascadeProfile> = DetMap::new();

    for level in &scene.levels {
        if excluded_levels
            .iter()
            .any(|ex| ex.eq_ignore_ascii_case(&level.name))
        {
            continue;
        }
        let pkg = defs.packages().get(level.package);
        let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);

        // Pass 1: locate exports of class `ParticleSystem` matching any needed emitter template.
        let mut ps_by_index: DetMap<i32, String> = DetMap::new();
        for index in 1..=export_count {
            let Ok(entry) = pkg.object(index) else {
                continue;
            };
            if entry.class == 0 {
                continue;
            }
            let Ok(cls_obj) = pkg.object(entry.class) else {
                continue;
            };
            if !cls_obj.name.eq_ignore_ascii_case("ParticleSystem") {
                continue;
            }
            let Ok(path) = pkg.path_of(index) else {
                continue;
            };
            let key = path.to_ascii_lowercase();
            if needed.contains(&key) {
                ps_by_index.insert(index, key);
            }
        }
        if ps_by_index.is_empty() {
            continue;
        }

        // Pass 2: collect child Cascade modules under each matched `ParticleSystem` (bounded <= 4 outer hops).
        let mut primary_by_tpl: DetMap<String, CookedCascadeProfile> = DetMap::new();
        let mut fallback_col_by_tpl: DetMap<String, CookedCascadeProfile> = DetMap::new();

        for index in 1..=export_count {
            let Ok(entry) = pkg.object(index) else {
                continue;
            };
            if entry.class == 0 || entry.outer <= 0 {
                continue;
            }
            let Ok(cls_obj) = pkg.object(entry.class) else {
                continue;
            };
            let cls_name = cls_obj.name.as_str();
            let is_target_mod = cls_name.eq_ignore_ascii_case("ParticleModuleColor")
                || cls_name.eq_ignore_ascii_case("ParticleModuleColorOverLife")
                || cls_name.eq_ignore_ascii_case("ParticleModuleSize")
                || cls_name.eq_ignore_ascii_case("ParticleModuleLifetime")
                || cls_name.eq_ignore_ascii_case("ParticleModuleSpawn");
            if !is_target_mod {
                continue;
            }

            // Walk outer chain up to 4 hops to match the owning ParticleSystem export.
            let mut cur_outer = entry.outer;
            let mut matched_tpl: Option<&str> = None;
            for _ in 0..4 {
                if let Some(tpl) = ps_by_index.get(&cur_outer) {
                    matched_tpl = Some(tpl.as_str());
                    break;
                }
                match pkg.object(cur_outer) {
                    Ok(parent) if parent.outer > 0 => cur_outer = parent.outer,
                    _ => break,
                }
            }
            let Some(tpl_key) = matched_tpl else {
                continue;
            };

            let Ok(tagged) =
                props::read_tagged(pkg, index, PropertyPrefix::Ordinary.bytes(), &typer)
            else {
                continue;
            };

            if cls_name.eq_ignore_ascii_case("ParticleModuleColor") {
                let dst = primary_by_tpl.entry(tpl_key.to_owned()).or_default();
                if dst.color_rgb.is_none()
                    && let Some(fields) = prop_struct_fields(&tagged.entries, "StartColor")
                    && let Some(rgb) = eval_raw_distribution_vec3(pkg, fields)
                {
                    dst.color_rgb = sanitize_cascade_color(rgb);
                }
                if dst.alpha.is_none()
                    && let Some(fields) = prop_struct_fields(&tagged.entries, "StartAlpha")
                    && let Some(a) = eval_raw_distribution_float(pkg, fields)
                {
                    dst.alpha = sanitize_cascade_alpha(a);
                }
            } else if cls_name.eq_ignore_ascii_case("ParticleModuleColorOverLife") {
                let dst = fallback_col_by_tpl.entry(tpl_key.to_owned()).or_default();
                if dst.color_rgb.is_none()
                    && let Some(fields) = prop_struct_fields(&tagged.entries, "ColorOverLife")
                    && let Some(rgb) = eval_raw_distribution_vec3(pkg, fields)
                {
                    dst.color_rgb = sanitize_cascade_color(rgb);
                }
                if dst.alpha.is_none()
                    && let Some(fields) = prop_struct_fields(&tagged.entries, "AlphaOverLife")
                    && let Some(a) = eval_raw_distribution_float(pkg, fields)
                {
                    dst.alpha = sanitize_cascade_alpha(a);
                }
            } else if cls_name.eq_ignore_ascii_case("ParticleModuleSize") {
                let dst = primary_by_tpl.entry(tpl_key.to_owned()).or_default();
                if dst.size_uu.is_none()
                    && let Some(fields) = prop_struct_fields(&tagged.entries, "StartSize")
                    && let Some(sz) = eval_raw_distribution_vec3(pkg, fields)
                {
                    dst.size_uu = sanitize_cascade_size_from_vec(sz);
                }
            } else if cls_name.eq_ignore_ascii_case("ParticleModuleLifetime") {
                let dst = primary_by_tpl.entry(tpl_key.to_owned()).or_default();
                if dst.lifetime_sec.is_none()
                    && let Some(fields) = prop_struct_fields(&tagged.entries, "Lifetime")
                    && let Some(lt) = eval_raw_distribution_float(pkg, fields)
                {
                    dst.lifetime_sec = sanitize_cascade_lifetime(lt);
                }
            } else if cls_name.eq_ignore_ascii_case("ParticleModuleSpawn") {
                let dst = primary_by_tpl.entry(tpl_key.to_owned()).or_default();
                if dst.spawn_rate.is_none()
                    && let Some(fields) = prop_struct_fields(&tagged.entries, "Rate")
                    && let Some(rate) = eval_raw_distribution_float(pkg, fields)
                {
                    dst.spawn_rate = sanitize_cascade_spawn_rate(rate);
                }
            }
        }

        // Merge per-package extractions (ParticleModuleColor takes precedence over ColorOverLife).
        for tpl_key in ps_by_index.into_values() {
            let mut merged = primary_by_tpl.remove(&tpl_key).unwrap_or_default();
            if let Some(col) = fallback_col_by_tpl.remove(&tpl_key) {
                merged.fill_from(&col);
            }
            if merged.has_any() {
                profiles
                    .entry(tpl_key)
                    .and_modify(|existing| existing.fill_from(&merged))
                    .or_insert(merged);
            }
        }
    }

    profiles
}

/// Reads a placed `WillowInteractiveObject` export and returns an ambient emitter when its
/// `InteractiveObjectDefinition` matches a live VFX prop:
/// - `*FireBarrel*` -> [`AmbientEmitterKind::FireFlame`] at `Location.Z + FIRE_BARREL_Z_OFFSET * scale`
/// - `*IO_RolandHQProjector*` -> [`AmbientEmitterKind::HologramBeam`] at `Location.Z + ROLAND_PROJECTOR_Z_OFFSET * scale` (**UNVERIFIED**)
/// - `*CharacterCustomizationMachine*` / `*QuickChange*` -> [`AmbientEmitterKind::HologramBeam`] at
///   `Location.Z + QUICK_CHANGE_HOLO_Z_OFFSET * scale` (**UNVERIFIED**)
fn read_interactive_vfx_export(
    pkg: &Package,
    level_name: &str,
    index: i32,
    path: &str,
) -> Option<AmbientEmitter> {
    let tagged =
        props::read_tagged(pkg, index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes).ok()?;
    if prop_bool(&tagged.entries, "bHidden").unwrap_or(false) {
        return None;
    }
    let def_ref = prop_object(&tagged.entries, "InteractiveObjectDefinition")?;
    let def_path = pkg.path_of(def_ref).ok()?;
    let def_lower = def_path.to_ascii_lowercase();
    let (kind, z_offset) = if def_lower.contains("firebarrel") {
        (AmbientEmitterKind::FireFlame, FIRE_BARREL_Z_OFFSET)
    } else if def_lower.contains("rolandhqprojector") {
        (AmbientEmitterKind::HologramBeam, ROLAND_PROJECTOR_Z_OFFSET)
    } else if def_lower.contains("charactercustomizationmachine") || def_lower.contains("quickchange") {
        (AmbientEmitterKind::HologramBeam, QUICK_CHANGE_HOLO_Z_OFFSET)
    } else {
        return None;
    };
    let mut location = prop_vec3(&tagged.entries, "Location")?;
    let rotation = prop_rotator(&tagged.entries, "Rotation").unwrap_or_default();
    let mut scale = prop_float(&tagged.entries, "DrawScale")
        .filter(|&v| v > 0.0)
        .unwrap_or(1.0);
    if let Some(s3) = prop_vec3(&tagged.entries, "DrawScale3D") {
        let avg = (s3[0].abs() + s3[1].abs() + s3[2].abs()) / 3.0;
        if avg.is_finite() && avg > 0.0 {
            scale *= avg;
        }
    }
    if !location.iter().all(|v| v.is_finite()) || !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let clamped_scale = scale.clamp(0.45, 2.5);
    location[2] += z_offset * clamped_scale;
    if !location[2].is_finite() {
        return None;
    }
    let seed = fnv1a_32(&[level_name.as_bytes(), path.as_bytes(), def_path.as_bytes()]);
    Some(AmbientEmitter {
        level: level_name.to_string(),
        path: path.to_string(),
        template: def_path,
        kind,
        location,
        rotation,
        scale: clamped_scale,
        seed,
    })
}

fn read_emitter_export(pkg: &Package, level_name: &str, index: i32, path: &str) -> EmitterRead {
    let Ok(actor_tagged) =
        props::read_tagged(pkg, index, PropertyPrefix::PlacedActor.bytes(), &NoArrayTypes)
    else {
        return EmitterRead::Invalid;
    };

    let mut location = prop_vec3(&actor_tagged.entries, "Location").unwrap_or([0.0; 3]);
    let rotation = prop_rotator(&actor_tagged.entries, "Rotation").unwrap_or_default();
    let mut scale = prop_float(&actor_tagged.entries, "DrawScale")
        .filter(|&v| v > 0.0)
        .unwrap_or(1.0);
    if let Some(s3) = prop_vec3(&actor_tagged.entries, "DrawScale3D") {
        let avg = (s3[0].abs() + s3[1].abs() + s3[2].abs()) / 3.0;
        if avg.is_finite() && avg > 0.0 {
            scale *= avg;
        }
    }
    let mut hidden = prop_bool(&actor_tagged.entries, "bHidden").unwrap_or(false);

    let Some(comp_ref) = prop_object(&actor_tagged.entries, "ParticleSystemComponent")
        .filter(|&r| r > 0)
        .or_else(|| {
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
            (1..=count).find(|&i| {
                pkg.object(i).is_ok_and(|e| {
                    e.outer == index
                        && e.class != 0
                        && pkg
                            .path_of(e.class)
                            .ok()
                            .is_some_and(|c| c.ends_with("ParticleSystemComponent"))
                })
            })
        })
    else {
        return EmitterRead::Invalid;
    };

    let Ok(comp_tagged) =
        props::read_tagged(pkg, comp_ref, PropertyPrefix::Component.bytes(), &NoArrayTypes)
    else {
        return EmitterRead::Invalid;
    };

    if prop_bool(&comp_tagged.entries, "HiddenGame").unwrap_or(false) {
        hidden = true;
    }
    if hidden {
        return EmitterRead::Hidden;
    }

    let auto_activate = prop_bool(&comp_tagged.entries, "bAutoActivate").unwrap_or(true);
    if !auto_activate {
        return EmitterRead::Inactive;
    }

    if let Some(tr) = prop_vec3(&comp_tagged.entries, "Translation") {
        location[0] += tr[0];
        location[1] += tr[1];
        location[2] += tr[2];
    }
    if let Some(sc) = prop_float(&comp_tagged.entries, "Scale")
        && sc > 0.0
    {
        scale *= sc;
    }
    if let Some(s3) = prop_vec3(&comp_tagged.entries, "Scale3D") {
        let avg = (s3[0].abs() + s3[1].abs() + s3[2].abs()) / 3.0;
        if avg.is_finite() && avg > 0.0 {
            scale *= avg;
        }
    }
    if !location.iter().all(|v| v.is_finite()) || !scale.is_finite() || scale <= 0.0 {
        return EmitterRead::Invalid;
    }
    let clamped_scale = scale.clamp(0.45, 2.5);

    let Some(template_ref) = prop_object(&comp_tagged.entries, "Template") else {
        return EmitterRead::Unclassified;
    };
    let Ok(template) = pkg.path_of(template_ref) else {
        return EmitterRead::Invalid;
    };
    let Some(kind) = classify_emitter_template(&template) else {
        return EmitterRead::Unclassified;
    };

    let seed = fnv1a_32(&[level_name.as_bytes(), path.as_bytes(), template.as_bytes()]);
    EmitterRead::Active(AmbientEmitter {
        level: level_name.to_string(),
        path: path.to_string(),
        template,
        kind,
        location,
        rotation,
        scale: clamped_scale,
        seed,
    })
}

fn fnv1a_32(parts: &[&[u8]]) -> u32 {
    let mut h: u32 = 0x811C_9DC5;
    for part in parts {
        for &b in *part {
            h ^= u32::from(b);
            h = h.wrapping_mul(0x0100_0193);
        }
        h ^= 0xFF;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

/// Deterministic unit hash in `[0.0, 1.0)` from `(seed, salt)`.
fn hash_unit(seed: u32, salt: u32) -> f64 {
    let mut x = seed.wrapping_add(salt.wrapping_mul(0x9E37_79B9));
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846C_A68B);
    x ^= x >> 16;
    f64::from(x >> 8) * (1.0 / 16_777_216.0)
}

fn smoothstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    if edge1 <= edge0 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn dist_sq_3(pos: [f32; 3], cam: [f64; 3]) -> f64 {
    let dx = f64::from(pos[0]) - cam[0];
    let dy = f64::from(pos[1]) - cam[1];
    let dz = f64::from(pos[2]) - cam[2];
    dx * dx + dy * dy + dz * dz
}

fn push_ambient_quad(
    out: &mut Vec<AmbientQuad>,
    pos: [f32; 3],
    half_size: f32,
    roll_rad: f32,
    color: [f32; 4],
    shape: AmbientQuadShape,
    blend: AmbientBlend,
    phase: f32,
    cam: [f64; 3],
) {
    if !pos.iter().all(|v| v.is_finite())
        || !half_size.is_finite()
        || half_size <= 0.0
        || !roll_rad.is_finite()
        || !phase.is_finite()
        || !color.iter().all(|v| v.is_finite())
        || color[0] < 0.0
        || color[1] < 0.0
        || color[2] < 0.0
        || color[3] <= 0.002
    {
        return;
    }
    // Guard against stray pitch-black / zero-color quads (especially alpha-blended wisps/drips
    // floating over snow or wreckage; UNVERIFIED host safety floor).
    let peak_rgb = color[0].max(color[1]).max(color[2]);
    let min_peak = match blend {
        AmbientBlend::Alpha => 0.08,
        AmbientBlend::Additive => 0.005,
    };
    if peak_rgb < min_peak {
        return;
    }
    let color = [color[0], color[1], color[2], color[3].clamp(0.0, 1.0)];
    let dist_sq = dist_sq_3(pos, cam);
    if !dist_sq.is_finite() {
        return;
    }
    out.push(AmbientQuad {
        position: pos,
        half_size,
        roll_rad,
        color,
        shape,
        blend,
        phase,
        velocity: [0.0; 3],
        stretch: 1.0,
        subuv_frame: 0.0,
        dist_sq,
    });
}

#[allow(clippy::too_many_arguments)]
fn push_ambient_quad_subuv(
    out: &mut Vec<AmbientQuad>,
    pos: [f32; 3],
    half_size: f32,
    roll_rad: f32,
    color: [f32; 4],
    shape: AmbientQuadShape,
    blend: AmbientBlend,
    phase: f32,
    velocity: [f32; 3],
    stretch: f32,
    subuv_frame: f32,
    cam: [f64; 3],
) {
    let prev_len = out.len();
    push_ambient_quad(out, pos, half_size, roll_rad, color, shape, blend, phase, cam);
    if out.len() > prev_len
        && let Some(q) = out.last_mut()
    {
        q.velocity = if velocity.iter().all(|v| v.is_finite()) {
            velocity
        } else {
            [0.0; 3]
        };
        q.stretch = if stretch.is_finite() {
            stretch.clamp(1.0, WEATHER_PSA_MAX_STRETCH)
        } else {
            1.0
        };
        q.subuv_frame = if subuv_frame.is_finite() && subuv_frame >= 0.0 {
            subuv_frame
        } else {
            0.0
        };
    }
}

fn cascade_period(
    profile: Option<&CookedCascadeProfile>,
    default_period: f64,
    min_period: f64,
    max_period: f64,
) -> f64 {
    match profile.and_then(|p| p.lifetime_sec) {
        Some(lt) if lt.is_finite() && lt > 0.0 => f64::from(lt).clamp(min_period, max_period),
        _ => default_period,
    }
}

fn cascade_particle_count(
    profile: Option<&CookedCascadeProfile>,
    default_count: usize,
    min_count: usize,
    max_count: usize,
    period_sec: f64,
) -> usize {
    match profile.and_then(|p| p.spawn_rate) {
        Some(rate) if rate.is_finite() && rate > 0.0 => {
            let est = (f64::from(rate) * period_sec * 0.45).round();
            if est.is_finite() && est > 0.0 {
                (est as usize).clamp(min_count, max_count)
            } else {
                default_count
            }
        }
        _ => default_count,
    }
}

fn cascade_half_size(
    profile: Option<&CookedCascadeProfile>,
    default_half_size: f64,
    min_size: f64,
    max_size: f64,
    scale: f64,
    growth_factor: f64,
) -> f32 {
    match profile.and_then(|p| p.size_uu) {
        Some(sz) if sz.is_finite() && sz > 0.0 => {
            (f64::from(sz) * growth_factor * pow_f64(scale, 0.55)).clamp(min_size, max_size) as f32
        }
        _ => default_half_size as f32,
    }
}

fn cascade_alpha(
    profile: Option<&CookedCascadeProfile>,
    default_alpha: f64,
    max_alpha: f64,
) -> f64 {
    match profile.and_then(|p| p.alpha) {
        Some(a) if a.is_finite() && a > 0.0 => {
            (default_alpha * (0.35 + 0.85 * f64::from(a))).clamp(0.02, max_alpha)
        }
        _ => default_alpha,
    }
}

fn cascade_color_rgb(
    profile: Option<&CookedCascadeProfile>,
    default_rgb: [f32; 3],
    hdr_additive: bool,
    max_channel: f32,
) -> [f32; 3] {
    let Some(cooked) = profile.and_then(|p| p.color_rgb) else {
        return default_rgb;
    };
    let peak = cooked[0].max(cooked[1]).max(cooked[2]);
    if !peak.is_finite() || peak <= 0.0 {
        return default_rgb;
    }
    let scale = if peak > max_channel {
        max_channel / peak
    } else {
        1.0
    };
    let capped = [cooked[0] * scale, cooked[1] * scale, cooked[2] * scale];
    let weight = if hdr_additive { 0.75 } else { 0.70 };
    let inv = 1.0 - weight;
    [
        (default_rgb[0] * inv + capped[0] * weight).clamp(CASCADE_COLOR_MIN, max_channel),
        (default_rgb[1] * inv + capped[1] * weight).clamp(CASCADE_COLOR_MIN, max_channel),
        (default_rgb[2] * inv + capped[2] * weight).clamp(CASCADE_COLOR_MIN, max_channel),
    ]
}

/// Emits soft rising volumetric steam wisps for a `SteamVent` emitter (**UNVERIFIED** host approximation,
/// modulated by extracted [`CookedCascadeProfile`] when present).
fn emit_steam_vent(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    let scale = f64::from(em.scale);
    let period = cascade_period(profile, 3.6 + hash_unit(em.seed, 1) * 1.1, 0.8, 10.0);
    let puffs = cascade_particle_count(profile, 6, 3, 12, period);
    let count = puffs.min(max_quads);
    let t_base = f64::from(elapsed) / period;
    let base_alpha = cascade_alpha(profile, 0.20, 0.45);

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(17);
        let phase_off = (i as f64 / puffs as f64) + hash_unit(em.seed, salt + 2) * 0.14;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x45D9_F3B)).wrapping_add(salt);

        let angle = hash_unit(p_seed, 3) * std::f64::consts::TAU;
        let spread = (6.0 + hash_unit(p_seed, 4) * 18.0) * scale;
        let curl = sin_f64(u * 4.5 + hash_unit(p_seed, 5) * std::f64::consts::TAU) * 10.0 * scale;
        let rise = u * (115.0 + hash_unit(p_seed, 6) * 55.0) * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(angle) * spread * u + curl) as f32,
            (f64::from(em.location[1]) + sin_f64(angle) * spread * u - curl * 0.65) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(70.0, 210.0, dist);
        let far_fade = 1.0 - smoothstep_f64(2100.0, LOCAL_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.20, u) * (1.0 - smoothstep_f64(0.62, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (22.0 + 36.0 * u) * pow_f64(scale, 0.65),
            8.0,
            120.0,
            scale,
            0.65 + 0.70 * u,
        );
        let roll = ((hash_unit(p_seed, 7) - 0.5) * std::f64::consts::TAU
            + u * (hash_unit(p_seed, 8) - 0.5) * 1.4) as f32;
        // Cool warm-tinted pale steam (sub-1.0 linear so it never triggers HDR bloom).
        let shade = (0.56 + 0.08 * (1.0 - u)) as f32;
        let rgb = cascade_color_rgb(profile, [shade * 1.02, shade * 1.01, shade * 0.96], false, 0.95);
        let color = [rgb[0], rgb[1], rgb[2], alpha];
        let shader_phase = (hash_unit(p_seed, 9) * 10.0 + u * 2.5) as f32;
        push_ambient_quad(
            out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            shader_phase,
            cam,
        );
    }
}

/// Emits tall dark-warm billowing smoke puffs for a `ChimneySmoke` stack (**UNVERIFIED** host approximation,
/// modulated by extracted [`CookedCascadeProfile`] when present).
fn emit_chimney_smoke(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    let scale = f64::from(em.scale);
    let period = cascade_period(profile, 6.2 + hash_unit(em.seed, 11) * 1.8, 1.5, 12.0);
    let puffs = cascade_particle_count(profile, 7, 4, 12, period);
    let count = puffs.min(max_quads);
    let t_base = f64::from(elapsed) / period;
    let base_alpha = cascade_alpha(profile, 0.24, 0.40);

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(23);
        let phase_off = (i as f64 / puffs as f64) + hash_unit(em.seed, salt + 12) * 0.12;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x27D4_EB2D)).wrapping_add(salt);

        // Gentle prevailing Sanctuary crosswind drift (+X/+Y) as smoke rises.
        let wind_x = (95.0 + hash_unit(p_seed, 13) * 45.0) * u * u;
        let wind_y = (42.0 + (hash_unit(p_seed, 14) - 0.5) * 40.0) * u * u;
        let rise = (290.0 + hash_unit(p_seed, 15) * 90.0) * u * sqrt_f64(scale);

        let pos = [
            (f64::from(em.location[0]) + wind_x) as f32,
            (f64::from(em.location[1]) + wind_y) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(100.0, 260.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4800.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.16, u) * (1.0 - smoothstep_f64(0.58, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (42.0 + 92.0 * u) * pow_f64(scale, 0.55),
            16.0,
            180.0,
            scale,
            0.60 + 0.85 * u,
        );
        let roll = ((hash_unit(p_seed, 16) - 0.5) * std::f64::consts::TAU
            + u * (hash_unit(p_seed, 17) - 0.5) * 1.1) as f32;
        // Dusty industrial charcoal smoke warming slightly as it thins into sky light;
        // enforce a >= 0.12 linear channel floor so smoke wisps never render as pitch-black blobs (UNVERIFIED).
        let base = (0.18 + 0.12 * u) as f32;
        let rgb = cascade_color_rgb(profile, [base * 1.05, base * 0.98, base * 0.90], false, 0.55);
        let color = [rgb[0].max(0.12), rgb[1].max(0.12), rgb[2].max(0.12), alpha];
        let shader_phase = (hash_unit(p_seed, 18) * 12.0 + u * 2.0) as f32;
        push_ambient_quad(
            out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            shader_phase,
            cam,
        );
    }
}

/// Emits intermittent HDR electrical spark showers for an `ElectricSpark` emitter (**UNVERIFIED** host
/// approximation, modulated by extracted [`CookedCascadeProfile`] when present).
fn emit_electric_sparks(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    // Periodic burst window (active ~0.55 s out of every ~2.4 s) so wires crackle authentically instead of spraying nonstop.
    let burst_period = 2.1 + hash_unit(em.seed, 21) * 1.1;
    let burst_cycle = f64::from(elapsed) / burst_period + hash_unit(em.seed, 22);
    let burst_u = burst_cycle.rem_euclid(1.0);
    if burst_u > 0.34 {
        return;
    }
    let burst_t = burst_u * burst_period;
    let burst_gen = burst_cycle.floor() as i64 as u32;
    let is_electric_cyan = em.template.to_ascii_lowercase().contains("electricfence")
        || em.template.to_ascii_lowercase().contains("beacon");

    let sparks = cascade_particle_count(profile, 5, 3, 10, 0.6);
    let count = sparks.min(max_quads);
    let gravity = 380.0_f64;
    let base_alpha = cascade_alpha(profile, 1.0, 1.0);

    for i in 0..count {
        let p_seed = em
            .seed
            .wrapping_add(burst_gen.wrapping_mul(0x9E37_79B9))
            .wrapping_add((i as u32).wrapping_mul(31));
        let delay = hash_unit(p_seed, 23) * 0.12;
        let life = cascade_period(profile, 0.24 + hash_unit(p_seed, 24) * 0.28, 0.25, 1.10);
        let age = burst_t - delay;
        if age <= 0.0 || age >= life {
            continue;
        }
        let u = age / life;
        let az = hash_unit(p_seed, 25) * std::f64::consts::TAU;
        let horiz = 35.0 + hash_unit(p_seed, 26) * 85.0;
        let vz0 = 20.0 + hash_unit(p_seed, 27) * 95.0;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(az) * horiz * age) as f32,
            (f64::from(em.location[1]) + sin_f64(az) * horiz * age) as f32,
            (f64::from(em.location[2]) + vz0 * age - 0.5 * gravity * age * age) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let far_fade = 1.0 - smoothstep_f64(1800.0, LOCAL_EMITTER_MAX_DIST, dist);
        let alpha = (base_alpha * (1.0 - u) * (1.0 - u * 0.35) * far_fade) as f32;
        if alpha <= 0.01 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (2.2 + hash_unit(p_seed, 28) * 1.8) * (1.0 - 0.45 * u),
            1.6,
            14.0,
            1.0,
            1.0 - 0.45 * u,
        );
        // HDR intensity (> 1.0) so bright electrical sparks naturally catch HDR bloom.
        let default_rgb = if is_electric_cyan {
            [0.85, 2.25, 3.40]
        } else {
            [3.20, 1.95, 0.65]
        };
        let rgb = cascade_color_rgb(profile, default_rgb, true, 4.0);
        let color = [rgb[0], rgb[1], rgb[2], alpha];
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::Spark,
            AmbientBlend::Additive,
            u as f32,
            cam,
        );
    }
}

/// Emits soft rising HDR cyan-blue projector/shield wisps for a `HologramBeam` emitter (**UNVERIFIED** host
/// approximation, modulated by extracted [`CookedCascadeProfile`] when present).
///
/// Roland's HQ `IO_RolandHQProjector` and the Quick Change `CharacterCustomizationMachine` emit a tighter,
/// vertically stacked cyan holographic beam shimmer column so close-range inspection shows crisp cyan scan
/// wisps (**UNVERIFIED** host calibration).
fn emit_hologram_beam(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    let tpl_lower = em.template.to_ascii_lowercase();
    let is_roland_projector =
        tpl_lower.contains("rolandhqprojector") || tpl_lower.contains("holovid");
    let is_quick_change = tpl_lower.contains("charactercustomizationmachine")
        || tpl_lower.contains("quickchange")
        || tpl_lower.contains("cmholo");

    if is_roland_projector || is_quick_change {
        emit_cyan_projector_shimmer(em, profile, cam, elapsed, max_quads, is_roland_projector, out);
        return;
    }

    let is_welcome = tpl_lower.contains("part_welcome");
    let is_access_scan =
        tpl_lower.contains("hyperionaccessscan") || tpl_lower.contains("accessscan");
    let is_eye_glow = tpl_lower.contains("loader_eyeglow") || tpl_lower.contains("eyeglow");
    if is_welcome || is_access_scan || is_eye_glow {
        emit_glacial_scanner_or_eye_glow(
            em,
            profile,
            cam,
            elapsed,
            max_quads,
            is_access_scan,
            is_eye_glow,
            out,
        );
        return;
    }

    let scale = f64::from(em.scale);
    let period = cascade_period(profile, 3.2, 0.8, 10.0);
    let wisps = cascade_particle_count(profile, 6, 3, 12, period);
    let count = wisps.min(max_quads);
    let t_base = f64::from(elapsed) / period;
    let base_alpha = cascade_alpha(profile, 0.42, 0.75);

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(37);
        let phase_off = i as f64 / wisps as f64;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let p_seed = em.seed.wrapping_add(salt);

        let orbit_ang = u * std::f64::consts::TAU * 0.75 + hash_unit(p_seed, 31) * std::f64::consts::TAU;
        let radius = (10.0 + 26.0 * (1.0 - u * 0.4)) * scale;
        let rise = (u - 0.15) * 160.0 * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(orbit_ang) * radius) as f32,
            (f64::from(em.location[1]) + sin_f64(orbit_ang) * radius) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(60.0, 180.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4800.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.22, u) * (1.0 - smoothstep_f64(0.70, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (18.0 + 14.0 * u) * pow_f64(scale, 0.6),
            6.0,
            110.0,
            scale,
            0.75 + 0.50 * u,
        );
        // Soft HDR cyan-teal projector glow that gently catches bloom.
        let rgb = cascade_color_rgb(profile, [0.45, 1.55, 2.35], true, 3.5);
        let color = [rgb[0], rgb[1], rgb[2], alpha];
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::HoloWisp,
            AmbientBlend::Additive,
            (f64::from(elapsed) * 1.4 + phase_off * 6.0) as f32,
            cam,
        );
    }
}

/// Clean-room cyan holographic beam shimmer for Roland's HQ `IO_RolandHQProjector` and the Quick Change
/// `CharacterCustomizationMachine` (**UNVERIFIED** host visual calibration).
fn emit_cyan_projector_shimmer(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    is_roland_projector: bool,
    out: &mut Vec<AmbientQuad>,
) {
    let scale = f64::from(em.scale);
    let t = f64::from(elapsed);
    let column_layers: usize = if is_roland_projector { 5 } else { 4 };
    let shimmer_wisps: usize = if is_roland_projector { 5 } else { 4 };
    let total_target = (column_layers + shimmer_wisps).min(max_quads);
    if total_target == 0 {
        return;
    }

    let base_alpha = cascade_alpha(profile, 0.46, 0.78);
    let beam_height = if is_roland_projector { 120.0 } else { 96.0 } * scale;
    let base_rgb = if is_roland_projector {
        [0.24_f32, 1.55, 2.60]
    } else {
        [0.32_f32, 1.65, 2.45]
    };
    let rgb = cascade_color_rgb(profile, base_rgb, true, 3.5);

    // 1. Vertical glowing cyan beam core discs with subtle scanline pulse.
    let core_count = column_layers.min(total_target);
    for i in 0..core_count {
        let frac = (i as f64 + 0.5) / column_layers as f64;
        let dz = (frac - 0.5) * beam_height;
        let pulse = 0.78 + 0.22 * sin_f64(t * 3.4 + frac * std::f64::consts::TAU + hash_unit(em.seed, i as u32));
        let pos = [
            em.location[0],
            em.location[1],
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(28.0, 88.0, dist);
        let far_fade = 1.0 - smoothstep_f64(2400.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let cone_profile = if is_roland_projector {
            // Ceiling projector widens downward toward Roland's tactical map table.
            1.25 - 0.55 * frac
        } else {
            // Quick Change pedestal widens upward from the front emitter pad.
            0.70 + 0.55 * frac
        };
        let alpha = (base_alpha * 0.72 * pulse * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = ((20.0 + 18.0 * cone_profile) * pow_f64(scale, 0.6)) as f32;
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            [rgb[0], rgb[1], rgb[2], alpha],
            AmbientQuadShape::HoloWisp,
            AmbientBlend::Additive,
            (t * 2.2 + frac * 6.0) as f32,
            cam,
        );
    }

    // 2. Orbiting rising holographic shimmer motes along the beam envelope.
    let wisp_count = total_target.saturating_sub(core_count);
    let period = cascade_period(profile, 2.6, 0.8, 8.0);
    let t_base = t / period;
    for i in 0..wisp_count {
        let salt = (i as u32).wrapping_mul(41).wrapping_add(101);
        let phase_off = i as f64 / shimmer_wisps as f64;
        let u = (t_base + phase_off).rem_euclid(1.0);
        let p_seed = em.seed.wrapping_add(salt);

        let orbit_ang = u * std::f64::consts::TAU * 1.25 + hash_unit(p_seed, 33) * std::f64::consts::TAU;
        let radius = (8.0 + 18.0 * (1.0 - 0.35 * u)) * scale;
        let dz = (u - 0.5) * beam_height;
        let pos = [
            (f64::from(em.location[0]) + cos_f64(orbit_ang) * radius) as f32,
            (f64::from(em.location[1]) + sin_f64(orbit_ang) * radius) as f32,
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(28.0, 88.0, dist);
        let far_fade = 1.0 - smoothstep_f64(2400.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.18, u) * (1.0 - smoothstep_f64(0.72, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = ((9.0 + 8.0 * (1.0 - u * 0.3)) * pow_f64(scale, 0.6)) as f32;
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            [rgb[0], rgb[1], rgb[2], alpha],
            AmbientQuadShape::HoloWisp,
            AmbientBlend::Additive,
            (t * 2.8 + phase_off * 6.28) as f32,
            cam,
        );
    }
}

/// Emits gentle sunlit dust trickles/drifts for a placed `AmbientDust` emitter (**UNVERIFIED** host
/// approximation, modulated by extracted [`CookedCascadeProfile`] when present).
fn emit_ambient_dust_emitter(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    let scale = f64::from(em.scale);
    let falling = em.template.to_ascii_lowercase().contains("falling");
    let period = cascade_period(profile, 4.8 + hash_unit(em.seed, 41) * 1.4, 0.6, 12.0);
    let motes = cascade_particle_count(profile, 4, 2, 8, period);
    let count = motes.min(max_quads);
    let t_base = f64::from(elapsed) / period;
    let base_alpha = cascade_alpha(profile, 0.34, 0.65);

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(43);
        let phase_off = (i as f64 / motes as f64) + hash_unit(em.seed, salt + 42) * 0.15;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x1656_67B1)).wrapping_add(salt);

        let ang = hash_unit(p_seed, 43) * std::f64::consts::TAU;
        let rad = (12.0 + hash_unit(p_seed, 44) * 55.0) * scale;
        let sway = sin_f64(u * 5.0 + hash_unit(p_seed, 45) * std::f64::consts::TAU) * 14.0;
        let dz = if falling {
            -u * 135.0 * scale
        } else {
            (u - 0.5) * 70.0 * scale
        };

        let pos = [
            (f64::from(em.location[0]) + cos_f64(ang) * rad + sway) as f32,
            (f64::from(em.location[1]) + sin_f64(ang) * rad - sway * 0.5) as f32,
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(90.0, 220.0, dist);
        let far_fade = 1.0 - smoothstep_f64(1900.0, LOCAL_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.22, u) * (1.0 - smoothstep_f64(0.72, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (2.4 + hash_unit(p_seed, 46) * 2.2) * pow_f64(scale, 0.4),
            1.5,
            14.0,
            scale,
            0.80 + 0.40 * hash_unit(p_seed, 46),
        );
        let rgb = cascade_color_rgb(profile, [1.30, 1.02, 0.64], true, 2.8);
        let color = [rgb[0], rgb[1], rgb[2], alpha];
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::DustMote,
            AmbientBlend::Additive,
            (hash_unit(p_seed, 47) * 6.28 + f64::from(elapsed) * 1.2) as f32,
            cam,
        );
    }
}

/// Precision-preserving toroidal wrap of `coord` inside `[center - span/2, center + span/2)`.
fn wrap_toroidal(coord: f64, center: f64, span: f64) -> f64 {
    let half = span * 0.5;
    let c_mod = center.rem_euclid(span);
    let rel = (coord - c_mod + half).rem_euclid(span) - half;
    center + rel
}

/// Emits a strictly bounded camera-local field of [`AMBIENT_DUST_MOTE_COUNT`] warm sunlit Pandora dust motes
/// from the pre-allocated `pool`, wrapped toroidally in world space so moving through Sanctuary exhibits
/// natural 3D parallax while honoring near/far shells, view frustum, and crosshair clear-zone (**UNVERIFIED**).
fn emit_sunlit_dust_motes(
    pool: &[DustMoteParticle],
    palette: &AmbientBiomePalette,
    cam: [f64; 3],
    view: Option<&CameraViewFilter>,
    elapsed: f32,
    outdoor_density: f32,
    out: &mut Vec<AmbientQuad>,
) {
    let density = if outdoor_density.is_finite() {
        f64::from(outdoor_density.clamp(0.0, 1.0))
    } else {
        1.0
    };
    if density <= 0.001 || pool.is_empty() {
        return;
    }
    let t = f64::from(elapsed);
    let base_rgb = palette.dust_rgb;

    for p in pool {
        let sway_x = sin_f64(t * p.sway_freq[0] + p.phase_offset) * p.sway_amp[0];
        let sway_y = cos_f64(t * p.sway_freq[1] + p.phase_offset * 1.13) * p.sway_amp[1];
        let sway_z = sin_f64(t * p.sway_freq[2] + p.phase_offset * 0.87) * p.sway_amp[2];

        let wx = wrap_toroidal(p.offset[0] + sway_x, cam[0], DUST_BOX_XY);
        let wy = wrap_toroidal(p.offset[1] + sway_y, cam[1], DUST_BOX_XY);
        let wz = wrap_toroidal(p.offset[2] + sway_z, cam[2], DUST_BOX_Z);

        let pos = [wx as f32, wy as f32, wz as f32];
        if let Some(vf) = view
            && !is_in_view_frustum(pos, p.half_size * 2.0, vf)
        {
            continue;
        }
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        if dist <= f64::from(DUST_MOTE_MIN_DIST) || dist >= f64::from(DUST_MOTE_MAX_DIST) {
            continue;
        }
        let crosshair_fade = view.map_or(1.0_f64, |vf| f64::from(evaluate_crosshair_clear_factor(pos, vf)));
        if crosshair_fade <= 0.005 {
            continue;
        }
        let near_fade = smoothstep_f64(
            f64::from(DUST_MOTE_MIN_DIST),
            f64::from(DUST_MOTE_FADE_IN_DIST),
            dist,
        );
        let far_fade = 1.0
            - smoothstep_f64(
                f64::from(DUST_MOTE_FADE_OUT_DIST),
                f64::from(DUST_MOTE_MAX_DIST),
                dist,
            );
        let twinkle = 0.62 + 0.38 * sin_f64(t * p.twinkle_freq + p.phase_offset);
        let alpha = (0.32 * near_fade * far_fade * twinkle * density * crosshair_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        // Warm Pandora sunlight gold modulated by biome dust tint; strictly R > G > B.
        let warmth = p.warmth;
        let color = [
            base_rgb[0] * (0.93 + 0.17 * warmth),
            base_rgb[1] * (0.93 + 0.14 * warmth),
            base_rgb[2] * (0.91 + 0.21 * (1.0 - warmth)),
            alpha,
        ];
        push_ambient_quad(
            out,
            pos,
            p.half_size,
            0.0,
            color,
            AmbientQuadShape::DustMote,
            AmbientBlend::Additive,
            (t * 0.9 + p.phase_offset) as f32,
            cam,
        );
    }
}

/// Emits volcanic / industrial ash flakes (alpha-blended, strictly above non-black safety floor) and
/// rising glowing ember sparks (additive HDR) from the pre-allocated fixed-capacity `pool`, honoring
/// the view frustum and near-camera crosshair clear-zone (**UNVERIFIED** host approximation).
#[allow(clippy::too_many_arguments)]
fn emit_camera_ash_embers(
    pool: &[AshEmberParticle],
    palette: &AmbientBiomePalette,
    cam: [f64; 3],
    view: Option<&CameraViewFilter>,
    elapsed: f32,
    ash_ember_intensity: f32,
    outdoor_density: f32,
    max_quads: usize,
    alpha_out: &mut Vec<AmbientQuad>,
    additive_out: &mut Vec<AmbientQuad>,
) {
    let density = if outdoor_density.is_finite() {
        f64::from(outdoor_density.clamp(0.0, 1.0))
    } else {
        1.0
    };
    let intensity = if ash_ember_intensity.is_finite() {
        f64::from(ash_ember_intensity.clamp(0.0, 1.0))
    } else {
        0.0
    };
    if density <= 0.001 || intensity <= 0.0 || pool.is_empty() || max_quads == 0 {
        return;
    }
    let t = f64::from(elapsed);
    let start_total = alpha_out.len() + additive_out.len();
    let keepout_xy = f64::from(SNOW_NEAR_KEEPOUT_XY);

    for p in pool {
        if (alpha_out.len() + additive_out.len()).saturating_sub(start_total) >= max_quads {
            return;
        }
        let osc = t * p.sway_freq + p.phase_offset;
        let wx = wrap_toroidal(p.offset[0] + sin_f64(osc) * p.sway_amp, cam[0], DUST_BOX_XY);
        let wy = wrap_toroidal(p.offset[1] + cos_f64(osc * 0.9) * p.sway_amp, cam[1], DUST_BOX_XY);
        let wz = wrap_toroidal(p.offset[2] + sin_f64(osc * 0.65) * 10.0, cam[2], DUST_BOX_Z);
        let pos = [wx as f32, wy as f32, wz as f32];
        if let Some(vf) = view
            && !is_in_view_frustum(pos, p.half_size * 2.0, vf)
        {
            continue;
        }
        let dx = f64::from(pos[0]) - cam[0];
        let dy = f64::from(pos[1]) - cam[1];
        let dz = f64::from(pos[2]) - cam[2];
        let dist_xy = sqrt_f64(dx * dx + dy * dy);
        let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
        if !dist_xy.is_finite()
            || !dist.is_finite()
            || dist_xy <= keepout_xy
            || dist <= f64::from(DUST_MOTE_MIN_DIST)
            || dist >= f64::from(DUST_MOTE_MAX_DIST)
        {
            continue;
        }
        let crosshair_fade = view.map_or(1.0_f64, |vf| f64::from(evaluate_crosshair_clear_factor(pos, vf)));
        if crosshair_fade <= 0.005 {
            continue;
        }
        let near_fade = smoothstep_f64(f64::from(DUST_MOTE_MIN_DIST), f64::from(DUST_MOTE_FADE_IN_DIST), dist);
        let far_fade = 1.0
            - smoothstep_f64(f64::from(DUST_MOTE_FADE_OUT_DIST), f64::from(DUST_MOTE_MAX_DIST), dist);
        if p.is_ember {
            let glow = 0.70 + 0.30 * sin_f64(t * 3.1 + p.phase_offset);
            let alpha = ((0.55 + 0.35 * intensity) * near_fade * far_fade * glow * density * crosshair_fade) as f32;
            if alpha <= 0.008 {
                continue;
            }
            let e_rgb = palette.ember_rgb;
            let shift = 1.0 + p.tint_var * 0.16;
            push_ambient_quad(
                additive_out,
                pos,
                p.half_size,
                0.0,
                [
                    (e_rgb[0] * shift).clamp(0.5, 4.0),
                    (e_rgb[1] * shift).clamp(0.2, 4.0),
                    (e_rgb[2] * shift).clamp(0.05, 4.0),
                    alpha.clamp(0.0, 1.0),
                ],
                AmbientQuadShape::Spark,
                AmbientBlend::Additive,
                (t * 1.4 + p.phase_offset) as f32,
                cam,
            );
        } else {
            let alpha = ((0.30 + 0.24 * intensity) * near_fade * far_fade * density * crosshair_fade) as f32;
            if alpha <= 0.006 {
                continue;
            }
            let a_rgb = palette.ash_rgb;
            let v = 1.0 + p.tint_var * 0.20;
            push_ambient_quad(
                alpha_out,
                pos,
                p.half_size,
                (p.phase_offset + t * (p.tint_var as f64) * 2.2) as f32,
                [
                    (a_rgb[0] * v).clamp(0.14, 0.55),
                    (a_rgb[1] * v).clamp(0.14, 0.55),
                    (a_rgb[2] * v).clamp(0.14, 0.55),
                    alpha.clamp(0.0, 0.55),
                ],
                AmbientQuadShape::SmokeWisp,
                AmbientBlend::Alpha,
                (t * 0.85 + p.phase_offset) as f32,
                cam,
            );
        }
    }
}

/// Emits live particles from the inline fixed-capacity [`AmbientTransientRing`] with zero heap allocations.
fn emit_transient_ring(
    ring: &AmbientTransientRing,
    cam: [f64; 3],
    view: Option<&CameraViewFilter>,
    max_quads: usize,
    alpha_out: &mut Vec<AmbientQuad>,
    additive_out: &mut Vec<AmbientQuad>,
) {
    if max_quads == 0 {
        return;
    }
    let start_total = alpha_out.len() + additive_out.len();
    for p in ring.iter_oldest_first() {
        if (alpha_out.len() + additive_out.len()).saturating_sub(start_total) >= max_quads {
            break;
        }
        if let Some(vf) = view
            && !is_in_view_frustum(p.position, p.half_size * 2.0, vf)
        {
            continue;
        }
        let u = (p.age / p.duration).clamp(0.0, 1.0);
        let fade_in = (u / 0.14).clamp(0.0, 1.0);
        let fade_out = (1.0 - u) * (1.0 - u * 0.35);
        let crosshair_fade = view.map_or(1.0_f32, |vf| evaluate_crosshair_clear_factor(p.position, vf));
        let alpha = (p.color[3] * fade_in * fade_out * crosshair_fade).clamp(0.0, 1.0);
        if alpha <= 0.004 {
            continue;
        }
        let dst = match p.blend {
            AmbientBlend::Alpha => &mut *alpha_out,
            AmbientBlend::Additive => &mut *additive_out,
        };
        push_ambient_quad(
            dst,
            p.position,
            p.half_size,
            p.roll_rad,
            [p.color[0], p.color[1], p.color[2], alpha],
            p.shape,
            p.blend,
            u,
            cam,
        );
    }
}

/// Emits camera-local arctic blizzard snowfall from the pre-allocated fixed-capacity `pool`:
/// 1. Crisp fluttering foreground crystals (`NearCrystal`, faster depth parallax)
/// 2. Softer, denser mid-field crystals (`MidCrystal`)
/// 3. Wind-slanted diagonal falling snow streaks (`WindStreak`, rolled along `wind.streak_roll_rad`)
/// 4. Sweeping low-altitude icy spindrift wind gusts (`WindGust`)
///
/// Every emitted quad strictly honors the horizontal camera near-keepout cylinder
/// (`dist_xy > SNOW_NEAR_KEEPOUT_XY`), plus the view-frustum cone and near-camera crosshair / ADS
/// clear-zone when `view` is supplied so snowfall never white-outs hip reticles or ADS sights
/// (**UNVERIFIED** host approximation).
#[allow(clippy::too_many_arguments)]
fn emit_camera_blizzard(
    pool: &[BlizzardParticle],
    wind: &BlizzardWindState,
    palette: &AmbientBiomePalette,
    cam: [f64; 3],
    camera_velocity: [f32; 3],
    view: Option<&CameraViewFilter>,
    elapsed: f32,
    snowfall_intensity: f32,
    outdoor_density: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    if pool.len() < BLIZZARD_POOL_CAPACITY || max_quads == 0 {
        return;
    }
    let density = if outdoor_density.is_finite() {
        f64::from(outdoor_density.clamp(0.0, 1.0))
    } else {
        1.0
    };
    if density <= 0.001 {
        return;
    }
    let intensity = f64::from(snowfall_intensity.clamp(0.0, 1.0));
    if intensity <= 0.0 {
        return;
    }

    let total_flakes = camera_snowflake_count(snowfall_intensity);
    let near_target = ((total_flakes * 2) / 5).min(BLIZZARD_NEAR_CRYSTAL_CAP);
    let mid_target = total_flakes
        .saturating_sub(near_target)
        .min(BLIZZARD_MID_CRYSTAL_CAP);
    let streak_target = camera_snow_streak_count(snowfall_intensity).min(SNOW_STREAK_MAX_COUNT);
    let gust_target = camera_snow_gust_count(snowfall_intensity).min(SNOW_GUST_MAX_COUNT);

    let t = f64::from(elapsed);
    let gust_surge = f64::from(wind.gust_surge.clamp(0.0, 1.0));
    let keepout_xy = f64::from(SNOW_NEAR_KEEPOUT_XY);
    let keepout_fade_end = keepout_xy + 55.0;
    let start_len = out.len();
    let cap_end = start_len.saturating_add(max_quads);

    let near_slice = &pool[0..near_target];
    let mid_start = BLIZZARD_NEAR_CRYSTAL_CAP;
    let mid_slice = &pool[mid_start..mid_start + mid_target];
    let streak_start = SNOWFLAKE_MAX_COUNT;
    let streak_slice = &pool[streak_start..streak_start + streak_target];
    let gust_start = SNOWFLAKE_MAX_COUNT + SNOW_STREAK_MAX_COUNT;
    let gust_slice = &pool[gust_start..gust_start + gust_target];

    // Emit foreground crystals, mid-field crystals, wind-slanted streaks, and low-altitude gusts.
    for slice in [near_slice, mid_slice, streak_slice, gust_slice] {
        for p in slice {
            if out.len() >= cap_end {
                return;
            }
            let (span_xy, span_z) = p.layer.wrap_spans();
            let osc = t * p.flutter_freq + p.phase_offset;
            let fx = sin_f64(osc) * p.flutter_amp;
            let fy = cos_f64(osc * 0.92 + 0.7) * p.flutter_amp * 0.85;
            let wx = wrap_toroidal(p.offset[0] + fx, cam[0], span_xy);
            let wy = wrap_toroidal(p.offset[1] + fy, cam[1], span_xy);
            let wz = if span_z > 0.0 {
                let fz = sin_f64(osc * 0.70 + 1.3) * (p.flutter_amp * 0.35);
                wrap_toroidal(p.offset[2] + fz, cam[2], span_z)
            } else {
                // Low-altitude sweeping spindrift band around/below eye level.
                cam[2] - 72.0 + p.offset[2] * 128.0 + sin_f64(osc * 0.65) * 14.0
            };

            let pos = [wx as f32, wy as f32, wz as f32];
            if !pos.iter().all(|v| v.is_finite()) {
                continue;
            }
            if let Some(vf) = view
                && !is_in_view_frustum(pos, p.base_half_size * 1.5, vf)
            {
                continue;
            }
            let dx = f64::from(pos[0]) - cam[0];
            let dy = f64::from(pos[1]) - cam[1];
            let dz = f64::from(pos[2]) - cam[2];
            let dist_xy = sqrt_f64(dx * dx + dy * dy);
            if !dist_xy.is_finite() || dist_xy <= keepout_xy {
                continue;
            }
            let dist_sq = dx * dx + dy * dy + dz * dz;
            let dist = sqrt_f64(dist_sq);
            if !dist.is_finite() {
                continue;
            }
            let crosshair_fade =
                view.map_or(1.0_f64, |vf| f64::from(evaluate_crosshair_clear_factor(pos, vf)));
            if crosshair_fade <= 0.005 {
                continue;
            }
            let cyl_fade = smoothstep_f64(keepout_xy, keepout_fade_end, dist_xy);
            let gust_mult = 0.78 + 0.52 * gust_surge;
            let speed_scale = f64::from(palette.wind_speed_scale.clamp(0.25, 2.0));
            let wind_scale = (0.72 + 0.58 * intensity) * gust_mult * speed_scale;
            let fall_scale = 0.88 + 0.30 * intensity;
            let inherit = f64::from(WEATHER_VELOCITY_INHERIT_PARENT);
            let rel_vel = [
                (p.base_vel[0] * wind_scale - f64::from(camera_velocity[0]) * inherit) as f32,
                (p.base_vel[1] * wind_scale - f64::from(camera_velocity[1]) * inherit) as f32,
                (p.base_vel[2] * fall_scale - f64::from(camera_velocity[2]) * inherit) as f32,
            ];
            let cam_speed = sqrt_f64(
                f64::from(camera_velocity[0]) * f64::from(camera_velocity[0])
                    + f64::from(camera_velocity[1]) * f64::from(camera_velocity[1])
                    + f64::from(camera_velocity[2]) * f64::from(camera_velocity[2]),
            ) as f32;
            let rel_speed = sqrt_f64(
                f64::from(rel_vel[0]) * f64::from(rel_vel[0])
                    + f64::from(rel_vel[1]) * f64::from(rel_vel[1])
                    + f64::from(rel_vel[2]) * f64::from(rel_vel[2]),
            ) as f32;
            let flake_tile = (p.seed % 16) as f32;

            match p.layer {
                BlizzardLayer::NearCrystal => {
                    if dist <= f64::from(SNOWFLAKE_NEAR_MIN_DIST)
                        || dist >= f64::from(SNOWFLAKE_NEAR_MAX_DIST)
                    {
                        continue;
                    }
                    let near_fade = smoothstep_f64(
                        f64::from(SNOWFLAKE_NEAR_MIN_DIST),
                        f64::from(SNOWFLAKE_FADE_IN_DIST),
                        dist,
                    );
                    let far_fade = 1.0
                        - smoothstep_f64(
                            f64::from(SNOWFLAKE_NEAR_FADE_OUT_DIST),
                            f64::from(SNOWFLAKE_NEAR_MAX_DIST),
                            dist,
                        );
                    let glint = 0.84 + 0.16 * sin_f64(t * 2.4 + p.phase_offset);
                    let alpha = ((0.68 + 0.24 * intensity)
                        * near_fade
                        * cyl_fade
                        * far_fade
                        * glint
                        * density
                        * crosshair_fade) as f32;
                    if alpha <= 0.005 {
                        continue;
                    }
                    let ice = p.tint_var * 0.06;
                    let color = [
                        (0.86 + ice).clamp(0.80, 0.94),
                        (0.92 + ice * 0.7).clamp(0.87, 0.97),
                        (0.98 - ice * 0.3).clamp(0.95, 0.99),
                        alpha.clamp(0.0, 1.0),
                    ];
                    let roll = (p.phase_offset + t * (p.tint_var as f64) * 3.0) as f32;
                    let psa_stretch = if cam_speed > 80.0 {
                        (1.0 + (rel_speed - 220.0).max(0.0) / 360.0).clamp(1.0, WEATHER_PSA_MAX_STRETCH)
                    } else {
                        1.0
                    };
                    push_ambient_quad_subuv(
                        out,
                        pos,
                        p.base_half_size,
                        roll,
                        color,
                        AmbientQuadShape::Snowflake,
                        AmbientBlend::Alpha,
                        (t * 1.0 + p.phase_offset) as f32,
                        if psa_stretch > 1.02 { rel_vel } else { [0.0; 3] },
                        psa_stretch,
                        flake_tile,
                        cam,
                    );
                }
                BlizzardLayer::MidCrystal => {
                    if dist <= f64::from(SNOWFLAKE_MID_MIN_DIST)
                        || dist >= f64::from(SNOWFLAKE_MAX_DIST)
                    {
                        continue;
                    }
                    let near_fade = smoothstep_f64(
                        f64::from(SNOWFLAKE_MID_MIN_DIST),
                        f64::from(SNOWFLAKE_MID_FADE_IN_DIST),
                        dist,
                    );
                    let far_fade = 1.0
                        - smoothstep_f64(
                            f64::from(SNOWFLAKE_FADE_OUT_DIST),
                            f64::from(SNOWFLAKE_MAX_DIST),
                            dist,
                        );
                    let glint = 0.80 + 0.20 * sin_f64(t * 1.9 + p.phase_offset);
                    let alpha = ((0.50 + 0.28 * intensity)
                        * near_fade
                        * cyl_fade
                        * far_fade
                        * glint
                        * density
                        * crosshair_fade) as f32;
                    if alpha <= 0.005 {
                        continue;
                    }
                    let ice = p.tint_var * 0.08;
                    let snow_base = palette.snow_rgb;
                    let color = [
                        (snow_base[0] * 0.985 + ice).clamp(0.66, 0.82),
                        (snow_base[1] * 0.935 + ice * 0.8).clamp(0.78, 0.90),
                        (snow_base[2] * 0.960 - ice * 0.4).clamp(0.92, 0.98),
                        alpha.clamp(0.0, 1.0),
                    ];
                    let roll = (p.phase_offset + t * (p.tint_var as f64) * 2.0) as f32;
                    let psa_stretch = if cam_speed > 110.0 {
                        (1.0 + (rel_speed - 240.0).max(0.0) / 420.0).clamp(1.0, 2.4)
                    } else {
                        1.0
                    };
                    push_ambient_quad_subuv(
                        out,
                        pos,
                        p.base_half_size,
                        roll,
                        color,
                        AmbientQuadShape::Snowflake,
                        AmbientBlend::Alpha,
                        (t * 0.8 + p.phase_offset) as f32,
                        if psa_stretch > 1.02 { rel_vel } else { [0.0; 3] },
                        psa_stretch,
                        flake_tile,
                        cam,
                    );
                }
                BlizzardLayer::WindStreak => {
                    if dist <= f64::from(SNOW_STREAK_MIN_DIST)
                        || dist >= f64::from(SNOW_STREAK_MAX_DIST)
                    {
                        continue;
                    }
                    let near_fade = smoothstep_f64(
                        f64::from(SNOW_STREAK_MIN_DIST),
                        f64::from(SNOW_STREAK_FADE_IN_DIST),
                        dist,
                    );
                    let far_fade = 1.0
                        - smoothstep_f64(
                            f64::from(SNOW_STREAK_FADE_OUT_DIST),
                            f64::from(SNOW_STREAK_MAX_DIST),
                            dist,
                        );
                    let gust_boost = 0.72 + 0.28 * gust_surge;
                    let shimmer = 0.86 + 0.14 * sin_f64(t * 2.8 + p.phase_offset);
                    let alpha = ((0.34 + 0.30 * intensity)
                        * near_fade
                        * cyl_fade
                        * far_fade
                        * gust_boost
                        * shimmer
                        * density
                        * crosshair_fade) as f32;
                    if alpha <= 0.005 {
                        continue;
                    }
                    let half_size =
                        (p.base_half_size * (0.92 + 0.22 * wind.gust_surge)).clamp(8.5, 24.0);
                    let roll = wind.streak_roll_rad + p.tint_var * 0.20;
                    let ice = p.tint_var * 0.08;
                    let color = [
                        (0.80 + ice).clamp(0.72, 0.88),
                        (0.88 + ice * 0.7).clamp(0.82, 0.94),
                        (0.97 - ice * 0.3).clamp(0.94, 0.99),
                        alpha.clamp(0.0, 0.72),
                    ];
                    let psa_stretch = (1.65 + (rel_speed / 420.0)).clamp(1.65, WEATHER_PSA_MAX_STRETCH);
                    let panner_frame = ((t * 14.0 + p.phase_offset * 5.0).rem_euclid(32.0)) as f32;
                    push_ambient_quad_subuv(
                        out,
                        pos,
                        half_size,
                        roll,
                        color,
                        AmbientQuadShape::SnowGust,
                        AmbientBlend::Alpha,
                        (t * 2.2 + p.phase_offset) as f32,
                        rel_vel,
                        psa_stretch,
                        panner_frame,
                        cam,
                    );
                }
                BlizzardLayer::WindGust => {
                    if dist <= f64::from(SNOW_SPINDRIFT_MIN_DIST)
                        || dist >= f64::from(SNOW_GUST_MAX_DIST)
                    {
                        continue;
                    }
                    let near_fade = smoothstep_f64(
                        f64::from(SNOW_SPINDRIFT_MIN_DIST),
                        f64::from(SNOW_GUST_FADE_IN_DIST),
                        dist,
                    );
                    let far_fade = 1.0
                        - smoothstep_f64(
                            f64::from(SNOW_GUST_FADE_OUT_DIST),
                            f64::from(SNOW_GUST_MAX_DIST),
                            dist,
                        );
                    let local_surge = 0.55 + 0.45 * sin_f64(t * p.flutter_freq + p.phase_offset);
                    let surge = (0.55 * gust_surge + 0.45 * local_surge).clamp(0.25, 1.0);
                    let alpha = ((0.14 + 0.14 * intensity)
                        * near_fade
                        * cyl_fade
                        * far_fade
                        * surge
                        * density
                        * crosshair_fade) as f32;
                    if alpha <= 0.004 {
                        continue;
                    }
                    let half_size =
                        (p.base_half_size * (0.88 + 0.18 * (intensity as f32))).clamp(42.0, 98.0);
                    let roll = (-0.12 - 0.14 * wind.gust_surge + p.tint_var * 0.22) as f32;
                    let shade = p.tint_var * 0.08;
                    let gust_base = palette.wind_gust_rgb;
                    let color = [
                        (gust_base[0] + shade * 0.7).clamp(0.38, 0.54),
                        (gust_base[1] + shade * 0.8).clamp(0.56, 0.70),
                        (gust_base[2] + shade * 0.6).clamp(0.82, 0.92),
                        alpha.clamp(0.0, 0.28),
                    ];
                    let panner_frame = ((t * 10.0 + p.phase_offset * 5.0).rem_euclid(32.0)) as f32;
                    push_ambient_quad_subuv(
                        out,
                        pos,
                        half_size,
                        roll,
                        color,
                        AmbientQuadShape::SnowGust,
                        AmbientBlend::Alpha,
                        (t * 1.45 + p.phase_offset) as f32,
                        [0.0; 3],
                        1.8,
                        panner_frame,
                        cam,
                    );
                }
            }
        }
    }
}

/// Emits a drifting local snowfall curtain around a placed `Snowfall` weather emitter (**UNVERIFIED** host
/// approximation, modulated by extracted [`CookedCascadeProfile`] when present).
fn emit_snowfall_emitter(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    let scale = f64::from(em.scale);
    let period = cascade_period(profile, 5.2 + hash_unit(em.seed, 51) * 1.6, 1.2, 12.0);
    let flakes = cascade_particle_count(profile, 10, 4, 14, period);
    let count = flakes.min(max_quads);
    let t_base = f64::from(elapsed) / period;
    let base_alpha = cascade_alpha(profile, 0.68, 0.92);

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(53);
        let phase_off = (i as f64 / flakes as f64) + hash_unit(em.seed, salt + 52) * 0.12;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x3C6E_F372)).wrapping_add(salt);

        let ang = hash_unit(p_seed, 53) * std::f64::consts::TAU;
        let rad = (35.0 + hash_unit(p_seed, 54) * 210.0) * scale;
        let flutter = sin_f64(u * 6.0 + hash_unit(p_seed, 55) * std::f64::consts::TAU) * 18.0 * scale;
        let wind_x = (85.0 + hash_unit(p_seed, 56) * 45.0) * u * scale;
        let wind_y = (38.0 + (hash_unit(p_seed, 57) - 0.5) * 35.0) * u * scale;
        let dz = (210.0 - 330.0 * u) * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(ang) * rad + wind_x + flutter) as f32,
            (f64::from(em.location[1]) + sin_f64(ang) * rad + wind_y - flutter * 0.6) as f32,
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(140.0, 260.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4200.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.18, u) * (1.0 - smoothstep_f64(0.75, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        // Keep placed snowfall flakes fine (1.4..3.8 uu) and strictly sub-1.0 linear twilight blue-white
        // so they never bloat into blurry lens stars or bright orbs (**UNVERIFIED** host calibration).
        let half_size = cascade_half_size(
            profile,
            ((1.4 + hash_unit(p_seed, 58) * 1.8) * pow_f64(scale, 0.40)).clamp(1.4, 3.8),
            1.4,
            3.8,
            scale,
            0.55 + 0.35 * hash_unit(p_seed, 58),
        );
        let roll = (hash_unit(p_seed, 59) * std::f64::consts::TAU + u * 2.4) as f32;
        let default_rgb = [0.55_f32, 0.72, 0.94];
        let rgb = match profile.and_then(|p| p.color_rgb) {
            Some(cooked) => {
                let peak = cooked[0].max(cooked[1]).max(cooked[2]);
                if peak.is_finite() && peak > 0.0 {
                    let norm = [cooked[0] / peak, cooked[1] / peak, cooked[2] / peak];
                    [
                        (default_rgb[0] * (0.75 + 0.25 * norm[0])).clamp(0.42, 0.64),
                        (default_rgb[1] * (0.75 + 0.25 * norm[1])).clamp(0.56, 0.80),
                        (default_rgb[2] * (0.75 + 0.25 * norm[2])).clamp(0.76, 0.96),
                    ]
                } else {
                    default_rgb
                }
            }
            None => default_rgb,
        };
        let color = [rgb[0], rgb[1], rgb[2], alpha];
        push_ambient_quad(
            out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::Snowflake,
            AmbientBlend::Alpha,
            (hash_unit(p_seed, 60) * 6.28 + u * 2.0) as f32,
            cam,
        );
    }
}

/// Emits sweeping wind-blown snow clouds around a placed `BlowingSnow` emitter (**UNVERIFIED** host
/// approximation, modulated by extracted [`CookedCascadeProfile`] when present).
fn emit_blowing_snow_emitter(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    let scale = f64::from(em.scale);
    let period = cascade_period(profile, 4.4 + hash_unit(em.seed, 61) * 1.4, 1.2, 12.0);
    let gusts = cascade_particle_count(profile, 6, 3, 12, period);
    let count = gusts.min(max_quads);
    let t_base = f64::from(elapsed) / period;
    let base_alpha = cascade_alpha(profile, 0.12, 0.20);

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(67);
        let phase_off = (i as f64 / gusts as f64) + hash_unit(em.seed, salt + 62) * 0.14;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x517C_C1B7)).wrapping_add(salt);

        let lateral = (hash_unit(p_seed, 63) - 0.5) * 160.0 * scale;
        let sweep_x = (240.0 + hash_unit(p_seed, 64) * 110.0) * (u - 0.25) * scale;
        let sweep_y = (95.0 + (hash_unit(p_seed, 65) - 0.4) * 70.0) * (u - 0.25) * scale + lateral;
        let wave_z = (15.0 + hash_unit(p_seed, 66) * 45.0 + sin_f64(u * 4.5 + hash_unit(p_seed, 67) * 6.28) * 18.0)
            * scale;

        let pos = [
            (f64::from(em.location[0]) + sweep_x) as f32,
            (f64::from(em.location[1]) + sweep_y) as f32,
            (f64::from(em.location[2]) + wave_z) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(120.0, 280.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4500.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.20, u) * (1.0 - smoothstep_f64(0.65, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        // Tightened spindrift quad size budget (32..88 uu; **UNVERIFIED** host calibration).
        let half_size = cascade_half_size(
            profile,
            ((32.0 + 44.0 * u) * pow_f64(scale, 0.55)).clamp(32.0, 88.0),
            32.0,
            88.0,
            scale,
            0.65 + 0.45 * u,
        );
        let roll = ((hash_unit(p_seed, 68) - 0.5) * 0.28) as f32;
        // Arctic twilight spindrift linear RGB [0.26, 0.42, 0.70] (**UNVERIFIED** host calibration);
        // cooked Cascade hue modulates inside the twilight envelope so unlit white StartColor never
        // washes out Glacial_P's snow ground.
        let default_rgb = [0.26_f32, 0.42, 0.70];
        let rgb = match profile.and_then(|p| p.color_rgb) {
            Some(cooked) => {
                let peak = cooked[0].max(cooked[1]).max(cooked[2]);
                if peak.is_finite() && peak > 0.0 {
                    let norm = [cooked[0] / peak, cooked[1] / peak, cooked[2] / peak];
                    [
                        (default_rgb[0] * (0.75 + 0.25 * norm[0])).clamp(0.18, 0.34),
                        (default_rgb[1] * (0.75 + 0.25 * norm[1])).clamp(0.30, 0.50),
                        (default_rgb[2] * (0.75 + 0.25 * norm[2])).clamp(0.54, 0.74),
                    ]
                } else {
                    default_rgb
                }
            }
            None => default_rgb,
        };
        let color = [rgb[0], rgb[1], rgb[2], alpha.clamp(0.0, 0.20)];
        push_ambient_quad(
            out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::SnowGust,
            AmbientBlend::Alpha,
            (hash_unit(p_seed, 69) * 10.0 + u * 3.0) as f32,
            cam,
        );
    }
}

/// Zero-allocation ASCII case-insensitive substring check.
fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() {
        return true;
    }
    if n.len() > h.len() {
        return false;
    }
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// Returns the dynamic-light cull distance (uu) for emitter kinds that cast real-time flickering
/// point lights, or `None` for non-emissive atmospheric kinds (**UNVERIFIED**).
fn flicker_light_cull_dist_uu(kind: AmbientEmitterKind) -> Option<f64> {
    match kind {
        AmbientEmitterKind::FireFlame => Some(f64::from(AMBIENT_FIRE_LIGHT_CULL_DIST_UU)),
        AmbientEmitterKind::ElectricSpark | AmbientEmitterKind::HologramBeam => {
            Some(f64::from(AMBIENT_SPARK_LIGHT_CULL_DIST_UU))
        }
        _ => None,
    }
}

/// Synthesizes one zero-allocation dynamic point light (`is_static_baked = false`, empty `path` /
/// `level` strings so no heap allocation occurs) for a nearby `FireFlame`, `ElectricSpark`, or
/// `HologramBeam` emitter (**UNVERIFIED** host lighting calibration against `Borderlands2.exe`).
fn synthesize_flickering_emitter_light(
    em: &AmbientEmitter,
    dist_sq: f64,
    elapsed_sec: f64,
) -> Option<DynamicLight> {
    let max_dist = flicker_light_cull_dist_uu(em.kind)?;
    let dist = sqrt_f64(dist_sq.max(0.0));
    if !dist.is_finite() || dist > max_dist {
        return None;
    }
    let dist_fade = 1.0 - smoothstep_f64(max_dist * 0.75, max_dist, dist);
    if dist_fade <= 0.01 {
        return None;
    }
    let scale = if em.scale.is_finite() && em.scale > 0.0 { em.scale.clamp(0.4, 2.5) } else { 1.0 };

    match em.kind {
        AmbientEmitterKind::FireFlame => {
            // Template-aware furnace / fire-barrel / torch sizing (UNVERIFIED).
            let (base_brightness, base_radius, z_lift): (f64, f64, f32) =
                if contains_ascii_ignore_case(&em.template, "furnace")
                    || contains_ascii_ignore_case(&em.path, "furnace")
                {
                    let (b, r, z) = (2.6, 460.0, 24.0);
                    (b, r, z)
                } else if contains_ascii_ignore_case(&em.template, "barrel")
                    || contains_ascii_ignore_case(&em.path, "barrel")
                    || contains_ascii_ignore_case(&em.template, "brazier")
                    || contains_ascii_ignore_case(&em.template, "bonfire")
                    || contains_ascii_ignore_case(&em.template, "wreck")
                {
                    let (b, r, z) = (2.2, 380.0, 20.0);
                    (b, r, z)
                } else if contains_ascii_ignore_case(&em.template, "eye")
                    || contains_ascii_ignore_case(&em.template, "torch")
                    || contains_ascii_ignore_case(&em.template, "candle")
                {
                    let (b, r, z) = (1.65, 260.0, 12.0);
                    (b, r, z)
                } else {
                    let (b, r, z) = (2.0, 360.0, 18.0);
                    (b, r, z)
                };

            // Deterministic 3-harmonic organic fire flicker seeded by `em.seed` (UNVERIFIED).
            let tau = std::f64::consts::TAU;
            let p1 = hash_unit(em.seed, 91) * tau;
            let p2 = hash_unit(em.seed, 92) * tau;
            let p3 = hash_unit(em.seed, 93) * tau;
            let f1 = 4.7 + hash_unit(em.seed, 94) * 1.8;
            let f2 = 10.9 + hash_unit(em.seed, 95) * 3.4;
            let f3 = 18.3 + hash_unit(em.seed, 96) * 5.2;
            let w1 = sin_f64(elapsed_sec * f1 + p1);
            let w2 = sin_f64(elapsed_sec * f2 + p2);
            let w3 = cos_f64(elapsed_sec * f3 + p3);
            let flicker = (0.50 * w1 + 0.32 * w2 + 0.18 * w3).clamp(-1.0, 1.0);

            let brightness = (base_brightness * (1.0 + 0.28 * flicker) * dist_fade) as f32;
            if !brightness.is_finite() || brightness <= 0.05 {
                return None;
            }
            let radius =
                (base_radius * f64::from(scale) * (1.0 + 0.06 * w1)).clamp(128.0, 900.0) as f32;
            let hot = (0.5 + 0.5 * flicker) as f32;
            let color = [
                AMBIENT_FIRE_LIGHT_BASE_RGB[0],
                (AMBIENT_FIRE_LIGHT_BASE_RGB[1] - 0.06 + 0.14 * hot).clamp(0.0, 1.0),
                (AMBIENT_FIRE_LIGHT_BASE_RGB[2] - 0.03 + 0.07 * hot).clamp(0.0, 1.0),
            ];
            let pos = [
                em.location[0],
                em.location[1],
                em.location[2] + z_lift * scale,
            ];
            Some(
                DynamicLight::point(String::new(), pos, color, brightness, radius)
                    .with_falloff_exponent(AMBIENT_FIRE_LIGHT_FALLOFF),
            )
        }
        AmbientEmitterKind::ElectricSpark => {
            // Intermittent burst window synchronized with `emit_electric_sparks` (UNVERIFIED).
            let burst_period = 2.1 + hash_unit(em.seed, 21) * 1.1;
            let burst_cycle = elapsed_sec / burst_period + hash_unit(em.seed, 22);
            let burst_u = burst_cycle.rem_euclid(1.0);
            if burst_u > 0.34 {
                return None;
            }
            let env = sin_f64((burst_u / 0.34) * std::f64::consts::PI).max(0.0);
            let tau = std::f64::consts::TAU;
            let p1 = hash_unit(em.seed, 97) * tau;
            let p2 = hash_unit(em.seed, 98) * tau;
            let crackle = (0.5 + 0.5 * sin_f64(elapsed_sec * 37.0 + p1))
                * (0.5 + 0.5 * cos_f64(elapsed_sec * 61.0 + p2));
            let brightness = (2.4 * env * (0.40 + 0.60 * crackle) * dist_fade) as f32;
            if !brightness.is_finite() || brightness <= 0.05 {
                return None;
            }
            let radius = (240.0 * f64::from(scale)).clamp(128.0, 520.0) as f32;
            Some(
                DynamicLight::point(
                    String::new(),
                    em.location,
                    AMBIENT_SPARK_LIGHT_BASE_RGB,
                    brightness,
                    radius,
                )
                .with_falloff_exponent(AMBIENT_SPARK_LIGHT_FALLOFF),
            )
        }
        AmbientEmitterKind::HologramBeam => {
            // Subtle intermittent scanning / micro-shimmer cyan-blue pulse (UNVERIFIED).
            let tau = std::f64::consts::TAU;
            let scan_period = 1.6 + hash_unit(em.seed, 99) * 0.9;
            let scan_u = (elapsed_sec / scan_period + hash_unit(em.seed, 100)).rem_euclid(1.0);
            let scan_wave = 0.5 + 0.5 * sin_f64(scan_u * tau);
            let shimmer = 0.5 + 0.5 * sin_f64(elapsed_sec * 23.0 + hash_unit(em.seed, 101) * tau);
            let brightness =
                (1.35 * (0.45 + 0.40 * scan_wave + 0.15 * shimmer) * dist_fade) as f32;
            if !brightness.is_finite() || brightness <= 0.05 {
                return None;
            }
            let radius = (220.0 * f64::from(scale)).clamp(128.0, 480.0) as f32;
            Some(
                DynamicLight::point(
                    String::new(),
                    em.location,
                    AMBIENT_HOLO_LIGHT_BASE_RGB,
                    brightness,
                    radius,
                )
                .with_falloff_exponent(AMBIENT_SPARK_LIGHT_FALLOFF),
            )
        }
        _ => None,
    }
}

/// Emits warm glowing HDR flames, rising embers, and warm rising smoke wisps for a placed `FireFlame`
/// furnace/wreckage/fire-barrel emitter (**UNVERIFIED** host approximation, modulated by extracted
/// [`CookedCascadeProfile`] when present).
fn emit_fire_flame_emitter(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    additive_out: &mut Vec<AmbientQuad>,
    alpha_out: &mut Vec<AmbientQuad>,
) {
    const EMBERS: usize = 3;
    const SMOKE_WISPS: usize = 3;
    let before_total = additive_out.len() + alpha_out.len();
    let scale = f64::from(em.scale);
    let flame_period = cascade_period(profile, 1.15 + hash_unit(em.seed, 71) * 0.45, 0.45, 4.5);
    let flames = cascade_particle_count(profile, 6, 3, 10, flame_period);
    let flame_count = flames.min(max_quads);
    let t_flame = f64::from(elapsed) / flame_period;
    let base_alpha = cascade_alpha(profile, 0.72, 0.95);

    for i in 0..flame_count {
        let salt = (i as u32).wrapping_mul(73);
        let phase_off = (i as f64 / flames as f64) + hash_unit(em.seed, salt + 72) * 0.14;
        let cycle = t_flame + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x6C8E_9CF5)).wrapping_add(salt);

        let ang = hash_unit(p_seed, 73) * std::f64::consts::TAU;
        let spread = (4.0 + hash_unit(p_seed, 74) * 14.0) * scale;
        let lick = sin_f64(u * 6.5 + hash_unit(p_seed, 75) * std::f64::consts::TAU) * 6.0 * scale;
        let rise = u * (52.0 + hash_unit(p_seed, 76) * 32.0) * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(ang) * spread * (1.0 - 0.35 * u) + lick) as f32,
            (f64::from(em.location[1]) + sin_f64(ang) * spread * (1.0 - 0.35 * u) - lick * 0.5) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(45.0, 130.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4000.0, FIRE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.18, u) * (1.0 - smoothstep_f64(0.55, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (16.0 + 18.0 * (1.0 - u * 0.45)) * pow_f64(scale, 0.65),
            6.0,
            96.0,
            scale,
            1.0 - u * 0.35,
        );
        let roll = ((hash_unit(p_seed, 77) - 0.5) * 0.30) as f32;
        let heat = (1.0 - u) as f32;
        let default_rgb = [
            2.20 + 1.15 * heat,
            0.72 + 0.98 * heat,
            0.14 + 0.24 * heat * heat,
        ];
        let rgb = cascade_color_rgb(profile, default_rgb, true, 4.0);
        let color = [rgb[0], rgb[1], rgb[2], alpha];
        push_ambient_quad(
            additive_out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::FlameWisp,
            AmbientBlend::Additive,
            (f64::from(elapsed) * 1.8 + hash_unit(p_seed, 78) * 6.28) as f32,
            cam,
        );
    }

    let used = (additive_out.len() + alpha_out.len()).saturating_sub(before_total);
    let remaining_after_flames = max_quads.saturating_sub(used);
    let ember_count = EMBERS.min(remaining_after_flames);
    let ember_period = 2.4 + hash_unit(em.seed, 79) * 0.9;
    let t_ember = f64::from(elapsed) / ember_period;

    for i in 0..ember_count {
        let salt = (i as u32).wrapping_mul(83);
        let phase_off = (i as f64 / EMBERS as f64) + hash_unit(em.seed, salt + 80) * 0.18;
        let cycle = t_ember + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x94D0_49BB)).wrapping_add(salt);

        let orbit = hash_unit(p_seed, 81) * std::f64::consts::TAU + u * 4.2;
        let rad = (8.0 + u * 28.0) * scale;
        let rise_speed = (95.0 + hash_unit(p_seed, 82) * 65.0) * scale;
        let rise = 18.0 * scale + u * rise_speed;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(orbit) * rad) as f32,
            (f64::from(em.location[1]) + sin_f64(orbit) * rad) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        // Analytical tangent velocity of the rising spiral orbit for crisp PSA_Velocity ember
        // alignment along Flynt's fiery ship, Liar's Berg braziers, and Three Horns campfires
        // (UNVERIFIED host tuning).
        let inv_period = 1.0 / ember_period;
        let vx = (28.0 * scale * cos_f64(orbit) - rad * 4.2 * sin_f64(orbit)) * inv_period;
        let vy = (28.0 * scale * sin_f64(orbit) + rad * 4.2 * cos_f64(orbit)) * inv_period;
        let vz = rise_speed * inv_period;
        let velocity = [vx as f32, vy as f32, vz as f32];
        let stretch = (1.65 + hash_unit(p_seed, 84) * 0.65) as f32;

        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let far_fade = 1.0 - smoothstep_f64(3800.0, FIRE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.14, u) * (1.0 - smoothstep_f64(0.68, 1.0, u));
        let alpha = (0.88 * life_fade * far_fade) as f32;
        if alpha <= 0.008 {
            continue;
        }
        let half_size = ((1.8 + hash_unit(p_seed, 83) * 1.6) * (1.0 - 0.35 * u)) as f32;
        let ember_rgb = cascade_color_rgb(profile, [3.10, 1.35, 0.28], true, 4.0);
        let color = [ember_rgb[0], ember_rgb[1], ember_rgb[2], alpha];
        push_ambient_quad_subuv(
            additive_out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::Spark,
            AmbientBlend::Additive,
            u as f32,
            velocity,
            stretch,
            0.0,
            cam,
        );
    }

    // Rising warm smoke wisps curling above burning wreckage and fire barrels (alpha-blended).
    let used_now = (additive_out.len() + alpha_out.len()).saturating_sub(before_total);
    let smoke_count = SMOKE_WISPS.min(max_quads.saturating_sub(used_now));
    let smoke_period = 3.6 + hash_unit(em.seed, 84) * 1.1;
    let t_smoke = f64::from(elapsed) / smoke_period;
    for i in 0..smoke_count {
        let salt = (i as u32).wrapping_mul(89);
        let phase_off = (i as f64 / SMOKE_WISPS as f64) + hash_unit(em.seed, salt + 85) * 0.16;
        let cycle = t_smoke + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x2545_F491)).wrapping_add(salt);

        let wind_x = (36.0 + hash_unit(p_seed, 86) * 28.0) * u * u * scale;
        let wind_y = (18.0 + (hash_unit(p_seed, 87) - 0.5) * 24.0) * u * u * scale;
        let rise = (42.0 + u * (120.0 + hash_unit(p_seed, 88) * 55.0)) * scale;

        let pos = [
            (f64::from(em.location[0]) + wind_x) as f32,
            (f64::from(em.location[1]) + wind_y) as f32,
            (f64::from(em.location[2]) + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(60.0, 180.0, dist);
        let far_fade = 1.0 - smoothstep_f64(3800.0, FIRE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.22, u) * (1.0 - smoothstep_f64(0.58, 1.0, u));
        let alpha = (0.24 * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        let half_size = ((22.0 + 44.0 * u) * pow_f64(scale, 0.60)) as f32;
        let roll = ((hash_unit(p_seed, 89) - 0.5) * std::f64::consts::TAU + u * 0.8) as f32;
        // Warm soot-amber tint near the flame base cooling into charcoal smoke higher up.
        let glow = (1.0 - u) as f32;
        let color = [
            0.22 + 0.16 * glow,
            0.18 + 0.09 * glow,
            0.16 + 0.04 * glow,
            alpha,
        ];
        push_ambient_quad(
            alpha_out,
            pos,
            half_size,
            roll,
            color,
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            (hash_unit(p_seed, 90) * 8.0 + u * 2.2) as f32,
            cam,
        );
    }
}

/// Emits falling water/icicle-melt or oil droplets for a placed `Drip` emitter (`Part_OilDripContinuous`,
/// `Part_IcicleMelt_OneOff`; **UNVERIFIED** host approximation, modulated by extracted
/// [`CookedCascadeProfile`] when present).
fn emit_drip_emitter(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    let scale = f64::from(em.scale);
    let is_oil = em.template.to_ascii_lowercase().contains("oil");
    let period = cascade_period(profile, 1.65 + hash_unit(em.seed, 91) * 0.75, 0.45, 6.0);
    let drops = cascade_particle_count(profile, 4, 2, 8, period);
    let count = drops.min(max_quads);
    let t_base = f64::from(elapsed) / period;
    let gravity = 320.0_f64;
    // Keep oil/water drips translucent rather than opaque dark blobs (**UNVERIFIED** host calibration).
    let base_alpha = if is_oil {
        cascade_alpha(profile, 0.48, 0.65)
    } else {
        cascade_alpha(profile, 0.62, 0.82)
    };

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(97);
        let phase_off = (i as f64 / drops as f64) + hash_unit(em.seed, salt + 92) * 0.18;
        let cycle = t_base + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x369D_EA0F)).wrapping_add(salt);

        let jitter_x = (hash_unit(p_seed, 93) - 0.5) * 14.0 * scale;
        let jitter_y = (hash_unit(p_seed, 94) - 0.5) * 14.0 * scale;
        let fall_t = u * period * 0.85;
        let drop_z = -0.5 * gravity * fall_t * fall_t * pow_f64(scale, 0.5);

        let pos = [
            (f64::from(em.location[0]) + jitter_x) as f32,
            (f64::from(em.location[1]) + jitter_y) as f32,
            (f64::from(em.location[2]) + drop_z) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(45.0, 120.0, dist);
        let far_fade = 1.0 - smoothstep_f64(1800.0, LOCAL_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.10, u) * (1.0 - smoothstep_f64(0.82, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (2.4 + hash_unit(p_seed, 95) * 1.4) * pow_f64(scale, 0.45),
            1.8,
            12.0,
            scale,
            0.85 + 0.30 * hash_unit(p_seed, 95),
        );
        let default_rgb = if is_oil {
            [0.18, 0.15, 0.12]
        } else {
            [0.72, 0.88, 0.98]
        };
        let rgb = cascade_color_rgb(profile, default_rgb, false, 0.96);
        let color = [
            rgb[0].max(0.10),
            rgb[1].max(0.10),
            rgb[2].max(0.10),
            alpha,
        ];
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            color,
            AmbientQuadShape::Drip,
            AmbientBlend::Alpha,
            u as f32,
            cam,
        );
    }
}

/// Emits crisp subtle cyan/orange holographic scan wisps (`Part_Welcome`, `Part_HyperionAccessScan`)
/// or a compact glowing red/amber eye flare (`Part_Loader_EyeGlow`).
///
/// Zero per-frame heap allocations; all procedural sizing/motion/color tunings are **UNVERIFIED**
/// against the running game.
#[allow(clippy::too_many_arguments)]
fn emit_glacial_scanner_or_eye_glow(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    is_access_scan: bool,
    is_eye_glow: bool,
    out: &mut Vec<AmbientQuad>,
) {
    if max_quads == 0 {
        return;
    }
    let scale = f64::from(em.scale);
    let t = f64::from(elapsed);

    if is_eye_glow {
        let pulse = 0.80 + 0.20 * sin_f64(t * 4.2 + hash_unit(em.seed, 101) * std::f64::consts::TAU);
        let dist = sqrt_f64(dist_sq_3(em.location, cam));
        let far_fade = 1.0 - smoothstep_f64(3600.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let base_alpha = cascade_alpha(profile, 0.86, 1.0);
        let rgb = cascade_color_rgb(profile, [2.95, 0.45, 0.14], true, 3.8);

        let core_alpha = (base_alpha * pulse * far_fade) as f32;
        if core_alpha > 0.005 {
            let core_size = cascade_half_size(
                profile,
                (10.0 + 3.0 * pulse) * pow_f64(scale, 0.55),
                4.0,
                40.0,
                scale,
                0.70,
            );
            push_ambient_quad(
                out,
                em.location,
                core_size,
                0.0,
                [rgb[0], rgb[1], rgb[2], core_alpha],
                AmbientQuadShape::Spark,
                AmbientBlend::Additive,
                (t * 2.0) as f32,
                cam,
            );
        }
        if max_quads >= 2 {
            let halo_alpha = (base_alpha * 0.40 * pulse * far_fade) as f32;
            if halo_alpha > 0.005 {
                let halo_size = cascade_half_size(
                    profile,
                    (22.0 + 6.0 * pulse) * pow_f64(scale, 0.55),
                    8.0,
                    64.0,
                    scale,
                    0.95,
                );
                push_ambient_quad(
                    out,
                    em.location,
                    halo_size,
                    0.0,
                    [rgb[0] * 0.85, rgb[1] * 0.90, rgb[2] * 0.70, halo_alpha],
                    AmbientQuadShape::HoloWisp,
                    AmbientBlend::Additive,
                    (t * 1.4) as f32,
                    cam,
                );
            }
        }
        return;
    }

    // `Part_Welcome` (cyan) and `Part_HyperionAccessScan` (orange/amber sweeping scan wisps).
    let period = cascade_period(profile, if is_access_scan { 2.2 } else { 3.0 }, 0.8, 8.0);
    let wisps = cascade_particle_count(profile, 5, 3, 8, period).min(max_quads);
    let base_alpha = cascade_alpha(profile, if is_access_scan { 0.48 } else { 0.42 }, 0.76);
    let default_rgb = if is_access_scan {
        [2.35_f32, 1.15, 0.25]
    } else {
        [0.35_f32, 1.75, 2.55]
    };
    let rgb = cascade_color_rgb(profile, default_rgb, true, 3.6);
    let t_base = t / period;

    for i in 0..wisps {
        let salt = (i as u32).wrapping_mul(59).wrapping_add(107);
        let phase_off = i as f64 / wisps as f64;
        let u = (t_base + phase_off).rem_euclid(1.0);
        let p_seed = em.seed.wrapping_add(salt);

        let (dx, dy, dz) = if is_access_scan {
            // Sweeping horizontal scan band oscillating back and forth across the doorway anchor.
            let sweep = sin_f64(u * std::f64::consts::TAU + hash_unit(p_seed, 108) * 1.2) * 32.0 * scale;
            let height = (u - 0.5) * 86.0 * scale;
            (sweep, cos_f64(u * std::f64::consts::TAU) * 8.0 * scale, height)
        } else {
            // Soft ascending cyan welcome holographic ring wisps.
            let ang = u * std::f64::consts::TAU + hash_unit(p_seed, 109) * std::f64::consts::TAU;
            let rad = (12.0 + 18.0 * (1.0 - 0.35 * u)) * scale;
            (cos_f64(ang) * rad, sin_f64(ang) * rad, (u - 0.35) * 90.0 * scale)
        };
        let pos = [
            (f64::from(em.location[0]) + dx) as f32,
            (f64::from(em.location[1]) + dy) as f32,
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(30.0, 95.0, dist);
        let far_fade = 1.0 - smoothstep_f64(3200.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.20, u) * (1.0 - smoothstep_f64(0.75, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (if is_access_scan { 14.0 } else { 16.0 } + 10.0 * (1.0 - u * 0.35))
                * pow_f64(scale, 0.55),
            6.0,
            84.0,
            scale,
            0.75 + 0.35 * u,
        );
        push_ambient_quad(
            out,
            pos,
            half_size,
            0.0,
            [rgb[0], rgb[1], rgb[2], alpha],
            AmbientQuadShape::HoloWisp,
            AmbientBlend::Additive,
            (t * 2.1 + phase_off * 6.0) as f32,
            cam,
        );
    }
}

/// Emits falling misty water sheets and rising base spray/mist puffs for placed waterfall and
/// water-splash emitters (`Part_WaterfallTall`, `Part_WaterfallBaseSplashesNoSmoke`,
/// `Part_Water_Jump_Splash`).
///
/// Zero per-frame heap allocations; all procedural sizing/motion/color tunings are **UNVERIFIED**
/// against the running game.
fn emit_waterfall_mist(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    if max_quads == 0 {
        return;
    }
    let scale = f64::from(em.scale);
    let tpl_lower = em.template.to_ascii_lowercase();
    let is_tall = tpl_lower.contains("waterfalltall");
    let t = f64::from(elapsed);
    let base_alpha = cascade_alpha(profile, if is_tall { 0.30 } else { 0.24 }, 0.52);
    let default_rgb = [0.68_f32, 0.84, 0.95];
    let rgb = cascade_color_rgb(profile, default_rgb, false, 0.96);

    let before = out.len();
    let sheet_target = if is_tall { 5usize } else { 3usize };
    let sheet_count = sheet_target.min(max_quads);
    let sheet_period = cascade_period(profile, if is_tall { 1.9 } else { 1.25 }, 0.6, 6.0);
    let t_sheet = t / sheet_period;

    for i in 0..sheet_count {
        let salt = (i as u32).wrapping_mul(113);
        let phase_off = (i as f64 / sheet_target as f64) + hash_unit(em.seed, salt + 1) * 0.14;
        let cycle = t_sheet + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x7F4A_7C15)).wrapping_add(salt);

        let lateral = (hash_unit(p_seed, 2) - 0.5) * (if is_tall { 90.0 } else { 48.0 }) * scale;
        let depth = (hash_unit(p_seed, 3) - 0.5) * 28.0 * scale;
        let (dz, vz, shape, stretch) = if is_tall {
            // Falling misty water sheet descending cleanly below the anchor.
            ((60.0 - 380.0 * u) * scale, -220.0 * scale, AmbientQuadShape::SnowGust, 2.2_f32)
        } else {
            // Rising & arcing splash spray droplets.
            let arc = (48.0 + hash_unit(p_seed, 4) * 32.0) * (u * (1.0 - u) * 4.0) * scale;
            (arc, 95.0 * (1.0 - 2.0 * u) * scale, AmbientQuadShape::Drip, 1.5_f32)
        };
        let pos = [
            (f64::from(em.location[0]) + lateral) as f32,
            (f64::from(em.location[1]) + depth) as f32,
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(55.0, 160.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4200.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.16, u) * (1.0 - smoothstep_f64(0.72, 1.0, u));
        let alpha = (base_alpha * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (if is_tall { 42.0 + 36.0 * u } else { 14.0 + 18.0 * u }) * pow_f64(scale, 0.55),
            6.0,
            140.0,
            scale,
            0.70 + 0.55 * u,
        );
        push_ambient_quad_subuv(
            out,
            pos,
            half_size,
            if is_tall { std::f32::consts::FRAC_PI_2 } else { 0.0 },
            [rgb[0].max(0.18), rgb[1].max(0.22), rgb[2].max(0.26), alpha],
            shape,
            AmbientBlend::Alpha,
            (t * 1.4 + phase_off * 6.0) as f32,
            [0.0, 0.0, vz as f32],
            stretch,
            0.0,
            cam,
        );
    }

    // Soft rising base mist puffs around the plunge pool / splash zone.
    let rem = max_quads.saturating_sub(out.len().saturating_sub(before));
    let puff_target = if is_tall { 4usize } else { 3usize };
    let puff_count = puff_target.min(rem);
    let mist_period = 3.2 + hash_unit(em.seed, 117) * 1.1;
    let t_mist = t / mist_period;
    for i in 0..puff_count {
        let salt = (i as u32).wrapping_mul(127);
        let phase_off = (i as f64 / puff_target as f64) + hash_unit(em.seed, salt + 1) * 0.16;
        let cycle = t_mist + phase_off;
        let u = cycle.rem_euclid(1.0);
        let epoch = cycle.floor() as i64 as u32;
        let p_seed = em.seed.wrapping_add(epoch.wrapping_mul(0x9E37_79B9)).wrapping_add(salt);

        let ang = hash_unit(p_seed, 2) * std::f64::consts::TAU;
        let rad = (12.0 + hash_unit(p_seed, 3) * (if is_tall { 65.0 } else { 42.0 }) * u) * scale;
        let base_z = if is_tall { -240.0 * scale } else { 8.0 * scale };
        let rise = u * (if is_tall { 115.0 } else { 62.0 }) * scale;
        let pos = [
            (f64::from(em.location[0]) + cos_f64(ang) * rad) as f32,
            (f64::from(em.location[1]) + sin_f64(ang) * rad) as f32,
            (f64::from(em.location[2]) + base_z + rise) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(60.0, 180.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4200.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let life_fade = smoothstep_f64(0.0, 0.22, u) * (1.0 - smoothstep_f64(0.60, 1.0, u));
        let alpha = (base_alpha * 0.72 * life_fade * near_fade * far_fade) as f32;
        if alpha <= 0.004 {
            continue;
        }
        let half_size = ((28.0 + 44.0 * u) * pow_f64(scale, 0.55)).clamp(12.0, 120.0) as f32;
        let roll = ((hash_unit(p_seed, 4) - 0.5) * std::f64::consts::TAU + u * 0.8) as f32;
        push_ambient_quad(
            out,
            pos,
            half_size,
            roll,
            [rgb[0].max(0.22), rgb[1].max(0.26), rgb[2].max(0.30), alpha],
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            (hash_unit(p_seed, 5) * 10.0 + u * 2.0) as f32,
            cam,
        );
    }
}

/// Emits slow elevated orbital flight silhouettes for distant circling Rakks
/// (`Part_Distant_Rakks_SubUVLess`).
///
/// Zero per-frame heap allocations; all procedural sizing/motion/color tunings are **UNVERIFIED**
/// against the running game.
fn emit_distant_rakks(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    if max_quads == 0 {
        return;
    }
    let scale = f64::from(em.scale);
    let t = f64::from(elapsed);
    let period = cascade_period(profile, 10.5, 4.0, 12.0);
    let birds = cascade_particle_count(profile, 6, 3, 10, period).min(max_quads);
    let base_alpha = cascade_alpha(profile, 0.68, 0.88);
    let default_rgb = [0.22_f32, 0.19, 0.18];
    let rgb = cascade_color_rgb(profile, default_rgb, false, 0.45);

    for i in 0..birds {
        let salt = (i as u32).wrapping_mul(131);
        let p_seed = em.seed.wrapping_add(salt);
        let orbit_radius = (180.0 + hash_unit(p_seed, 1) * 260.0) * scale;
        let omega = (std::f64::consts::TAU / period) * (0.78 + hash_unit(p_seed, 2) * 0.44);
        let angle = hash_unit(p_seed, 3) * std::f64::consts::TAU + t * omega;
        let alt_base = (85.0 + hash_unit(p_seed, 4) * 140.0) * scale;
        let bob = sin_f64(t * 1.15 + hash_unit(p_seed, 5) * std::f64::consts::TAU) * 22.0 * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(angle) * orbit_radius) as f32,
            (f64::from(em.location[1]) + sin_f64(angle) * orbit_radius) as f32,
            (f64::from(em.location[2]) + alt_base + bob) as f32,
        ];
        let vx = -sin_f64(angle) * orbit_radius * omega;
        let vy = cos_f64(angle) * orbit_radius * omega;
        let vz = cos_f64(t * 1.15 + hash_unit(p_seed, 5) * std::f64::consts::TAU) * 22.0 * scale * 1.15;

        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(140.0, 320.0, dist);
        let far_fade = 1.0 - smoothstep_f64(4800.0, SKYLINE_EMITTER_MAX_DIST, dist);
        let alpha = (base_alpha * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let flap = 0.85 + 0.15 * sin_f64(t * 4.8 + hash_unit(p_seed, 6) * std::f64::consts::TAU);
        let half_size = cascade_half_size(
            profile,
            (18.0 + hash_unit(p_seed, 7) * 10.0) * flap * pow_f64(scale, 0.55),
            10.0,
            56.0,
            scale,
            0.75,
        );
        let roll = (0.18 * sin_f64(angle)) as f32;
        push_ambient_quad_subuv(
            out,
            pos,
            half_size,
            roll,
            [rgb[0].max(0.12), rgb[1].max(0.12), rgb[2].max(0.12), alpha],
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            (t * 0.9 + hash_unit(p_seed, 8) * 6.0) as f32,
            [vx as f32, vy as f32, vz as f32],
            2.35,
            0.0,
            cam,
        );
    }
}

/// Emits soft drifting firefly glowbugs (`Part_InsectsGlowBugs`, warm additive glow) or subtle
/// dusty flying insects (`Part_Insects01_Flying`, soft alpha motes).
///
/// Zero per-frame heap allocations; all procedural sizing/motion/color tunings are **UNVERIFIED**
/// against the running game.
#[allow(clippy::too_many_arguments)]
fn emit_ambient_insects(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    additive_out: &mut Vec<AmbientQuad>,
    alpha_out: &mut Vec<AmbientQuad>,
) {
    if max_quads == 0 {
        return;
    }
    let scale = f64::from(em.scale);
    let t = f64::from(elapsed);
    let is_glowbugs = em.template.to_ascii_lowercase().contains("glowbug");
    let count = cascade_particle_count(profile, if is_glowbugs { 8 } else { 6 }, 3, 12, 4.0)
        .min(max_quads);
    let base_alpha = cascade_alpha(profile, if is_glowbugs { 0.72 } else { 0.38 }, 0.90);
    let default_rgb = if is_glowbugs {
        [1.45_f32, 1.95, 0.45]
    } else {
        [0.34_f32, 0.29, 0.22]
    };
    let rgb = cascade_color_rgb(profile, default_rgb, is_glowbugs, if is_glowbugs { 3.2 } else { 0.65 });

    for i in 0..count {
        let salt = (i as u32).wrapping_mul(137);
        let p_seed = em.seed.wrapping_add(salt);
        let base_ang = hash_unit(p_seed, 1) * std::f64::consts::TAU;
        let rad = (18.0 + hash_unit(p_seed, 2) * 78.0) * scale;
        let freq = 0.65 + hash_unit(p_seed, 3) * 0.95;
        let ph = hash_unit(p_seed, 4) * std::f64::consts::TAU;

        let dx = cos_f64(base_ang + t * freq * 0.35) * rad + sin_f64(t * freq * 1.4 + ph) * 14.0;
        let dy = sin_f64(base_ang + t * freq * 0.35) * rad + cos_f64(t * freq * 1.2 + ph) * 14.0;
        let dz = (hash_unit(p_seed, 5) - 0.3) * 60.0 * scale + sin_f64(t * freq * 1.7 + ph) * 16.0;
        let pos = [
            (f64::from(em.location[0]) + dx) as f32,
            (f64::from(em.location[1]) + dy) as f32,
            (f64::from(em.location[2]) + dz) as f32,
        ];
        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(45.0, 130.0, dist);
        let far_fade = 1.0 - smoothstep_f64(2100.0, LOCAL_EMITTER_MAX_DIST, dist);
        let blink = if is_glowbugs {
            0.35 + 0.65 * (0.5 + 0.5 * sin_f64(t * (1.8 + hash_unit(p_seed, 6) * 2.2) + ph))
        } else {
            0.78 + 0.22 * sin_f64(t * 2.4 + ph)
        };
        let alpha = (base_alpha * blink * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (if is_glowbugs { 3.2 } else { 2.4 } + hash_unit(p_seed, 7) * 1.8) * pow_f64(scale, 0.35),
            1.8,
            10.0,
            scale,
            0.75,
        );
        if is_glowbugs {
            push_ambient_quad(
                additive_out,
                pos,
                half_size,
                0.0,
                [rgb[0], rgb[1], rgb[2], alpha],
                AmbientQuadShape::DustMote,
                AmbientBlend::Additive,
                (t * 1.5 + ph) as f32,
                cam,
            );
        } else {
            push_ambient_quad(
                alpha_out,
                pos,
                half_size,
                (t * 3.0 + ph) as f32,
                [rgb[0].max(0.14), rgb[1].max(0.12), rgb[2].max(0.10), alpha],
                AmbientQuadShape::Snowflake,
                AmbientBlend::Alpha,
                (t * 2.0 + ph) as f32,
                cam,
            );
        }
    }
}

/// Emits gentle wind-swirling orbiting paper/debris eddies for `Blowing_Trash_Orbit_Part`.
///
/// Zero per-frame heap allocations; all procedural sizing/motion/color tunings are **UNVERIFIED**
/// against the running game.
fn emit_blowing_trash(
    em: &AmbientEmitter,
    profile: Option<&CookedCascadeProfile>,
    cam: [f64; 3],
    elapsed: f32,
    max_quads: usize,
    out: &mut Vec<AmbientQuad>,
) {
    if max_quads == 0 {
        return;
    }
    let scale = f64::from(em.scale);
    let t = f64::from(elapsed);
    let period = cascade_period(profile, 5.4, 2.0, 12.0);
    let pieces = cascade_particle_count(profile, 6, 3, 10, period).min(max_quads);
    let base_alpha = cascade_alpha(profile, 0.56, 0.80);
    let default_rgb = [0.58_f32, 0.50, 0.38];
    let rgb = cascade_color_rgb(profile, default_rgb, false, 0.85);

    for i in 0..pieces {
        let salt = (i as u32).wrapping_mul(139);
        let p_seed = em.seed.wrapping_add(salt);
        let orbit_radius = (34.0 + hash_unit(p_seed, 1) * 76.0) * scale;
        let omega = (std::f64::consts::TAU / period) * (0.75 + hash_unit(p_seed, 2) * 0.50);
        let ang = hash_unit(p_seed, 3) * std::f64::consts::TAU + t * omega;
        let bob = 18.0 * scale + sin_f64(t * 2.1 + hash_unit(p_seed, 4) * std::f64::consts::TAU) * 28.0 * scale;

        let pos = [
            (f64::from(em.location[0]) + cos_f64(ang) * orbit_radius) as f32,
            (f64::from(em.location[1]) + sin_f64(ang) * orbit_radius) as f32,
            (f64::from(em.location[2]) + bob) as f32,
        ];
        let vx = -sin_f64(ang) * orbit_radius * omega;
        let vy = cos_f64(ang) * orbit_radius * omega;
        let vz = cos_f64(t * 2.1 + hash_unit(p_seed, 4) * std::f64::consts::TAU) * 28.0 * scale * 2.1;

        let dist = sqrt_f64(dist_sq_3(pos, cam));
        let near_fade = smoothstep_f64(50.0, 140.0, dist);
        let far_fade = 1.0 - smoothstep_f64(2100.0, LOCAL_EMITTER_MAX_DIST, dist);
        let alpha = (base_alpha * near_fade * far_fade) as f32;
        if alpha <= 0.005 {
            continue;
        }
        let half_size = cascade_half_size(
            profile,
            (6.0 + hash_unit(p_seed, 5) * 6.0) * pow_f64(scale, 0.5),
            4.0,
            24.0,
            scale,
            0.75,
        );
        let roll = (hash_unit(p_seed, 6) * std::f64::consts::TAU + t * (1.8 + hash_unit(p_seed, 7) * 2.4)) as f32;
        push_ambient_quad_subuv(
            out,
            pos,
            half_size,
            roll,
            [rgb[0].max(0.16), rgb[1].max(0.14), rgb[2].max(0.12), alpha],
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            (t * 1.2 + hash_unit(p_seed, 8) * 6.0) as f32,
            [vx as f32, vy as f32, vz as f32],
            1.45,
            0.0,
            cam,
        );
    }
}

// ---------------------------------------------------------------------------
// Wave 21 #2 — Per-Map Atmospheric Signature Effects (UNVERIFIED host curves)
// ---------------------------------------------------------------------------

/// Canonical Sanctuary hub neon & hologram sign locations driven by
/// [`SanctuarySignFlickerProfile`] (**UNVERIFIED** host atmosphere calibration).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SanctuarySignKind {
    /// Moxxi's Bar warm neon-magenta sign & marquee hum.
    Moxxis,
    /// Dr. Zed's Clinic red-amber neon cross & flickering tube.
    Zeds,
    /// Marcus Munitions bright amber-gold gun-shop neon & holographic emblem.
    MarcusMunitions,
    /// Scooter's Catch-A-Ride cyan-orange garage neon & hologram projector shimmer.
    ScootersCatchARide,
    /// Crazy Earl's Black Market door slit moody violet-amber tube flicker.
    CrazyEarlsSlit,
}

/// Deterministic Sanctuary neon hum/buzz & occasional warm tube flicker profile
/// (**UNVERIFIED** host visual approximation; finite-guarded & bounded).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SanctuarySignFlickerProfile {
    pub kind: SanctuarySignKind,
    /// Base linear HDR RGB tint for the sign tube/hologram.
    pub base_rgb: [f32; 3],
    /// Nominal emissive intensity multiplier in `[0.20, 4.00]`.
    pub base_intensity: f32,
    /// Subtle electrical hum modulation frequency (Hz) in `[0.50, 12.0]`.
    pub hum_hz: f32,
    /// Subtle electrical hum modulation amplitude in `[0.0, 0.20]`.
    pub hum_amplitude: f32,
    /// Cycle period (seconds) between occasional warm neon tube flicker dips (`>= 1.5 s`).
    pub flicker_period_sec: f32,
    /// Fractional dip depth during a flicker event in `[0.0, 0.70]`.
    pub flicker_dip_depth: f32,
    /// Strict minimum intensity floor in `[0.15, 0.90]` so signs never extinguish pitch-black.
    pub min_intensity_floor: f32,
    /// Deterministic per-sign phase offset (seconds) so Sanctuary signs never flicker in lockstep.
    pub phase_offset_sec: f32,
    /// Optional hologram scanline shimmer frequency (Hz; `0.0` for pure neon tubes).
    pub hologram_scanline_hz: f32,
}

/// Evaluated Sanctuary neon/hologram sign flicker sample for one frame (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SanctuarySignFlickerSample {
    pub kind: SanctuarySignKind,
    /// Bounded intensity scale in `[profile.min_intensity_floor, 1.0 + profile.hum_amplitude]`.
    pub intensity_scale: f32,
    /// Final finite, non-negative linear HDR RGB emissive color for the sign.
    pub emissive_rgb: [f32; 3],
    /// `true` while the sign is inside its brief occasional warm tube flicker dip window.
    pub is_flickering: bool,
    /// Normalized electrical hum phase in `[0.0, 1.0]`.
    pub hum_phase_01: f32,
}

impl SanctuarySignFlickerProfile {
    /// Returns the canonical clean-room flicker profile for a Sanctuary neon/hologram sign
    /// (**UNVERIFIED** host calibration).
    pub fn for_sign(kind: SanctuarySignKind) -> Self {
        match kind {
            SanctuarySignKind::Moxxis => Self {
                kind,
                base_rgb: [1.45, 0.24, 0.78],
                base_intensity: 1.35,
                hum_hz: 2.4,
                hum_amplitude: 0.06,
                flicker_period_sec: 7.5,
                flicker_dip_depth: 0.28,
                min_intensity_floor: 0.35,
                phase_offset_sec: 0.35,
                hologram_scanline_hz: 0.8,
            },
            SanctuarySignKind::Zeds => Self {
                kind,
                base_rgb: [1.50, 0.22, 0.16],
                base_intensity: 1.25,
                hum_hz: 3.1,
                hum_amplitude: 0.08,
                flicker_period_sec: 5.2,
                flicker_dip_depth: 0.44,
                min_intensity_floor: 0.25,
                phase_offset_sec: 1.70,
                hologram_scanline_hz: 0.0,
            },
            SanctuarySignKind::MarcusMunitions => Self {
                kind,
                base_rgb: [1.55, 0.96, 0.22],
                base_intensity: 1.40,
                hum_hz: 2.1,
                hum_amplitude: 0.05,
                flicker_period_sec: 8.6,
                flicker_dip_depth: 0.24,
                min_intensity_floor: 0.40,
                phase_offset_sec: 3.15,
                hologram_scanline_hz: 1.2,
            },
            SanctuarySignKind::ScootersCatchARide => Self {
                kind,
                base_rgb: [0.32, 1.18, 1.48],
                base_intensity: 1.30,
                hum_hz: 3.6,
                hum_amplitude: 0.09,
                flicker_period_sec: 6.1,
                flicker_dip_depth: 0.36,
                min_intensity_floor: 0.28,
                phase_offset_sec: 4.40,
                hologram_scanline_hz: 2.5,
            },
            SanctuarySignKind::CrazyEarlsSlit => Self {
                kind,
                base_rgb: [1.05, 0.42, 1.35],
                base_intensity: 1.10,
                hum_hz: 4.0,
                hum_amplitude: 0.11,
                flicker_period_sec: 4.6,
                flicker_dip_depth: 0.52,
                min_intensity_floor: 0.22,
                phase_offset_sec: 2.55,
                hologram_scanline_hz: 0.0,
            },
        }
    }

    /// Returns all 5 canonical Sanctuary sign flicker profiles in deterministic order.
    pub fn all_sanctuary_signs() -> [Self; 5] {
        [
            Self::for_sign(SanctuarySignKind::Moxxis),
            Self::for_sign(SanctuarySignKind::Zeds),
            Self::for_sign(SanctuarySignKind::MarcusMunitions),
            Self::for_sign(SanctuarySignKind::ScootersCatchARide),
            Self::for_sign(SanctuarySignKind::CrazyEarlsSlit),
        ]
    }

    /// Returns a strictly finite, bounded copy of this profile (replacing any NaN/Inf fields with
    /// safe canonical defaults for `self.kind`).
    pub fn sanitized(self) -> Self {
        let def = Self::for_sign(self.kind);
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let base_rgb = [
            finite_or(self.base_rgb[0], def.base_rgb[0]).clamp(0.0, 4.0),
            finite_or(self.base_rgb[1], def.base_rgb[1]).clamp(0.0, 4.0),
            finite_or(self.base_rgb[2], def.base_rgb[2]).clamp(0.0, 4.0),
        ];
        Self {
            kind: self.kind,
            base_rgb,
            base_intensity: finite_or(self.base_intensity, def.base_intensity).clamp(0.20, 4.0),
            hum_hz: finite_or(self.hum_hz, def.hum_hz).clamp(0.50, 12.0),
            hum_amplitude: finite_or(self.hum_amplitude, def.hum_amplitude).clamp(0.0, 0.20),
            flicker_period_sec: finite_or(self.flicker_period_sec, def.flicker_period_sec)
                .clamp(1.5, 30.0),
            flicker_dip_depth: finite_or(self.flicker_dip_depth, def.flicker_dip_depth)
                .clamp(0.0, 0.70),
            min_intensity_floor: finite_or(self.min_intensity_floor, def.min_intensity_floor)
                .clamp(0.15, 0.90),
            phase_offset_sec: finite_or(self.phase_offset_sec, def.phase_offset_sec)
                .clamp(-1000.0, 1000.0),
            hologram_scanline_hz: finite_or(self.hologram_scanline_hz, def.hologram_scanline_hz)
                .clamp(0.0, 16.0),
        }
    }

    /// Deterministically evaluates neon hum/buzz & occasional warm tube flicker at `elapsed_sec`
    /// (**UNVERIFIED** host curve; non-finite or negative `elapsed_sec` clamps cleanly to `0.0`).
    pub fn evaluate(&self, elapsed_sec: f32) -> SanctuarySignFlickerSample {
        let p = self.sanitized();
        let t = if elapsed_sec.is_finite() && elapsed_sec > 0.0 { f64::from(elapsed_sec) } else { 0.0 };
        let shifted_t = (t + f64::from(p.phase_offset_sec)).max(0.0);

        // Subtle electrical hum + optional hologram scanline shimmer.
        let hum_wave = sin_f64(shifted_t * std::f64::consts::TAU * f64::from(p.hum_hz));
        let hum_phase_01 = ((0.5 + 0.5 * hum_wave) as f32).clamp(0.0, 1.0);
        let holo_wave = if p.hologram_scanline_hz > 0.0 {
            0.35 * sin_f64(shifted_t * std::f64::consts::TAU * f64::from(p.hologram_scanline_hz))
        } else { 0.0 };
        let hum_delta = (hum_wave * 0.75 + holo_wave * 0.25) * f64::from(p.hum_amplitude);

        // Occasional brief warm neon tube double-dip within each `flicker_period_sec` cycle.
        let period = f64::from(p.flicker_period_sec);
        let cycle_u = (shifted_t / period).rem_euclid(1.0);
        // Flicker window occupies [0.84..0.96] of each cycle (~12% duty cycle) with a double-dip pulse.
        let (dip, is_flickering) = if (0.84..0.96).contains(&cycle_u) {
            let local_u = (cycle_u - 0.84) / 0.12;
            let pulse = sin_f64(local_u * std::f64::consts::PI * 2.0).abs();
            let envelope = sin_f64(local_u * std::f64::consts::PI).max(0.0);
            let dip_amt = f64::from(p.flicker_dip_depth) * pulse * envelope;
            (dip_amt, dip_amt > 0.04)
        } else { (0.0, false) };

        let max_scale = 1.0 + p.hum_amplitude;
        let raw_scale = (1.0 + hum_delta - dip) as f32;
        let intensity_scale = if raw_scale.is_finite() { raw_scale.clamp(p.min_intensity_floor, max_scale) } else { 1.0 };
        let gain = p.base_intensity * intensity_scale;
        let emissive_rgb = [
            (p.base_rgb[0] * gain).clamp(0.0, 16.0),
            (p.base_rgb[1] * gain).clamp(0.0, 16.0),
            (p.base_rgb[2] * gain).clamp(0.0, 16.0),
        ];

        SanctuarySignFlickerSample {
            kind: p.kind,
            intensity_scale,
            emissive_rgb,
            is_flickering,
            hum_phase_01,
        }
    }
}

/// Coastal Southern Shelf / Liar's Berg plume category for [`CoastalEmberSmokeProfile`]
/// (**UNVERIFIED** host atmosphere calibration).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CoastalPlumeKind {
    /// Upward drifting glowing ash & sparks rising off Captain Flynt's burning ship.
    FlyntsShipEmbers,
    /// Gentle warm-grey chimney smoke wisps rising over Liar's Berg rooftops.
    LiarsBergChimneySmoke,
}

/// Profile for Southern Shelf burning-ship embers & Liar's Berg chimney smoke wisps, respecting
/// `shelter_01` indoor attenuation (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoastalEmberSmokeProfile {
    pub kind: CoastalPlumeKind,
    /// Vertical rise speed (uu/s, strictly positive).
    pub upward_speed_uu_per_sec: f32,
    /// Crosswind horizontal drift velocity `[vx, vy]` (uu/s).
    pub horizontal_drift_xy_uu_per_sec: [f32; 2],
    /// Base linear RGB tint (non-black floor `>= 0.14` enforced for smoke wisps).
    pub base_rgb: [f32; 3],
    /// Base opacity in `[0.05, 0.85]`.
    pub base_alpha: f32,
    /// Hard upper cap on active particles for this plume (`<= 24`).
    pub max_particle_count: usize,
    /// Horizontal plume spread radius (uu).
    pub plume_radius_uu: f32,
    /// Vertical plume rise span (uu).
    pub plume_height_uu: f32,
    /// Weight in `[0.0, 1.0]` controlling how strongly `shelter_01` attenuates this plume indoors.
    pub shelter_attenuation_weight: f32,
}

/// Evaluated Southern Shelf ember/chimney-smoke sample for one frame (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CoastalEmberSmokeSample {
    pub kind: CoastalPlumeKind,
    /// Effective outdoor exposure after `shelter_01` attenuation in `[0.0, 1.0]`.
    pub effective_exposure_01: f32,
    /// Active particle count scaled by `effective_exposure_01` (`<= max_particle_count`).
    pub active_count: usize,
    /// Modulated upward rise speed (uu/s).
    pub rise_speed_uu_per_sec: f32,
    /// Modulated horizontal wind drift velocity `[vx, vy]` (uu/s).
    pub drift_xy_uu_per_sec: [f32; 2],
    /// Finite linear RGB tint honoring non-black smoke floor.
    pub tint_rgb: [f32; 3],
    /// Attenuated opacity in `[0.0, 0.85]`.
    pub alpha: f32,
    /// Glowing spark flicker pulse in `[0.0, 1.0]` (`0.0` for chimney smoke).
    pub ember_spark_pulse_01: f32,
}

impl CoastalEmberSmokeProfile {
    /// Preset for upward drifting ash & glowing sparks near Captain Flynt's burning ship in
    /// `SouthernShelf_P` (**UNVERIFIED** host calibration).
    pub fn flynts_burning_ship() -> Self {
        Self {
            kind: CoastalPlumeKind::FlyntsShipEmbers,
            upward_speed_uu_per_sec: 125.0,
            horizontal_drift_xy_uu_per_sec: [88.0, -46.0],
            base_rgb: [1.65, 0.58, 0.14],
            base_alpha: 0.72,
            max_particle_count: 20,
            plume_radius_uu: 160.0,
            plume_height_uu: 460.0,
            shelter_attenuation_weight: 1.0,
        }
    }

    /// Preset for gentle chimney smoke wisps over Liar's Berg in `SouthernShelf_P`
    /// (**UNVERIFIED** host calibration).
    pub fn liars_berg_chimney() -> Self {
        Self {
            kind: CoastalPlumeKind::LiarsBergChimneySmoke,
            upward_speed_uu_per_sec: 48.0,
            horizontal_drift_xy_uu_per_sec: [54.0, -28.0],
            base_rgb: [0.46, 0.49, 0.54],
            base_alpha: 0.34,
            max_particle_count: 14,
            plume_radius_uu: 92.0,
            plume_height_uu: 320.0,
            shelter_attenuation_weight: 1.0,
        }
    }

    /// Returns a finite, bounded copy of this profile.
    pub fn sanitized(self) -> Self {
        let def = match self.kind {
            CoastalPlumeKind::FlyntsShipEmbers => Self::flynts_burning_ship(),
            CoastalPlumeKind::LiarsBergChimneySmoke => Self::liars_berg_chimney(),
        };
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let min_rgb = match self.kind {
            CoastalPlumeKind::FlyntsShipEmbers => 0.0,
            CoastalPlumeKind::LiarsBergChimneySmoke => 0.14,
        };
        Self {
            kind: self.kind,
            upward_speed_uu_per_sec: finite_or(
                self.upward_speed_uu_per_sec,
                def.upward_speed_uu_per_sec,
            )
            .clamp(5.0, 450.0),
            horizontal_drift_xy_uu_per_sec: [
                finite_or(
                    self.horizontal_drift_xy_uu_per_sec[0],
                    def.horizontal_drift_xy_uu_per_sec[0],
                )
                .clamp(-600.0, 600.0),
                finite_or(
                    self.horizontal_drift_xy_uu_per_sec[1],
                    def.horizontal_drift_xy_uu_per_sec[1],
                )
                .clamp(-600.0, 600.0),
            ],
            base_rgb: [
                finite_or(self.base_rgb[0], def.base_rgb[0]).clamp(min_rgb, 4.0),
                finite_or(self.base_rgb[1], def.base_rgb[1]).clamp(min_rgb, 4.0),
                finite_or(self.base_rgb[2], def.base_rgb[2]).clamp(min_rgb, 4.0),
            ],
            base_alpha: finite_or(self.base_alpha, def.base_alpha).clamp(0.05, 0.85),
            max_particle_count: self.max_particle_count.clamp(1, 24),
            plume_radius_uu: finite_or(self.plume_radius_uu, def.plume_radius_uu)
                .clamp(12.0, 600.0),
            plume_height_uu: finite_or(self.plume_height_uu, def.plume_height_uu)
                .clamp(40.0, 1200.0),
            shelter_attenuation_weight: finite_or(
                self.shelter_attenuation_weight,
                def.shelter_attenuation_weight,
            )
            .clamp(0.0, 1.0),
        }
    }

    /// Deterministically evaluates coastal embers or chimney smoke at `elapsed_sec` and
    /// `shelter_01` (`0.0` = outdoors, `1.0` = indoors; **UNVERIFIED** host curve).
    pub fn evaluate(&self, elapsed_sec: f32, shelter_01: f32) -> CoastalEmberSmokeSample {
        let p = self.sanitized();
        let t = if elapsed_sec.is_finite() && elapsed_sec > 0.0 { f64::from(elapsed_sec) } else { 0.0 };
        let shelter = if shelter_01.is_finite() { shelter_01.clamp(0.0, 1.0) } else { 0.0 };
        let effective_exposure_01 = (1.0 - shelter * p.shelter_attenuation_weight).clamp(0.0, 1.0);

        let gust = 0.5 + 0.5 * sin_f64(t * 0.72 + 0.45 * cos_f64(t * 0.29));
        let wind_scale = (0.78 + 0.44 * gust) as f32;
        let rise_mod = (0.90 + 0.20 * (0.5 + 0.5 * sin_f64(t * 1.15))) as f32;

        let ember_spark_pulse_01 = match p.kind {
            CoastalPlumeKind::FlyntsShipEmbers => {
                let raw = 0.5 + 0.5 * sin_f64(t * 3.8 + 0.7 * sin_f64(t * 1.3));
                (raw as f32).clamp(0.0, 1.0) * effective_exposure_01
            }
            CoastalPlumeKind::LiarsBergChimneySmoke => 0.0,
        };

        let active_count = if effective_exposure_01 <= 0.01 { 0 } else {
            ((p.max_particle_count as f32) * effective_exposure_01)
                .round()
                .clamp(1.0, p.max_particle_count as f32) as usize
        };
        let alpha = (p.base_alpha * effective_exposure_01).clamp(0.0, 0.85);
        let spark_boost = 1.0 + 0.25 * ember_spark_pulse_01;
        let tint_rgb = [
            (p.base_rgb[0] * spark_boost).clamp(0.0, 6.0),
            (p.base_rgb[1] * spark_boost).clamp(0.0, 6.0),
            (p.base_rgb[2] * spark_boost).clamp(0.0, 6.0),
        ];

        CoastalEmberSmokeSample {
            kind: p.kind,
            effective_exposure_01,
            active_count,
            rise_speed_uu_per_sec: p.upward_speed_uu_per_sec * rise_mod,
            drift_xy_uu_per_sec: [
                p.horizontal_drift_xy_uu_per_sec[0] * wind_scale * effective_exposure_01,
                p.horizontal_drift_xy_uu_per_sec[1] * wind_scale * effective_exposure_01,
            ],
            tint_rgb,
            alpha,
            ember_spark_pulse_01,
        }
    }
}

/// Three Horns (`Ice_P`) ground-level crosswind snow-drift sheet profile with directional
/// speed/angle modulation smoothly suppressed indoors via `shelter_01` (**UNVERIFIED** host curve).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindDriftSnowProfile {
    /// Base horizontal ground-level snow drift speed (uu/s).
    pub base_speed_uu_per_sec: f32,
    /// Additional crosswind gust speed bonus (uu/s).
    pub gust_speed_bonus_uu_per_sec: f32,
    /// Crosswind gust modulation frequency (Hz).
    pub gust_hz: f32,
    /// Dominant crosswind bearing angle (radians, UE3 `+X` = 0, CCW around `+Z`).
    pub base_angle_rad: f32,
    /// Maximum smooth directional sway angle around `base_angle_rad` (radians).
    pub angle_sway_rad: f32,
    /// Directional crosswind sway frequency (Hz).
    pub sway_hz: f32,
    /// Base ground-sheet opacity capped `<= 0.32` so sheets never white-out visibility.
    pub base_sheet_opacity: f32,
    /// Ground-hugging sheet altitude band above snow floor (uu).
    pub sheet_height_uu: f32,
    /// Glacial ice-white linear RGB tint.
    pub tint_rgb: [f32; 3],
}

/// Evaluated ground-level wind-drift snow sheet sample for one frame (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WindDriftSnowSample {
    /// Effective outdoor exposure `(1.0 - shelter_01)` in `[0.0, 1.0]`.
    pub effective_exposure_01: f32,
    /// Modulated ground-level drift speed (uu/s; `0.0` when fully sheltered indoors).
    pub drift_speed_uu_per_sec: f32,
    /// Modulated crosswind bearing angle (radians).
    pub drift_angle_rad: f32,
    /// Resolved horizontal drift velocity vector `[vx, vy]` (uu/s).
    pub drift_velocity_xy_uu_per_sec: [f32; 2],
    /// Smoothly attenuated sheet opacity in `[0.0, 0.32]` (`0.0` indoors).
    pub sheet_opacity: f32,
    /// Current gust factor in `[0.0, 1.0]`.
    pub gust_factor_01: f32,
    /// Ground-level sheet altitude band (uu).
    pub sheet_height_uu: f32,
    /// Linear RGB snow-sheet tint.
    pub tint_rgb: [f32; 3],
}

impl WindDriftSnowProfile {
    /// Default Three Horns Divide / Valley (`Ice_P`) ground-level crosswind snow-drift sheet
    /// profile (**UNVERIFIED** host calibration).
    pub fn three_horns_divide() -> Self {
        Self {
            base_speed_uu_per_sec: 210.0,
            gust_speed_bonus_uu_per_sec: 145.0,
            gust_hz: 0.22,
            base_angle_rad: -0.48,
            angle_sway_rad: 0.24,
            sway_hz: 0.11,
            base_sheet_opacity: 0.22,
            sheet_height_uu: 42.0,
            tint_rgb: COOKED_GLACIAL_SNOW_FLAKE_RGB,
        }
    }

    /// Selects a ground-level wind-drift snow sheet profile for arctic maps (`Ice_P`, `Glacial_P`,
    /// `SouthernShelf_P`, `TundraExpress_P`), returning `None` for non-arctic maps such as
    /// `Sanctuary_P` (**UNVERIFIED** host biome mapping).
    pub fn for_map(map_name: &str) -> Option<Self> {
        if AmbientWeatherPreset::for_map(map_name) != AmbientWeatherPreset::ArcticBlizzard {
            return None;
        }
        let stem = normalize_map_stem(map_name);
        let mut p = Self::three_horns_divide();
        if stem == "glacial_p" || stem.starts_with("glacial_") {
            p.base_speed_uu_per_sec = 250.0;
            p.gust_speed_bonus_uu_per_sec = 180.0;
            p.base_sheet_opacity = 0.26;
        } else if stem == "southernshelf_p" || stem.starts_with("southernshelf_") {
            p.base_speed_uu_per_sec = 195.0;
            p.gust_speed_bonus_uu_per_sec = 120.0;
            p.base_sheet_opacity = 0.19;
        }
        Some(p)
    }

    /// Returns a strictly finite, bounded copy of this profile.
    pub fn sanitized(self) -> Self {
        let def = Self::three_horns_divide();
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        Self {
            base_speed_uu_per_sec: finite_or(self.base_speed_uu_per_sec, def.base_speed_uu_per_sec)
                .clamp(10.0, 800.0),
            gust_speed_bonus_uu_per_sec: finite_or(
                self.gust_speed_bonus_uu_per_sec,
                def.gust_speed_bonus_uu_per_sec,
            )
            .clamp(0.0, 500.0),
            gust_hz: finite_or(self.gust_hz, def.gust_hz).clamp(0.02, 2.0),
            base_angle_rad: finite_or(self.base_angle_rad, def.base_angle_rad)
                .clamp(-std::f32::consts::TAU, std::f32::consts::TAU),
            angle_sway_rad: finite_or(self.angle_sway_rad, def.angle_sway_rad)
                .clamp(0.0, std::f32::consts::FRAC_PI_2),
            sway_hz: finite_or(self.sway_hz, def.sway_hz).clamp(0.01, 1.5),
            base_sheet_opacity: finite_or(self.base_sheet_opacity, def.base_sheet_opacity)
                .clamp(0.0, 0.32),
            sheet_height_uu: finite_or(self.sheet_height_uu, def.sheet_height_uu)
                .clamp(8.0, 160.0),
            tint_rgb: [
                finite_or(self.tint_rgb[0], def.tint_rgb[0]).clamp(0.15, 1.2),
                finite_or(self.tint_rgb[1], def.tint_rgb[1]).clamp(0.15, 1.2),
                finite_or(self.tint_rgb[2], def.tint_rgb[2]).clamp(0.15, 1.2),
            ],
        }
    }

    /// Deterministically evaluates ground-level crosswind snow-drift velocity, angle, and indoor
    /// shelter suppression at `elapsed_sec` and `shelter_01` (**UNVERIFIED** host curve).
    pub fn evaluate(&self, elapsed_sec: f32, shelter_01: f32) -> WindDriftSnowSample {
        let p = self.sanitized();
        let t = if elapsed_sec.is_finite() && elapsed_sec > 0.0 { f64::from(elapsed_sec) } else { 0.0 };
        let shelter = if shelter_01.is_finite() { shelter_01.clamp(0.0, 1.0) } else { 0.0 };
        let effective_exposure_01 = (1.0 - shelter).clamp(0.0, 1.0);
        // Smooth quadratic fade-out indoors so doorway entry suppresses drift sheets cleanly.
        let smooth_exposure = effective_exposure_01 * effective_exposure_01;

        let gust_arg = t * std::f64::consts::TAU * f64::from(p.gust_hz) + 0.4 * sin_f64(t * 0.37);
        let gust_factor_01 = ((0.5 + 0.5 * sin_f64(gust_arg)) as f32).clamp(0.0, 1.0);

        let sway = sin_f64(t * std::f64::consts::TAU * f64::from(p.sway_hz));
        let drift_angle_rad = (f64::from(p.base_angle_rad) + sway * f64::from(p.angle_sway_rad)) as f32;

        let raw_speed = p.base_speed_uu_per_sec + p.gust_speed_bonus_uu_per_sec * gust_factor_01;
        let drift_speed_uu_per_sec = if effective_exposure_01 <= 1e-4 { 0.0 } else { raw_speed * effective_exposure_01 };
        let vx = (f64::from(drift_speed_uu_per_sec) * cos_f64(f64::from(drift_angle_rad))) as f32;
        let vy = (f64::from(drift_speed_uu_per_sec) * sin_f64(f64::from(drift_angle_rad))) as f32;
        let sheet_opacity = if effective_exposure_01 <= 1e-4 { 0.0 } else {
            (p.base_sheet_opacity * (0.72 + 0.28 * gust_factor_01) * smooth_exposure)
                .clamp(0.0, 0.32)
        };

        WindDriftSnowSample {
            effective_exposure_01,
            drift_speed_uu_per_sec,
            drift_angle_rad,
            drift_velocity_xy_uu_per_sec: [vx, vy],
            sheet_opacity,
            gust_factor_01,
            sheet_height_uu: p.sheet_height_uu,
            tint_rgb: p.tint_rgb,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use ow_assets::scene::{Scene, SceneAssets};
    use ow_core::{DetMap, PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;

    fn synthetic_emitter(name: &str, template: &str, loc: [f32; 3], kind: AmbientEmitterKind) -> AmbientEmitter {
        AmbientEmitter {
            level: "TestLevel".into(),
            path: format!("TheWorld.PersistentLevel.{name}"),
            template: template.into(),
            kind,
            location: loc,
            rotation: Rotator::default(),
            scale: 1.0,
            seed: fnv1a_32(&[b"TestLevel", name.as_bytes(), template.as_bytes()]),
        }
    }

    #[test]
    fn classifies_real_sanctuary_emitter_templates_and_rejects_explosions_and_gore() {
        assert_eq!(
            classify_emitter_template("FX_ENV_Smoke.Particles.Sanctuary.Part_SewerSteam"),
            Some(AmbientEmitterKind::SteamVent)
        );
        assert_eq!(
            classify_emitter_template("FX_MysteryMeat.Particles.Props.Part_HeaterSteam"),
            Some(AmbientEmitterKind::SteamVent)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Smoke.Particles.Part_VentSteam_Large"),
            Some(AmbientEmitterKind::SteamVent)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Smoke.Particles.Part_SmokeStack"),
            Some(AmbientEmitterKind::ChimneySmoke)
        );
        assert_eq!(
            classify_emitter_template("fx_env_sparks.Particles.Part_SparkShowerGenericLoop"),
            Some(AmbientEmitterKind::ElectricSpark)
        );
        assert_eq!(
            classify_emitter_template("fx_env_sparks.Particles.Part_ElectricFence_Fizzle"),
            Some(AmbientEmitterKind::ElectricSpark)
        );
        assert_eq!(
            classify_emitter_template("fx_io_transmitterbeacon.Particles.Part_BeaconSparks"),
            Some(AmbientEmitterKind::ElectricSpark)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Sanctuary.Particles.Part_DomeTop"),
            Some(AmbientEmitterKind::HologramBeam)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Sanctuary.Particles.Part_Sanctuary_PylonBeams"),
            Some(AmbientEmitterKind::HologramBeam)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Dust.Particles.Part_AmbientDust"),
            Some(AmbientEmitterKind::AmbientDust)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Dust.Materials.Part_DustFallingTrickle"),
            Some(AmbientEmitterKind::AmbientDust)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_InteractiveObjects.Particles.Part_CarCrusherDust"),
            Some(AmbientEmitterKind::AmbientDust)
        );

        // One-shot explosions, gore, impacts, and liftoff templates must NOT be classified as ambient.
        assert_eq!(
            classify_emitter_template("FX_ENV_InteractiveObjects.Particles.Explosions.Props.Explosion_StraightUp_Part"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_GOR_Particles.Particles.Blood.Part_Gib_Explosion"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Dust.Particles.Dynamic.Part_Impact_Large"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Sanctuary.Particles.Part_Sanctuary_Liftoff_Debris"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Water.Particles.Part_WaterDripFlow"),
            None
        );
    }

    #[test]
    fn ambient_state_steps_deterministically_enforces_bounds_and_rejects_non_finite() {
        let emitters = vec![
            synthetic_emitter("Emitter_Steam", "Part_SewerSteam", [300.0, 0.0, 0.0], AmbientEmitterKind::SteamVent),
            synthetic_emitter("Emitter_Smoke", "Part_SmokeStack", [450.0, 80.0, 20.0], AmbientEmitterKind::ChimneySmoke),
            synthetic_emitter("Emitter_Spark", "Part_SparkShowerGenericLoop", [240.0, -40.0, 20.0], AmbientEmitterKind::ElectricSpark),
            synthetic_emitter("Emitter_Holo", "Part_DomeTop", [320.0, 40.0, 50.0], AmbientEmitterKind::HologramBeam),
            synthetic_emitter("Emitter_Dust", "Part_AmbientDust", [260.0, 10.0, 15.0], AmbientEmitterKind::AmbientDust),
        ];

        let mut a = AmbientVfxState::from_emitters(emitters.clone(), true);
        let mut b = AmbientVfxState::from_emitters(emitters, true);

        assert_eq!(a.counts().active_emitters(), 5);
        assert_eq!(
            a.summary(),
            "ambient vfx: 5 emitters (1 steam, 1 smoke, 1 sparks, 1 holo, 1 dust) + 48 dust motes"
        );

        // Non-finite or non-positive dt is ignored cleanly.
        a.step(f32::NAN);
        a.step(f32::INFINITY);
        a.step(-0.5);
        a.step(0.0);
        assert_eq!(a.elapsed(), 0.0);

        a.step(0.20);
        b.step(0.20);
        let (alpha_a, add_a) = a.collect_quads([0.0, 0.0, 60.0]);
        let (alpha_b, add_b) = b.collect_quads([0.0, 0.0, 60.0]);
        assert_eq!(alpha_a, alpha_b);
        assert_eq!(add_a, add_b);
        assert!(!alpha_a.is_empty(), "steam + smoke must emit alpha wisps");
        assert!(!add_a.is_empty(), "holo + dust motes must emit additive quads");
        assert!(alpha_a.len() + add_a.len() <= MAX_AMBIENT_QUADS);

        // Alpha quads must be sorted back-to-front by dist_sq.
        for pair in alpha_a.windows(2) {
            assert!(pair[0].dist_sq >= pair[1].dist_sq);
        }

        // Camera-local dust motes respect the 150..900 uu non-obstruction shell, and toroidal wrap spans
        // stay >= 2 * DUST_MOTE_MAX_DIST on every axis so wraps occur strictly where far_fade == 0.
        assert!(DUST_BOX_XY >= 2.0 * f64::from(DUST_MOTE_MAX_DIST));
        assert!(DUST_BOX_Z >= 2.0 * f64::from(DUST_MOTE_MAX_DIST));
        let dust_only = AmbientVfxState::empty();
        let (d_alpha, d_add) = dust_only.collect_quads([100.0, -50.0, 70.0]);
        assert!(d_alpha.is_empty());
        assert!(!d_add.is_empty() && d_add.len() <= AMBIENT_DUST_MOTE_COUNT);
        for q in &d_add {
            let d = sqrt_f64(q.dist_sq);
            assert!(
                d > f64::from(DUST_MOTE_MIN_DIST) && d < f64::from(DUST_MOTE_MAX_DIST),
                "dust mote at distance {d} escaped 150..900 uu shell"
            );
        }

        // Non-finite camera returns empty without panic.
        let (nf_alpha, nf_add) = a.collect_quads([f32::NAN, 0.0, 0.0]);
        assert!(nf_alpha.is_empty() && nf_add.is_empty());
    }

    #[test]
    fn enforces_max_emitters_and_max_ambient_quads_cap() {
        let mut many = Vec::new();
        for i in 0..(MAX_AMBIENT_EMITTERS + 40) {
            many.push(synthetic_emitter(
                &format!("Emitter_{i:03}"),
                "Part_SewerSteam",
                [250.0 + (i as f32) * 4.0, 0.0, 0.0],
                AmbientEmitterKind::SteamVent,
            ));
        }
        let mut state = AmbientVfxState::from_emitters(many, true);
        assert_eq!(state.emitters().len(), MAX_AMBIENT_EMITTERS);
        state.step(0.15);
        let (alpha, add) = state.collect_quads([0.0, 0.0, 60.0]);
        assert!(
            alpha.len() + add.len() <= MAX_AMBIENT_QUADS,
            "total ambient quads {} exceeded cap {}",
            alpha.len() + add.len(),
            MAX_AMBIENT_QUADS
        );
    }

    #[test]
    fn camera_sorted_prioritization_retains_148_plus_emitters_and_activates_nearest_cluster() {
        // Place 160 synthetic emitters across two distant clusters (80 near X=200, 80 near X=5000).
        // All 160 must be retained (no premature 64-emitter alphabetical truncation), and moving
        // the camera between clusters must dynamically prioritize whichever cluster is closest.
        let mut emitters = Vec::with_capacity(160);
        for i in 0..80 {
            emitters.push(synthetic_emitter(
                &format!("A_Near_{i:03}"),
                "Part_SewerSteam",
                [200.0 + (i as f32) * 3.0, 0.0, 20.0],
                AmbientEmitterKind::SteamVent,
            ));
        }
        for i in 0..80 {
            emitters.push(synthetic_emitter(
                &format!("Z_Far_{i:03}"),
                "Part_SewerSteam",
                [5000.0 + (i as f32) * 3.0, 0.0, 20.0],
                AmbientEmitterKind::SteamVent,
            ));
        }
        let mut state = AmbientVfxState::from_emitters(emitters, false);
        assert_eq!(state.emitters().len(), 160, "all 160 emitters (>= 148) must be retained");
        state.step(0.40);

        // Camera near cluster A -> prioritized indices all belong to cluster A (x < 1000).
        let prio_a = state.prioritized_emitters_near([100.0, 0.0, 60.0], MAX_ACTIVE_EMITTERS_PER_FRAME);
        assert_eq!(prio_a.len(), MAX_ACTIVE_EMITTERS_PER_FRAME);
        assert!(prio_a.iter().all(|&idx| state.emitters()[idx].location[0] < 1000.0));
        let (alpha_a, add_a) = state.collect_quads([100.0, 0.0, 60.0]);
        assert!(!alpha_a.is_empty());
        assert!(alpha_a.len() + add_a.len() <= MAX_AMBIENT_QUADS);
        assert!(alpha_a.iter().all(|q| q.position[0] < 1000.0));

        // Camera near cluster Z -> prioritized indices all belong to cluster Z (x > 4500),
        // which would have been permanently lost under the old 64-emitter alphabetical cap!
        let prio_z = state.prioritized_emitters_near([4900.0, 0.0, 60.0], MAX_ACTIVE_EMITTERS_PER_FRAME);
        assert_eq!(prio_z.len(), MAX_ACTIVE_EMITTERS_PER_FRAME);
        assert!(prio_z.iter().all(|&idx| state.emitters()[idx].location[0] > 4500.0));
        let (alpha_z, add_z) = state.collect_quads([4900.0, 0.0, 60.0]);
        assert!(!alpha_z.is_empty());
        assert!(alpha_z.len() + add_z.len() <= MAX_AMBIENT_QUADS);
        assert!(alpha_z.iter().all(|q| q.position[0] > 4500.0));
    }

    #[test]
    fn roland_hq_projector_and_quick_change_emit_cyan_holographic_beam_shimmer() {
        // Template classification covers Roland HQ Projector and Quick Change Customization Machine.
        assert_eq!(
            classify_emitter_template("GD_Episode10Data.InteractiveObjects.IO_RolandHQProjector"),
            Some(AmbientEmitterKind::HologramBeam)
        );
        assert_eq!(
            classify_emitter_template("GD_GameSystemMachines.InteractiveObjects.CharacterCustomizationMachine"),
            Some(AmbientEmitterKind::HologramBeam)
        );
        assert_eq!(
            classify_emitter_template("FX_IO_HoloVids.Particles.Holos.Part_HoloVid_Glows_Looping"),
            Some(AmbientEmitterKind::HologramBeam)
        );
        assert_eq!(
            classify_emitter_template("FX_Shared_Tech.Particles.Part_HyperionEyeProjector"),
            Some(AmbientEmitterKind::HologramBeam)
        );

        let roland = synthetic_emitter(
            "WillowInteractiveObject_0",
            "GD_Episode10Data.InteractiveObjects.IO_RolandHQProjector",
            [200.0, 0.0, 120.0],
            AmbientEmitterKind::HologramBeam,
        );
        let quick_change = synthetic_emitter(
            "WillowInteractiveObject_6",
            "GD_GameSystemMachines.InteractiveObjects.CharacterCustomizationMachine",
            [260.0, 40.0, 140.0],
            AmbientEmitterKind::HologramBeam,
        );

        let mut a = AmbientVfxState::from_emitters(vec![roland.clone(), quick_change.clone()], false);
        let mut b = AmbientVfxState::from_emitters(vec![roland, quick_change], false);
        a.step(0.55);
        b.step(0.55);

        // Close inspection camera (~120 uu away).
        let cam = [80.0, 0.0, 120.0];
        let (alpha_a, add_a) = a.collect_quads(cam);
        let (alpha_b, add_b) = b.collect_quads(cam);
        assert!(alpha_a.is_empty() && alpha_b.is_empty());
        assert_eq!(add_a, add_b, "projector shimmer must be bit-identical across runs");
        assert!(
            add_a.len() >= 10,
            "expected cyan beam core + shimmer wisps from both projectors, got {}",
            add_a.len()
        );
        for q in &add_a {
            assert_eq!(q.shape, AmbientQuadShape::HoloWisp);
            assert_eq!(q.blend, AmbientBlend::Additive);
            assert!(
                q.color[2] > q.color[1] && q.color[1] > q.color[0],
                "projector beam shimmer must be cyan-dominant, got {:?}",
                q.color
            );
            assert!(q.half_size > 0.0 && q.color[3] > 0.0);
        }
    }

    #[test]
    fn classifies_real_snow_weather_blowing_snow_and_furnace_fire_templates() {
        // Real cooked BL2 snow weather / snowfall templates (Glacial_P, Glacial_FX, Glacial_Dynamic).
        assert_eq!(
            classify_emitter_template("FX_ENV_Weather.Particles.Snow.WeatherSystem_Snow_IceP"),
            Some(AmbientEmitterKind::Snowfall)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_Snow_Slow_Large"),
            Some(AmbientEmitterKind::Snowfall)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_Snow_Cover"),
            Some(AmbientEmitterKind::Snowfall)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_IceP_Snow"),
            Some(AmbientEmitterKind::Snowfall)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Weather.Particles.Part_Snowfall_Ambient"),
            Some(AmbientEmitterKind::Snowfall)
        );

        // Real cooked blowing snow / wind spindrift templates.
        assert_eq!(
            classify_emitter_template("FX_MysteryMeat.Particles.Props.Part_World_Blowing_Snow_LightBlue"),
            Some(AmbientEmitterKind::BlowingSnow)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_SnowGust_Ridge"),
            Some(AmbientEmitterKind::BlowingSnow)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_Snow_Gust_Low"),
            Some(AmbientEmitterKind::BlowingSnow)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_SnowSplash_Cliff"),
            Some(AmbientEmitterKind::BlowingSnow)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_Snow_Drift"),
            Some(AmbientEmitterKind::BlowingSnow)
        );

        // Real cooked furnace / fire barrel / camp fire templates.
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Fire_Barrel_Loop"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Fire_Medium"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Fire_Large"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Campfire_Loop"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Torch_Fire"),
            Some(AmbientEmitterKind::FireFlame)
        );

        // Excluded skybox fire and combat impacts must remain rejected.
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Skybox_Fire"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Sky_Fire"),
            None
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_Snow_Impact"),
            None
        );
    }

    #[test]
    fn auto_detects_snow_weather_vs_sanctuary_sunlit_dust_and_supports_overrides() {
        // Sanctuary-like emitters stay in SunlitDust mode (snowfall_intensity == 0.0).
        let sanctuary = AmbientVfxState::from_emitters(
            vec![
                synthetic_emitter("Emitter_Steam", "Part_SewerSteam", [300.0, 0.0, 0.0], AmbientEmitterKind::SteamVent),
                synthetic_emitter("Emitter_Dust", "Part_AmbientDust", [260.0, 10.0, 15.0], AmbientEmitterKind::AmbientDust),
            ],
            true,
        );
        assert_eq!(sanctuary.snowfall_intensity(), 0.0);
        assert_eq!(sanctuary.weather_mode(), AmbientWeatherMode::SunlitDust);
        let (s_alpha, s_add) = sanctuary.collect_quads([0.0, 0.0, 60.0]);
        assert!(s_add.iter().any(|q| q.shape == AmbientQuadShape::DustMote));
        assert!(s_alpha.iter().all(|q| q.shape != AmbientQuadShape::Snowflake && q.shape != AmbientQuadShape::SnowGust));

        // Glacial-like emitters auto-enable SnowBlizzard weather at DEFAULT_SNOWFALL_INTENSITY (0.75).
        let mut glacial = AmbientVfxState::from_emitters(
            vec![
                synthetic_emitter(
                    "Emitter_Weather",
                    "FX_ENV_Weather.Particles.Snow.WeatherSystem_Snow_IceP",
                    [360.0, 0.0, 60.0],
                    AmbientEmitterKind::Snowfall,
                ),
                synthetic_emitter(
                    "Emitter_Blow",
                    "FX_MysteryMeat.Particles.Props.Part_World_Blowing_Snow_LightBlue",
                    [420.0, -40.0, 20.0],
                    AmbientEmitterKind::BlowingSnow,
                ),
                synthetic_emitter(
                    "Emitter_Furnace",
                    "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire",
                    [260.0, 30.0, 25.0],
                    AmbientEmitterKind::FireFlame,
                ),
            ],
            true,
        );
        assert_eq!(glacial.snowfall_intensity(), DEFAULT_SNOWFALL_INTENSITY);
        assert_eq!(glacial.weather_mode(), AmbientWeatherMode::SnowBlizzard);
        let counts = glacial.counts();
        assert_eq!(counts.snow, 1);
        assert_eq!(counts.blowing_snow, 1);
        assert_eq!(counts.fire, 1);
        assert_eq!(counts.active_emitters(), 3);
        assert!(glacial.summary().contains("1 snow, 1 blowing_snow, 1 fire"));
        assert!(glacial.summary().contains("snow weather (90%"));

        glacial.step(0.35);
        let (g_alpha, g_add) = glacial.collect_quads([0.0, 0.0, 60.0]);
        assert!(g_alpha.iter().any(|q| q.shape == AmbientQuadShape::Snowflake));
        assert!(g_alpha.iter().any(|q| q.shape == AmbientQuadShape::SnowGust));
        assert!(g_add.iter().any(|q| q.shape == AmbientQuadShape::FlameWisp));
        assert!(
            g_add.iter().all(|q| q.shape != AmbientQuadShape::DustMote),
            "warm golden dust motes must not emit during active snow weather"
        );

        // Explicit intensity overrides and clamping (including non-finite).
        let disabled = glacial.clone().with_snowfall_intensity(0.0);
        assert_eq!(disabled.snowfall_intensity(), 0.0);
        assert_eq!(disabled.weather_mode(), AmbientWeatherMode::SunlitDust);
        let (_, disabled_add) = disabled.collect_quads([0.0, 0.0, 60.0]);
        assert!(disabled_add.iter().any(|q| q.shape == AmbientQuadShape::DustMote));

        assert_eq!(AmbientVfxState::empty().with_snowfall_intensity(1.8).snowfall_intensity(), 1.0);
        assert_eq!(AmbientVfxState::empty().with_snowfall_intensity(-0.4).snowfall_intensity(), 0.0);
        assert_eq!(AmbientVfxState::empty().with_snowfall_intensity(f32::NAN).snowfall_intensity(), 0.0);
        assert_eq!(AmbientVfxState::empty().with_snowfall_intensity(f32::INFINITY).snowfall_intensity(), 0.0);

        let snow_only = AmbientVfxState::empty()
            .with_dust_motes(false)
            .with_snowfall_intensity(0.65);
        assert!(!snow_only.is_empty());
        assert_eq!(snow_only.weather_mode(), AmbientWeatherMode::SnowBlizzard);
    }

    #[test]
    fn snow_weather_respects_distance_shells_wrap_spans_bounds_and_determinism() {
        // Toroidal wrap spans must stay >= 2 * max_dist so wrapping always happens at far_fade == 0.
        assert!(SNOWFLAKE_BOX_XY >= 2.0 * f64::from(SNOWFLAKE_MAX_DIST));
        assert!(SNOWFLAKE_BOX_Z >= 2.0 * f64::from(SNOWFLAKE_MAX_DIST));
        assert!(SNOW_GUST_BOX_XY >= 2.0 * f64::from(SNOW_GUST_MAX_DIST));

        // Intensity-scaled camera particle counts stay within specification.
        assert_eq!(camera_snowflake_count(0.0), 0);
        assert_eq!(camera_snow_gust_count(0.0), 0);
        for intensity in [0.45_f32, 0.65, 0.75, 1.0] {
            let flakes = camera_snowflake_count(intensity);
            let gusts = camera_snow_gust_count(intensity);
            assert!((SNOWFLAKE_MIN_COUNT..=SNOWFLAKE_MAX_COUNT).contains(&flakes));
            assert!((SNOW_GUST_MIN_COUNT..=SNOW_GUST_MAX_COUNT).contains(&gusts));
        }

        // Camera-only blizzard check: deterministic, alpha-only, distance shells enforced, finite quads.
        let mut a = AmbientVfxState::empty().with_snowfall_intensity(0.75);
        let mut b = AmbientVfxState::empty().with_snowfall_intensity(0.75);
        a.step(0.42);
        b.step(0.42);
        let (alpha_a, add_a) = a.collect_quads([120.0, -80.0, 68.0]);
        let (alpha_b, add_b) = b.collect_quads([120.0, -80.0, 68.0]);
        assert_eq!(alpha_a, alpha_b);
        assert_eq!(add_a, add_b);
        assert!(add_a.is_empty(), "camera-only snow weather emits no warm additive dust motes");
        assert!(alpha_a.iter().any(|q| q.shape == AmbientQuadShape::Snowflake));
        assert!(alpha_a.iter().any(|q| q.shape == AmbientQuadShape::SnowGust));

        for pair in alpha_a.windows(2) {
            assert!(pair[0].dist_sq >= pair[1].dist_sq, "alpha quads must stay sorted back-to-front");
        }
        for q in &alpha_a {
            assert!(q.position.iter().all(|v| v.is_finite()));
            assert!(q.color.iter().all(|v| v.is_finite()) && q.color[3] > 0.0 && q.color[3] <= 1.0);
            assert!(q.half_size.is_finite() && q.half_size > 0.0);
            let d = sqrt_f64(q.dist_sq);
            match q.shape {
                AmbientQuadShape::Snowflake => {
                    assert!(
                        d > f64::from(SNOWFLAKE_MIN_DIST) && d < f64::from(SNOWFLAKE_MAX_DIST),
                        "camera snowflake at {d} escaped 110..1150 uu shell"
                    );
                }
                AmbientQuadShape::SnowGust => {
                    assert!(
                        d > f64::from(SNOW_GUST_MIN_DIST) && d < f64::from(SNOW_GUST_MAX_DIST),
                        "camera snow gust at {d} escaped {}..{} uu shell",
                        SNOW_GUST_MIN_DIST,
                        SNOW_GUST_MAX_DIST,
                    );
                }
                other => panic!("unexpected camera snow shape {other:?}"),
            }
        }

        // Stress test: MAX_AMBIENT_EMITTERS mixed snow/blowing-snow/fire emitters + max blizzard intensity stays <= MAX_AMBIENT_QUADS.
        let mut stress = Vec::new();
        for i in 0..(MAX_AMBIENT_EMITTERS + 24) {
            let (tpl, kind) = match i % 3 {
                0 => ("FX_ENV_Weather.Particles.Snow.WeatherSystem_Snow_IceP", AmbientEmitterKind::Snowfall),
                1 => ("FX_MysteryMeat.Particles.Props.Part_World_Blowing_Snow_LightBlue", AmbientEmitterKind::BlowingSnow),
                _ => ("FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire", AmbientEmitterKind::FireFlame),
            };
            stress.push(synthetic_emitter(
                &format!("Emitter_Stress_{i:03}"),
                tpl,
                [260.0 + (i as f32) * 5.0, (i as f32 % 7.0) * 15.0, 20.0],
                kind,
            ));
        }
        let mut full = AmbientVfxState::from_emitters(stress, true).with_snowfall_intensity(1.0);
        assert_eq!(full.emitters().len(), MAX_AMBIENT_EMITTERS);
        full.step(0.25);
        let (alpha, add) = full.collect_quads([0.0, 0.0, 60.0]);
        assert!(
            alpha.len() + add.len() <= MAX_AMBIENT_QUADS,
            "total snow/fire quads {} exceeded cap {}",
            alpha.len() + add.len(),
            MAX_AMBIENT_QUADS
        );
        for q in alpha.iter().chain(add.iter()) {
            assert!(q.position.iter().all(|v| v.is_finite()));
            assert!(q.color.iter().all(|v| v.is_finite()));
            assert!(q.half_size.is_finite() && q.half_size > 0.0);
        }
        for pair in alpha.windows(2) {
            assert!(pair[0].dist_sq >= pair[1].dist_sq);
        }
    }

    #[test]
    fn glacial_live_emitters_fire_barrels_drips_and_long_range_wreckage_fire() {
        use ow_assets::scene::SceneLevel;
        use ow_package::testkit::{PackageBuilder, container};

        // 1. Template classifications for live-active Glacial_P emitters.
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Fire_Body_Eyes"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_FireBarrel_Flame"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Fire.Particles.Part_Burning_Wreckage"),
            Some(AmbientEmitterKind::FireFlame)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Water.Particles.Part_OilDripContinuous"),
            Some(AmbientEmitterKind::Drip)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_IcicleMelt_OneOff"),
            Some(AmbientEmitterKind::Drip)
        );
        assert_eq!(
            classify_emitter_template("FX_ENV_Snow.Particles.Part_IceCracks"),
            Some(AmbientEmitterKind::BlowingSnow)
        );
        // Exclusions remain intact.
        assert_eq!(classify_emitter_template("FX_ENV_Fire.Part_Skybox_Fire"), None);
        assert_eq!(classify_emitter_template("FX_ENV_Fire.Part_Sky_Fire"), None);
        assert_eq!(classify_emitter_template("FX_ENV_Fire.Part_Explosion_Fire"), None);

        // 2. Burning wreckage fire at 3,300 uu from camera emits BOTH additive flames/embers AND
        //    alpha rising smoke wisps (within FIRE_EMITTER_MAX_DIST = 5500 uu), while drips emit Drip quads.
        let mut state = AmbientVfxState::from_emitters(
            vec![
                synthetic_emitter(
                    "Emitter_WreckFire",
                    "FX_ENV_Fire.Particles.Part_Fire_Body_Eyes",
                    [3_300.0, 0.0, 40.0],
                    AmbientEmitterKind::FireFlame,
                ),
                synthetic_emitter(
                    "Emitter_IcicleDrip",
                    "FX_ENV_Snow.Particles.Part_IcicleMelt_OneOff",
                    [280.0, 20.0, 120.0],
                    AmbientEmitterKind::Drip,
                ),
                synthetic_emitter(
                    "Emitter_OilDrip",
                    "FX_ENV_Water.Particles.Part_OilDripContinuous",
                    [340.0, -30.0, 110.0],
                    AmbientEmitterKind::Drip,
                ),
            ],
            false,
        );
        assert_eq!(state.counts().fire, 1);
        assert_eq!(state.counts().drip, 2);
        assert!(state.summary().contains("1 fire, 2 drip"));
        state.step(0.35);
        let (alpha, add) = state.collect_quads([0.0, 0.0, 60.0]);
        assert!(
            add.iter().any(|q| q.shape == AmbientQuadShape::FlameWisp),
            "FireFlame at 3,300 uu must emit additive FlameWisp quads"
        );
        assert!(
            alpha.iter().any(|q| q.shape == AmbientQuadShape::SmokeWisp),
            "FireFlame must also emit rising alpha SmokeWisp quads"
        );
        assert!(
            alpha.iter().any(|q| q.shape == AmbientQuadShape::Drip),
            "Drip emitters must emit alpha Drip quads"
        );
        assert!(alpha.len() + add.len() <= MAX_AMBIENT_QUADS);
        assert!(MAX_AMBIENT_QUADS <= crate::vfx::MAX_VFX_QUADS);

        // 3. Synthetic package discovery of placed WillowInteractiveObject fire barrel (GD_FireBarrel.IO_FireBarrel).
        fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
            let mut out = [0u8; 12];
            out[0..4].copy_from_slice(&x.to_le_bytes());
            out[4..8].copy_from_slice(&y.to_le_bytes());
            out[8..12].copy_from_slice(&z.to_le_bytes());
            out
        }
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_willow = b.add_import("Core", "Package", 0, "WillowGame");
        let pkg_fb = b.add_import("Core", "Package", 0, "GD_FireBarrel");
        let pkg_chest = b.add_import("Core", "Package", 0, "GD_LootChest");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_io = b.add_import("Core", "Class", pkg_willow, "WillowInteractiveObject");
        let io_def_barrel = b.add_import("WillowGame", "InteractiveObjectDefinition", pkg_fb, "IO_FireBarrel");
        let io_def_chest = b.add_import("WillowGame", "InteractiveObjectDefinition", pkg_chest, "IO_LootChest");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        let mut barrel_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        barrel_pay.extend(b.object_tag("InteractiveObjectDefinition", io_def_barrel));
        barrel_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes(500.0, 200.0, 100.0)));
        barrel_pay.extend(b.float_tag("DrawScale", 1.0));
        barrel_pay.extend(b.none());
        let barrel = b.add_export(cls_io, "WillowInteractiveObject_0", barrel_pay);
        b.set_outer(barrel, pers);

        let mut chest_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        chest_pay.extend(b.object_tag("InteractiveObjectDefinition", io_def_chest));
        chest_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes(600.0, 200.0, 100.0)));
        chest_pay.extend(b.none());
        let chest = b.add_export(cls_io, "WillowInteractiveObject_1", chest_pay);
        b.set_outer(chest, pers);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_fire_barrel_vfx_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthSnow_P.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthSnow_P").unwrap())
            .unwrap();
        let mut scene = Scene::empty("SynthSnow_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthSnow_P".into(),
            package: pkg_id,
        });
        let discovered = AmbientVfxState::from_scene(&defs, &scene);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(discovered.counts().fire, 1);
        assert_eq!(discovered.emitters().len(), 1);
        let em = &discovered.emitters()[0];
        assert_eq!(em.kind, AmbientEmitterKind::FireFlame);
        assert_eq!(em.location, [500.0, 200.0, 100.0 + FIRE_BARREL_Z_OFFSET]);
        assert!(em.template.contains("IO_FireBarrel"), "{}", em.template);
    }

    #[test]
    fn extracts_cooked_cascade_modules_from_synthetic_upk_clamps_and_falls_back() {
        use ow_assets::scene::SceneLevel;
        use ow_package::testkit::{PackageBuilder, container};

        fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
            let mut out = [0u8; 12];
            out[0..4].copy_from_slice(&x.to_le_bytes());
            out[4..8].copy_from_slice(&y.to_le_bytes());
            out[8..12].copy_from_slice(&z.to_le_bytes());
            out
        }

        fn float_array_bytes(vals: &[f32]) -> Vec<u8> {
            let mut out = Vec::with_capacity(vals.len() * 4);
            for &v in vals {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        }

        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let pkg_fx = b.add_import("Core", "Package", 0, "SynthFX");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_emitter = b.add_import("Core", "Class", pkg_engine, "Emitter");
        let cls_psc = b.add_import("Core", "Class", pkg_engine, "ParticleSystemComponent");
        let cls_ps = b.add_import("Core", "Class", pkg_engine, "ParticleSystem");
        let cls_mod_color = b.add_import("Core", "Class", pkg_engine, "ParticleModuleColor");
        let cls_mod_col = b.add_import("Core", "Class", pkg_engine, "ParticleModuleColorOverLife");
        let cls_mod_size = b.add_import("Core", "Class", pkg_engine, "ParticleModuleSize");
        let cls_mod_life = b.add_import("Core", "Class", pkg_engine, "ParticleModuleLifetime");
        let cls_mod_spawn = b.add_import("Core", "Class", pkg_engine, "ParticleModuleSpawn");
        let cls_dvc = b.add_import("Core", "Class", pkg_engine, "DistributionVectorConstant");
        let cls_dvu = b.add_import("Core", "Class", pkg_engine, "DistributionVectorUniform");
        let cls_dfc = b.add_import("Core", "Class", pkg_engine, "DistributionFloatConstant");
        let cls_dfu = b.add_import("Core", "Class", pkg_engine, "DistributionFloatUniform");
        let missing_smoke_tpl = b.add_import("Engine", "ParticleSystem", pkg_fx, "Part_SmokeStack");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        // --- ParticleSystem 1: Distribution* subobjects (Part_SewerSteam) ---
        let ps_steam = b.add_export(cls_ps, "Part_SewerSteam", vec![0u8; 8]);

        // DistributionVectorConstant: Constant = [0.20, 0.85, 0.95] (Component 8-byte prefix)
        let mut d_color_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        d_color_pay.extend(b.struct_tag("Constant", "Vector", &vec3_bytes(0.20, 0.85, 0.95)));
        d_color_pay.extend(b.none());
        let d_color = b.add_export(cls_dvc, "DistributionVectorConstant_0", d_color_pay);

        // DistributionFloatUniform: Min = 0.30, Max = 0.70 -> avg 0.50
        let mut d_alpha_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        d_alpha_pay.extend(b.float_tag("Min", 0.30));
        d_alpha_pay.extend(b.float_tag("Max", 0.70));
        d_alpha_pay.extend(b.none());
        let d_alpha = b.add_export(cls_dfu, "DistributionFloatUniform_0", d_alpha_pay);

        let mut sc_fields = Vec::new();
        sc_fields.extend(b.object_tag("Distribution", d_color));
        sc_fields.extend(b.none());
        let mut sa_fields = Vec::new();
        sa_fields.extend(b.object_tag("Distribution", d_alpha));
        sa_fields.extend(b.none());
        let mut mod_color_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_color_pay.extend(b.struct_tag("StartColor", "RawDistributionVector", &sc_fields));
        mod_color_pay.extend(b.struct_tag("StartAlpha", "RawDistributionFloat", &sa_fields));
        mod_color_pay.extend(b.none());
        let mod_color = b.add_export(cls_mod_color, "ParticleModuleColor_0", mod_color_pay);
        b.set_outer(mod_color, ps_steam);
        b.set_outer(d_color, mod_color);
        b.set_outer(d_alpha, mod_color);

        // DistributionVectorUniform for StartSize: Min=[20,20,20], Max=[60,60,60] -> full=40 -> half=20 uu
        let mut d_size_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        d_size_pay.extend(b.struct_tag("Min", "Vector", &vec3_bytes(20.0, 20.0, 20.0)));
        d_size_pay.extend(b.struct_tag("Max", "Vector", &vec3_bytes(60.0, 60.0, 60.0)));
        d_size_pay.extend(b.none());
        let d_size = b.add_export(cls_dvu, "DistributionVectorUniform_0", d_size_pay);
        let mut ss_fields = Vec::new();
        ss_fields.extend(b.object_tag("Distribution", d_size));
        ss_fields.extend(b.none());
        let mut mod_size_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_size_pay.extend(b.struct_tag("StartSize", "RawDistributionVector", &ss_fields));
        mod_size_pay.extend(b.none());
        let mod_size = b.add_export(cls_mod_size, "ParticleModuleSize_0", mod_size_pay);
        b.set_outer(mod_size, ps_steam);
        b.set_outer(d_size, mod_size);

        // DistributionFloatConstant for Lifetime: Constant = 5.0
        let mut d_life_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        d_life_pay.extend(b.float_tag("Constant", 5.0));
        d_life_pay.extend(b.none());
        let d_life = b.add_export(cls_dfc, "DistributionFloatConstant_0", d_life_pay);
        let mut lt_fields = Vec::new();
        lt_fields.extend(b.object_tag("Distribution", d_life));
        lt_fields.extend(b.none());
        let mut mod_life_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_life_pay.extend(b.struct_tag("Lifetime", "RawDistributionFloat", &lt_fields));
        mod_life_pay.extend(b.none());
        let mod_life = b.add_export(cls_mod_life, "ParticleModuleLifetime_0", mod_life_pay);
        b.set_outer(mod_life, ps_steam);
        b.set_outer(d_life, mod_life);

        // DistributionFloatUniform for Spawn Rate: Min = 4.0, Max = 12.0 -> avg 8.0
        let mut d_rate_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        d_rate_pay.extend(b.float_tag("Min", 4.0));
        d_rate_pay.extend(b.float_tag("Max", 12.0));
        d_rate_pay.extend(b.none());
        let d_rate = b.add_export(cls_dfu, "DistributionFloatUniform_1", d_rate_pay);
        let mut rt_fields = Vec::new();
        rt_fields.extend(b.object_tag("Distribution", d_rate));
        rt_fields.extend(b.none());
        let mut mod_spawn_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_spawn_pay.extend(b.struct_tag("Rate", "RawDistributionFloat", &rt_fields));
        mod_spawn_pay.extend(b.none());
        let mod_spawn = b.add_export(cls_mod_spawn, "ParticleModuleSpawn_0", mod_spawn_pay);
        b.set_outer(mod_spawn, ps_steam);
        b.set_outer(d_rate, mod_spawn);

        // --- ParticleSystem 2: Baked LookupTable arrays + clamping extremes (Part_Fire_Medium) ---
        let ps_fire = b.add_export(cls_ps, "Part_Fire_Medium", vec![0u8; 8]);

        // ColorOverLife LookupTable: extreme [12.0, 2.5, 0.01] -> clamped [4.0, 2.5, 0.05]; AlphaOverLife curve peak 5.0 -> 1.0
        let mut col_fields = Vec::new();
        col_fields.extend(b.object_tag("Distribution", 0));
        col_fields.extend(b.array_tag(
            "LookupTable",
            8,
            &float_array_bytes(&[0.01, 12.0, 12.0, 2.5, 0.01, 12.0, 2.5, 0.01]),
        ));
        col_fields.extend(b.none());
        let mut aol_fields = Vec::new();
        aol_fields.extend(b.object_tag("Distribution", 0));
        aol_fields.extend(b.array_tag(
            "LookupTable",
            7,
            &float_array_bytes(&[0.0, 5.0, 0.0, 2.5, 5.0, 2.5, 0.0]),
        ));
        aol_fields.extend(b.none());
        let mut mod_col_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_col_pay.extend(b.struct_tag("ColorOverLife", "RawDistributionVector", &col_fields));
        mod_col_pay.extend(b.struct_tag("AlphaOverLife", "RawDistributionFloat", &aol_fields));
        mod_col_pay.extend(b.none());
        let mod_col = b.add_export(cls_mod_col, "ParticleModuleColorOverLife_0", mod_col_pay);
        b.set_outer(mod_col, ps_fire);

        // StartSize LookupTable (Op=2, NumElements=2, ChunkSize=6): avg [700, 700, 700] -> half=350 -> clamped 240.0
        let mut fsize_fields = Vec::new();
        fsize_fields.extend(b.object_tag("Distribution", 0));
        fsize_fields.extend(b.byte_tag("Op", 2));
        fsize_fields.extend(b.byte_tag("LookupTableNumElements", 2));
        fsize_fields.extend(b.byte_tag("LookupTableChunkSize", 6));
        fsize_fields.extend(b.array_tag(
            "LookupTable",
            14,
            &float_array_bytes(&[
                500.0, 900.0, 500.0, 500.0, 500.0, 900.0, 900.0, 900.0, 500.0, 500.0, 500.0, 900.0,
                900.0, 900.0,
            ]),
        ));
        fsize_fields.extend(b.none());
        let mut mod_fsize_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_fsize_pay.extend(b.struct_tag("StartSize", "RawDistributionVector", &fsize_fields));
        mod_fsize_pay.extend(b.none());
        let mod_fsize = b.add_export(cls_mod_size, "ParticleModuleSize_1", mod_fsize_pay);
        b.set_outer(mod_fsize, ps_fire);

        // Lifetime LookupTable: 0.05 -> clamped to 0.25
        let mut flife_fields = Vec::new();
        flife_fields.extend(b.object_tag("Distribution", 0));
        flife_fields.extend(b.array_tag("LookupTable", 4, &float_array_bytes(&[0.05, 0.05, 0.05, 0.05])));
        flife_fields.extend(b.none());
        let mut mod_flife_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_flife_pay.extend(b.struct_tag("Lifetime", "RawDistributionFloat", &flife_fields));
        mod_flife_pay.extend(b.none());
        let mod_flife = b.add_export(cls_mod_life, "ParticleModuleLifetime_1", mod_flife_pay);
        b.set_outer(mod_flife, ps_fire);

        // Spawn Rate LookupTable: 120.0 -> clamped to 60.0
        let mut frate_fields = Vec::new();
        frate_fields.extend(b.object_tag("Distribution", 0));
        frate_fields.extend(b.array_tag("LookupTable", 4, &float_array_bytes(&[120.0, 120.0, 120.0, 120.0])));
        frate_fields.extend(b.none());
        let mut mod_fspawn_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        mod_fspawn_pay.extend(b.struct_tag("Rate", "RawDistributionFloat", &frate_fields));
        mod_fspawn_pay.extend(b.none());
        let mod_fspawn = b.add_export(cls_mod_spawn, "ParticleModuleSpawn_1", mod_fspawn_pay);
        b.set_outer(mod_fspawn, ps_fire);

        // Helper to place an Engine.Emitter + ParticleSystemComponent referencing `tpl_ref`.
        let mut place_emitter = |name: &str, comp_name: &str, loc: [f32; 3], tpl_ref: i32| {
            let mut comp_pay = vec![0u8; PropertyPrefix::Component.bytes()];
            comp_pay.extend(b.object_tag("Template", tpl_ref));
            comp_pay.extend(b.none());
            let comp = b.add_export(cls_psc, comp_name, comp_pay);

            let mut em_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
            em_pay.extend(b.struct_tag("Location", "Vector", &vec3_bytes(loc[0], loc[1], loc[2])));
            em_pay.extend(b.object_tag("ParticleSystemComponent", comp));
            em_pay.extend(b.none());
            let em = b.add_export(cls_emitter, name, em_pay);
            b.set_outer(em, pers);
            b.set_outer(comp, em);
        };

        place_emitter("Emitter_0", "ParticleSystemComponent_0", [260.0, 0.0, 20.0], ps_steam);
        place_emitter("Emitter_1", "ParticleSystemComponent_1", [320.0, 40.0, 20.0], ps_fire);
        place_emitter(
            "Emitter_2",
            "ParticleSystemComponent_2",
            [380.0, -30.0, 20.0],
            missing_smoke_tpl,
        );

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_cascade_extract_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthCascade_P.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthCascade_P").unwrap())
            .unwrap();
        let mut scene = Scene::empty("SynthCascade_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthCascade_P".into(),
            package: pkg_id,
        });

        let mut state = AmbientVfxState::from_scene(&defs, &scene);
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(state.emitters().len(), 3);
        assert_eq!(state.cooked_cascade_matched_count(), 2);
        assert!(
            state.summary().contains("2 cooked cascade"),
            "summary should report matched cooked cascade count: {}",
            state.summary()
        );

        // Verify Part_SewerSteam extracted exact values from Distribution* subobjects.
        let p_steam = state
            .cascade_profile("Part_SewerSteam")
            .expect("Part_SewerSteam profile extracted");
        assert_eq!(p_steam.color_rgb, Some([0.20, 0.85, 0.95]));
        assert_eq!(p_steam.alpha, Some(0.50));
        assert_eq!(p_steam.size_uu, Some(20.0));
        assert_eq!(p_steam.lifetime_sec, Some(5.0));
        assert_eq!(p_steam.spawn_rate, Some(8.0));

        // Verify Part_Fire_Medium extracted and clamped LookupTable values safely.
        let p_fire = state
            .cascade_profile("Part_Fire_Medium")
            .expect("Part_Fire_Medium profile extracted");
        assert_eq!(p_fire.color_rgb, Some([4.0, 2.5, 0.05]));
        assert_eq!(p_fire.alpha, Some(1.0));
        assert_eq!(p_fire.size_uu, Some(240.0));
        assert_eq!(p_fire.lifetime_sec, Some(0.25));
        assert_eq!(p_fire.spawn_rate, Some(60.0));

        // Verify missing ParticleSystem falls back gracefully to None.
        assert!(state.cascade_profile("SynthFX.Part_SmokeStack").is_none());

        // Verify quad emission stays finite, bounded, and visibly modulated by cooked profiles.
        state.step(0.35);
        let (alpha_cooked, add_cooked) = state.collect_quads([0.0, 0.0, 60.0]);
        assert!(!alpha_cooked.is_empty());
        assert!(!add_cooked.is_empty());
        assert!(alpha_cooked.len() + add_cooked.len() <= MAX_AMBIENT_QUADS);
        for q in alpha_cooked.iter().chain(add_cooked.iter()) {
            assert!(q.position.iter().all(|v| v.is_finite()));
            assert!(q.color.iter().all(|v| v.is_finite()));
            assert!(q.half_size.is_finite() && q.half_size > 0.0);
        }

        // Compare identical emitter with vs without CookedCascadeProfile: tint and size must differ cleanly.
        let em = synthetic_emitter(
            "Emitter_ColorCheck",
            "SynthFX.Part_Fire_Medium",
            [280.0, 0.0, 40.0],
            AmbientEmitterKind::FireFlame,
        );
        let mut base_state = AmbientVfxState::from_emitters(vec![em.clone()], false);
        let mut cooked_state = AmbientVfxState::from_emitters(vec![em], false).with_cascade_profile(
            "SynthFX.Part_Fire_Medium",
            CookedCascadeProfile {
                color_rgb: Some([0.15, 0.80, 3.60]),
                alpha: Some(0.90),
                size_uu: Some(64.0),
                lifetime_sec: Some(2.4),
                spawn_rate: Some(10.0),
            },
        );
        base_state.step(0.40);
        cooked_state.step(0.40);
        let (_, base_add) = base_state.collect_quads([0.0, 0.0, 60.0]);
        let (_, cooked_add) = cooked_state.collect_quads([0.0, 0.0, 60.0]);
        let base_flame = base_add
            .iter()
            .find(|q| q.shape == AmbientQuadShape::FlameWisp)
            .expect("base flame");
        let cooked_flame = cooked_add
            .iter()
            .find(|q| q.shape == AmbientQuadShape::FlameWisp)
            .expect("cooked flame");
        assert!(
            cooked_flame.color[2] > base_flame.color[2] * 3.0,
            "blue cooked StartColor must shift FlameWisp blue channel: base={:?} cooked={:?}",
            base_flame.color,
            cooked_flame.color
        );
        assert!(
            cooked_flame.half_size > base_flame.half_size,
            "larger cooked StartSize must enlarge FlameWisp half_size: base={} cooked={}",
            base_flame.half_size,
            cooked_flame.half_size
        );
    }

    #[test]
    fn arctic_twilight_spindrift_and_snowfall_respect_calibrated_color_alpha_size_and_non_black_guards() {
        assert_eq!(SNOW_GUST_MAX_COUNT, 32);
        assert_eq!(SNOW_NEAR_KEEPOUT_XY, 70.0);
        assert_eq!(SNOW_SPINDRIFT_MIN_DIST, 240.0);

        // 1. Camera-only snow weather at full intensity: verify crisp near/mid snow crystals,
        //    diagonal wind-slanted snow streaks, low-altitude spindrift gusts, and strict keepout.
        let mut cam_snow = AmbientVfxState::empty().with_snowfall_intensity(1.0);
        cam_snow.step(0.60);
        let cam = [0.0_f32, 0.0, 65.0];
        let (alpha, add) = cam_snow.collect_quads(cam);
        assert!(add.is_empty());

        let mut flake_n = 0usize;
        let mut streak_n = 0usize;
        let mut gust_n = 0usize;
        for q in &alpha {
            let dx = f64::from(q.position[0]) - f64::from(cam[0]);
            let dy = f64::from(q.position[1]) - f64::from(cam[1]);
            let dist_xy = sqrt_f64(dx * dx + dy * dy);
            assert!(
                dist_xy >= f64::from(SNOW_NEAR_KEEPOUT_XY),
                "camera blizzard quad {:?} violated near keepout cylinder: dist_xy={dist_xy:?}",
                q.shape
            );
            let d = sqrt_f64(q.dist_sq);
            match q.shape {
                AmbientQuadShape::Snowflake => {
                    flake_n += 1;
                    assert!(
                        (1.15..=3.40).contains(&q.half_size),
                        "camera snowflake half_size {:?} outside 1.15..=3.40 uu",
                        q.half_size
                    );
                    assert!(
                        q.color[0] < 1.0 && q.color[1] < 1.0 && q.color[2] < 1.0,
                        "camera snowflake linear RGB {:?} must stay strictly sub-1.0",
                        q.color
                    );
                    assert!(
                        q.color[2] > q.color[1] && q.color[1] > q.color[0],
                        "camera snowflake RGB {:?} should preserve cool arctic tint",
                        q.color
                    );
                }
                AmbientQuadShape::SnowGust => {
                    assert!(
                        q.color[0] < 1.0 && q.color[1] < 1.0 && q.color[2] < 1.0,
                        "camera snow streak/gust RGB {:?} must stay sub-1.0",
                        q.color
                    );
                    assert!(
                        q.color[2] > q.color[1] && q.color[1] > q.color[0],
                        "camera snow streak/gust RGB {:?} must preserve cool icy tint",
                        q.color
                    );
                    if q.half_size <= 24.5 {
                        streak_n += 1;
                        assert!(
                            d > f64::from(SNOW_STREAK_MIN_DIST) && d < f64::from(SNOW_STREAK_MAX_DIST),
                            "wind-slanted streak at {d:?} uu outside streak shell"
                        );
                        assert!(
                            q.roll_rad < -0.25 && q.roll_rad > -1.45,
                            "wind-slanted snow streak must tilt diagonally, got roll={:?}",
                            q.roll_rad
                        );
                    } else {
                        gust_n += 1;
                        assert!(
                            d > f64::from(SNOW_SPINDRIFT_MIN_DIST)
                                && d < f64::from(SNOW_GUST_MAX_DIST),
                            "camera spindrift gust at {d:?} uu violated spindrift clearance"
                        );
                        assert!(
                            (42.0..=98.0).contains(&q.half_size),
                            "camera snow gust half_size {:?} outside 42..=98 uu",
                            q.half_size
                        );
                        assert!(
                            q.color[3] > 0.0 && q.color[3] <= 0.28 + 1e-5,
                            "camera snow gust alpha {:?} exceeded 0.28 cap",
                            q.color[3]
                        );
                    }
                }
                other => panic!("unexpected shape in camera snow weather: {other:?}"),
            }
        }
        assert!(flake_n > 0, "expected camera snowflakes");
        assert!(streak_n > 0 && streak_n <= SNOW_STREAK_MAX_COUNT, "unexpected streak count {streak_n}");
        assert!(gust_n > 0 && gust_n <= SNOW_GUST_MAX_COUNT, "unexpected camera gust count {gust_n}");

        // 2. Placed BlowingSnow, ChimneySmoke, and oil Drip emitters under extreme bright/dark
        //    cooked Cascade profiles must stay within twilight spindrift caps and never emit
        //    pitch-black or opaque-black quads.
        let emitters = vec![
            synthetic_emitter(
                "Emitter_BlowSnow",
                "SynthSnow.Part_World_Blowing_Snow_LightBlue",
                [420.0, 0.0, 20.0],
                AmbientEmitterKind::BlowingSnow,
            ),
            synthetic_emitter(
                "Emitter_Smoke",
                "SynthSnow.Part_SmokeStack",
                [380.0, 40.0, 30.0],
                AmbientEmitterKind::ChimneySmoke,
            ),
            synthetic_emitter(
                "Emitter_OilDrip",
                "SynthSnow.Part_OilDripContinuous",
                [260.0, -20.0, 120.0],
                AmbientEmitterKind::Drip,
            ),
        ];
        let mut placed = AmbientVfxState::from_emitters(emitters, false)
            .with_cascade_profile(
                "SynthSnow.Part_World_Blowing_Snow_LightBlue",
                CookedCascadeProfile {
                    color_rgb: Some([4.0, 4.0, 4.0]),
                    alpha: Some(1.0),
                    size_uu: Some(240.0),
                    lifetime_sec: Some(4.0),
                    spawn_rate: Some(10.0),
                },
            )
            .with_cascade_profile(
                "SynthSnow.Part_SmokeStack",
                CookedCascadeProfile {
                    color_rgb: Some([0.05, 0.05, 0.05]),
                    alpha: Some(1.0),
                    size_uu: Some(40.0),
                    lifetime_sec: Some(5.0),
                    spawn_rate: Some(8.0),
                },
            )
            .with_cascade_profile(
                "SynthSnow.Part_OilDripContinuous",
                CookedCascadeProfile {
                    color_rgb: Some([0.05, 0.05, 0.05]),
                    alpha: Some(1.0),
                    size_uu: Some(6.0),
                    lifetime_sec: Some(2.0),
                    spawn_rate: Some(6.0),
                },
            );
        placed.step(0.45);
        let (p_alpha, _) = placed.collect_quads([0.0, 0.0, 60.0]);
        assert!(p_alpha.iter().any(|q| q.shape == AmbientQuadShape::SnowGust));
        assert!(p_alpha.iter().any(|q| q.shape == AmbientQuadShape::SmokeWisp));
        assert!(p_alpha.iter().any(|q| q.shape == AmbientQuadShape::Drip));

        for q in &p_alpha {
            let peak = q.color[0].max(q.color[1]).max(q.color[2]);
            assert!(
                peak >= 0.10,
                "alpha ambient quad {:?} has near-black color {:?}",
                q.shape,
                q.color
            );
            if q.shape == AmbientQuadShape::SnowGust {
                assert!(
                    (32.0..=88.0).contains(&q.half_size),
                    "placed BlowingSnow half_size {} outside 32..=88 uu",
                    q.half_size
                );
                assert!(
                    q.color[3] <= 0.20 + 1e-5,
                    "placed BlowingSnow alpha {} exceeded 0.20 cap",
                    q.color[3]
                );
                assert!(
                    q.color[0] <= 0.35 && q.color[1] <= 0.51 && q.color[2] <= 0.75,
                    "placed BlowingSnow RGB {:?} exceeded arctic twilight ceiling",
                    q.color
                );
            }
        }

        // 3. push_ambient_quad rejects pitch-black and negative-channel quads directly.
        let mut sink = Vec::new();
        let cam = [0.0, 0.0, 60.0];
        push_ambient_quad(
            &mut sink,
            [200.0, 0.0, 60.0],
            12.0,
            0.0,
            [0.0, 0.0, 0.0, 0.9],
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            0.0,
            cam,
        );
        push_ambient_quad(
            &mut sink,
            [200.0, 0.0, 60.0],
            12.0,
            0.0,
            [-0.1, 0.5, 0.5, 0.5],
            AmbientQuadShape::SmokeWisp,
            AmbientBlend::Alpha,
            0.0,
            cam,
        );
        push_ambient_quad(
            &mut sink,
            [200.0, 0.0, 60.0],
            12.0,
            0.0,
            [0.02, 0.02, 0.02, 0.8],
            AmbientQuadShape::Drip,
            AmbientBlend::Alpha,
            0.0,
            cam,
        );
        assert!(sink.is_empty(), "pitch-black / negative quads must be rejected");
        assert_eq!(classify_emitter_template("FX_ENV_Snow.Particles.Part_Snow_Debris"), None);
    }

    #[test]
    fn arctic_blizzard_streaks_keepout_moving_camera_zero_alloc_step_and_sanctuary_distinction() {
        // 1. Map weather preset classification distinguishes arctic maps from Sanctuary.
        assert_eq!(
            AmbientWeatherPreset::for_map("Glacial_P"),
            AmbientWeatherPreset::ArcticBlizzard
        );
        assert_eq!(
            AmbientWeatherPreset::for_map("SouthernShelf_P.upk"),
            AmbientWeatherPreset::ArcticBlizzard
        );
        assert_eq!(
            AmbientWeatherPreset::for_map("Ice_P"),
            AmbientWeatherPreset::ArcticBlizzard
        );
        assert_eq!(
            AmbientWeatherPreset::for_map("Sanctuary_P"),
            AmbientWeatherPreset::SunlitDust
        );

        // 2. Fixed-capacity particle pool is pre-allocated once and stepped in-place with zero
        //    heap reallocations across many frames and extreme dt values.
        let mut blizzard = AmbientVfxState::arctic_blizzard(DEFAULT_SNOWFALL_INTENSITY);
        assert_eq!(blizzard.weather_preset(), AmbientWeatherPreset::ArcticBlizzard);
        assert_eq!(blizzard.weather_mode(), AmbientWeatherMode::SnowBlizzard);
        assert_eq!(blizzard.blizzard_pool_len(), BLIZZARD_POOL_CAPACITY);
        let init_cap = blizzard.blizzard_pool_capacity();
        let init_ptr = blizzard.blizzard_pool.as_ptr();
        assert!(init_cap >= BLIZZARD_POOL_CAPACITY);

        let mut min_surge = f32::INFINITY;
        let mut max_surge = f32::NEG_INFINITY;
        let mut min_roll = f32::INFINITY;
        let mut max_roll = f32::NEG_INFINITY;
        for _ in 0..160 {
            blizzard.step(0.05);
            assert_eq!(blizzard.blizzard_pool_capacity(), init_cap);
            assert_eq!(blizzard.blizzard_pool.as_ptr(), init_ptr);
            let w = blizzard.wind_state();
            assert!(w.gust_surge.is_finite() && (0.0..=1.0).contains(&w.gust_surge));
            assert!(w.wind_velocity_xy.iter().all(|v| v.is_finite()));
            assert!(w.streak_roll_rad.is_finite() && w.streak_roll_rad < -0.25);
            min_surge = min_surge.min(w.gust_surge);
            max_surge = max_surge.max(w.gust_surge);
            min_roll = min_roll.min(w.streak_roll_rad);
            max_roll = max_roll.max(w.streak_roll_rad);
        }
        assert!(
            max_surge - min_surge > 0.25,
            "wind gust surge should modulate smoothly over time: min={min_surge:?} max={max_surge:?}"
        );
        assert!(
            max_roll - min_roll > 0.03,
            "wind-slanted streak roll should respond smoothly to gusts: min={min_roll:?} max={max_roll:?}"
        );

        // 3. Moving camera positions (including huge coordinates) never leave an empty snow void
        //    and strictly honor the ~70 uu horizontal near-keepout cylinder.
        let mut alpha_buf = Vec::with_capacity(MAX_AMBIENT_QUADS);
        let mut add_buf = Vec::with_capacity(MAX_AMBIENT_QUADS);
        let alpha_buf_ptr = alpha_buf.as_ptr();
        let camera_positions: [[f32; 3]; 5] = [
            [0.0, 0.0, 65.0],
            [1_450.0, -920.0, 140.0],
            [-12_800.0, 8_400.0, -320.0],
            [75_000.0, -64_000.0, 1_850.0],
            [-220_000.0, 195_000.0, 4_200.0],
        ];
        for cam in camera_positions {
            blizzard.collect_quads_into(cam, &mut alpha_buf, &mut add_buf);
            assert_eq!(alpha_buf.as_ptr(), alpha_buf_ptr, "collect_quads_into must reuse caller buffer");
            assert!(add_buf.is_empty(), "camera-only arctic blizzard must not emit warm additive dust");
            assert!(!alpha_buf.is_empty(), "camera at {cam:?} must not experience an empty snow void");
            assert!(alpha_buf.len() <= MAX_AMBIENT_QUADS);

            let mut saw_crystal = false;
            let mut saw_streak = false;
            let mut saw_gust = false;
            for q in &alpha_buf {
                assert!(q.position.iter().all(|v| v.is_finite()));
                assert!(q.color.iter().all(|v| v.is_finite()));
                assert!(q.half_size.is_finite() && q.half_size > 0.0);
                assert!(q.roll_rad.is_finite());
                let dx = f64::from(q.position[0]) - f64::from(cam[0]);
                let dy = f64::from(q.position[1]) - f64::from(cam[1]);
                let dist_xy = sqrt_f64(dx * dx + dy * dy);
                assert!(
                    dist_xy >= f64::from(SNOW_NEAR_KEEPOUT_XY),
                    "quad at {cam:?} breached near-keepout cylinder: dist_xy={dist_xy:?}"
                );
                match q.shape {
                    AmbientQuadShape::Snowflake => saw_crystal = true,
                    AmbientQuadShape::SnowGust if q.half_size <= 24.5 => {
                        saw_streak = true;
                        assert!(q.roll_rad < -0.25, "streak must be diagonally slanted: {:?}", q.roll_rad);
                    }
                    AmbientQuadShape::SnowGust => saw_gust = true,
                    other => panic!("unexpected shape in blizzard: {other:?}"),
                }
            }
            assert!(saw_crystal, "missing crystals at {cam:?}");
            assert!(saw_streak, "missing wind-slanted streaks at {cam:?}");
            assert!(saw_gust, "missing low-altitude wind gusts at {cam:?}");
        }

        // 4. Large dt and non-finite dt stay finite and bounded without reallocation.
        blizzard.step(10_000.0);
        blizzard.step(1e9);
        blizzard.step(f32::NAN);
        blizzard.step(f32::INFINITY);
        assert_eq!(blizzard.blizzard_pool.as_ptr(), init_ptr);
        assert!(blizzard.elapsed().is_finite());
        let (post_alpha, _) = blizzard.collect_quads([50_000.0, -50_000.0, 500.0]);
        assert!(!post_alpha.is_empty());
        assert!(post_alpha.iter().all(|q| q.position.iter().all(|v| v.is_finite())));

        // 5. Indoor/outdoor density modulation attenuates cleanly while keeping Sanctuary dust distinct.
        let indoor_blizzard = blizzard.clone().with_outdoor_density(0.0);
        let (in_alpha, in_add) = indoor_blizzard.collect_quads([0.0, 0.0, 65.0]);
        assert!(in_alpha.is_empty() && in_add.is_empty());

        let half_blizzard = blizzard.clone().with_outdoor_density(0.45);
        let (full_alpha, _) = blizzard.collect_quads([0.0, 0.0, 65.0]);
        let (half_alpha, _) = half_blizzard.collect_quads([0.0, 0.0, 65.0]);
        assert!(!half_alpha.is_empty());
        let full_avg_a: f32 = full_alpha.iter().map(|q| q.color[3]).sum::<f32>() / full_alpha.len() as f32;
        let half_avg_a: f32 = half_alpha.iter().map(|q| q.color[3]).sum::<f32>() / half_alpha.len() as f32;
        assert!(
            half_avg_a < full_avg_a * 0.65,
            "indoor/outdoor density should attenuate blizzard opacity: half={half_avg_a:?} full={full_avg_a:?}"
        );

        let mut sanctuary = AmbientVfxState::empty().with_weather_preset(AmbientWeatherPreset::SunlitDust);
        sanctuary.step(0.5);
        let (s_alpha, s_add) = sanctuary.collect_quads([0.0, 0.0, 65.0]);
        assert!(s_alpha.is_empty(), "Sanctuary camera weather must not emit alpha snow");
        assert!(!s_add.is_empty(), "Sanctuary camera weather must emit sunlit additive dust motes");
        for q in &s_add {
            assert_eq!(q.shape, AmbientQuadShape::DustMote);
            assert_eq!(q.blend, AmbientBlend::Additive);
            assert!(
                q.color[0] > q.color[1] && q.color[1] > q.color[2],
                "Sanctuary sunlit dust motes must keep warm golden tint: {:?}",
                q.color
            );
        }
        let sanctuary_indoors = sanctuary.with_outdoor_density(0.0);
        let (_, s_in_add) = sanctuary_indoors.collect_quads([0.0, 0.0, 65.0]);
        assert!(s_in_add.is_empty());
    }

    #[test]
    #[ignore = "reads installed Glacial_P and Sanctuary_P packages to report cooked Cascade extraction counts"]
    fn real_install_glacial_and_sanctuary_cooked_cascade_counts() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(Path::new(&root)).expect("BL2 install");
        for map_name in ["Glacial_P", "Sanctuary_P"] {
            let mut defs = DefStore::open(
                install.cooked.clone(),
                IdentityPolicy::FirstInScanOrder,
                ParityMode::Off,
            )
            .expect("DefStore");
            let mut space = ObjectSpace::new();
            let assets = SceneAssets::new(install.cooked.clone());
            let map = PackageName::parse(map_name).unwrap();
            let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect(map_name);
            let excluded = crate::movement::sanctuary::landed_excluded_levels(map_name);
            let state = AmbientVfxState::from_scene_excluding(&defs, &scene, &excluded);

            let mut with_color = 0usize;
            let mut with_alpha = 0usize;
            let mut with_size = 0usize;
            let mut with_life = 0usize;
            let mut with_rate = 0usize;
            for em in state.emitters() {
                if let Some(p) = state.emitter_cascade_profile(em) {
                    if p.color_rgb.is_some() {
                        with_color += 1;
                    }
                    if p.alpha.is_some() {
                        with_alpha += 1;
                    }
                    if p.size_uu.is_some() {
                        with_size += 1;
                    }
                    if p.lifetime_sec.is_some() {
                        with_life += 1;
                    }
                    if p.spawn_rate.is_some() {
                        with_rate += 1;
                    }
                }
            }
            println!(
                "[{map_name}] {} (matched={}/{}: color={with_color}, alpha={with_alpha}, size={with_size}, life={with_life}, rate={with_rate})",
                state.summary(),
                state.cooked_cascade_matched_count(),
                state.emitters().len(),
            );
            assert!(
                state.cooked_cascade_matched_count() > 0,
                "{map_name} must match real cooked Cascade modules"
            );
        }
    }

    #[test]
    #[ignore = "reads the installed Borderlands 2 Sanctuary_P packages"]
    fn sanctuary_discovers_real_ambient_emitters_and_produces_bounded_quads() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(Path::new(&root)).expect("BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let map = PackageName::parse("Sanctuary_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &assets, &map).expect("Sanctuary_P");

        let excluded = crate::movement::sanctuary::landed_excluded_levels("Sanctuary_P");
        let mut state = AmbientVfxState::from_scene_excluding(&defs, &scene, &excluded);
        let counts = state.counts();
        println!("{}", state.summary());
        println!(
            "discovered={} (excluded_levels={excluded:?}), inactive_skipped={}, hidden_skipped={}, unclassified_skipped={}",
            counts.total_discovered,
            counts.inactive_skipped,
            counts.hidden_skipped,
            counts.unclassified_skipped
        );

        let mut by_tpl: DetMap<(AmbientEmitterKind, String), usize> = DetMap::new();
        for em in state.emitters() {
            *by_tpl.entry((em.kind, em.template.clone())).or_insert(0) += 1;
        }
        for ((kind, tpl), n) in &by_tpl {
            println!("  [{kind:?}] {:2}x {tpl}", n);
        }

        // Verify real Sanctuary landed emitter counts discovered from the installed packages.
        assert!(counts.active_emitters() >= 30, "expected >= 30 active Sanctuary ambient emitters, got {}", counts.active_emitters());
        assert!(counts.steam >= 10, "expected >= 10 steam emitters in Sanctuary, got {}", counts.steam);
        assert!(counts.smoke >= 8, "expected >= 8 smoke stack emitters in Sanctuary, got {}", counts.smoke);
        assert!(counts.spark >= 8, "expected >= 8 spark emitters in Sanctuary, got {}", counts.spark);
        assert!(counts.holo >= 1, "expected >= 1 dome/hologram emitter in Sanctuary, got {}", counts.holo);
        assert!(counts.dust >= 6, "expected >= 6 dust emitters in Sanctuary, got {}", counts.dust);
        assert!(state.emitters().len() <= MAX_AMBIENT_EMITTERS);

        // Step and collect around Sanctuary's plaza player start.
        let plaza_eye = [8424.0, 632.0, 3850.0];
        state.step(0.25);
        let (alpha, add) = state.collect_quads(plaza_eye);
        println!(
            "plaza sample: {} alpha wisps, {} additive quads (total {} / {})",
            alpha.len(),
            add.len(),
            alpha.len() + add.len(),
            MAX_AMBIENT_QUADS
        );
        assert!(!alpha.is_empty(), "expected visible steam/smoke wisps near Sanctuary plaza");
        assert!(!add.is_empty(), "expected visible dust motes / sparks near Sanctuary plaza");
        assert!(alpha.len() + add.len() <= MAX_AMBIENT_QUADS);
    }

    #[test]
    fn biome_palettes_and_ash_ember_preset_match_cooked_biomes_with_zero_alloc_step() {
        let glacial = AmbientBiomePalette::for_map("Glacial_P");
        let ice = AmbientBiomePalette::for_map("Ice_P");
        let sanctuary = AmbientBiomePalette::for_map("Sanctuary_P");
        let volcano = AmbientBiomePalette::for_map("Boss_Volcano_P");
        let ash = AmbientBiomePalette::for_map("Ash_P.upk");

        assert_eq!(glacial.preset, AmbientWeatherPreset::ArcticBlizzard);
        assert_eq!(ice.preset, AmbientWeatherPreset::ArcticBlizzard);
        assert_eq!(sanctuary.preset, AmbientWeatherPreset::SunlitDust);
        assert_eq!(volcano.preset, AmbientWeatherPreset::AshEmber);
        assert_eq!(ash.preset, AmbientWeatherPreset::AshEmber);

        // Glacial_P carries cooked [0.75, 0.90, 1.00] snow tint and stronger wind than calmer Ice_P.
        assert_eq!(glacial.snow_rgb, COOKED_GLACIAL_SNOW_FLAKE_RGB);
        assert!(glacial.wind_speed_scale > ice.wind_speed_scale);

        // AshEmber weather preset allocates fixed pool once and steps in-place with zero reallocation.
        let mut ash_state = AmbientVfxState::ash_ember(0.90);
        assert_eq!(ash_state.weather_mode(), AmbientWeatherMode::AshEmber);
        assert_eq!(ash_state.weather_preset(), AmbientWeatherPreset::AshEmber);
        let init_cap = ash_state.ash_ember_pool_capacity();
        let init_ptr = ash_state.ash_ember_pool.as_ptr();
        assert!(init_cap >= AMBIENT_ASH_EMBER_COUNT);
        for _ in 0..80 {
            ash_state.step(0.05);
            assert_eq!(ash_state.ash_ember_pool_capacity(), init_cap);
            assert_eq!(ash_state.ash_ember_pool.as_ptr(), init_ptr);
        }
        let (alpha, add) = ash_state.collect_quads([0.0, 0.0, 65.0]);
        assert!(!alpha.is_empty(), "expected drifting volcanic ash flakes in alpha stream");
        assert!(!add.is_empty(), "expected rising glowing embers in additive stream");
        for q in &alpha {
            let peak = q.color[0].max(q.color[1]).max(q.color[2]);
            assert!(peak >= 0.14, "ash flake must honor non-black floor, got {:?}", q.color);
        }
        for q in &add {
            assert_eq!(q.shape, AmbientQuadShape::Spark);
            assert!(q.color[0] > q.color[1] && q.color[1] > q.color[2], "ember must be warm orange: {:?}", q.color);
        }
    }

    #[test]
    fn crosshair_clear_zone_clears_hip_and_ads_sightlines_and_frustum_culls_behind_camera() {
        let cam = [0.0_f32, 0.0, 65.0];
        let hip_view = CameraViewFilter::from_camera_basis(cam, [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let ads_view = hip_view.with_ads_blend(1.0);
        assert!((hip_view.forward[0] - 1.0).abs() < 1e-5);

        // Directly on the crosshair inside hip clear depth -> strictly 0.0 opacity.
        assert_eq!(evaluate_crosshair_clear_factor([120.0, 0.0, 65.0], &hip_view), 0.0);
        // Beyond hip clear depth (260 uu) -> hip stays 1.0, while ADS (420 uu clear depth) still clears it to 0.0!
        assert_eq!(evaluate_crosshair_clear_factor([260.0, 0.0, 65.0], &hip_view), 1.0);
        assert_eq!(evaluate_crosshair_clear_factor([260.0, 0.0, 65.0], &ads_view), 0.0);
        // Far peripheral snow (60 deg off-axis) stays completely visible even during ADS.
        let peripheral_hip = evaluate_crosshair_clear_factor([140.0, 240.0, 65.0], &hip_view);
        let peripheral_ads = evaluate_crosshair_clear_factor([140.0, 240.0, 65.0], &ads_view);
        assert!((peripheral_hip - 1.0).abs() < 1e-5, "peripheral hip={peripheral_hip:?}");
        assert!((peripheral_ads - 1.0).abs() < 1e-5, "peripheral ads={peripheral_ads:?}");

        // View frustum keeps forward targets and culls behind-camera targets.
        assert!(is_in_view_frustum([200.0, 0.0, 65.0], 8.0, &hip_view));
        assert!(!is_in_view_frustum([-200.0, 0.0, 65.0], 8.0, &hip_view));

        // Collect blizzard quads across hip and ADS views: zero quads inside the ADS inner clear cone,
        // zero quads behind the camera, and peripheral snow still renders cleanly.
        let mut blizzard = AmbientVfxState::arctic_blizzard(1.0);
        blizzard.step(0.45);
        let (omni_alpha, _) = blizzard.collect_quads(cam);
        let (hip_alpha, _) = blizzard.collect_quads_for_view(&hip_view);
        let (ads_alpha, _) = blizzard.collect_quads_for_view(&ads_view);

        assert!(!hip_alpha.is_empty(), "hip blizzard must still show peripheral snowfall");
        assert!(!ads_alpha.is_empty(), "ADS blizzard must still show outer peripheral snowfall");
        assert!(
            hip_alpha.len() < omni_alpha.len(),
            "view frustum culling must reduce behind-camera blizzard load: hip={:?} omni={:?}",
            hip_alpha.len(),
            omni_alpha.len()
        );
        for q in &ads_alpha {
            let dx = f64::from(q.position[0]) - f64::from(cam[0]);
            let dy = f64::from(q.position[1]) - f64::from(cam[1]);
            let dz = f64::from(q.position[2]) - f64::from(cam[2]);
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            let cos_ang = dx / dist.max(1e-6);
            assert!(
                !(dist < f64::from(CROSSHAIR_CLEAR_DIST_ADS_UU) * 0.72
                    && cos_ang >= f64::from(CROSSHAIR_CLEAR_INNER_COS_ADS)),
                "ADS crosshair inner clear-zone breached at dist={dist:?} cos_ang={cos_ang:?}"
            );
            assert!(
                is_in_view_frustum(q.position, q.half_size * 2.5, &ads_view),
                "behind-camera particle leaked past view frustum: pos={:?}",
                q.position
            );
        }

        // Rapid camera turns with pre-sized buffers perform zero reallocations on caller buffers
        // and never leave NaNs or exceed MAX_AMBIENT_QUADS.
        let mut alpha_buf = Vec::with_capacity(MAX_AMBIENT_QUADS);
        let mut add_buf = Vec::with_capacity(MAX_AMBIENT_QUADS);
        let alpha_ptr = alpha_buf.as_ptr();
        let add_ptr = add_buf.as_ptr();
        for step_i in 0..36usize {
            let yaw = (step_i as f64 / 36.0) * std::f64::consts::TAU;
            let fwd = [cos_f64(yaw) as f32, sin_f64(yaw) as f32, 0.0];
            let vf = CameraViewFilter::new(cam, fwd).with_ads_blend(0.5);
            blizzard.step(0.016);
            blizzard.collect_quads_for_view_into(&vf, &mut alpha_buf, &mut add_buf);
            assert_eq!(alpha_buf.as_ptr(), alpha_ptr);
            assert_eq!(add_buf.as_ptr(), add_ptr);
            assert!(alpha_buf.len() + add_buf.len() <= MAX_AMBIENT_QUADS);
        }
    }

    #[test]
    fn transient_ring_buffer_and_dust_pool_update_zero_alloc_and_wrap_cleanly() {
        let mut state = AmbientVfxState::empty();
        assert_eq!(state.transient_ring_capacity(), AMBIENT_TRANSIENT_RING_CAP);
        assert_eq!(state.transient_ring_len(), 0);
        let dust_cap = state.dust_pool_capacity();
        let dust_ptr = state.dust_pool.as_ptr();
        assert!(dust_cap >= AMBIENT_DUST_MOTE_COUNT);

        // Reject invalid/non-finite ring particles cleanly.
        assert!(!state.push_transient_particle(AmbientRingParticle {
            position: [f32::NAN, 0.0, 0.0],
            velocity: [0.0; 3],
            half_size: 4.0,
            roll_rad: 0.0,
            angular_vel: 0.0,
            color: [1.0, 1.0, 1.0, 0.8],
            shape: AmbientQuadShape::DustMote,
            blend: AmbientBlend::Additive,
            age: 0.0,
            duration: 1.0,
        }));
        assert_eq!(state.transient_ring_len(), 0);

        // Saturate past AMBIENT_TRANSIENT_RING_CAP -> wraps in-place without growing beyond 64.
        for i in 0..(AMBIENT_TRANSIENT_RING_CAP + 24) {
            assert!(state.push_transient_particle(AmbientRingParticle {
                position: [260.0 + i as f32, 35.0, 65.0],
                velocity: [0.0, 0.0, 12.0],
                half_size: 3.5,
                roll_rad: 0.0,
                angular_vel: 1.2,
                color: [1.5, 1.1, 0.6, 0.75],
                shape: AmbientQuadShape::DustMote,
                blend: AmbientBlend::Additive,
                age: 0.0,
                duration: 0.50,
            }));
        }
        assert_eq!(state.transient_ring_len(), AMBIENT_TRANSIENT_RING_CAP);

        for _ in 0..20 {
            state.step(0.02);
            assert_eq!(state.dust_pool_capacity(), dust_cap);
            assert_eq!(state.dust_pool.as_ptr(), dust_ptr);
        }
        assert_eq!(state.transient_ring_len(), AMBIENT_TRANSIENT_RING_CAP);
        state.step(0.10);
        state.step(0.10);
        assert_eq!(state.transient_ring_len(), 0);
    }

    #[test]
    fn flickering_dynamic_lights_zero_alloc_closest_first_and_nan_safe() {
        let emitters: Vec<AmbientEmitter> = (0..16)
            .map(|i| {
                let dist = 120.0 + (i as f32) * 80.0;
                synthetic_emitter(
                    &format!("FireBarrel_{i}"),
                    "FX_ENV_Fire.Particles.Glacial.Part_Claptrap_Furnace_Fire",
                    [dist, 0.0, 20.0],
                    AmbientEmitterKind::FireFlame,
                )
            })
            .collect();
        let state = AmbientVfxState::from_emitters(emitters, false);
        let mut out = Vec::with_capacity(MAX_AMBIENT_FLICKER_LIGHTS);
        let ptr = out.as_ptr();
        let cap = out.capacity();

        for step in 0..10 {
            state.emit_flickering_dynamic_lights([0.0, 0.0, 20.0], step as f32 * 0.08, &mut out);
            assert_eq!(out.len(), MAX_AMBIENT_FLICKER_LIGHTS);
            assert_eq!(out.as_ptr(), ptr, "must reuse caller buffer with zero reallocs");
            assert_eq!(out.capacity(), cap);
            for w in out.windows(2) {
                assert!(w[0].position[0] <= w[1].position[0]);
            }
            for l in &out {
                assert!(!l.is_static_baked);
                assert!(l.is_valid());
                assert!(l.color[0] > l.color[1] && l.color[1] > l.color[2]);
            }
        }

        // Non-finite camera clears cleanly; non-finite elapsed degrades to finite baseline.
        state.emit_flickering_dynamic_lights([f32::NAN, 0.0, 0.0], 1.0, &mut out);
        assert!(out.is_empty());
        state.emit_flickering_dynamic_lights([0.0, 0.0, 20.0], f32::NAN, &mut out);
        assert_eq!(out.len(), MAX_AMBIENT_FLICKER_LIGHTS);
        assert!(out.iter().all(|l| l.is_valid()));
    }
}
