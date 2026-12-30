//! Owner: lane G2-TEXTURED-SKINNED-GPU (Track G Wave 1), upgraded by lane P2-ANIMSEQ-AND-3D-PHASELOCK (Track P
//! Wave 1), lane WA4-ELEMENTAL-VFX-AND-3D-GROUND-LOOT, and lane WB-8-COMBAT-IMPACT-VFX. Self-contained
//! `wgpu 30.0.1` clean-room VFX renderer for glowing and alpha-blended 3D gameplay effects:
//! - Quad pipelines: kinetic & elemental bullet tracers, muzzle flashes, surface-aware impact bursts (crimson
//!   blood splatter & mist, snow/ice puffs & crystalline chips, crackling cyan shield rings, orange-white armor
//!   ricochets, stone/wood/metal dust & sparks), Torgue gyrojet rocket exhaust & smoke trails, bounded 64-slot
//!   persistent surface impact decals (bullet holes, scorch rings, blood splats, ice cracks), ballistic tumbling
//!   brass shell casings, expanding elemental nova burst rings, enemy status DoT particles, and Borderlands rarity
//!   loot pillars (`Depth32Float`, reverse-Z `Greater`, depth-write OFF, additive & alpha blending).
//! - 3D Phaselock vortex pipeline: procedural 3D UV-sphere inner energy core, two counter-rotating tilted 3D
//!   toroidal energy tether rings, and outer translucent containment bubble sphere with animated WGSL Fresnel and
//!   helical Siren plasma bands (`Depth32Float`, reverse-Z `GreaterEqual`, depth-write OFF, tuned additive blending).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-08-07-native-animseq-and-3d-phaselock.md`.
//!
//! **Status: UNVERIFIED.** Procedural quad shapes, beam widths, elemental HDR palettes, surface impact particle
//! profiles, persistent decal ring buffer timings/shapes, rocket smoke plumes, brass casing ballistics, nova ring
//! expansions, status-tick particle drift, spark trajectories, colours, fade timings, and the 3D Phaselock vortex
//! mesh/shader are clean-room host visual approximations; Borderlands 2's Cascade particle systems, DecalMaterials,
//! and shaders are not read here (AGENTS.md rule 7).

use ow_core::num::{atan2_f64, cos_f64, exp_f64, ln_f64, sin_f64, sqrt_f64, tan_f64};
use wgpu::util::DeviceExt;

use crate::ambient_vfx::{
    AmbientQuad, AmbientQuadShape, AmbientVfxState, CameraViewFilter, CookedGlacialWeatherTextures,
    CookedWeatherTexture, MAX_AMBIENT_QUADS, MAX_SCREEN_SNOW_SPLATS, ScreenSnowSplat,
};
use crate::frame::Mat4;
use crate::loadout::WeaponFamily;
use crate::loot::LootBeamVisual;
use crate::render::{DEPTH_FORMAT, FRONT_FACE, supports_scene_target};

/// Maximum real-time frame delta-time step (seconds, `UNVERIFIED` dt-spike clamp) used by
/// [`VfxState::step_clamped`] so frame hitches never skip entire bursts in a single tick.
pub const VFX_MAX_FRAME_DT_S: f32 = 0.1;

/// Hard cap on simultaneously rendered VFX quads so dynamic GPU vertex uploads stay strictly bounded.
pub const MAX_VFX_QUADS: usize = 1024;
/// Maximum vertices corresponding to [`MAX_VFX_QUADS`].
pub const MAX_VFX_VERTICES: usize = MAX_VFX_QUADS * 4;
/// Maximum `u32` indices corresponding to [`MAX_VFX_QUADS`].
pub const MAX_VFX_INDICES: usize = MAX_VFX_QUADS * 6;
/// Explicit per-category CPU particle budgets enforced on [`VfxState`] to guarantee bounded memory and
/// zero unbounded growth during sustained firefights (**UNVERIFIED** host budgets).
pub const MAX_TRACERS: usize = MAX_VFX_QUADS / 2;
pub const MAX_MUZZLE_FLASHES: usize = 64;
pub const MAX_SPARKS: usize = MAX_VFX_QUADS;
pub const MAX_CASINGS: usize = 128;
pub const MAX_BURST_RINGS: usize = MAX_VFX_QUADS / 4;
pub const MAX_TENDRILS: usize = MAX_VFX_QUADS / 2;
pub const MAX_ACID_CLOUDS: usize = 16;
pub const MAX_HEALING_ORBS: usize = MAX_SWEET_RELEASE_ORBS * 4;
pub const MAX_STATUS_PARTICLES: usize = 256;
pub const MAX_COMBAT_ALPHA_PARTICLES: usize = MAX_VFX_QUADS;
/// Bytes per quad VFX vertex: `position: vec3<f32>` (12) + `uv: vec2<f32>` (8) + `color: vec4<f32>` (16) +
/// `style: vec2<f32>` (8).
pub const VFX_VERTEX_BYTES: usize = 44;
/// Exact BL2 classic `HeightFogComponent` inscattering scale `1.0 / ln(2.0)` (matches `render/shaders.rs`).
pub const VFX_HEIGHT_FOG_INV_LN2: f32 = 1.442_695_04;
/// Classic UE3 height-fog slab lower Z bound (uu; matches `render/shaders.rs`).
pub const VFX_FOG_SLAB_BOTTOM_Z: f32 = -262_144.0;
/// Finite linear HDR safety ceiling for VFX fog inscatter and decal lighting (matches `render/shaders.rs`;
/// **UNVERIFIED** against running `Borderlands2.exe`).
pub const VFX_FOG_HDR_SAFETY_CEILING: f32 = 16.0;
/// Bytes of the quad & weather VFX globals uniform (`view_proj: mat4x4<f32>` + 8 x `vec4<f32>` = 192 bytes,
/// strictly 16-byte WGSL aligned).
pub const VFX_QUAD_GLOBALS_BYTES: u64 = 192;
const GLOBALS_BYTES: u64 = VFX_QUAD_GLOBALS_BYTES;
const _: () = assert!(VFX_QUAD_GLOBALS_BYTES == 64 + 8 * 16);
const _: () = assert!(VFX_QUAD_GLOBALS_BYTES % 16 == 0);

/// Bytes per 3D Phaselock vortex vertex: `position: vec3<f32>` (12) + `normal: vec3<f32>` (12) +
/// `uv: vec2<f32>` (8) + `part: f32` (4).
pub const PHASELOCK_VERTEX_BYTES: usize = 36;
/// Bytes of the 3D Phaselock uniform (`view_proj` 64 + `center_radius` 16 + `camera_time` 16 + `color_alpha` 16 +
/// `anim_params` 16 + `fog_color_max` 16 + `fog_params` 16 + `fog_extra` 16 = 176 bytes, strictly 16-byte aligned).
pub const VFX_PHASELOCK_UNIFORM_BYTES: u64 = 176;
const PHASELOCK_UNIFORM_BYTES: u64 = VFX_PHASELOCK_UNIFORM_BYTES;
const _: () = assert!(VFX_PHASELOCK_UNIFORM_BYTES == 128 + 3 * 16);
const _: () = assert!(VFX_PHASELOCK_UNIFORM_BYTES % 16 == 0);

/// Atmospheric HeightFog parameters applied to world-space translucent VFX quads, cooked SubUV
/// weather sprites, persistent surface decals, and the 3D Phaselock vortex.
///
/// Defaults to disabled (`max_opacity = 0.0`, `density = 0.0`) so existing callers that do not
/// call [`VfxRenderer::set_atmosphere_fog`] observe exact identity (`T = 1.0`, zero inscatter).
/// Matches BL2's `INV_LN2` classic slab and `exp2` exponential height fog math (`render/shaders.rs`);
/// VFX pass atmospheric integration remains **UNVERIFIED** against running `Borderlands2.exe`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct VfxAtmosphereFog {
    /// Linear HDR fog inscatter RGB (`LightColor * LightBrightness`).
    pub color_rgb: [f32; 3],
    /// Maximum fog opacity in `[0.0, 1.0]` (`0.0` disables fog completely).
    pub max_opacity: f32,
    /// Fog density (`1/uu` for exponential fog, or per-uu attenuation for classic slab fog; `<= 0.0` disables).
    pub density: f32,
    /// World-space fog reference height Z (uu).
    pub height_z: f32,
    /// Exponential vertical falloff rate (`1/uu`, `>= 0.0`). Ignored in classic slab mode.
    pub height_falloff: f32,
    /// Distance from camera (uu) before fog begins accumulating (`>= 0.0`).
    pub start_distance: f32,
    /// Optional classic slab extinction distance (uu; `<= 0.0` disables hard cutoff).
    pub extinction_distance: f32,
    /// `true` = classic UE3 height-slab fog; `false` = exponential height fog (`exp2` + `INV_LN2`).
    pub is_slab: bool,
}

impl VfxAtmosphereFog {
    /// Returns a finite-guarded, range-clamped copy safe for CPU reference evaluation and GPU upload.
    pub fn sanitized(self) -> Self {
        let clean_c = |v: f32| if v.is_finite() { v.clamp(0.0, VFX_FOG_HDR_SAFETY_CEILING) } else { 0.0 };
        let clean_pos = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
        let clean_finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let max_opacity = if self.max_opacity.is_finite() { self.max_opacity.clamp(0.0, 1.0) } else { 0.0 };
        let density = if self.density.is_finite() && self.density > 0.0 {
            if self.is_slab { self.density.min(0.999_999) } else { self.density.min(1.0) }
        } else {
            0.0_f32 // disabled
        };
        Self {
            color_rgb: [
                clean_c(self.color_rgb[0]),
                clean_c(self.color_rgb[1]),
                clean_c(self.color_rgb[2]),
            ],
            max_opacity,
            density,
            height_z: clean_finite(self.height_z),
            height_falloff: clean_pos(self.height_falloff).min(1.0),
            start_distance: clean_pos(self.start_distance),
            extinction_distance: clean_pos(self.extinction_distance),
            is_slab: self.is_slab,
        }
    }

    /// True when atmospheric fog can attenuate fragments (`max_opacity > 0.0 && density > 0.0`).
    pub fn is_active(&self) -> bool {
        let s = self.sanitized();
        s.max_opacity > 0.0 && s.density > 0.0
    }
}

/// Local sun/sky hemisphere lighting and directional shadow visibility applied to persistent
/// surface decals (`BulletHole` 22, `ScorchRing` 23, `BloodSplat` 24, `IceCrack` 25,
/// `SnowFootprint` 30).
///
/// Defaults to `enabled = false` (exact identity `[1.0, 1.0, 1.0]`) so existing callers that do
/// not call [`VfxRenderer::set_decal_lighting`] see zero behavior change.
///
/// **Status: UNVERIFIED** clean-room host-side lighting approximation for surface decals;
/// Borderlands 2's `DecalMaterial` lightmap/SHM sampling is not read here (AGENTS.md rule 7).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VfxDecalLighting {
    /// Direction toward the dominant directional sun light (normalized on upload/eval).
    pub sun_dir: [f32; 3],
    /// Linear RGB directional sun irradiance.
    pub sun_color_rgb: [f32; 3],
    /// Linear RGB upper-hemisphere sky ambient irradiance.
    pub sky_color_rgb: [f32; 3],
    /// Linear RGB lower-hemisphere ground bounce irradiance.
    pub ground_color_rgb: [f32; 3],
    /// Directional shadow visibility in `[0.0, 1.0]` (`1.0` = fully sunlit, `0.0` = in cliff/indoor shadow).
    pub shadow_visibility: f32,
    /// Minimum ambient floor multiplier in `[0.0, 1.0]` preventing pitch-black decals in deep shadow.
    pub min_ambient_floor: f32,
    /// Enables decal lighting modulation (`false` = exact identity `[1.0, 1.0, 1.0]`).
    pub enabled: bool,
}

impl Default for VfxDecalLighting {
    fn default() -> Self {
        Self {
            sun_dir: [0.0, 0.0, 1.0],
            sun_color_rgb: [0.0, 0.0, 0.0],
            sky_color_rgb: [1.0, 1.0, 1.0],
            ground_color_rgb: [1.0, 1.0, 1.0],
            shadow_visibility: 1.0,
            min_ambient_floor: 0.0,
            enabled: false,
        }
    }
}

impl VfxDecalLighting {
    /// Returns a finite-guarded, range-clamped copy with normalized `sun_dir`.
    pub fn sanitized(self) -> Self {
        let clean_c = |v: f32| if v.is_finite() { v.clamp(0.0, VFX_FOG_HDR_SAFETY_CEILING) } else { 0.0 };
        let sun_dir_f64 = normalize_or_default(self.sun_dir, [0.0, 0.0, 1.0]);
        let shadow_visibility = if self.shadow_visibility.is_finite() { self.shadow_visibility.clamp(0.0, 1.0) } else { 1.0 };
        let min_ambient_floor = if self.min_ambient_floor.is_finite() { self.min_ambient_floor.clamp(0.0, 1.0) } else { 0.0 };
        Self {
            sun_dir: [
                sun_dir_f64[0] as f32,
                sun_dir_f64[1] as f32,
                sun_dir_f64[2] as f32,
            ],
            sun_color_rgb: [
                clean_c(self.sun_color_rgb[0]),
                clean_c(self.sun_color_rgb[1]),
                clean_c(self.sun_color_rgb[2]),
            ],
            sky_color_rgb: [
                clean_c(self.sky_color_rgb[0]),
                clean_c(self.sky_color_rgb[1]),
                clean_c(self.sky_color_rgb[2]),
            ],
            ground_color_rgb: [
                clean_c(self.ground_color_rgb[0]),
                clean_c(self.ground_color_rgb[1]),
                clean_c(self.ground_color_rgb[2]),
            ],
            shadow_visibility,
            min_ambient_floor,
            enabled: self.enabled,
        }
    }

    /// Host-tuned sunlit arctic snow decal lighting preset (**UNVERIFIED** host approximation)
    /// allowing `shadow_visibility` (`0.0` in cliff/indoor shadows vs `1.0` on sunlit snow) to
    /// naturally darken snow footprints and bullet impacts in shadow.
    pub fn sunlit_snow_preset(sun_dir: [f32; 3], shadow_visibility: f32) -> Self {
        Self {
            sun_dir,
            sun_color_rgb: [0.85, 0.80, 0.72],
            sky_color_rgb: [0.34, 0.44, 0.58],
            ground_color_rgb: [0.22, 0.28, 0.36],
            shadow_visibility,
            min_ambient_floor: 0.14,
            enabled: true,
        }
        .sanitized()
    }
}

/// Returns `true` for persistent surface decal quad shape IDs (`BulletHole` 22, `ScorchRing` 23,
/// `BloodSplat` 24, `IceCrack` 25, `SnowFootprint` 30).
pub fn is_persistent_decal_shape(shape: f32) -> bool {
    shape.is_finite() && ((shape > 21.5 && shape < 25.5) || (shape > 29.5 && shape < 30.5))
}

/// Pure-CPU reference evaluator for BL2 `INV_LN2` classic slab and `exp2` exponential HeightFog
/// transmittance `T in [0.0, 1.0]` matching `QUAD_SHADER`, `WEATHER_SUBUV_SHADER`, and
/// `PHASELOCK_SHADER` (finite-guarded; returns `1.0` when disabled, within `start_distance`, or on
/// non-finite inputs).
pub fn evaluate_vfx_height_fog_transmittance(
    camera_pos: [f32; 3],
    world_pos: [f32; 3],
    fog: &VfxAtmosphereFog,
) -> f32 {
    if !is_finite_3(camera_pos) || !is_finite_3(world_pos) {
        return 1.0;
    }
    let s = fog.sanitized();
    if s.max_opacity <= 0.0 || s.density <= 0.0 {
        return 1.0;
    }
    let dx = f64::from(world_pos[0]) - f64::from(camera_pos[0]);
    let dy = f64::from(world_pos[1]) - f64::from(camera_pos[1]);
    let dz = f64::from(world_pos[2]) - f64::from(camera_pos[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    if !dist_sq.is_finite() || dist_sq <= 0.0 {
        return 1.0;
    }
    let euclid_dist = sqrt_f64(dist_sq);
    let d_eff = (euclid_dist - f64::from(s.start_distance)).max(0.0);
    if !d_eff.is_finite() || d_eff <= 0.0 {
        return 1.0;
    }

    let eye_z = f64::from(camera_pos[2]);
    let height_z = f64::from(s.height_z);
    let min_t = (1.0 - f64::from(s.max_opacity)).clamp(0.0, 1.0);
    let inv_ln2 = f64::from(VFX_HEIGHT_FOG_INV_LN2);
    let ln2 = std::f64::consts::LN_2;

    let t_raw = if s.is_slab {
        let slab_bottom = f64::from(VFX_FOG_SLAB_BOTTOM_Z);
        if height_z <= slab_bottom {
            return 1.0;
        }
        let inv_dz = if dz.abs() < 0.001 { 1000.0 } else { 1.0 / dz };
        let t_min = ((slab_bottom - eye_z) * inv_dz).clamp(0.0, 1.0);
        let t_max = ((height_z - eye_z) * inv_dz).clamp(0.0, 1.0);
        let path = (t_max - t_min).abs() * d_eff;
        if !path.is_finite() || path <= 0.0 {
            return 1.0;
        }
        if s.extinction_distance > 0.0 && path >= f64::from(s.extinction_distance) {
            return min_t as f32;
        }
        let one_minus_d = (1.0 - f64::from(s.density).min(0.999_999)).max(1e-6);
        let k = ln_f64(one_minus_d) * inv_ln2;
        let exp_arg = (path * k).max(-60.0);
        exp_f64(exp_arg * ln2).clamp(0.0, 1.0)
    } else {
        let hf = f64::from(s.height_falloff).max(0.0);
        let cam_arg = ((eye_z - height_z) * hf * inv_ln2).clamp(-20.0, 20.0);
        let d_cam = f64::from(s.density) * exp_f64(-cam_arg * ln2);
        let a = (dz * hf).clamp(-20.0, 20.0);
        let i_line = if a.abs() < 1e-4 { 1.0 } else { (1.0 - exp_f64(-(a * inv_ln2) * ln2)) / a };
        let tau = (d_eff * d_cam * i_line).max(0.0);
        let tau_log2 = (tau * inv_ln2).min(40.0);
        exp_f64(-tau_log2 * ln2).clamp(0.0, 1.0)
    };

    if !t_raw.is_finite() {
        return 1.0;
    }
    (t_raw.max(min_t).clamp(0.0, 1.0)) as f32
}

/// Applies atmospheric HeightFog transmittance `transmittance` to linear HDR `rgb`:
/// - Additive VFX (`is_additive == true`): `rgb * T`
/// - Alpha-blended VFX / weather / decals (`is_additive == false`): `rgb * T + fog_inscatter * (1.0 - T)`
///
/// Finite-guarded and clamped non-negative.
pub fn apply_vfx_atmosphere_fog(
    rgb: [f32; 3],
    transmittance: f32,
    fog: &VfxAtmosphereFog,
    is_additive: bool,
) -> [f32; 3] {
    let t = if transmittance.is_finite() { transmittance.clamp(0.0, 1.0) } else { 1.0 };
    let clean_in = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let r = clean_in(rgb[0]);
    let g = clean_in(rgb[1]);
    let b = clean_in(rgb[2]);
    if is_additive {
        [r * t, g * t, b * t]
    } else {
        let insc = fog.sanitized().color_rgb;
        let one_minus_t = 1.0 - t;
        [
            r * t + insc[0] * one_minus_t,
            g * t + insc[1] * one_minus_t,
            b * t + insc[2] * one_minus_t,
        ]
    }
}

/// Pure-CPU reference evaluator for persistent surface decal sun/sky hemisphere lighting and
/// directional shadow visibility matching `QUAD_SHADER::eval_decal_lighting` (**UNVERIFIED**
/// host-side tuning). Returns exact `[1.0, 1.0, 1.0]` when `!lighting.enabled`.
pub fn evaluate_decal_lighting(lighting: &VfxDecalLighting, surface_normal: [f32; 3]) -> [f32; 3] {
    if !lighting.enabled {
        return [1.0, 1.0, 1.0];
    }
    let l = lighting.sanitized();
    let n = normalize_or_default(surface_normal, [0.0, 0.0, 1.0]);
    let hemi_t = (n[2] * 0.5 + 0.5).clamp(0.0, 1.0) as f32;
    let ndotl = (n[0] * f64::from(l.sun_dir[0])
        + n[1] * f64::from(l.sun_dir[1])
        + n[2] * f64::from(l.sun_dir[2]))
    .clamp(0.0, 1.0) as f32;
    let sun_weight = ndotl * l.shadow_visibility;
    let mut out = [0.0_f32; 3];
    for i in 0..3 {
        let amb = l.ground_color_rgb[i] + (l.sky_color_rgb[i] - l.ground_color_rgb[i]) * hemi_t;
        let lit = amb + l.sun_color_rgb[i] * sun_weight;
        out[i] = lit.max(l.min_ambient_floor);
    }
    out
}

/// Modulates a surface decal's base linear RGB by [`evaluate_decal_lighting`] (**UNVERIFIED**).
pub fn apply_decal_lighting(
    base_rgb: [f32; 3],
    surface_normal: [f32; 3],
    lighting: &VfxDecalLighting,
) -> [f32; 3] {
    let mult = evaluate_decal_lighting(lighting, surface_normal);
    let clean = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    [
        clean(base_rgb[0]) * mult[0],
        clean(base_rgb[1]) * mult[1],
        clean(base_rgb[2]) * mult[2],
    ]
}

/// Pure-CPU reference evaluator for optional soft-particle depth feathering:
/// `smoothstep(0.0, soft_range_uu, z_scene_uu - z_frag_uu)` (**UNVERIFIED** host approximation).
///
/// Returns `1.0` (exact identity) when `soft_range_uu <= 0.0` or non-finite, or when either depth
/// input is non-finite. Returns `0.0` when `z_scene_uu <= z_frag_uu`.
pub fn evaluate_soft_particle_fade(z_scene_uu: f32, z_frag_uu: f32, soft_range_uu: f32) -> f32 {
    if !soft_range_uu.is_finite()
        || soft_range_uu <= 0.0
        || !z_scene_uu.is_finite()
        || !z_frag_uu.is_finite()
    {
        return 1.0;
    }
    let t = ((z_scene_uu - z_frag_uu) / soft_range_uu).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Returns the WGSL source of the quad VFX shader (`QUAD_SHADER`) for validation and inspection.
pub const fn quad_shader_wgsl() -> &'static str {
    QUAD_SHADER
}

/// Returns the WGSL source of the cooked SubUV weather shader (`WEATHER_SUBUV_SHADER`) for validation.
pub const fn weather_subuv_shader_wgsl() -> &'static str {
    WEATHER_SUBUV_SHADER
}

/// Returns the WGSL source of the 3D Phaselock vortex shader (`PHASELOCK_SHADER`) for validation.
pub const fn phaselock_shader_wgsl() -> &'static str {
    PHASELOCK_SHADER
}

/// Default bullet tracer lifetime in seconds (**UNVERIFIED** host approximation, ~0.125 s).
pub const DEFAULT_TRACER_DURATION: f32 = 0.125;
/// Default bullet tracer half-width in uu (**UNVERIFIED** host approximation).
pub const DEFAULT_TRACER_HALF_WIDTH: f32 = 2.05;
/// Default linear RGB colour for bullet tracers (**UNVERIFIED** host approximation).
pub const DEFAULT_TRACER_COLOR: [f32; 3] = [3.2, 2.35, 0.90];

/// Default muzzle flash lifetime in seconds (**UNVERIFIED** host approximation, ~0.048 s).
pub const DEFAULT_MUZZLE_FLASH_DURATION: f32 = 0.048;
/// Default linear RGB warm-amber muzzle flash colour (**UNVERIFIED** host approximation).
pub const DEFAULT_MUZZLE_FLASH_COLOR: [f32; 3] = [3.8, 2.25, 0.65];

/// Default impact spark burst lifetime in seconds (**UNVERIFIED** host approximation, ~0.18 s).
pub const DEFAULT_SPARK_DURATION: f32 = 0.18;
/// Default linear RGB warm-gold impact spark colour (**UNVERIFIED** host approximation).
pub const DEFAULT_SPARK_COLOR: [f32; 3] = [3.0, 1.85, 0.55];
/// Number of spark quads spawned per impact (**UNVERIFIED** host approximation).
const SPARKS_PER_IMPACT: usize = 8;
/// Downward gravity applied to impact sparks in uu/s^2 (**UNVERIFIED** host approximation).
const SPARK_GRAVITY: f32 = 420.0;

/// Default Siren purple/magenta linear RGB tint for Maya's Phaselock vortex (**UNVERIFIED** host approximation).
pub const DEFAULT_PHASELOCK_COLOR: [f32; 3] = [0.82, 0.20, 1.0];
/// Installed `LiftActionSkill.BubbleFXScale` divisor (`DrawScale = Bounds.SphereRadius / 66.7`;
/// confirmed in game 2026-10-03 on three bullymong variants, `docs/verification/PHASELOCK_STOCK_DATA.md` Round 5).
pub const PHASELOCK_BUBBLE_BASE_RADIUS_UU: f32 = 66.7;
/// Real-game-confirmed visible Phaselock rim radius per `DrawScale` unit (`48.6 uu`, mean of `47.6 / 48.6 / 49.5 uu`
/// measured across baby/adult/ranged bullymong captures; `docs/verification/PHASELOCK_STOCK_DATA.md` Round 5).
pub const PHASELOCK_RIM_RADIUS_PER_DRAW_SCALE_UU: f32 = 48.6;
/// Stock `LiftActionSkill.LiftDuration` in seconds (confirmed live 2026-10-02 & 2026-10-21;
/// `docs/verification/PHASELOCK_STOCK_DATA.md`).
pub const PHASELOCK_LIFT_DURATION_SEC: f32 = 0.7;
/// Stock `LiftActionSkill.LockFadeOutTime` outro duration in seconds (confirmed live 2026-10-02;
/// `docs/verification/PHASELOCK_STOCK_DATA.md`).
pub const PHASELOCK_LOCK_FADE_OUT_SEC: f32 = 1.1;
/// Stock `Default__LiftActionSkill.ReleaseBufferTime` in seconds (confirmed live 2026-11-12;
/// `docs/verification/PHASELOCK_STOCK_DATA.md`).
pub const PHASELOCK_RELEASE_BUFFER_SEC: f32 = 1.0;
/// Stock `Default__PhaseLockDefinition.DropTime` in seconds (`docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED**).
pub const PHASELOCK_DROP_TIME_SEC: f32 = 0.5;
/// Stock `Default__PhaseLockDefinition.HeightFromGround` lift offset in uu (`docs/verification/PHASELOCK_STOCK_DATA.md`,
/// **UNVERIFIED**).
pub const PHASELOCK_HEIGHT_FROM_GROUND_UU: f32 = 200.0;
/// Stock `LiftActionSkill.LiftSnapTimePct` (`0.5`; first half of lift duration, **UNVERIFIED**).
pub const PHASELOCK_LIFT_SNAP_TIME_PCT: f32 = 0.5;
/// Stock `LiftActionSkill.LiftSnapHeightPct` (`0.5`; half of lift height reached at snap time, **UNVERIFIED**).
pub const PHASELOCK_LIFT_SNAP_HEIGHT_PCT: f32 = 0.5;
/// Stock `LiftActionSkill.LiftBobAmplitude` in uu (`30.0`, smoothed by `VInterpTo` speed `1.0`; confirmed live
/// 2026-10-02 with RMS 0.001 uu over 435 frames, `docs/verification/NATIVE_PHASELOCK_TARGETING.md` section 5).
pub const PHASELOCK_BOB_AMPLITUDE_UU: f32 = 30.0;
/// Stock `LiftActionSkill.LiftBobFrequency` (`0.5`, giving a `4.0 s` period via `sin(t * 0.5 * pi)`; confirmed live
/// 2026-10-02, `docs/verification/NATIVE_PHASELOCK_TARGETING.md` section 5).
pub const PHASELOCK_BOB_FREQUENCY_HZ: f32 = 0.5;
/// Stock `VInterpTo` smoothing speed (`1.0 / s`) applied to `GetBobLocation` (confirmed live 2026-10-02;
/// `docs/verification/NATIVE_PHASELOCK_TARGETING.md` section 5).
pub const PHASELOCK_BOB_VINTERP_SPEED: f32 = 1.0;
/// Stock `LiftActionSkill.BubbleFXIntroTime` in seconds (`0.2 s`; `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md`
/// section 4, **UNVERIFIED**).
pub const PHASELOCK_BUBBLE_INTRO_TIME_SEC: f32 = 0.2;
/// Stock `LiftActionSkill.BubbleFXOutroOverlapTime` in seconds (`0.2 s`;
/// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 4, **UNVERIFIED**).
pub const PHASELOCK_BUBBLE_OUTRO_OVERLAP_SEC: f32 = 0.2;
/// Stock `LiftActionSkill.MissTraceDistance` in uu for miss impact placement (`docs/verification/PHASELOCK_STOCK_DATA.md`,
/// **UNVERIFIED**).
pub const PHASELOCK_MISS_TRACE_DISTANCE_UU: f32 = 1024.0;
/// Default duration (seconds) of the Phaselock `SphereCollapse` ramp before release
/// (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md`, **UNVERIFIED**).
pub const PHASELOCK_COLLAPSE_DURATION_SEC: f32 = 2.0;
/// Maximum `SphereCollapse` parameter value reached at release (`0.0 -> 0.75`;
/// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md`, **UNVERIFIED**).
pub const PHASELOCK_MAX_COLLAPSE_VALUE: f32 = 0.75;
/// Procedural outer containment bubble mesh radius multiplier in [`build_phaselock_vortex_mesh`].
const PHASELOCK_OUTER_BUBBLE_MESH_RADIUS: f32 = 1.48;
/// Maximum homing Sweet Release healing orbs spawned per kill (Maya rank 1..=5; **UNVERIFIED** host visual cap).
pub const MAX_SWEET_RELEASE_ORBS: usize = 5;
/// Swirling billboard clusters emitted per active Cloud Kill corrosive cloud (**UNVERIFIED** host approximation).
const ACID_CLOUD_BILLBOARDS: usize = 6;
/// Linear RGB palette for Phaselock iridescent magenta/violet arcs (**UNVERIFIED** host approximation).
pub const PHASELOCK_TENDRIL_MAGENTA_RGB: [f32; 3] = [1.95, 0.35, 2.95];
/// Linear RGB palette for Phaselock / Converge electric cyan arcs (**UNVERIFIED** host approximation).
pub const PHASELOCK_TENDRIL_CYAN_RGB: [f32; 3] = [0.32, 2.05, 3.15];
/// Linear RGB palette for Converge purple-cyan singularity pull (**UNVERIFIED** host approximation).
pub const CONVERGE_PULL_RGB: [f32; 3] = [1.45, 0.65, 3.20];
/// Linear RGB palette for Cloud Kill acidic lime-green corrosive mist (**UNVERIFIED** host approximation).
pub const CLOUD_KILL_ACID_RGB: [f32; 3] = [0.85, 3.15, 0.24];
/// Linear RGB palette for Sweet Release homing magenta-pink healing orbs (**UNVERIFIED** host approximation).
pub const SWEET_RELEASE_ORB_RGB: [f32; 3] = [2.85, 0.52, 2.15];
/// First-person Phaselock hand-FX notify offset in seconds (`Phase_Lock_Lift` `AnimNotify_UseBehavior` ->
/// `PlayPhaselockHandFXFirstPerson`; confirmed live `0.25-0.49 s` hand flash/orb in
/// `docs/verification/REALGAME_GROUND_TRUTH.md` & `docs/verification/PHASELOCK_STOCK_DATA.md`).
pub const PHASELOCK_HAND_FX_NOTIFY_SEC: f32 = 0.25;
/// First-person Phaselock miss-fizzle hand notify offset in seconds (`Phase_Lock_Fail`;
/// `docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED** live).
pub const PHASELOCK_MISS_HAND_FX_NOTIFY_SEC: f32 = 0.05;
/// Elapsed time in seconds where Maya's Phaselock target burst and lift reach peak (`0.75-1.00 s` target
/// burst & lift peak confirmed live in `docs/verification/REALGAME_GROUND_TRUTH.md`).
pub const PHASELOCK_LIFT_PEAK_SEC: f32 = 1.0;
/// Base `LiftActionSkill.LockDuration` attribute value in seconds before Suspension (`5.0 s`; confirmed live
/// 2026-10-02 in `docs/verification/PHASELOCK_STOCK_DATA.md`).
pub const PHASELOCK_BASE_LOCK_ATTRIBUTE_SEC: f32 = 5.0;
/// Live-confirmed visible Phaselock hold window in seconds from `0.25 s` cast flash through `~5.5 s`
/// pre-release halo (`docs/verification/REALGAME_GROUND_TRUTH.md` & `docs/verification/ACTION_SKILL_HUD.md`).
pub const PHASELOCK_BASE_VISIBLE_LOCK_SEC: f32 = 5.5;
/// Base Phaselock total active skill duration (`LiftDuration 0.7 s + LockDuration 5.0 s = 5.7 s`; live-confirmed
/// `ReleaseTarget` at `5.730-5.743 s` in `docs/verification/PHASELOCK_STOCK_DATA.md` &
/// `docs/verification/ACTION_SKILL_HUD.md`).
pub const PHASELOCK_BASE_SKILL_DURATION_SEC: f32 =
    PHASELOCK_LIFT_DURATION_SEC + PHASELOCK_BASE_LOCK_ATTRIBUTE_SEC;
/// Base Maya Phaselock cooldown in seconds (`13.0 s` pool draining at `1.0/s` after `ReleaseTarget`, ready at
/// `~18.73 s`; confirmed live in `docs/verification/ACTION_SKILL_HUD.md` &
/// `docs/verification/PHASELOCK_STOCK_DATA.md`).
pub const PHASELOCK_COOLDOWN_SEC: f32 = 13.0;
/// Per-grade Suspension duration bonus in seconds (`+0.5 s` per grade `0..=5`; cooked `GD_Siren_Streaming_SF.upk`,
/// `docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED** live).
pub const PHASELOCK_SUSPENSION_BONUS_PER_GRADE_SEC: f32 = 0.5;
/// Phaselock diminishing-returns duration multiplier (`0.6x`; `docs/verification/PHASELOCK_STOCK_DATA.md`,
/// **UNVERIFIED** live).
pub const PHASELOCK_DIMINISHING_RETURNS_SCALE: f32 = 0.6;
/// Cooked `PhaseLockIntroLifetime` target burst intro duration in seconds (`0.25 s`;
/// `docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED** live).
pub const PHASELOCK_INTRO_LIFETIME_SEC: f32 = 0.25;
/// Cooked Converge behavior provider delay in seconds (`1.25 s`; `docs/verification/PHASELOCK_STOCK_DATA.md`,
/// **UNVERIFIED** live).
pub const PHASELOCK_CONVERGE_DELAY_SEC: f32 = 1.25;
/// Cooked Helios behavior provider delay in seconds (`0.75 s`; `docs/verification/PHASELOCK_STOCK_DATA.md`,
/// **UNVERIFIED** live).
pub const PHASELOCK_HELIOS_DELAY_SEC: f32 = 0.75;
/// Staggered interval in seconds between cooked `Part_Ruin_Pulses` Slag (`+0.0 s`), Shock (`+1.0 s`), and
/// Corrosive (`+2.0 s`) emitters (`GD_Siren_Streaming_SF.upk`, **UNVERIFIED** live).
pub const PHASELOCK_RUIN_PULSE_INTERVAL_SEC: f32 = 1.0;
/// Cooked `Phaselock_TatooGlow` first-person tattoo glow duration in seconds (`1.0 s`;
/// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md`, **UNVERIFIED** live).
pub const PHASELOCK_TATTOO_GLOW_DURATION_SEC: f32 = 1.0;
/// Stock `PhaselockLight` point-light radius (uu) and peak brightness (`500.0 uu`, `4.0`;
/// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 4, **UNVERIFIED** live).
pub const PHASELOCK_LIGHT_RADIUS_UU: f32 = 500.0;
pub const PHASELOCK_LIGHT_BRIGHTNESS: f32 = 4.0;
/// Linear HDR RGB palette for Sub-Sequence seeking violet-cobalt orb (informed by cooked `Part_Subsequence`,
/// **UNVERIFIED** host HDR fit).
pub const SUB_SEQUENCE_ORB_RGB: [f32; 3] = [1.55, 0.72, 3.65];
/// Linear HDR RGB palette for the live-confirmed `4.7-5.2 s` bright cyan-white Phaselock shrinking release ring
/// (`docs/verification/REALGAME_GROUND_TRUTH.md` & cooked `Part_SirenASEnemyOrbEnd`, **UNVERIFIED** HDR fit).
pub const PHASELOCK_RELEASE_CYAN_RGB: [f32; 3] = [0.48, 2.95, 3.85];
/// Linear HDR RGB palette for the live-confirmed `5.3-5.5 s` faint wider violet pre-drop halo
/// (`docs/verification/REALGAME_GROUND_TRUTH.md`, **UNVERIFIED** HDR fit).
pub const PHASELOCK_RELEASE_HALO_VIOLET_RGB: [f32; 3] = [1.28, 0.44, 2.55];
/// Linear RGB palette for Maya's **Thoughtlock** magenta/violet psychic shift (**UNVERIFIED** host tuning).
pub const THOUGHTLOCK_MAGENTA_VIOLET_RGB: [f32; 3] = [1.45, 0.14, 1.35];
/// Hard upper bound on vertices generated by any procedural 3D Phaselock mesh (**UNVERIFIED** host cap).
pub const PHASELOCK_MAX_MESH_VERTICES: usize = 8_192;
/// Hard upper bound on triangle-list indices generated by any procedural 3D Phaselock mesh (**UNVERIFIED** host cap).
pub const PHASELOCK_MAX_MESH_INDICES: usize = 49_152;

/// Status-effect DoT tick interval in seconds (`0.33 s`; `docs/verification/NATIVE_STATUS_EFFECTS_APPLY_AND_PHASELOCK.md`
/// section 2.4, **UNVERIFIED** live).
pub const STATUS_DOT_TICK_CADENCE_SEC: f32 = 0.33;
/// Cooked `Status_Incendiary` base duration in seconds (`5.0 s`; `Startup.upk`, **UNVERIFIED** live).
pub const STATUS_INCENDIARY_DURATION_SEC: f32 = 5.0;
/// Cooked `Status_Corrosive` base duration in seconds (`8.0 s`; `Startup.upk`, **UNVERIFIED** live).
pub const STATUS_CORROSIVE_DURATION_SEC: f32 = 8.0;
/// Cooked `Status_Shock` base duration in seconds (`2.0 s`; `Startup.upk`, **UNVERIFIED** live).
pub const STATUS_SHOCK_DURATION_SEC: f32 = 2.0;
/// Host base visual duration in seconds for Slag coat (`Status_Amp`, scaled by player count in game; **UNVERIFIED**).
pub const STATUS_SLAG_BASE_DURATION_SEC: f32 = 8.0;

/// Ballistic brass shell casing lifetime in seconds (from cooked `Assault_Shells` in
/// `docs/verification/WEAPON_VISUALS.md`; host visual presentation remains **UNVERIFIED**).
pub const DEFAULT_CASING_DURATION: f32 = 0.35;
/// World-space vertical gravity acceleration applied to ejected shell casings in uu/s^2
/// (midpoint of cooked `Assault_Shells` `-650..-400 cm/s^2`; **UNVERIFIED**).
pub const CASING_GRAVITY_Z_UU_S2: f32 = -525.0;
/// Cooked `Assault_Shells` ejection velocity bounds `(x_fwd, y_right, z_up)` in uu/s
/// (`docs/verification/WEAPON_VISUALS.md`; socket orientation fit remains **UNVERIFIED**).
pub const CASING_VEL_X_RANGE_UU_S: (f32, f32) = (125.0, 225.0);
pub const CASING_VEL_Y_RANGE_UU_S: (f32, f32) = (100.0, 140.0);
pub const CASING_VEL_Z_RANGE_UU_S: (f32, f32) = (120.0, 175.0);
/// Warm metallic brass HDR linear RGB colour for ejected shell casings (**UNVERIFIED** host approximation).
const DEFAULT_CASING_COLOR: [f32; 3] = [2.35, 1.82, 0.62];
/// Crimson plastic shotgun shell hull HDR linear RGB colour (**UNVERIFIED** host approximation).
pub const SHOTGUN_HULL_COLOR: [f32; 3] = [2.25, 0.34, 0.24];
/// Heavy sniper rifle brass HDR linear RGB colour (**UNVERIFIED** host approximation).
const SNIPER_CASING_COLOR: [f32; 3] = [2.55, 1.98, 0.70];

/// Default expanding elemental nova burst ring lifetime in seconds (**UNVERIFIED** host approximation).
pub const DEFAULT_BURST_RING_DURATION: f32 = 0.34;
/// Number of radial elemental ember/arc quads spawned per elemental burst (**UNVERIFIED** host approximation).
const SPARKS_PER_BURST: usize = 16;

/// Default elemental status-tick particle lifetime in seconds (**UNVERIFIED** host approximation).
pub const DEFAULT_STATUS_PARTICLE_DURATION: f32 = 0.48;
/// Number of status-tick particles spawned per tick around an afflicted target (**UNVERIFIED** host approximation).
const STATUS_PARTICLES_PER_TICK: usize = 4;

/// Combat elemental family for tinted tracers, muzzle flashes, impact sparks, skill novas, and enemy status ticks.
///
/// **Status: UNVERIFIED** clean-room host HDR linear RGB palette approximation.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VfxElement {
    #[default]
    Kinetic,
    Fire,
    Shock,
    Corrosive,
    Explosive,
    Slag,
}

impl VfxElement {
    /// Alias for [`VfxElement::Kinetic`] for callers referring to non-elemental weapons as `Physical`.
    #[allow(non_upper_case_globals)]
    pub const Physical: Self = Self::Kinetic;

    /// Distinct HDR linear RGB signature matching BL2's iconic elemental tints (**UNVERIFIED** host palette).
    pub const fn element_color_rgb(self) -> [f32; 3] {
        match self {
            VfxElement::Kinetic => DEFAULT_TRACER_COLOR,
            VfxElement::Fire => [3.40, 1.15, 0.22],
            VfxElement::Shock => [0.35, 2.25, 3.60],
            VfxElement::Corrosive => [0.95, 3.20, 0.28],
            VfxElement::Explosive => [3.60, 2.35, 0.32],
            VfxElement::Slag => [2.15, 0.38, 3.50],
        }
    }

    /// Hotter HDR muzzle-flash tint for [`Self`] (**UNVERIFIED** host palette).
    pub const fn muzzle_color_rgb(self) -> [f32; 3] {
        match self {
            VfxElement::Kinetic => DEFAULT_MUZZLE_FLASH_COLOR,
            VfxElement::Fire => [3.80, 1.45, 0.30],
            VfxElement::Shock => [0.55, 2.60, 3.90],
            VfxElement::Corrosive => [1.20, 3.50, 0.40],
            VfxElement::Explosive => [3.95, 2.65, 0.45],
            VfxElement::Slag => [2.50, 0.62, 3.85],
        }
    }

    /// Parses a case-insensitive elemental tag (e.g. `"fire"`, `"incendiary"`, `"shock"`, `"corrosive"`,
    /// `"explosive"`, `"slag"`), defaulting to [`VfxElement::Kinetic`].
    pub fn from_name(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "fire" | "incendiary" | "burn" => VfxElement::Fire,
            "shock" | "electric" | "electrocute" => VfxElement::Shock,
            "corrosive" | "corrode" | "acid" => VfxElement::Corrosive,
            "explosive" | "blast" => VfxElement::Explosive,
            "slag" | "slagged" => VfxElement::Slag,
            _ => VfxElement::Kinetic,
        }
    }
}

/// Distinct elemental death FX profile for killed enemies (**UNVERIFIED** clean-room host
/// visual approximation; Borderlands 2's death particle archetypes and dissolve timings are not
/// read here, AGENTS.md rule 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ElementalDeathKind {
    /// Rising orange/charcoal embers, soot scorch puff, and warm ember ring.
    IncendiaryAsh,
    /// Jagged cyan electric arcs, blue-white ozone flash, and shock ring.
    ShockElectrocute,
    /// Bubbling neon-green acid vapor, low puddle mist, and sputtering acid droplets.
    CorrosiveMelt,
    /// Violet crystalline slag shatter shards, dark-purple smoke, and violet ring.
    SlagShatter,
    /// Warm blast flash, heavy debris smoke, and explosive shrapnel burst.
    ExplosiveGib,
}

impl ElementalDeathKind {
    /// Maps this death FX kind to its base [`VfxElement`].
    pub const fn to_vfx_element(self) -> VfxElement {
        match self {
            ElementalDeathKind::IncendiaryAsh => VfxElement::Fire,
            ElementalDeathKind::ShockElectrocute => VfxElement::Shock,
            ElementalDeathKind::CorrosiveMelt => VfxElement::Corrosive,
            ElementalDeathKind::SlagShatter => VfxElement::Slag,
            ElementalDeathKind::ExplosiveGib => VfxElement::Explosive,
        }
    }

    /// Host dissolve duration in seconds (`1.1..=1.6 s`, **UNVERIFIED** clean-room approximation).
    pub const fn dissolve_duration_sec(self) -> f32 {
        match self {
            ElementalDeathKind::IncendiaryAsh => 1.45,
            ElementalDeathKind::ShockElectrocute => 1.25,
            ElementalDeathKind::CorrosiveMelt => 1.60,
            ElementalDeathKind::SlagShatter => 1.35,
            ElementalDeathKind::ExplosiveGib => 1.10,
        }
    }

    /// Per-element emissive rim tint (linear RGB, **UNVERIFIED** clean-room host palette).
    pub const fn rim_color_rgb(self) -> [f32; 3] {
        match self {
            ElementalDeathKind::IncendiaryAsh => [3.20, 0.95, 0.18],
            ElementalDeathKind::ShockElectrocute => [0.35, 2.35, 3.80],
            ElementalDeathKind::CorrosiveMelt => [0.85, 3.10, 0.22],
            ElementalDeathKind::SlagShatter => [2.10, 0.35, 3.45],
            ElementalDeathKind::ExplosiveGib => [3.50, 1.85, 0.32],
        }
    }
}

/// Alias naming [`VfxState`] as a bounded VFX pool for Wave 14+ callers.
pub type VfxPool = VfxState;

/// Returns the HDR linear RGB palette for `element` (**UNVERIFIED** host palette).
pub const fn element_color_rgb(element: VfxElement) -> [f32; 3] {
    element.element_color_rgb()
}

/// Fixed capacity of the persistent surface impact decal ring buffer (**UNVERIFIED** host polish).
pub const MAX_IMPACT_DECALS: usize = 64;
/// Lifetime in seconds for persistent surface impact decals (**UNVERIFIED** host polish).
pub const DECAY_LIFETIME_SEC: f32 = 18.0;
/// Smooth fade-out window in seconds over the end of an impact decal's lifetime (**UNVERIFIED** host polish).
pub const IMPACT_DECAL_FADE_OUT_SEC: f32 = 3.0;
/// Lifetime in seconds for snow footprint decals before smooth fade-out completes (**UNVERIFIED** host polish).
pub const SNOW_FOOTPRINT_LIFETIME_SEC: f32 = 12.0;
/// Half-extent radius in uu for an oriented snow boot footprint decal (**UNVERIFIED** host polish).
pub const SNOW_FOOTPRINT_RADIUS_UU: f32 = 12.0;
/// Lateral half-stance offset in uu separating alternating left/right snow footprints (**UNVERIFIED** host polish).
pub const SNOW_FOOTPRINT_STANCE_HALF_WIDTH_UU: f32 = 8.0;
/// Subtly darkened snow-blue indent RGB tint for snow footprints (**UNVERIFIED** host polish).
pub const SNOW_FOOTPRINT_COLOR_RGB: [f32; 3] = [0.24, 0.36, 0.52];
/// World-space offset along the hit surface normal in uu to prevent Z-fighting (**UNVERIFIED** host polish).
pub const IMPACT_DECAL_NORMAL_BIAS_UU: f32 = 1.5;
/// Default warm-amber linear HDR exhaust core tint for Torgue gyrojets & rockets (**UNVERIFIED** host approximation).
const DEFAULT_ROCKET_FLAME_RGB: [f32; 3] = [3.40, 1.75, 0.35];

/// Surface material category for surface-aware combat impact VFX (crimson blood splatter, snow/ice puffs,
/// crackling shield rings, armor ricochets, and material-appropriate dust/sparks).
///
/// **Status: UNVERIFIED** clean-room host visual approximation; Borderlands 2's `PhysicalMaterial` /
/// `ImpactEffect` lookup tables are not read here (AGENTS.md rule 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ImpactSurfaceKind {
    #[default]
    Metal,
    Stone,
    Rock,
    Snow,
    Ice,
    Flesh,
    Armor,
    Shield,
    Wood,
}

impl ImpactSurfaceKind {
    /// Suggested persistent surface decal kind for a static impact on `self` (`None` for energy shields;
    /// **UNVERIFIED** host polish).
    pub const fn default_decal_kind(self) -> Option<ImpactDecalKind> {
        match self {
            ImpactSurfaceKind::Flesh => Some(ImpactDecalKind::BloodSplat),
            ImpactSurfaceKind::Snow | ImpactSurfaceKind::Ice => Some(ImpactDecalKind::IceCrack),
            ImpactSurfaceKind::Metal
            | ImpactSurfaceKind::Stone
            | ImpactSurfaceKind::Rock
            | ImpactSurfaceKind::Armor
            | ImpactSurfaceKind::Wood => Some(ImpactDecalKind::BulletHole),
            ImpactSurfaceKind::Shield => None,
        }
    }
}

/// Procedural surface impact decal style for the bounded 64-slot persistent decal ring buffer.
///
/// **Status: UNVERIFIED** clean-room host polish; Borderlands 2's `DecalMaterial` assets are not read here.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImpactDecalKind {
    BulletHole,
    ScorchRing,
    BloodSplat,
    IceCrack,
    SnowFootprint,
}

/// Physical projectile visual archetype for [`VfxState::spawn_projectile_trail_fx`]
/// (`UNVERIFIED` clean-room host visual presentation).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProjectileVfxKind {
    /// Torgue rocket-propelled explosive gyrojet (pistol / AR / shotgun): blazing yellow-orange core
    /// orb + fiery exhaust ribbon + expanding smoky-grey smoke puffs.
    TorgueGyrojet,
    /// Rocket launcher warhead: large HDR warhead glow + bright thruster ribbon + heavy smoke contrail.
    Rocket,
    /// Thrown ballistic grenade: bright pulsing fuse orb + elemental trail streak + subtle smoke wisp.
    Grenade,
    /// Tediore reload-thrown spinning weapon: glowing tumbling cross-beams + fiery core + exhaust trail.
    TedioreThrow,
    /// E-Tech dart / plasma caster / Maliwan elemental bolt: vivid glowing elemental orb + plasma tail.
    EtechPlasma,
    /// Standard kinetic/elemental light bullet: glowing tracer streak + crisp tip glow.
    BulletTracer,
}

const SHAPE_TRACER: f32 = 0.0;
const SHAPE_MUZZLE: f32 = 1.0;
const SHAPE_SPARK: f32 = 2.0;
const SHAPE_LOOT_BEAM: f32 = 3.0;
#[allow(dead_code)]
const SHAPE_LOOT_GEM: f32 = 4.0;
const SHAPE_SMOKE_WISP: f32 = 5.0;
const SHAPE_DUST_MOTE: f32 = 6.0;
const SHAPE_HOLO_WISP: f32 = 7.0;
const SHAPE_CASING: f32 = 8.0;
const SHAPE_NOVA_RING: f32 = 9.0;
const SHAPE_STATUS: f32 = 10.0;
const SHAPE_SNOWFLAKE: f32 = 11.0;
const SHAPE_SNOW_GUST: f32 = 12.0;
const SHAPE_FLAME_WISP: f32 = 13.0;
const SHAPE_DRIP: f32 = 14.0;
const SHAPE_BEACON_FLARE: f32 = 15.0;
const SHAPE_GROUND_SHADOW: f32 = 16.0;
const SHAPE_TENDRIL_ARC: f32 = 17.0;
const SHAPE_ACID_CLOUD: f32 = 18.0;
const SHAPE_HEALING_ORB: f32 = 19.0;
const SHAPE_BLOOD_SPLATTER: f32 = 20.0;
const SHAPE_SHIELD_RING: f32 = 21.0;
const SHAPE_DECAL_BULLET_HOLE: f32 = 22.0;
const SHAPE_DECAL_SCORCH_RING: f32 = 23.0;
const SHAPE_DECAL_BLOOD_SPLAT: f32 = 24.0;
const SHAPE_DECAL_ICE_CRACK: f32 = 25.0;
const SHAPE_SLAG_CRYSTAL: f32 = 26.0;
const SHAPE_SHOCK_ARC: f32 = 27.0;
const SHAPE_CRIT_STAR: f32 = 28.0;
const SHAPE_PHASELOCK_RELEASE_RING: f32 = 29.0;
const SHAPE_DECAL_SNOW_FOOTPRINT: f32 = 30.0;
const SHAPE_SPOTLIGHT_CONE: f32 = 31.0;

const _: () = assert!(MAX_AMBIENT_QUADS <= MAX_VFX_QUADS);
const _: () = assert!(MAX_IMPACT_DECALS <= MAX_VFX_QUADS);

const PART_CORE_SPHERE: f32 = 0.0;
const PART_RING_A: f32 = 1.0;
const PART_RING_B: f32 = 2.0;
const PART_OUTER_BUBBLE: f32 = 3.0;

const WEATHER_SUBUV_SHADER: &str = r#"
struct Globals {
    view_proj: mat4x4<f32>,
    // xyz = camera world eye (uu), w = fog_start_distance (uu)
    camera_fog_start: vec4<f32>,
    // xyz = linear HDR fog inscatter RGB, w = fog_max_opacity [0, 1] (0 disables fog)
    fog_color_max: vec4<f32>,
    // x = fog_density, y = fog_height_z, z = fog_height_falloff, w = fog_extinction_distance
    fog_params: vec4<f32>,
    // x = fog_is_slab (1/0), y = decal_lighting_enabled (1/0), z = decal_shadow_visibility, w = decal_min_ambient_floor
    flags_decal: vec4<f32>,
    // xyz = unit sun direction (toward sun), w = soft_particle_range_uu (<= 0 disables)
    sun_dir_soft: vec4<f32>,
    // xyz = linear sun direct RGB, w = soft_near_fade_start_uu (<= 0 disables)
    decal_sun_rgb: vec4<f32>,
    // xyz = linear sky hemisphere RGB, w = reserved (0.0)
    decal_sky_rgb: vec4<f32>,
    // xyz = linear ground bounce RGB, w = reserved (0.0)
    decal_ground_rgb: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

@group(1) @binding(0) var snow_flakes_tex: texture_2d<f32>;
@group(1) @binding(1) var snow_panner_tex: texture_2d<f32>;
@group(1) @binding(2) var snow_screen_tex: texture_2d<f32>;
@group(1) @binding(3) var snow_dissipate_tex: texture_2d<f32>;
@group(1) @binding(4) var weather_sampler: sampler;

const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;
const FOG_HDR_SAFETY_CEILING: f32 = 16.0;

fn sanitize_fog_rgb(c: vec3<f32>) -> vec3<f32> {
    let r = select(0.0, min(c.r, FOG_HDR_SAFETY_CEILING), c.r >= 0.0 && c.r <= 3.0e38);
    let g = select(0.0, min(c.g, FOG_HDR_SAFETY_CEILING), c.g >= 0.0 && c.g <= 3.0e38);
    let b = select(0.0, min(c.b, FOG_HDR_SAFETY_CEILING), c.b >= 0.0 && c.b <= 3.0e38);
    return vec3<f32>(r, g, b);
}

fn eval_height_fog_transmittance(world_pos: vec3<f32>) -> f32 {
    let max_opacity = clamp(globals.fog_color_max.w, 0.0, 1.0);
    let density = globals.fog_params.x;
    if (!(max_opacity > 0.0) || !(density > 0.0 && density <= 3.0e38)) {
        return 1.0;
    }
    let to_frag = world_pos - globals.camera_fog_start.xyz;
    let euclid_dist = length(to_frag);
    let start_dist = max(globals.camera_fog_start.w, 0.0);
    let d_eff = max(euclid_dist - start_dist, 0.0);
    if (!(d_eff > 0.0 && d_eff <= 3.0e38)) {
        return 1.0;
    }
    let eye_z = globals.camera_fog_start.z;
    let dz = to_frag.z;
    let height_z = globals.fog_params.y;
    let min_t = 1.0 - max_opacity;

    if (globals.flags_decal.x > 0.5) {
        if (height_z <= SLAB_BOTTOM_Z) {
            return 1.0;
        }
        let safe_dz = select(dz, 0.001, abs(dz) < 0.001);
        let inv_dz = select(1.0 / safe_dz, 1000.0, abs(dz) < 0.001);
        let t_min = clamp((SLAB_BOTTOM_Z - eye_z) * inv_dz, 0.0, 1.0);
        let t_max = clamp((height_z - eye_z) * inv_dz, 0.0, 1.0);
        let path = abs(t_max - t_min) * d_eff;
        if (!(path > 0.0)) {
            return 1.0;
        }
        let ext_dist = globals.fog_params.w;
        if (ext_dist > 0.0 && path >= ext_dist) {
            return min_t;
        }
        let k = log2(max(1.0 - min(density, 0.999999), 1e-6));
        let t_raw = clamp(exp2(max(path * k, -60.0)), 0.0, 1.0);
        return max(t_raw, min_t);
    }

    let hf = max(globals.fog_params.z, 0.0);
    let d_cam = density * exp2(-clamp((eye_z - height_z) * hf * INV_LN2, -20.0, 20.0));
    let a = clamp(dz * hf, -20.0, 20.0);
    let a_safe = select(a, 1.0, abs(a) < 1e-4);
    let i_line = select((1.0 - exp2(-a_safe * INV_LN2)) / a_safe, 1.0, abs(a) < 1e-4);
    let tau = max(d_eff * d_cam * i_line, 0.0);
    let t_raw = clamp(exp2(-min(tau * INV_LN2, 40.0)), 0.0, 1.0);
    return max(t_raw, min_t);
}

// Optional soft-particle depth feathering (`smoothstep(0.0, soft_range_uu, z_scene - z_frag)`;
// UNVERIFIED host approximation, returns exact 1.0 identity when soft_range_uu <= 0.0).
fn eval_soft_particle_fade(z_scene_uu: f32, z_frag_uu: f32, soft_range_uu: f32) -> f32 {
    if (!(soft_range_uu > 0.0 && soft_range_uu <= 3.0e38)) {
        return 1.0;
    }
    return smoothstep(0.0, soft_range_uu, z_scene_uu - z_frag_uu);
}

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // x: 0.0 = 4x4 Snow_Flakes_Dif, 1.0 = 8x4 Snow_Panner_Dif (linear blend),
    //    2.0 = 4x4 Snow_FlakesScreen_Dif + Snow_Dissipate_Mask, 3.0 = analytic screen snow splat fallback
    // y: SubUV frame (for x=0/1) or tile_idx + melt * 0.98 (for x=2/3)
    @location(3) style: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) @interpolate(flat) style: vec2<f32>,
    @location(3) world_pos: vec3<f32>,
};

@vertex
fn vs_world(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = globals.view_proj * vec4<f32>(v.position, 1.0);
    out.uv = v.uv;
    out.color = v.color;
    out.style = v.style;
    out.world_pos = v.position;
    return out;
}

@vertex
fn vs_screen(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    // Place camera-lens snow splats strictly inside clip depth near the reverse-Z near clip plane
    // (`z = 0.999`; UNVERIFIED host lens-overlay depth constant) paired with
    // `CompareFunction::Always` and `depth_write_enabled: Some(false)` so lens splats bypass world
    // depth testing cleanly in `post_ink_translucent` and never clip into nearby walls or snow.
    out.clip = vec4<f32>(v.position.x, v.position.y, 0.999, 1.0);
    out.uv = v.uv;
    out.color = v.color;
    out.style = v.style;
    out.world_pos = globals.camera_fog_start.xyz;
    return out;
}

fn subuv_coords(local_uv: vec2<f32>, frame_idx: u32, cols: u32, rows: u32) -> vec2<f32> {
    let total = cols * rows;
    let idx = frame_idx % total;
    let col = f32(idx % cols);
    let row = f32(idx / cols);
    // Inset slightly inside each atlas cell so bilinear filtering never bleeds neighboring tiles.
    // Flip Y so NDC/quad bottom (-1) maps to texture bottom (1) and top (+1) maps to top (0).
    let pad = 0.025;
    let u01 = clamp(
        vec2<f32>(local_uv.x * 0.5 + 0.5, 0.5 - local_uv.y * 0.5),
        vec2<f32>(pad),
        vec2<f32>(1.0 - pad),
    );
    return vec2<f32>((col + u01.x) / f32(cols), (row + u01.y) / f32(rows));
}

@fragment
fn fs_weather(in: VertexOut) -> @location(0) vec4<f32> {
    let mode = in.style.x;
    let uv = in.uv;
    let r = length(uv);
    let edge_feather = 1.0 - smoothstep(0.72, 1.0, r);
    var rgb = in.color.rgb;
    var out_alpha = 0.0;

    if (mode < 0.5) {
        // 4x4 Snow_Flakes_Dif random SubUV tile (PF_DXT1 luminance-masked sprite):
        // tighten radial feather & luma ramp so close snowflakes stay crisp windblown flecks
        // instead of bloated fuzzy 6-pointed asterisks (UNVERIFIED host calibration).
        let tile = u32(max(floor(in.style.y), 0.0)) % 16u;
        let tex_uv = subuv_coords(uv, tile, 4u, 4u);
        let sample_rgb = textureSample(snow_flakes_tex, weather_sampler, tex_uv).rgb;
        let luma = max(sample_rgb.r, max(sample_rgb.g, sample_rgb.b));
        let flake_feather = 1.0 - smoothstep(0.32, 0.86, r);
        let mask = smoothstep(0.18, 0.72, luma) * flake_feather;
        out_alpha = clamp(mask * in.color.a, 0.0, 1.0);
        rgb = in.color.rgb * mix(vec3<f32>(0.82), vec3<f32>(1.08), luma);
    } else {
        // 8x4 Snow_Panner_Dif linear-blended SubUV blowing snow gust (PSUVIM_Linear_Blend).
        let f_wrap = in.style.y - 32.0 * floor(in.style.y / 32.0);
        let f0 = u32(max(floor(f_wrap), 0.0)) % 32u;
        let f1 = (f0 + 1u) % 32u;
        let frac = fract(max(f_wrap, 0.0));
        let uv0 = subuv_coords(uv, f0, 8u, 4u);
        let uv1 = subuv_coords(uv, f1, 8u, 4u);
        let s0 = textureSample(snow_panner_tex, weather_sampler, uv0).rgb;
        let s1 = textureSample(snow_panner_tex, weather_sampler, uv1).rgb;
        let blended = mix(s0, s1, frac);
        let luma = max(blended.r, max(blended.g, blended.b));
        let mask = smoothstep(0.05, 0.62, luma) * edge_feather;
        out_alpha = clamp(mask * in.color.a, 0.0, 1.0);
        rgb = in.color.rgb * mix(vec3<f32>(0.85), vec3<f32>(1.06), luma);
    }

    let dist_cam = length(in.world_pos - globals.camera_fog_start.xyz);
    let soft_fade = select(1.0, eval_soft_particle_fade(dist_cam, globals.decal_sun_rgb.w, globals.sun_dir_soft.w), globals.decal_sun_rgb.w > 0.0);
    out_alpha = clamp(out_alpha * soft_fade, 0.0, 1.0);
    if (out_alpha <= 0.004) {
        discard;
    }

    let fog_t = eval_height_fog_transmittance(in.world_pos);
    let fog_inscatter = sanitize_fog_rgb(globals.fog_color_max.xyz);
    let fogged_rgb = max(rgb, vec3<f32>(0.0)) * fog_t + fog_inscatter * (1.0 - fog_t);
    return vec4<f32>(fogged_rgb, out_alpha);
}

@fragment
fn fs_screen_splat(in: VertexOut) -> @location(0) vec4<f32> {
    let uv = in.uv;
    let r = length(uv);
    if (r >= 1.0) {
        discard;
    }
    let tile = u32(max(floor(in.style.y), 0.0)) % 16u;
    let melt = clamp(fract(max(in.style.y, 0.0)) / 0.98, 0.0, 1.0);
    // Soft outer feather so lens-edge frost specks melt smoothly instead of hard-edged paper cutouts (UNVERIFIED).
    let edge_feather = 1.0 - smoothstep(0.35, 0.92, r);

    if (in.style.x < 2.5) {
        // Cooked 4x4 Snow_FlakesScreen_Dif eroded smoothly by Snow_Dissipate_Mask.
        let splat_uv = subuv_coords(uv, tile, 4u, 4u);
        let mask_uv = clamp(
            vec2<f32>(uv.x * 0.5 + 0.5, 0.5 - uv.y * 0.5),
            vec2<f32>(0.0),
            vec2<f32>(1.0),
        );
        let splat_rgb = textureSample(snow_screen_tex, weather_sampler, splat_uv).rgb;
        let diss_rgb = textureSample(snow_dissipate_tex, weather_sampler, mask_uv).rgb;
        let splat_luma = max(splat_rgb.r, max(splat_rgb.g, splat_rgb.b));
        let diss_luma = max(diss_rgb.r, max(diss_rgb.g, diss_rgb.b));
        let erode = smoothstep(melt - 0.14, melt + 0.18, diss_luma);
        let mask = smoothstep(0.14, 0.78, splat_luma) * erode * edge_feather;
        // Host-tuned lens-splat alpha ceiling (0.18; UNVERIFIED against running game).
        let out_alpha = clamp(mask * in.color.a, 0.0, 0.18);
        if (out_alpha <= 0.004) {
            discard;
        }
        return vec4<f32>(in.color.rgb, out_alpha);
    } else {
        // Analytic lens-edge frost mist fallback when cooked weather textures are absent
        // (soft radial mist speck with zero 6-point star lobes; UNVERIFIED host calibration).
        let core = (1.0 - smoothstep(0.08, 0.72, r)) * (1.0 - melt * 0.92);
        // Host-tuned analytic lens-splat alpha ceiling (0.16; UNVERIFIED against running game).
        let out_alpha = clamp(core * edge_feather * in.color.a, 0.0, 0.16);
        if (out_alpha <= 0.004) {
            discard;
        }
        return vec4<f32>(in.color.rgb, out_alpha);
    }
}
"#;

const QUAD_SHADER: &str = r#"
struct Globals {
    view_proj: mat4x4<f32>,
    // xyz = camera world eye (uu), w = fog_start_distance (uu)
    camera_fog_start: vec4<f32>,
    // xyz = linear HDR fog inscatter RGB, w = fog_max_opacity [0, 1] (0 disables fog)
    fog_color_max: vec4<f32>,
    // x = fog_density, y = fog_height_z, z = fog_height_falloff, w = fog_extinction_distance
    fog_params: vec4<f32>,
    // x = fog_is_slab (1/0), y = decal_lighting_enabled (1/0), z = decal_shadow_visibility, w = decal_min_ambient_floor
    flags_decal: vec4<f32>,
    // xyz = unit sun direction (toward sun), w = soft_particle_range_uu (<= 0 disables)
    sun_dir_soft: vec4<f32>,
    // xyz = linear sun direct RGB, w = soft_near_fade_start_uu (<= 0 disables)
    decal_sun_rgb: vec4<f32>,
    // xyz = linear sky hemisphere RGB, w = reserved (0.0)
    decal_sky_rgb: vec4<f32>,
    // xyz = linear ground bounce RGB, w = reserved (0.0)
    decal_ground_rgb: vec4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;
const FOG_HDR_SAFETY_CEILING: f32 = 16.0;

fn sanitize_fog_rgb(c: vec3<f32>) -> vec3<f32> {
    let r = select(0.0, min(c.r, FOG_HDR_SAFETY_CEILING), c.r >= 0.0 && c.r <= 3.0e38);
    let g = select(0.0, min(c.g, FOG_HDR_SAFETY_CEILING), c.g >= 0.0 && c.g <= 3.0e38);
    let b = select(0.0, min(c.b, FOG_HDR_SAFETY_CEILING), c.b >= 0.0 && c.b <= 3.0e38);
    return vec3<f32>(r, g, b);
}

fn eval_height_fog_transmittance(world_pos: vec3<f32>) -> f32 {
    let max_opacity = clamp(globals.fog_color_max.w, 0.0, 1.0);
    let density = globals.fog_params.x;
    if (!(max_opacity > 0.0) || !(density > 0.0 && density <= 3.0e38)) {
        return 1.0;
    }
    let to_frag = world_pos - globals.camera_fog_start.xyz;
    let euclid_dist = length(to_frag);
    let start_dist = max(globals.camera_fog_start.w, 0.0);
    let d_eff = max(euclid_dist - start_dist, 0.0);
    if (!(d_eff > 0.0 && d_eff <= 3.0e38)) {
        return 1.0;
    }
    let eye_z = globals.camera_fog_start.z;
    let dz = to_frag.z;
    let height_z = globals.fog_params.y;
    let min_t = 1.0 - max_opacity;

    if (globals.flags_decal.x > 0.5) {
        if (height_z <= SLAB_BOTTOM_Z) {
            return 1.0;
        }
        let safe_dz = select(dz, 0.001, abs(dz) < 0.001);
        let inv_dz = select(1.0 / safe_dz, 1000.0, abs(dz) < 0.001);
        let t_min = clamp((SLAB_BOTTOM_Z - eye_z) * inv_dz, 0.0, 1.0);
        let t_max = clamp((height_z - eye_z) * inv_dz, 0.0, 1.0);
        let path = abs(t_max - t_min) * d_eff;
        if (!(path > 0.0)) {
            return 1.0;
        }
        let ext_dist = globals.fog_params.w;
        if (ext_dist > 0.0 && path >= ext_dist) {
            return min_t;
        }
        let k = log2(max(1.0 - min(density, 0.999999), 1e-6));
        let t_raw = clamp(exp2(max(path * k, -60.0)), 0.0, 1.0);
        return max(t_raw, min_t);
    }

    let hf = max(globals.fog_params.z, 0.0);
    let d_cam = density * exp2(-clamp((eye_z - height_z) * hf * INV_LN2, -20.0, 20.0));
    let a = clamp(dz * hf, -20.0, 20.0);
    let a_safe = select(a, 1.0, abs(a) < 1e-4);
    let i_line = select((1.0 - exp2(-a_safe * INV_LN2)) / a_safe, 1.0, abs(a) < 1e-4);
    let tau = max(d_eff * d_cam * i_line, 0.0);
    let t_raw = clamp(exp2(-min(tau * INV_LN2, 40.0)), 0.0, 1.0);
    return max(t_raw, min_t);
}

// Host-side sun/sky hemisphere lighting + directional shadow visibility for persistent surface decals
// (shapes 22..=25, 30; UNVERIFIED against running Borderlands2.exe; returns exact 1.0 when disabled).
fn eval_decal_lighting(surface_normal: vec3<f32>) -> vec3<f32> {
    if (globals.flags_decal.y < 0.5) {
        return vec3<f32>(1.0, 1.0, 1.0);
    }
    let n_len = length(surface_normal);
    let n = select(vec3<f32>(0.0, 0.0, 1.0), surface_normal / max(n_len, 1e-6), n_len > 1e-6);
    let sun_len = length(globals.sun_dir_soft.xyz);
    let sun_dir = select(vec3<f32>(0.0, 0.0, 1.0), globals.sun_dir_soft.xyz / max(sun_len, 1e-6), sun_len > 1e-6);
    let hemi_t = clamp(n.z * 0.5 + 0.5, 0.0, 1.0);
    let sky = sanitize_fog_rgb(globals.decal_sky_rgb.xyz);
    let ground = sanitize_fog_rgb(globals.decal_ground_rgb.xyz);
    let sun_col = sanitize_fog_rgb(globals.decal_sun_rgb.xyz);
    let shadow_vis = clamp(globals.flags_decal.z, 0.0, 1.0);
    let min_floor = clamp(globals.flags_decal.w, 0.0, 1.0);
    let ambient_rgb = mix(ground, sky, hemi_t);
    let ndotl = clamp(dot(n, sun_dir), 0.0, 1.0);
    let direct_rgb = sun_col * (ndotl * shadow_vis);
    return max(ambient_rgb + direct_rgb, vec3<f32>(min_floor));
}

// Optional soft-particle depth feathering (`smoothstep(0.0, soft_range_uu, z_scene - z_frag)`;
// UNVERIFIED host approximation, returns exact 1.0 identity when soft_range_uu <= 0.0).
fn eval_soft_particle_fade(z_scene_uu: f32, z_frag_uu: f32, soft_range_uu: f32) -> f32 {
    if (!(soft_range_uu > 0.0 && soft_range_uu <= 3.0e38)) {
        return 1.0;
    }
    return smoothstep(0.0, soft_range_uu, z_scene_uu - z_frag_uu);
}

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // x = shape id (0 tracer, 1 muzzle starburst, 2 impact spark, 3 loot beam, 4 loot gem,
    // 5 smoke wisp, 6 dust mote, 7 holo wisp, 8 brass casing, 9 nova ring, 10 status particle,
    // 11 snowflake crystal, 12 snow gust wisp, 13 flame plume, 14 drip droplet, 15 beacon flare,
    // 16 ground shadow, 17 Siren tendril arc, 18 Cloud Kill acid mist, 19 Sweet Release healing orb,
    // 20 blood splatter, 21 hexagonal shield ring, 22 bullet-hole decal, 23 scorch-ring decal,
    // 24 blood-splat decal, 25 ice-crack decal, 26 slag crystal facet, 27 jagged shock arc,
    // 28 critical hit 8-point starburst, 29 phaselock release cyan ring + violet halo,
    // 30 snow footprint boot indent decal, 31 additive volumetric eye spotlight cone),
    // y = animation phase / rotation angle / left-right footprint chirality
    @location(3) style: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) style: vec2<f32>,
    @location(3) world_pos: vec3<f32>,
};

@vertex
fn vs_main(v: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip = globals.view_proj * vec4<f32>(v.position, 1.0);
    // Shadow receivers can be nearly coplanar or gently undulating snow mounds at grazing
    // camera angles. Bias only ground shadow quads (shape 16) toward the camera in reverse Z,
    // retaining the shared Greater test and no depth writes (UNVERIFIED: capped at 0.025 / 12 uu
    // to clear slight terrain undulations without bleeding through vertical occluders).
    if (v.style.x > 15.5 && v.style.x < 16.5 && out.clip.w > 2.0) {
        out.clip.z *= 1.0 + min(0.025, 12.0 / out.clip.w);
    } else if (((v.style.x > 21.5 && v.style.x < 25.5) || (v.style.x > 29.5 && v.style.x < 30.5)) && out.clip.w > 2.0) {
        // Persistent surface impact & snow footprint decals (shapes 22..=25, 30) already sit +1.5 uu
        // along surface normal; add a small distance-scaled reverse-Z pull to stay Z-fighting-free (UNVERIFIED).
        out.clip.z *= 1.0 + min(0.008, 3.0 / out.clip.w);
    }
    out.uv = v.uv;
    out.color = v.color;
    out.style = v.style;
    out.world_pos = v.position;
    return out;
}

fn eval_quad_fragment(in: VertexOut, is_additive: bool) -> vec4<f32> {
    // Evaluate screen-space world-position derivatives in uniform control flow before any discard.
    let dpdx_w = dpdx(in.world_pos);
    let dpdy_w = dpdy(in.world_pos);
    let raw_n = cross(dpdx_w, dpdy_w);
    let raw_n_len = length(raw_n);
    var geom_n = select(vec3<f32>(0.0, 0.0, 1.0), raw_n / max(raw_n_len, 1e-6), raw_n_len > 1e-6);
    let to_cam_v = globals.camera_fog_start.xyz - in.world_pos;
    if (dot(geom_n, to_cam_v) < 0.0) {
        geom_n = -geom_n;
    }

    let shape = in.style.x;
    let phase = in.style.y;
    let uv = in.uv;
    let r = length(uv);
    var rgb = in.color.rgb;
    var mask = 0.0;

    if (shape < 0.5) {
        // Bullet tracer beam: hot core + bright outer glow, tapered smoothly at tail, head, and sides (UNVERIFIED).
        let core = exp(-uv.x * uv.x * 8.0);
        let glow = exp(-uv.x * uv.x * 2.2) * 0.60;
        let tail_taper = smoothstep(-1.0, -0.30, uv.y);
        let head_taper = 1.0 - smoothstep(0.75, 1.0, uv.y);
        let side_taper = 1.0 - smoothstep(0.78, 1.0, abs(uv.x));
        mask = (core + glow) * tail_taper * head_taper * side_taper;
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.98, 0.92) * 3.0, clamp(core * 0.72, 0.0, 1.0));
    } else if (shape < 1.5) {
        // Muzzle flash warm-amber starburst billboard (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let spikes_a = pow(max(abs(cos(ang * 3.0)), 1e-6), 6.0);
        let spikes_b = pow(max(abs(sin(ang * 2.0 + 0.5)), 1e-6), 8.0);
        let rays = spikes_a * 0.65 + spikes_b * 0.35;
        let core = exp(-r * r * 9.5);
        let flare = exp(-r * 2.5) * (0.42 + 0.58 * rays) * (1.0 - smoothstep(0.18, 1.0, r));
        let outer_cut = 1.0 - smoothstep(0.78, 1.0, r);
        mask = clamp(core + flare, 0.0, 1.0) * outer_cut;
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.97, 0.88) * 3.4, clamp(core * 0.78, 0.0, 1.0));
    } else if (shape < 2.5) {
        // Impact spark glow (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let core = exp(-dot(uv, uv) * 6.0);
        mask = core * (1.0 - smoothstep(0.12, 1.0, r));
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.95, 0.82) * 2.6, clamp(core * 0.6, 0.0, 1.0));
    } else if (shape < 3.5) {
        // Borderlands thin, crisp, tapered vertical rarity spire (UNVERIFIED host calibration).
        let t_h = clamp((uv.y + 1.0) * 0.5, 0.0, 1.0);
        let width_scale = mix(1.0, 0.08, t_h);
        let x_n = uv.x / max(width_scale, 0.08);
        let core = exp(-x_n * x_n * 42.0);
        let halo = exp(-x_n * x_n * 9.5) * 0.26;
        let base_flare = exp(-t_h * 9.0) * 0.35;
        let top_fade = pow(max(clamp(1.0 - t_h, 0.0, 1.0), 1e-6), 1.85);
        let bottom_fade = smoothstep(0.0, 0.03, t_h);
        let shimmer = 0.90 + 0.10 * sin(t_h * 18.0 - phase * 4.5);
        let side_fade = 1.0 - smoothstep(0.72, 1.0, abs(uv.x));
        mask = clamp((core + halo + base_flare * halo) * top_fade * bottom_fade * side_fade * shimmer, 0.0, 1.0);
        rgb = mix(in.color.rgb * 1.25, vec3<f32>(1.0, 0.99, 0.96) * 1.45, clamp(core * 0.38, 0.0, 1.0));
    } else if (shape < 4.5) {
        // Floating 3D loot pickup core gem: crisp diamond energy core + soft pulsing halo (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let diamond = abs(uv.x) + abs(uv.y);
        let core = smoothstep(0.58, 0.08, diamond);
        let halo = exp(-r * r * 4.2) * 0.55;
        let pulse = 0.90 + 0.10 * sin(phase * 5.2);
        mask = clamp((core + halo) * pulse, 0.0, 1.0) * (1.0 - smoothstep(0.45, 1.0, r));
        rgb = mix(in.color.rgb * 1.5, vec3<f32>(1.0, 0.99, 0.95) * 2.2, clamp(core * 0.65, 0.0, 1.0));
    } else if (shape < 5.5) {
        // Soft volumetric atmospheric steam/smoke wisp with procedural billow noise and feathered edge (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let radial = clamp(1.0 - smoothstep(0.12, 0.98, r), 0.0, 1.0);
        let p = uv * 2.35;
        let billow_a = 0.5 + 0.5 * sin(p.x * 2.1 + phase * 1.15) * cos(p.y * 2.3 - phase * 0.85);
        let billow_b = 0.5 + 0.5 * sin((p.x - p.y) * 3.4 - phase * 1.65) * cos((p.x + p.y) * 2.9 + phase * 1.25);
        let cloud = 0.52 + 0.32 * billow_a + 0.16 * billow_b;
        let edge_soft = pow(max(radial, 1e-6), 1.55);
        mask = clamp(edge_soft * cloud, 0.0, 1.0);
        let top_light = 0.86 + 0.18 * clamp(uv.y * 0.5 + 0.5, 0.0, 1.0);
        rgb = in.color.rgb * top_light;
    } else if (shape < 6.5) {
        // Sunlit Pandora dust mote: soft circular bokeh core + warm shimmer halo (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let core = exp(-r * r * 7.5);
        let halo = exp(-r * r * 2.6) * 0.35;
        let shimmer = 0.88 + 0.12 * sin(phase * 2.4);
        mask = clamp((core + halo) * shimmer, 0.0, 1.0) * (1.0 - smoothstep(0.35, 1.0, r));
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.96, 0.84) * 1.6, clamp(core * 0.45, 0.0, 1.0));
    } else if (shape < 7.5) {
        // Hologram / shield projector shimmer wisp: vertical glowing band with scanline ripple (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let x_fall = exp(-uv.x * uv.x * 5.2);
        let y_fall = 1.0 - smoothstep(0.18, 0.98, abs(uv.y));
        let scan = 0.72 + 0.28 * sin(uv.y * 14.0 - phase * 4.0);
        let edge = 1.0 - smoothstep(0.45, 1.0, r);
        mask = clamp(x_fall * y_fall * scan * edge, 0.0, 1.0);
        rgb = mix(in.color.rgb, vec3<f32>(0.78, 0.96, 1.0) * 1.8, clamp(x_fall * 0.45, 0.0, 1.0));
    } else if (shape < 8.5) {
        // Tumbling metallic brass shell casing silhouette with cylindrical shading & glint (UNVERIFIED).
        let ax = abs(uv.x);
        let ay = abs(uv.y);
        if (ax > 0.76 || ay > 0.34) {
            discard;
        }
        let edge_x = 1.0 - smoothstep(0.64, 0.76, ax);
        let edge_y = 1.0 - smoothstep(0.24, 0.34, ay);
        let groove = select(1.0, 0.72, uv.x < -0.48 && uv.x > -0.58);
        let cyl = 0.58 + 0.42 * cos(clamp(uv.y / 0.34, -1.0, 1.0) * 1.57);
        let glint_band = max(0.0, 1.0 - abs(uv.y - 0.08) * 5.2);
        let glint = pow(max(glint_band, 1e-6), 3.0) * (0.65 + 0.35 * abs(sin(phase * 2.0)));
        mask = clamp(edge_x * edge_y, 0.0, 1.0);
        rgb = in.color.rgb * (cyl * groove) + vec3<f32>(1.0, 0.94, 0.72) * (glint * 1.6);
    } else if (shape < 9.5) {
        // Expanding elemental nova shockwave ring (Helios / Ruin / Explosive splash; UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5);
        let ring_d = r - 0.76;
        let crest = exp(-(ring_d * ring_d) * 58.0);
        let band_d = r - 0.64;
        let halo = exp(-(band_d * band_d) * 12.0) * 0.42;
        let ripple = 0.80 + 0.20 * sin(ang * 8.0 + phase * 6.5);
        let outer_cut = 1.0 - smoothstep(0.84, 1.0, r);
        mask = clamp((crest + halo) * ripple * outer_cut, 0.0, 1.0);
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.98, 0.92) * 2.8, clamp(crest * 0.62, 0.0, 1.0));
    } else if (shape < 10.5) {
        // Enemy elemental status-tick particle (Burn / Shock / Corrode / Slag; UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase * 3.0;
        let flicker = 0.78 + 0.22 * sin(ang * 3.0 + phase * 7.5);
        let core = exp(-r * r * 9.5);
        let aura = exp(-r * r * 3.0) * 0.48;
        mask = clamp((core + aura) * flicker * (1.0 - smoothstep(0.32, 1.0, r)), 0.0, 1.0);
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.97, 0.92) * 2.3, clamp(core * 0.52, 0.0, 1.0));
    } else if (shape < 11.5) {
        // Crisp compact windblown snow fleck with soft radial feather & zero 6-point star bloat (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let core = 1.0 - smoothstep(0.10, 0.50, r);
        let soft_halo = exp(-r * r * 6.5) * 0.32;
        let outer_cut = 1.0 - smoothstep(0.45, 0.92, r);
        mask = clamp((core * 0.92 + soft_halo) * outer_cut, 0.0, 1.0);
        let core_tint = min(in.color.rgb * 1.15, vec3<f32>(0.90, 0.94, 0.98));
        rgb = mix(in.color.rgb, core_tint, clamp(core * 0.45, 0.0, 1.0));
    } else if (shape < 12.5) {
        // Elongated soft wind-swept translucent snow gust / spindrift wisp with zero square or blob border (UNVERIFIED).
        let e_uv = vec2<f32>(uv.x, uv.y * 2.25);
        let er = length(e_uv);
        if (er >= 1.0) {
            discard;
        }
        let radial = clamp(1.0 - smoothstep(0.06, 0.96, er), 0.0, 1.0);
        let streak_a = 0.5 + 0.5 * sin(uv.x * 5.2 - phase * 2.4 + uv.y * 2.6);
        let streak_b = 0.5 + 0.5 * cos(uv.x * 8.4 - phase * 3.1 - uv.y * 4.2);
        let wisp = 0.50 + 0.32 * streak_a + 0.18 * streak_b;
        mask = clamp(pow(max(radial, 1e-6), 1.85) * wisp, 0.0, 1.0);
        let highlight = 0.92 + 0.12 * clamp(uv.y * 0.5 + 0.5, 0.0, 1.0);
        rgb = in.color.rgb * highlight;
    } else if (shape < 13.5) {
        // Warm flickering HDR furnace / fire barrel flame plume (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let t_h = clamp((uv.y + 1.0) * 0.5, 0.0, 1.0);
        let sway = sin(t_h * 7.0 - phase * 6.5) * 0.18 * t_h;
        let width_scale = mix(0.68, 0.24, t_h);
        let x_n = (uv.x - sway) / max(width_scale, 0.16);
        let body = exp(-x_n * x_n * 3.6);
        let bottom_fade = smoothstep(0.0, 0.22, t_h);
        let top_fade = pow(max(clamp(1.0 - t_h, 0.0, 1.0), 1e-6), 1.35);
        let lick = 0.76 + 0.24 * sin(t_h * 11.0 - phase * 9.0 + uv.x * 4.0);
        let edge = 1.0 - smoothstep(0.45, 1.0, r);
        let core = exp(-x_n * x_n * 10.5) * (1.0 - smoothstep(0.10, 0.72, t_h));
        mask = clamp(body * bottom_fade * top_fade * lick * edge, 0.0, 1.0);
        let hot_core = vec3<f32>(3.4, 2.55, 1.15);
        rgb = mix(in.color.rgb, hot_core, clamp(core * 0.65, 0.0, 1.0));
    } else if (shape < 14.5) {
        // Vertical falling icicle-melt water or oil droplet teardrop with soft specular glint (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let t_h = clamp((uv.y + 1.0) * 0.5, 0.0, 1.0);
        let half_w = mix(0.42, 0.12, pow(max(t_h, 1e-6), 1.35));
        let dx = uv.x / max(half_w, 0.08);
        let dy = (uv.y + 0.12) * 1.22;
        let dr = length(vec2<f32>(dx, dy));
        if (dr >= 1.0) {
            discard;
        }
        let body = 1.0 - smoothstep(0.30, 0.96, dr);
        let outer_cut = 1.0 - smoothstep(0.75, 0.98, r);
        let glint = exp(-dot(uv - vec2<f32>(-0.10, -0.18), uv - vec2<f32>(-0.10, -0.18)) * 32.0);
        mask = clamp(body * outer_cut, 0.0, 1.0);
        rgb = in.color.rgb + vec3<f32>(0.55, 0.68, 0.78) * (glint * 0.65);
    } else if (shape < 15.5) {
        // Radiant un-inked additive optical beacon flare (e.g. Claptrap antenna cyan-emerald orb +
        // eye lens bloom; crisp glowing core + silky circular Gaussian aura, guaranteed zero
        // square quad border even over bright sunlit concrete; UNVERIFIED host presentation).
        if (r >= 0.92) {
            discard;
        }
        let rn = r / 0.92;
        let core = exp(-rn * rn * 28.0);
        let mid_halo = exp(-rn * rn * 7.5) * 0.62;
        let outer_aura = exp(-rn * rn * 3.2) * 0.24;
        let edge_fade = pow(max(clamp(1.0 - rn * rn, 0.0, 1.0), 1e-6), 2.0);
        mask = clamp((core + mid_halo + outer_aura) * edge_fade, 0.0, 1.0);
        let peak_c = max(in.color.r, max(in.color.g, in.color.b));
        let hot_core = in.color.rgb * 1.45 + vec3<f32>(0.08, 0.28, 0.32) * peak_c;
        rgb = mix(in.color.rgb, hot_core, clamp(core * 0.65, 0.0, 1.0));
    } else if (shape < 16.5) {
        // Soft directional grounded contact shadow ellipse on the ground plane (rendered through
        // alpha_quad_pipeline; UNVERIFIED host presentation).
        if (r >= 1.0) {
            discard;
        }
        // Keep contact at the sunward end of a long projection with a soft penumbra feather
        // around the perimeter so the widened ground band blends naturally on snow.
        mask = 1.0 - smoothstep(0.45, 1.0, r);
        rgb = in.color.rgb;
    } else if (shape < 17.5) {
        // Swirling / crackling Siren Phaselock energy tendril & Converge singularity pull ribbon (UNVERIFIED).
        let wave_a = sin(uv.y * 9.5 - phase * 11.0) * 0.24;
        let wave_b = sin(uv.y * 19.0 + phase * 15.0) * 0.09;
        let x_dist = abs(uv.x - (wave_a + wave_b));
        let core = exp(-x_dist * x_dist * 34.0);
        let plasma = exp(-x_dist * x_dist * 5.2) * 0.56;
        let pulse = 0.78 + 0.22 * sin(uv.y * 13.0 - phase * 16.0);
        let end_taper = (1.0 - smoothstep(0.58, 1.0, abs(uv.y))) * smoothstep(1.0, 0.65, abs(uv.x));
        mask = clamp((core + plasma) * pulse * end_taper, 0.0, 1.0);
        let iridescence = 0.5 + 0.5 * sin(uv.y * 6.0 + phase * 4.5);
        let hot_core = mix(vec3<f32>(0.55, 0.95, 1.0), vec3<f32>(1.0, 0.85, 1.0), iridescence) * 2.4;
        rgb = mix(in.color.rgb, hot_core, clamp(core * 0.58, 0.0, 1.0));
    } else if (shape < 18.5) {
        // Cloud Kill lingering acidic lime-green corrosive mist billow with rising toxic bubbles (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let radial = clamp(1.0 - smoothstep(0.10, 0.98, r), 0.0, 1.0);
        let p = uv * 2.8;
        let swirl_a = 0.5 + 0.5 * sin(p.x * 2.4 + phase * 2.2) * cos(p.y * 2.6 - phase * 1.9);
        let swirl_b = 0.5 + 0.5 * cos((p.x + p.y) * 3.8 - phase * 3.1);
        let bubble = pow(max(clamp(swirl_a * swirl_b, 0.0, 1.0), 1e-6), 2.4) * 0.65;
        let mist = pow(max(radial, 1e-6), 1.45) * (0.48 + 0.34 * swirl_a + 0.18 * swirl_b);
        mask = clamp(mist + bubble * radial, 0.0, 1.0);
        let toxic_core = vec3<f32>(1.45, 3.45, 0.42);
        rgb = mix(in.color.rgb, toxic_core, clamp(bubble * 0.85 + (1.0 - r) * 0.25, 0.0, 1.0));
    } else if (shape < 19.5) {
        // Sweet Release homing magenta-pink healing orb with radiant rose-white heart core (UNVERIFIED).
        if (r >= 0.96) {
            discard;
        }
        let rn = r / 0.96;
        let core = exp(-rn * rn * 22.0);
        let bloom = exp(-rn * rn * 5.4) * 0.65;
        let halo = exp(-rn * rn * 2.2) * 0.28;
        let pulse = 0.88 + 0.12 * sin(phase * 7.5);
        let edge = pow(max(clamp(1.0 - rn * rn, 0.0, 1.0), 1e-6), 1.8);
        mask = clamp((core + bloom + halo) * pulse * edge, 0.0, 1.0);
        let heart = vec3<f32>(3.35, 1.95, 2.85);
        rgb = mix(in.color.rgb, heart, clamp(core * 0.72, 0.0, 1.0));
    } else if (shape < 20.5) {
        // Organic crimson blood splatter droplet / mist burst with irregular radial lobes & zero square edge (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let lobe_a = sin(ang * 3.0 + phase * 1.7) * 0.20;
        let lobe_b = cos(ang * 5.0 - phase * 2.3) * 0.13;
        let lobe_c = sin(ang * 7.0 + phase * 0.9) * 0.07;
        let organic_r = r / max(0.62 + lobe_a + lobe_b + lobe_c, 0.28);
        let body = 1.0 - smoothstep(0.42, 0.96, organic_r);
        let wet_core = exp(-r * r * 6.5) * 0.45;
        let outer_cut = 1.0 - smoothstep(0.72, 0.98, r);
        mask = clamp((body * 0.92 + wet_core) * outer_cut, 0.0, 1.0);
        let deep_blood = in.color.rgb * 0.58;
        rgb = mix(in.color.rgb, deep_blood, clamp(wet_core * 0.85, 0.0, 1.0));
    } else if (shape < 21.5) {
        // Crackling electric-cyan hexagonal shield impact ring with honeycomb energy lattice & spark crest (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5);
        let hex_mod = 0.92 + 0.08 * cos(ang * 6.0 + phase);
        let hr = r / hex_mod;
        let crest = exp(-((hr - 0.78) * (hr - 0.78)) * 72.0);
        let inner_glow = exp(-((hr - 0.52) * (hr - 0.52)) * 14.0) * 0.45;
        let p = uv * 7.5;
        let g1 = abs(sin(p.x * 1.7320508));
        let g2 = abs(sin(p.x * 0.8660254 + p.y * 1.5));
        let g3 = abs(sin(-p.x * 0.8660254 + p.y * 1.5));
        let hex_edge = 1.0 - smoothstep(0.08, 0.28, min(g1, min(g2, g3)));
        let crackle = 0.72 + 0.28 * sin(ang * 12.0 - phase * 9.0);
        let disc_cut = 1.0 - smoothstep(0.84, 0.98, r);
        let hex_fill = hex_edge * (1.0 - smoothstep(0.55, 0.88, hr)) * 0.75;
        mask = clamp((crest + inner_glow + hex_fill) * crackle * disc_cut, 0.0, 1.0);
        let hot_arc = vec3<f32>(0.85, 2.85, 3.80);
        rgb = mix(in.color.rgb, hot_arc, clamp(crest * 0.75 + hex_fill * 0.35, 0.0, 1.0));
    } else if (shape < 22.5) {
        // Persistent BulletHole decal: dark recessed crater + jagged radial stress cracks + metallic scorch rim (UNVERIFIED).
        if (r >= 0.96) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let jag = 1.0 + 0.14 * sin(ang * 5.0 + phase * 2.1) + 0.08 * cos(ang * 9.0 - phase * 1.3);
        let jr = r / max(jag, 0.5);
        let crater = 1.0 - smoothstep(0.24, 0.44, jr);
        let rim = exp(-((jr - 0.44) * (jr - 0.44)) * 95.0);
        let scorch = (1.0 - smoothstep(0.32, 0.92, jr)) * 0.68;
        let crack_wave = pow(max(abs(cos(ang * 3.5 + sin(r * 6.0 + phase) * 0.4)), 1e-6), 18.0);
        let cracks = crack_wave * smoothstep(0.25, 0.42, r) * (1.0 - smoothstep(0.55, 0.90, r)) * 0.65;
        let outer_cut = 1.0 - smoothstep(0.78, 0.96, r);
        mask = clamp((crater * 0.96 + rim * 0.72 + scorch + cracks) * outer_cut, 0.0, 1.0);
        let crater_col = vec3<f32>(0.015, 0.015, 0.017);
        let scorch_col = vec3<f32>(0.045, 0.040, 0.036);
        let rim_col = in.color.rgb;
        rgb = mix(scorch_col, crater_col, clamp(crater + cracks * 0.5, 0.0, 1.0));
        rgb = mix(rgb, rim_col, clamp(rim * 0.78, 0.0, 1.0));
    } else if (shape < 23.5) {
        // Persistent ScorchRing decal: charred radial blast crater + soot rays + subtle cooling ember edge (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let rays = 0.76 + 0.16 * sin(ang * 7.0 + phase) + 0.08 * cos(ang * 13.0 - phase * 1.9);
        let rr = r / max(rays, 0.45);
        let blast_core = (1.0 - smoothstep(0.18, 0.68, rr)) * 0.78;
        let char_ring = exp(-((rr - 0.62) * (rr - 0.62)) * 24.0) * 0.92;
        let soot_fade = (1.0 - smoothstep(0.45, 0.96, rr)) * 0.52;
        let outer_cut = 1.0 - smoothstep(0.80, 0.98, r);
        mask = clamp((blast_core + char_ring + soot_fade) * outer_cut, 0.0, 1.0);
        let soot_dark = vec3<f32>(0.018, 0.016, 0.015);
        let ash_mid = vec3<f32>(0.065, 0.055, 0.048);
        let ember_hint = in.color.rgb * exp(-((rr - 0.54) * (rr - 0.54)) * 38.0) * 0.28;
        rgb = mix(ash_mid, soot_dark, clamp(char_ring * 0.8 + blast_core * 0.4, 0.0, 1.0)) + ember_hint;
    } else if (shape < 24.5) {
        // Persistent BloodSplat decal: organic multi-lobe dark-crimson spatter + satellite droplets (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let lobes = 0.64
            + 0.20 * sin(ang * 3.0 + phase * 1.3)
            + 0.14 * cos(ang * 5.0 - phase * 2.1)
            + 0.09 * sin(ang * 8.0 + phase * 0.7);
        let lr = r / max(lobes, 0.28);
        let main_splat = 1.0 - smoothstep(0.56, 0.82, lr);
        let sat_ang = sin(ang * 6.0 + phase * 3.1);
        let sat_r = exp(-((r - 0.78) * (r - 0.78)) * 120.0);
        let satellites = smoothstep(0.72, 0.94, sat_ang) * sat_r * 0.90;
        let outer_cut = 1.0 - smoothstep(0.84, 0.98, r);
        mask = clamp((main_splat * 0.92 + satellites) * outer_cut, 0.0, 1.0);
        let center_pool = 1.0 - smoothstep(0.10, 0.62, lr);
        let dark_crimson = in.color.rgb * 0.42;
        rgb = mix(in.color.rgb, dark_crimson, clamp(center_pool * 0.75, 0.0, 1.0));
    } else if (shape < 25.5) {
        // Persistent IceCrack decal: frosted crystalline radial fracture lines + pale icy impact core (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let crack_a = pow(max(abs(cos(ang * 3.0 + sin(r * 5.0 + phase) * 0.25)), 1e-6), 24.0);
        let crack_b = pow(max(abs(sin(ang * 5.0 - r * 3.2 + phase * 1.7)), 1e-6), 32.0) * 0.75;
        let ring_fracture = exp(-((r - 0.48) * (r - 0.48)) * 75.0) * (0.65 + 0.35 * sin(ang * 6.0 + phase));
        let frost_core = (1.0 - smoothstep(0.08, 0.56, r)) * 0.68;
        let frost_halo = (1.0 - smoothstep(0.32, 0.92, r)) * 0.28;
        let radial_lines = (crack_a + crack_b) * (1.0 - smoothstep(0.55, 0.96, r));
        let outer_cut = 1.0 - smoothstep(0.82, 0.98, r);
        mask = clamp((frost_core + frost_halo + radial_lines * 0.92 + ring_fracture * 0.62) * outer_cut, 0.0, 1.0);
        let frost_white = vec3<f32>(0.88, 0.96, 1.00);
        let crack_highlight = clamp(radial_lines * 0.75 + ring_fracture * 0.55 + frost_core * 0.35, 0.0, 1.0);
        rgb = mix(in.color.rgb, frost_white, crack_highlight);
    } else if (shape < 26.5) {
        // Faceted purple-violet crystalline Slag coat / shard gleam with sharp angular planes (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase * 0.5;
        let facet_poly = max(abs(uv.x) * 1.25 + abs(uv.y) * 0.68, abs(uv.y) * 1.05 + abs(uv.x) * 0.42);
        let crystal = 1.0 - smoothstep(0.54, 0.86, facet_poly);
        let ridge = exp(-((facet_poly - 0.60) * (facet_poly - 0.60)) * 90.0);
        let glint_base = max(0.5 + 0.5 * cos(ang * 4.0 + phase * 3.2), 0.0);
        let glint_sq = glint_base * glint_base;
        let glint = (glint_sq * glint_sq) * 0.55;
        let outer_cut = 1.0 - smoothstep(0.76, 0.98, r);
        mask = clamp((crystal * 0.82 + ridge * 0.75 + glint * crystal) * outer_cut, 0.0, 1.0);
        let deep_slag = in.color.rgb * vec3<f32>(0.55, 0.32, 0.85);
        let bright_edge = vec3<f32>(2.45, 0.92, 3.85);
        rgb = mix(deep_slag, in.color.rgb, clamp(crystal * 0.65, 0.0, 1.0));
        rgb = mix(rgb, bright_edge, clamp(ridge * 0.75 + glint * 0.45, 0.0, 1.0));
    } else if (shape < 27.5) {
        // High-frequency jagged electric cyan-blue Shock lightning arc ribbon with forked secondary crackle (UNVERIFIED).
        let jag_a = sin(uv.y * 17.0 + phase * 19.0) * 0.16 + sin(uv.y * 37.0 - phase * 29.0) * 0.07;
        let jag_b = cos(uv.y * 23.0 - phase * 24.0) * 0.22;
        let d_main = abs(uv.x - jag_a);
        let d_fork = abs(uv.x - jag_b);
        let bolt = exp(-d_main * d_main * 95.0);
        let fork = exp(-d_fork * d_fork * 55.0) * 0.48 * smoothstep(-0.35, 0.45, uv.y);
        let aura = exp(-d_main * d_main * 11.0) * 0.44;
        let end_taper = (1.0 - smoothstep(0.66, 1.0, abs(uv.y))) * (1.0 - smoothstep(0.75, 1.0, abs(uv.x)));
        let strobe = 0.74 + 0.26 * abs(sin(phase * 22.0 + uv.y * 9.0));
        mask = clamp((bolt + fork + aura) * end_taper * strobe, 0.0, 1.0);
        let arc_white = vec3<f32>(1.45, 3.15, 4.00);
        rgb = mix(in.color.rgb, arc_white, clamp(bolt * 0.78 + fork * 0.42, 0.0, 1.0));
    } else if (shape < 28.5) {
        // Razor-sharp 8-point golden-white critical hit starburst flare with pinpoint core (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let c_maj = abs(cos(ang * 2.0));
        let c_maj2 = c_maj * c_maj;
        let c_maj4 = c_maj2 * c_maj2;
        let c_maj8 = c_maj4 * c_maj4;
        let major_spikes = c_maj8 * c_maj4 * c_maj2;
        let c_min = abs(cos(ang * 2.0 + 0.78539816));
        let c_min2 = c_min * c_min;
        let c_min4 = c_min2 * c_min2;
        let c_min8 = c_min4 * c_min4;
        let minor_spikes = (c_min8 * c_min8 * c_min2) * 0.68;
        let star = (major_spikes + minor_spikes) * exp(-r * 2.35);
        let pinpoint = exp(-r * r * 28.0);
        let ring_hint = exp(-((r - 0.46) * (r - 0.46)) * 64.0) * 0.34;
        let outer_cut = 1.0 - smoothstep(0.76, 0.98, r);
        mask = clamp((pinpoint + star + ring_hint) * outer_cut, 0.0, 1.0);
        let crit_core = vec3<f32>(4.0, 3.65, 2.25);
        rgb = mix(in.color.rgb, crit_core, clamp(pinpoint * 0.85 + major_spikes * 0.35, 0.0, 1.0));
    } else if (shape < 29.5) {
        // Phaselock release shrinking bright cyan-white ring + faint wider violet outer halo
        // (informed by REALGAME_GROUND_TRUTH.md 4.7-5.5 s captures & Part_SirenASEnemyOrbEnd; UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5);
        let inner_ring = exp(-((r - 0.62) * (r - 0.62)) * 96.0);
        let outer_halo = exp(-((r - 0.84) * (r - 0.84)) * 28.0) * 0.48;
        let wisp = 0.84 + 0.16 * sin(ang * 10.0 - phase * 7.5);
        let outer_cut = 1.0 - smoothstep(0.86, 0.98, r);
        mask = clamp((inner_ring * 1.15 + outer_halo) * wisp * outer_cut, 0.0, 1.0);
        let cyan_white = vec3<f32>(1.15, 3.45, 4.00);
        let violet_halo = vec3<f32>(1.20, 0.42, 2.45);
        rgb = mix(violet_halo, in.color.rgb, clamp(inner_ring * 0.85 + 0.25, 0.0, 1.0));
        rgb = mix(rgb, cyan_white, clamp(inner_ring * 0.68, 0.0, 1.0));
    } else if (shape < 30.5) {
        // Subtly darkened snow-blue boot footprint indent oriented along +uv.y heading;
        // phase >= 0.0 = left boot, phase < 0.0 = right boot (UNVERIFIED host polish).
        if (abs(uv.x) > 0.72 || abs(uv.y) > 0.96) {
            discard;
        }
        let lx = select(-uv.x, uv.x, phase >= 0.0);
        // Forefoot/toe oval (+y) + heel oval (-y) + slightly narrowed inner arch waist.
        let toe_d = length(vec2<f32>((lx - 0.03) / 0.30, (uv.y - 0.28) / 0.42));
        let heel_d = length(vec2<f32>((lx + 0.02) / 0.25, (uv.y + 0.46) / 0.28));
        let arch_d = length(vec2<f32>((lx - 0.05) / 0.20, (uv.y + 0.08) / 0.24));
        let sole_d = min(toe_d, min(heel_d, arch_d));
        if (sole_d >= 1.18) {
            discard;
        }
        let recess = 1.0 - smoothstep(0.62, 0.96, sole_d);
        let snow_rim = exp(-((sole_d - 0.94) * (sole_d - 0.94)) * 42.0) * 0.38;
        let tread = 0.88 + 0.12 * sin(uv.y * 26.0);
        let outer_cut = (1.0 - smoothstep(0.55, 0.72, abs(uv.x))) * (1.0 - smoothstep(0.84, 0.96, abs(uv.y)));
        mask = clamp((recess * 0.90 + snow_rim) * outer_cut, 0.0, 1.0);
        let deep_indent = in.color.rgb * tread;
        let rim_snow = min(in.color.rgb * 1.55 + vec3<f32>(0.08, 0.12, 0.16), vec3<f32>(0.82, 0.90, 0.98));
        rgb = mix(deep_indent, rim_snow, clamp(snow_rim * 0.95, 0.0, 1.0));
    } else {
        // Subtle additive volumetric eye spotlight cone (drawn in post_ink_translucent; UNVERIFIED).
        // uv.y in [-1, 1] maps apex (-1) -> far cone end (+1); uv.x in [-1, 1] spans cone width.
        let ax = abs(uv.x);
        if (ax >= 0.99 || uv.y < -1.0 || uv.y > 1.0) {
            discard;
        }
        let t = clamp(uv.y * 0.5 + 0.5, 0.0, 1.0);
        let chord = sqrt(max(1.0 - ax * ax, 0.0));
        let radial = pow(max(chord, 1e-6), 1.65);
        let near_fade = smoothstep(0.0, 0.08, t);
        let far_fade = pow(max(1.0 - t, 1e-6), 1.85);
        let core_beam = exp(-ax * ax * 5.2) * 0.42 * pow(max(1.0 - t, 1e-6), 1.35);
        let side_cut = 1.0 - smoothstep(0.82, 0.99, ax);
        mask = clamp((radial * 0.72 + core_beam) * near_fade * far_fade * side_cut, 0.0, 1.0);
        let core_tint = in.color.rgb * 1.35 + vec3<f32>(0.08, 0.22, 0.28);
        rgb = mix(in.color.rgb, core_tint, clamp(core_beam * 1.1, 0.0, 1.0));
    }

    let is_decal = (shape > 21.5 && shape < 25.5) || (shape > 29.5 && shape < 30.5);
    if (is_decal) {
        rgb = rgb * eval_decal_lighting(geom_n);
    }

    rgb = max(rgb, vec3<f32>(0.0));
    // Guard against any non-shadow quad emitting a pitch-black opaque rectangle (UNVERIFIED safety floor).
    let peak_rgb = max(rgb.r, max(rgb.g, rgb.b));
    if ((shape < 15.5 && peak_rgb <= 0.005) || (shape > 16.5 && peak_rgb <= 0.005)) {
        discard;
    }

    let fog_t = eval_height_fog_transmittance(in.world_pos);
    if (is_additive) {
        rgb = rgb * fog_t;
    } else {
        let fog_inscatter = sanitize_fog_rgb(globals.fog_color_max.xyz);
        rgb = rgb * fog_t + fog_inscatter * (1.0 - fog_t);
    }

    let is_decal_or_shadow = is_decal || (shape > 15.5 && shape < 16.5);
    let dist_cam = length(to_cam_v);
    let soft_fade = select(1.0, eval_soft_particle_fade(dist_cam, globals.decal_sun_rgb.w, globals.sun_dir_soft.w), !is_decal_or_shadow && globals.decal_sun_rgb.w > 0.0);
    let alpha = clamp(mask * in.color.a * soft_fade, 0.0, 1.0);
    if (alpha <= 0.001) {
        discard;
    }
    return vec4<f32>(rgb, alpha);
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    return eval_quad_fragment(in, true);
}

@fragment
fn fs_alpha(in: VertexOut) -> @location(0) vec4<f32> {
    return eval_quad_fragment(in, false);
}
"#;

const PHASELOCK_SHADER: &str = r#"
const TAU: f32 = 6.28318530718;
const INV_LN2: f32 = 1.44269504;
const SLAB_BOTTOM_Z: f32 = -262144.0;

struct PhaselockUniform {
    view_proj: mat4x4<f32>,
    // xyz = world centre (uu), w = animated effective radius (uu)
    center_radius: vec4<f32>,
    // xyz = camera world position (uu), w = sim_time (seconds)
    camera_time: vec4<f32>,
    // rgb = linear Siren tint, a = envelope opacity [0, 1]
    color_alpha: vec4<f32>,
    // x = scale_in, y = fade_out, z = sphere_collapse (0.0 -> 0.75 over final 2.0 s), w = pulse
    anim_params: vec4<f32>,
    // xyz = linear HDR fog inscatter RGB, w = fog_max_opacity [0, 1] (0 disables fog)
    fog_color_max: vec4<f32>,
    // x = fog_density, y = fog_height_z, z = fog_height_falloff, w = fog_extinction_distance
    fog_params: vec4<f32>,
    // x = fog_start_distance (uu), y = fog_is_slab (1/0), z = soft_particle_range_uu (<= 0 disables), w = reserved
    fog_extra: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: PhaselockUniform;

fn eval_phaselock_fog_transmittance(world_pos: vec3<f32>) -> f32 {
    let max_opacity = clamp(u.fog_color_max.w, 0.0, 1.0);
    let density = u.fog_params.x;
    if (!(max_opacity > 0.0) || !(density > 0.0 && density <= 3.0e38)) {
        return 1.0;
    }
    let to_frag = world_pos - u.camera_time.xyz;
    let euclid_dist = length(to_frag);
    let start_dist = max(u.fog_extra.x, 0.0);
    let d_eff = max(euclid_dist - start_dist, 0.0);
    if (!(d_eff > 0.0 && d_eff <= 3.0e38)) {
        return 1.0;
    }
    let eye_z = u.camera_time.z;
    let dz = to_frag.z;
    let height_z = u.fog_params.y;
    let min_t = 1.0 - max_opacity;

    if (u.fog_extra.y > 0.5) {
        if (height_z <= SLAB_BOTTOM_Z) {
            return 1.0;
        }
        let safe_dz = select(dz, 0.001, abs(dz) < 0.001);
        let inv_dz = select(1.0 / safe_dz, 1000.0, abs(dz) < 0.001);
        let t_min = clamp((SLAB_BOTTOM_Z - eye_z) * inv_dz, 0.0, 1.0);
        let t_max = clamp((height_z - eye_z) * inv_dz, 0.0, 1.0);
        let path = abs(t_max - t_min) * d_eff;
        if (!(path > 0.0)) {
            return 1.0;
        }
        let ext_dist = u.fog_params.w;
        if (ext_dist > 0.0 && path >= ext_dist) {
            return min_t;
        }
        let k = log2(max(1.0 - min(density, 0.999999), 1e-6));
        let t_raw = clamp(exp2(max(path * k, -60.0)), 0.0, 1.0);
        return max(t_raw, min_t);
    }

    let hf = max(u.fog_params.z, 0.0);
    let d_cam = density * exp2(-clamp((eye_z - height_z) * hf * INV_LN2, -20.0, 20.0));
    let a = clamp(dz * hf, -20.0, 20.0);
    let a_safe = select(a, 1.0, abs(a) < 1e-4);
    let i_line = select((1.0 - exp2(-a_safe * INV_LN2)) / a_safe, 1.0, abs(a) < 1e-4);
    let tau = max(d_eff * d_cam * i_line, 0.0);
    let t_raw = clamp(exp2(-min(tau * INV_LN2, 40.0)), 0.0, 1.0);
    return max(t_raw, min_t);
}

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // 0 = inner energy core sphere, 1 = tether ring A, 2 = tether ring B, 3 = outer containment bubble
    @location(3) part: f32,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) part: f32,
};

fn rot_z(v: vec3<f32>, a: f32) -> vec3<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec3<f32>(v.x * c - v.y * s, v.x * s + v.y * c, v.z);
}

fn rot_x(v: vec3<f32>, a: f32) -> vec3<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec3<f32>(v.x, v.y * c - v.z * s, v.y * s + v.z * c);
}

fn rot_y(v: vec3<f32>, a: f32) -> vec3<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec3<f32>(v.x * c + v.z * s, v.y, -v.x * s + v.z * c);
}

fn animate_dir(v: vec3<f32>, part: f32, t: f32) -> vec3<f32> {
    if (part < 0.5) {
        // Inner core: steady axial spin with slight harmonic wobble.
        return rot_x(rot_z(v, t * 1.15), sin(t * 1.7) * 0.14);
    } else if (part < 1.5) {
        // Ring A: counter-rotating fast orbit with gentle gyroscopic precession.
        let spun = rot_z(v, t * 2.15);
        return rot_y(rot_x(spun, sin(t * 0.9) * 0.18), t * 0.55);
    } else if (part < 2.5) {
        // Ring B: opposite rotation and opposing precession plane.
        let spun = rot_z(v, -t * 1.75);
        return rot_x(rot_y(spun, cos(t * 1.1) * 0.20), -t * 0.65);
    } else {
        // Outer containment shell: slow arcane drift.
        return rot_z(v, -t * 0.42);
    }
}

@vertex
fn vs_phaselock(v: VertexIn) -> VertexOut {
    let t = u.camera_time.w;
    let collapse = clamp(u.anim_params.z, 0.0, 0.75);
    let bubble_pull = select(1.0, 1.0 - collapse * 0.42, v.part >= 2.5);
    let local_pos = animate_dir(v.position, v.part, t) * bubble_pull;
    let local_nrm = normalize(animate_dir(v.normal, v.part, t));
    let world_pos = u.center_radius.xyz + local_pos * u.center_radius.w;

    var out: VertexOut;
    out.clip = u.view_proj * vec4<f32>(world_pos, 1.0);
    out.world_pos = world_pos;
    out.world_normal = local_nrm;
    out.uv = v.uv;
    out.part = v.part;
    return out;
}

@fragment
fn fs_phaselock(in: VertexOut) -> @location(0) vec4<f32> {
    let t = u.camera_time.w;
    let n = select(
        vec3<f32>(0.0, 0.0, 1.0),
        normalize(in.world_normal),
        dot(in.world_normal, in.world_normal) > 1e-8,
    );
    let to_cam = u.camera_time.xyz - in.world_pos;
    let view_dir = select(vec3<f32>(1.0, 0.0, 0.0), normalize(to_cam), dot(to_cam, to_cam) > 1e-8);
    let ndotv = abs(dot(n, view_dir));
    let rim = clamp(1.0 - ndotv, 0.0, 1.0);

    let tint = clamp(u.color_alpha.rgb, vec3<f32>(0.0), vec3<f32>(1.5));
    let deep_violet = tint * vec3<f32>(0.42, 0.18, 0.90);
    let siren_magenta = tint * vec3<f32>(0.98, 0.30, 0.88);
    let arcane_cyan = vec3<f32>(0.16, 0.82, 0.98);
    let collapse = clamp(u.anim_params.z, 0.0, 0.75);
    let iridescence = 0.5 + 0.5 * sin(rim * 5.4 + in.uv.x * TAU * 2.0 - t * 3.1);

    var rgb = siren_magenta;
    var layer_alpha = 0.0;
    let rim_safe = max(rim, 1e-6);

    if (in.part < 0.5) {
        // Inner 3D energy core: live-confirmed dark-violet sphere with near-black center and blue-violet
        // helical wisps (REALGAME_GROUND_TRUTH.md 1.5-4.5 s hold capture; shader curves UNVERIFIED).
        let fresnel_soft = pow(rim_safe, 1.55);
        let fresnel_edge = pow(rim_safe, 2.95);
        let center_void = smoothstep(0.20, 0.88, ndotv);
        let helix_a = max(0.5 + 0.5 * sin(in.uv.x * TAU * 4.0 + in.uv.y * TAU * 3.0 - t * 4.8), 0.0);
        let helix_b = max(0.5 + 0.5 * sin(in.uv.x * TAU * 3.0 - in.uv.y * TAU * 5.0 + t * 3.6), 0.0);
        let plasma = pow(max(helix_a * 0.62 + helix_b * 0.38, 1e-6), 1.75);
        let cyan_vein = pow(max(clamp(helix_a * helix_b, 0.0, 1.0), 1e-6), 2.8);

        let near_black_violet = deep_violet * 0.14;
        rgb = mix(deep_violet, siren_magenta, clamp(0.28 + plasma * 0.64, 0.0, 1.0));
        rgb = mix(rgb, near_black_violet, center_void * 0.78);
        rgb = mix(rgb, arcane_cyan, clamp(cyan_vein * 0.58 + fresnel_edge * (0.24 + 0.18 * iridescence), 0.0, 0.72));
        // Keep per-layer intensity controlled so overlapping shells never clip to flat white.
        rgb = rgb * (0.42 + 0.62 * fresnel_soft + 0.14 * collapse);
        layer_alpha = (0.14 + 0.24 * plasma * (1.0 - center_void * 0.55) + 0.38 * fresnel_soft) * (0.85 + 0.15 * u.anim_params.w);
    } else if (in.part < 2.5) {
        // Counter-rotating 3D toroidal energy tendril rings with crackling plasma knots (UNVERIFIED).
        let is_ring_b = step(1.5, in.part);
        let dir = mix(1.0, -1.0, is_ring_b);
        let speed_boost = 1.0 + collapse * 0.85;
        let pulse_a = max(0.5 + 0.5 * sin(in.uv.x * TAU * 3.0 - dir * t * 6.4 * speed_boost), 0.0);
        let pulse_b = max(0.5 + 0.5 * sin(in.uv.x * TAU * 9.0 + dir * t * 9.2 * speed_boost + in.uv.y * TAU * 2.0), 0.0);
        let filament = pow(max(clamp(pulse_a * pulse_b, 0.0, 1.0), 1e-6), 2.2);
        let energy = 0.34 + 0.44 * pow(max(pulse_a, 1e-6), 1.6) + 0.22 * pulse_b;
        let tube_rim = pow(rim_safe, 1.35);

        let base_ring = mix(siren_magenta, deep_violet * 1.18, is_ring_b * 0.45);
        let cyan_mix = clamp((0.20 + 0.40 * is_ring_b) * (pulse_a * pulse_a) + 0.22 * filament + 0.18 * tube_rim, 0.0, 0.78);
        rgb = mix(base_ring, arcane_cyan, cyan_mix) * (0.64 + 0.36 * energy);
        layer_alpha = (0.28 + 0.34 * energy + 0.12 * filament) * (0.72 + 0.28 * (1.0 - rim * 0.4));
    } else {
        // Outer translucent containment bubble sphere: blue-violet hold wisps that brighten into a
        // shrinking cyan-white release ring during late SphereCollapse outro
        // (REALGAME_GROUND_TRUTH.md 4.7-5.5 s captures & Part_SirenASEnemyOrbEnd; shader curves UNVERIFIED).
        let crisp_rim = pow(rim_safe, 2.75);
        let soft_shell = pow(rim_safe, 1.35) * 0.22;
        let release_flash = smoothstep(0.28, 0.62, collapse);
        let frill = 1.0 + collapse * 0.32 * sin(in.uv.x * TAU * 11.0 + in.uv.y * TAU * 7.0 - t * 6.0);
        let band_a = max(0.5 + 0.5 * sin(in.uv.y * TAU * 5.0 + in.uv.x * TAU * 2.0 - t * 2.9), 0.0);
        let band_b = max(0.5 + 0.5 * cos(in.uv.y * TAU * 8.0 - in.uv.x * TAU * 3.0 + t * 2.1), 0.0);
        let arcane_band = pow(max(band_a, 1e-6), 3.8) * 0.65 + pow(max(band_b, 1e-6), 4.8) * 0.35;

        rgb = mix(deep_violet, siren_magenta, clamp(crisp_rim * 0.68 + arcane_band * 0.42, 0.0, 1.0));
        rgb = mix(
            rgb,
            arcane_cyan,
            clamp(arcane_band * crisp_rim * 0.58 + crisp_rim * iridescence * 0.24 + collapse * 0.30, 0.0, 0.68),
        );
        let release_cyan = vec3<f32>(0.55, 1.08, 1.15);
        rgb = mix(rgb, release_cyan, clamp(release_flash * (0.52 + 0.44 * crisp_rim), 0.0, 0.88));
        rgb = rgb * (0.50 + 0.50 * crisp_rim * frill + 0.24 * collapse);
        layer_alpha = soft_shell * 0.45 + crisp_rim * (0.44 + 0.24 * collapse) + arcane_band * (0.11 + 0.18 * crisp_rim);
    }

    rgb = max(rgb, vec3<f32>(0.0));
    let peak = max(rgb.r, max(rgb.g, rgb.b));
    let final_alpha = clamp(layer_alpha * u.color_alpha.a, 0.0, 0.85);
    if (final_alpha <= 0.002 || peak <= 0.005) {
        discard;
    }
    let fog_t = eval_phaselock_fog_transmittance(in.world_pos);
    return vec4<f32>(min(rgb, vec3<f32>(1.15)) * fog_t, final_alpha);
}
"#;

/// Active Phaselock vortex specification rendered around a Phaselocked target.
///
/// **Status: UNVERIFIED** clean-room host visual approximation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockOrb {
    /// World-space centre of the Phaselock vortex (uu).
    pub position: [f32; 3],
    /// Visual core radius in uu (tether rings and outer containment bubble scale proportionally).
    pub radius: f32,
    /// Remaining duration in seconds (used for smooth collapse fade-out).
    pub remaining: f32,
    /// Total duration in seconds (used for smooth cast scale-in and progress).
    pub duration: f32,
    /// Linear RGB glow tint (defaults to [`DEFAULT_PHASELOCK_COLOR`]).
    pub color: [f32; 3],
    /// Optional explicit `SphereCollapse` parameter override in `0.0..=PHASELOCK_MAX_COLLAPSE_VALUE`
    /// (`None` uses the automatic `0.0 -> 0.75` ramp over the final `2.0 s`; **UNVERIFIED**).
    pub sphere_collapse: Option<f32>,
}

/// Computes the Phaselock bubble draw scale (`Bounds.SphereRadius / PHASELOCK_BUBBLE_BASE_RADIUS_UU`)
/// from a target's mesh bounding sphere radius in uu (confirmed in game 2026-10-03 on three bullymong
/// variants, `docs/verification/PHASELOCK_STOCK_DATA.md` Round 5). Returns `None` if
/// `bounds_sphere_radius_uu` is non-finite or `<= 0.0`.
pub fn phaselock_bubble_draw_scale(bounds_sphere_radius_uu: f32) -> Option<f32> {
    if !bounds_sphere_radius_uu.is_finite() || bounds_sphere_radius_uu <= 0.0 {
        return None;
    }
    let scale = bounds_sphere_radius_uu / PHASELOCK_BUBBLE_BASE_RADIUS_UU;
    scale.is_finite().then_some(scale)
}

/// Computes the real-game-confirmed visible Phaselock bubble rim radius in uu
/// (`DrawScale * 48.6 = (Bounds.SphereRadius / 66.7) * 48.6`; confirmed in game 2026-10-03,
/// `docs/verification/PHASELOCK_STOCK_DATA.md` Round 5).
pub fn phaselock_visible_rim_radius_uu(bounds_sphere_radius_uu: f32) -> Option<f32> {
    let draw_scale = phaselock_bubble_draw_scale(bounds_sphere_radius_uu)?;
    let rim = draw_scale * PHASELOCK_RIM_RADIUS_PER_DRAW_SCALE_UU;
    rim.is_finite().then_some(rim)
}

/// Geometric circumsphere fallback radius `sqrt(r^2 + hh^2)` from a target collision cylinder's
/// `(cylinder_radius_uu, cylinder_half_height_uu)` when no skeletal `Mesh.Bounds.SphereRadius` is
/// available (**UNVERIFIED** host proxy; `PHASELOCK_STOCK_DATA.md` Round 5 confirmed the game reads
/// `Mesh.Bounds.SphereRadius`, not collision cylinder directly).
pub fn phaselock_cylinder_bounds_radius(
    cylinder_radius_uu: f32,
    cylinder_half_height_uu: f32,
) -> Option<f32> {
    if !cylinder_radius_uu.is_finite()
        || !cylinder_half_height_uu.is_finite()
        || cylinder_radius_uu <= 0.0
        || cylinder_half_height_uu <= 0.0
    {
        return None;
    }
    let r = f64::from(cylinder_radius_uu);
    let hh = f64::from(cylinder_half_height_uu);
    let sq = r * r + hh * hh;
    if !sq.is_finite() || sq <= 0.0 {
        return None;
    }
    let out = sqrt_f64(sq) as f32;
    (out.is_finite() && out > 0.0).then_some(out)
}

/// Computes the stock Phaselock `LiftEndLocation.Z` (`ground_z + collision_half_height + height_from_ground`),
/// optionally clamped beneath `ceiling_z - collision_half_height` and never below the target's standing
/// centre `ground_z + collision_half_height` (`docs/verification/PHASELOCK_STOCK_DATA.md` &
/// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 2.2; ceiling clearance rule **UNVERIFIED**).
pub fn evaluate_phaselock_lift_end_z(
    ground_z_uu: f32,
    collision_half_height_uu: f32,
    height_from_ground_uu: f32,
    ceiling_z_uu: Option<f32>,
) -> Option<f32> {
    if !ground_z_uu.is_finite()
        || !collision_half_height_uu.is_finite()
        || !height_from_ground_uu.is_finite()
        || collision_half_height_uu < 0.0
        || height_from_ground_uu < 0.0
    {
        return None;
    }
    let start_z = f64::from(ground_z_uu) + f64::from(collision_half_height_uu);
    let mut end_z = start_z + f64::from(height_from_ground_uu);
    if let Some(ceil) = ceiling_z_uu {
        if !ceil.is_finite() {
            return None;
        }
        let max_z = (f64::from(ceil) - f64::from(collision_half_height_uu)).max(start_z);
        end_z = end_z.min(max_z);
    }
    let out = end_z as f32;
    out.is_finite().then_some(out)
}

/// Evaluates the stock Phaselock lift Z curve over `PHASELOCK_LIFT_DURATION_SEC` (`0.7 s`):
/// quadratic snap to `50%` height at `0.35 s` (`LiftSnapTimePct` / `LiftSnapHeightPct`), followed by a
/// C1-smooth quadratic ease-out to `lift_end_z_uu` (`docs/verification/PHASELOCK_STOCK_DATA.md`, **UNVERIFIED**).
pub fn evaluate_phaselock_lift_z(
    start_z_uu: f32,
    lift_end_z_uu: f32,
    elapsed_since_cast_sec: f32,
) -> f32 {
    if !start_z_uu.is_finite() || !lift_end_z_uu.is_finite() {
        return 0.0;
    }
    if !elapsed_since_cast_sec.is_finite() || elapsed_since_cast_sec <= 0.0 {
        return start_z_uu;
    }
    let u = (f64::from(elapsed_since_cast_sec) / f64::from(PHASELOCK_LIFT_DURATION_SEC)).clamp(0.0, 1.0);
    let snap_t = f64::from(PHASELOCK_LIFT_SNAP_TIME_PCT);
    let snap_h = f64::from(PHASELOCK_LIFT_SNAP_HEIGHT_PCT);
    let frac = if u <= snap_t {
        let s = u / snap_t;
        snap_h * s * s
    } else {
        let s = (u - snap_t) / (1.0 - snap_t);
        let inv = 1.0 - s;
        snap_h + (1.0 - snap_h) * (1.0 - inv * inv)
    };
    (f64::from(start_z_uu) + (f64::from(lift_end_z_uu) - f64::from(start_z_uu)) * frac) as f32
}

/// Evaluates the stock raw Phaselock hover bob target Z (`LiftEndLocation.Z + 30 * sin(t * 0.5 * pi)`,
/// timed from `SkillStartTime`; confirmed live 2026-10-02 in `docs/verification/NATIVE_PHASELOCK_TARGETING.md`
/// section 5).
pub fn evaluate_phaselock_bob_target_z(lift_end_z_uu: f32, elapsed_since_cast_sec: f32) -> f32 {
    if !lift_end_z_uu.is_finite() {
        return 0.0;
    }
    let t = if elapsed_since_cast_sec.is_finite() {
        f64::from(elapsed_since_cast_sec)
    } else {
        0.0
    };
    let phase = t * f64::from(PHASELOCK_BOB_FREQUENCY_HZ) * std::f64::consts::PI;
    (f64::from(lift_end_z_uu) + f64::from(PHASELOCK_BOB_AMPLITUDE_UU) * sin_f64(phase)) as f32
}

/// Steps a lifted target's Phaselock hover bob Z using the stock `VInterpTo(prev_z, target_z, dt, 1.0)`
/// first-order lag filter (confirmed in game 2026-10-02 over 435 frames with RMS error 0.001 uu: ~16 uu
/// visible amplitude, 4.0 s period, ~0.6 s phase lag; `docs/verification/NATIVE_PHASELOCK_TARGETING.md`
/// section 5).
pub fn step_phaselock_bob_z(
    prev_z_uu: f32,
    lift_end_z_uu: f32,
    elapsed_since_cast_sec: f32,
    dt_sec: f32,
) -> f32 {
    if !prev_z_uu.is_finite() || !lift_end_z_uu.is_finite() {
        return if lift_end_z_uu.is_finite() {
            lift_end_z_uu
        } else {
            0.0
        };
    }
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return prev_z_uu;
    }
    let target = f64::from(evaluate_phaselock_bob_target_z(
        lift_end_z_uu,
        elapsed_since_cast_sec,
    ));
    let prev = f64::from(prev_z_uu);
    let diff = target - prev;
    if diff * diff < 0.0001 {
        return target as f32;
    }
    let alpha = (f64::from(dt_sec) * f64::from(PHASELOCK_BOB_VINTERP_SPEED)).clamp(0.0, 1.0);
    (prev + diff * alpha) as f32
}

/// Evaluates the clamped `SphereCollapse` ramp (`0.0 -> 0.75`) over the final `2.0 s` of a Phaselock
/// hold (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md`, **UNVERIFIED**).
pub fn evaluate_phaselock_sphere_collapse(remaining: f32, duration: f32) -> f32 {
    if !remaining.is_finite() || !duration.is_finite() || duration <= 0.0 {
        return 0.0;
    }
    let window = PHASELOCK_COLLAPSE_DURATION_SEC.min(duration);
    if window <= 0.0 || remaining >= window {
        return 0.0;
    }
    let t = ((window - remaining.max(0.0)) / window).clamp(0.0, 1.0);
    t * PHASELOCK_MAX_COLLAPSE_VALUE
}

impl PhaselockOrb {
    /// Builds a validated Phaselock orb with [`DEFAULT_PHASELOCK_COLOR`]; returns `None` if any value is non-finite
    /// or if `radius <= 0` or `duration <= 0`.
    pub fn new(position: [f32; 3], radius: f32, duration: f32) -> Option<Self> {
        if !is_finite_3(position)
            || !radius.is_finite()
            || radius <= 0.0
            || !duration.is_finite()
            || duration <= 0.0
        {
            return None;
        }
        Some(Self {
            position,
            radius,
            remaining: duration,
            duration,
            color: DEFAULT_PHASELOCK_COLOR,
            sphere_collapse: None,
        })
    }

    /// Builds a validated Phaselock orb scaled from a target mesh's `Bounds.SphereRadius` using
    /// `DrawScale = Bounds.SphereRadius / PHASELOCK_BUBBLE_BASE_RADIUS_UU` (`66.7`;
    /// confirmed in game 2026-10-03, `docs/verification/PHASELOCK_STOCK_DATA.md` Round 5).
    pub fn from_bounds_sphere(
        position: [f32; 3],
        bounds_sphere_radius_uu: f32,
        duration: f32,
    ) -> Option<Self> {
        let draw_scale = phaselock_bubble_draw_scale(bounds_sphere_radius_uu)?;
        let radius = (PHASELOCK_BUBBLE_BASE_RADIUS_UU * draw_scale) / PHASELOCK_OUTER_BUBBLE_MESH_RADIUS;
        Self::new(position, radius, duration)
    }

    /// Builds a validated Phaselock orb scaled from a target collision cylinder's
    /// `(cylinder_radius_uu, cylinder_half_height_uu)` via [`phaselock_cylinder_bounds_radius`]
    /// (**UNVERIFIED** geometric circumsphere proxy when mesh bounds are unavailable).
    pub fn from_target_cylinder(
        position: [f32; 3],
        cylinder_radius_uu: f32,
        cylinder_half_height_uu: f32,
        duration: f32,
    ) -> Option<Self> {
        let bounds_r = phaselock_cylinder_bounds_radius(cylinder_radius_uu, cylinder_half_height_uu)?;
        Self::from_bounds_sphere(position, bounds_r, duration)
    }

    pub fn with_color(mut self, color: [f32; 3]) -> Self {
        self.color = color;
        self
    }

    /// Sets an optional explicit `SphereCollapse` override (`0.0..=0.75`); pass `None` to use the
    /// automatic final-`2.0 s` ramp (`docs/verification/NATIVE_PHASELOCK_PRESENTATION.md`, **UNVERIFIED**).
    pub fn with_sphere_collapse(mut self, sphere_collapse: Option<f32>) -> Self {
        self.sphere_collapse = sphere_collapse;
        self
    }

    /// Effective bubble draw scale relative to [`PHASELOCK_BUBBLE_BASE_RADIUS_UU`] (`66.7 uu`).
    pub fn bubble_draw_scale(&self) -> f32 {
        (self.radius * PHASELOCK_OUTER_BUBBLE_MESH_RADIUS) / PHASELOCK_BUBBLE_BASE_RADIUS_UU
    }

    /// Real-game-confirmed visible rim radius in uu (`bubble_draw_scale() * 48.6 uu`;
    /// `docs/verification/PHASELOCK_STOCK_DATA.md` Round 5).
    pub fn visible_rim_radius_uu(&self) -> f32 {
        self.bubble_draw_scale() * PHASELOCK_RIM_RADIUS_PER_DRAW_SCALE_UU
    }

    fn is_valid(&self) -> bool {
        is_finite_3(self.position)
            && self.radius.is_finite()
            && self.radius > 0.0
            && self.duration.is_finite()
            && self.duration > 0.0
            && self.remaining.is_finite()
            && self.remaining >= 0.0
            && is_non_negative_3(self.color)
            && self.sphere_collapse.is_none_or(|c| c.is_finite() && c >= 0.0)
    }
}

/// Deterministic animation envelope computed for an active [`PhaselockOrb`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockAnimState {
    /// Effective 3D radius in uu after scale-in, sustained pulse, and collapse fade-out.
    pub effective_radius: f32,
    /// Overall opacity envelope in `[0.0, 1.0]`.
    pub alpha: f32,
    /// Cast scale-in factor in `[0.0, 1.0]`.
    pub scale_in: f32,
    /// Collapse fade-out factor in `[0.0, 1.0]`.
    pub fade_out: f32,
    /// Normalized lifetime progress in `[0.0, 1.0]`.
    pub progress: f32,
    /// Sustained harmonic breathing multiplier around `1.0`.
    pub pulse: f32,
    /// `SphereCollapse` contraction parameter ramping `0.0 -> 0.75` over the final `2.0 s` (**UNVERIFIED**).
    pub sphere_collapse: f32,
    /// Simulation time in seconds driving counter-rotation and shader scroll.
    pub sim_time: f32,
}

impl PhaselockAnimState {
    /// Returns `true` when every field is finite and within its expected animation bounds.
    pub fn is_finite(&self) -> bool {
        self.effective_radius.is_finite()
            && self.effective_radius >= 0.0
            && self.alpha.is_finite()
            && (0.0..=1.0).contains(&self.alpha)
            && self.scale_in.is_finite()
            && (0.0..=1.0).contains(&self.scale_in)
            && self.fade_out.is_finite()
            && (0.0..=1.0).contains(&self.fade_out)
            && self.progress.is_finite()
            && (0.0..=1.0).contains(&self.progress)
            && self.pulse.is_finite()
            && self.pulse > 0.0
            && self.sphere_collapse.is_finite()
            && (0.0..=PHASELOCK_MAX_COLLAPSE_VALUE).contains(&self.sphere_collapse)
            && self.sim_time.is_finite()
    }
}

/// Evaluates the deterministic 3D Phaselock animation envelope (cast scale-in, sustained breathing pulse,
/// final-`2.0 s` `SphereCollapse` ramp, and end-of-duration collapse fade-out).
///
/// Strictly finite/NaN-safe even if `orb` contains non-finite or non-positive fields (**UNVERIFIED** host tuning).
pub fn evaluate_phaselock_anim(orb: &PhaselockOrb, sim_time: f32) -> PhaselockAnimState {
    let t = if sim_time.is_finite() { sim_time.rem_euclid(1_000_000.0) } else { 0.0 };
    let duration = if orb.duration.is_finite() && orb.duration > 0.0 { orb.duration } else { 0.0 };
    let remaining = if orb.remaining.is_finite() { orb.remaining.max(0.0) } else { 0.0 };
    let radius = if orb.radius.is_finite() && orb.radius > 0.0 { orb.radius.min(2_000.0) } else { 0.0 };
    let pulse = 1.0 + 0.045 * sin_f64(f64::from(t) * 5.2) as f32;
    if duration <= 0.0 || radius <= 0.0 {
        return PhaselockAnimState {
            effective_radius: 0.0,
            alpha: 0.0,
            scale_in: 0.0,
            fade_out: 0.0,
            progress: 1.0,
            pulse,
            sphere_collapse: 0.0,
            sim_time: t,
        };
    }

    let age = (duration - remaining).max(0.0);
    let progress = (age / duration).clamp(0.0, 1.0);

    // Smooth ease-out cubic scale-in over the first 0.18 s.
    let in_lin = (age / 0.18).clamp(0.0, 1.0);
    let inv_in = 1.0 - in_lin;
    let scale_in = (1.0 - inv_in * inv_in * inv_in).clamp(0.0, 1.0);
    let settle_bump = 0.06 * sin_f64(f64::from(in_lin) * std::f64::consts::PI) as f32;

    // Smoothstep collapse fade-out over the final 0.28 s.
    let out_lin = (remaining / 0.28).clamp(0.0, 1.0);
    let fade_out = (out_lin * out_lin * (3.0 - 2.0 * out_lin)).clamp(0.0, 1.0);

    let sphere_collapse = match orb.sphere_collapse {
        Some(c) if c.is_finite() => c.clamp(0.0, PHASELOCK_MAX_COLLAPSE_VALUE),
        _ => evaluate_phaselock_sphere_collapse(remaining, duration),
    };
    let collapse_shrink = 1.0 - 0.32 * sphere_collapse;

    let radius_scale = ((0.25 + 0.75 * scale_in + settle_bump)
        * (0.35 + 0.65 * fade_out)
        * collapse_shrink
        * pulse)
        .max(0.05);
    let effective_radius = (radius * radius_scale).max(0.0);
    let alpha = (scale_in * fade_out).clamp(0.0, 1.0);

    PhaselockAnimState {
        effective_radius: if effective_radius.is_finite() { effective_radius } else { 0.0 },
        alpha: if alpha.is_finite() { alpha } else { 0.0 },
        scale_in,
        fade_out,
        progress,
        pulse,
        sphere_collapse,
        sim_time: t,
    }
}

/// Multi-stage Maya Phaselock VFX timeline stage calibrated to the live-confirmed real-game timeline
/// (`docs/verification/REALGAME_GROUND_TRUTH.md`, `docs/verification/PHASELOCK_STOCK_DATA.md`,
/// `docs/verification/ACTION_SKILL_HUD.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PhaselockStage {
    /// `0.00..0.70 s`: `0.25 s` first-person hand notify (`Phase_Lock_Lift`), dark blue-black vignette
    /// (`0.30-0.40 s`), saturated blue palm orb + cyan tattoo glow (`~0.45-0.49 s`).
    CastFlash,
    /// `0.70..1.00 s`: `LockTarget` (`LiftDuration = 0.70 s`), large blue-white target burst + vertical
    /// streaks + brief blue screen tint peaking at `1.00 s`.
    LiftOrb,
    /// `1.00..outro_start`: sustained dark violet sphere with near-black core and orbiting blue-violet
    /// wisps (`1.5-4.5 s` live capture) with `VInterpTo`-smoothed hover bob.
    HoldTether,
    /// Active skill-modifier burst windows during lock (`Helios` at `0.75 s`, `Converge` at `1.25 s`,
    /// `Ruin` staggered Slag/Shock/Corrosive pulses at `+0.0 / +1.0 / +2.0 s`, or `Sub-Sequence` seek).
    SkillModifierBursts,
    /// `outro_start..skill_duration_sec` (`4.60..5.70 s` base; `LockFadeOutTime = 1.1 s`): bright
    /// cyan-white shrinking release ring (`4.7-5.2 s`) followed by faint wider violet halo (`5.3-5.5 s`)
    /// before `ReleaseTarget` (`5.70 s`).
    ReleaseBurst,
}

/// Skill modifiers shaping Maya's Phaselock VFX timeline duration and burst triggers
/// (cooked `GD_Siren_Streaming_SF.upk` & `docs/verification/PHASELOCK_STOCK_DATA.md`; modifier burst
/// timings remain **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PhaselockModifiers {
    pub converge: bool,
    pub helios: bool,
    pub ruin: bool,
    pub sub_sequence: bool,
    /// Suspension rank (`0..=5`, `+0.5 s` lock duration per grade; clamped to `5`).
    pub suspension_grade: u8,
    /// Diminishing returns flag (`0.6x` lock duration scale on repeat locks within `25 s`).
    pub diminishing_returns: bool,
}

impl PhaselockModifiers {
    /// Returns a copy with `suspension_grade` clamped to the valid `0..=5` rank ceiling.
    pub const fn sanitized(mut self) -> Self {
        if self.suspension_grade > 5 {
            self.suspension_grade = 5;
        }
        self
    }

    /// Returns `true` when any visual skill modifier (`converge`, `helios`, `ruin`, `sub_sequence`) is active.
    pub const fn any_augment_active(self) -> bool {
        self.converge || self.helios || self.ruin || self.sub_sequence
    }
}

/// Complete 6-augment visual toggle bundle for Maya's 3D Phaselock orb & live VFX frame sync
/// (Converge pull vortex rings, Ruin multi-element Slag/Corrosive/Shock/Fire tendrils, Helios fiery
/// eruption flash, Sweet Release homing heal orbs, Thoughtlock magenta/violet shift, Sub-Sequence
/// orb re-seek; **UNVERIFIED** host visual tuning).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PhaselockAugmentVisuals {
    pub converge: bool,
    pub ruin: bool,
    pub helios: bool,
    pub sweet_release: bool,
    pub thoughtlock: bool,
    pub sub_sequence: bool,
}

impl PhaselockAugmentVisuals {
    /// Builds [`Self`] from [`PhaselockModifiers`] (with `sweet_release` and `thoughtlock` defaulting
    /// to `false` until explicitly set by the caller).
    pub const fn from_modifiers(mods: PhaselockModifiers) -> Self {
        Self {
            converge: mods.converge,
            ruin: mods.ruin,
            helios: mods.helios,
            sweet_release: false,
            thoughtlock: false,
            sub_sequence: mods.sub_sequence,
        }
    }

    /// Returns `true` when at least one of the 6 Maya Phaselock visual augments is active.
    pub const fn any_active(self) -> bool {
        self.converge
            || self.ruin
            || self.helios
            || self.sweet_release
            || self.thoughtlock
            || self.sub_sequence
    }

    /// Returns the linear RGB 3D orb tint for the active augment combination (`THOUGHTLOCK_MAGENTA_VIOLET_RGB`
    /// when `thoughtlock` is enabled, warm solar-violet accent when `helios` is active without `thoughtlock`,
    /// otherwise [`DEFAULT_PHASELOCK_COLOR`]; **UNVERIFIED** host tuning).
    pub const fn orb_tint_rgb(self) -> [f32; 3] {
        let helios_tint = [1.08, 0.34, 0.92];
        if self.thoughtlock {
            THOUGHTLOCK_MAGENTA_VIOLET_RGB
        } else if self.helios {
            helios_tint
        } else {
            DEFAULT_PHASELOCK_COLOR
        }
    }
}

impl From<PhaselockModifiers> for PhaselockAugmentVisuals {
    fn from(mods: PhaselockModifiers) -> Self {
        Self::from_modifiers(mods)
    }
}

/// Pure deterministic evaluation of Maya's multi-stage Phaselock VFX timeline at `elapsed_sec` since cast.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockTimelineEval {
    pub stage: PhaselockStage,
    pub elapsed_sec: f32,
    pub skill_duration_sec: f32,
    pub outro_start_sec: f32,
    pub total_end_sec: f32,
    /// True while first-person hand cast orb / swirls are active (`0.25..1.00 s`; live-confirmed onset).
    pub hand_orb_active: bool,
    /// Screen-edge dark blue-black vignette weight in `[0.0, 1.0]` (`0.30-0.45 s` peak; **UNVERIFIED** curve).
    pub vignette_strength: f32,
    /// Brief blue screen tint weight in `[0.0, 1.0]` during `0.70-1.05 s` target burst (**UNVERIFIED** curve).
    pub screen_tint_strength: f32,
    /// First-person Siren tattoo glow intensity in `[0.0, 0.8]` (`Phaselock_TatooGlow`, `1.0 s`; **UNVERIFIED**).
    pub tattoo_glow: f32,
    /// Normalized `PhaselockLight` brightness multiplier in `[0.0, 1.0]` (`0->1` lift, `1` hold, `1->0` outro;
    /// `docs/verification/NATIVE_PHASELOCK_PRESENTATION.md` section 4, **UNVERIFIED**).
    pub light_intensity_factor: f32,
    /// True while the 3D Phaselock target bubble is active (`0.70 s..skill_duration_sec`).
    pub bubble_visible: bool,
    /// `SphereCollapse` contraction parameter in `[0.0, 0.75]` over final `2.0 s` (**UNVERIFIED**).
    pub sphere_collapse: f32,
    /// Bright cyan-white shrinking release ring weight in `[0.0, 1.0]` (`~4.7-5.2 s` live capture; **UNVERIFIED**).
    pub release_cyan_ring_weight: f32,
    /// Faint wider violet pre-drop halo weight in `[0.0, 1.0]` (`~5.3-5.5 s` live capture; **UNVERIFIED**).
    pub release_violet_halo_weight: f32,
    /// True while a Converge / Helios / Ruin modifier burst window is currently executing.
    pub modifier_burst_active: bool,
    /// True while `elapsed_sec < skill_duration_sec` (before `ReleaseTarget`).
    pub active: bool,
}

/// Computes Maya's active Phaselock duration from cast to `ReleaseTarget` (`LiftDuration 0.7 s +
/// LockDuration`), factoring in Suspension (`+0.5 s` per grade `0..=5`) and diminishing returns (`0.6x`).
///
/// Base un-modified duration is `5.7 s` (`0.7 + 5.0`), matching live-confirmed `ReleaseTarget` at
/// `5.730-5.743 s` (`docs/verification/PHASELOCK_STOCK_DATA.md`, `docs/verification/ACTION_SKILL_HUD.md`).
pub fn phaselock_skill_duration_sec(modifiers: PhaselockModifiers) -> f32 {
    let base_lock = PHASELOCK_BASE_LOCK_ATTRIBUTE_SEC
        + f32::from(modifiers.suspension_grade.min(5)) * PHASELOCK_SUSPENSION_BONUS_PER_GRADE_SEC;
    let scaled_lock = if modifiers.diminishing_returns {
        base_lock * PHASELOCK_DIMINISHING_RETURNS_SCALE
    } else {
        base_lock
    };
    PHASELOCK_LIFT_DURATION_SEC + scaled_lock
}

/// Evaluates Maya's multi-stage Phaselock VFX timeline (`CastFlash` -> `LiftOrb` -> `HoldTether` /
/// `SkillModifierBursts` -> `ReleaseBurst`) at `elapsed_sec` since cast.
///
/// Live-confirmed anchors (`docs/verification/REALGAME_GROUND_TRUTH.md`,
/// `docs/verification/PHASELOCK_STOCK_DATA.md`): `0.25 s` hand FX notify, `0.70 s` `LockTarget`,
/// `1.00 s` lift/burst peak, `4.60 s` outro (`LockFadeOutTime = 1.1 s`), `5.70 s` `ReleaseTarget`,
/// `6.70 s` `EndSkill` (`ReleaseBufferTime = 1.0 s`). Modifier burst windows and curve shapes are **UNVERIFIED**.
pub fn evaluate_phaselock_timeline(
    elapsed_sec: f32,
    modifiers: PhaselockModifiers,
) -> PhaselockTimelineEval {
    let t = if elapsed_sec.is_finite() {
        elapsed_sec.max(0.0)
    } else {
        0.0
    };
    let skill_duration_sec = phaselock_skill_duration_sec(modifiers);
    let outro_start_sec = (skill_duration_sec - PHASELOCK_LOCK_FADE_OUT_SEC).max(PHASELOCK_LIFT_PEAK_SEC);
    let total_end_sec = skill_duration_sec + PHASELOCK_RELEASE_BUFFER_SEC;
    let active = t < skill_duration_sec;

    let hand_orb_active = t >= PHASELOCK_HAND_FX_NOTIFY_SEC && t <= PHASELOCK_LIFT_PEAK_SEC;
    let vignette_strength = if (0.25..0.65).contains(&t) {
        let u = ((t - 0.25) / 0.40).clamp(0.0, 1.0);
        (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let screen_tint_strength = if (PHASELOCK_LIFT_DURATION_SEC..1.10).contains(&t) {
        let u = ((t - PHASELOCK_LIFT_DURATION_SEC) / 0.40).clamp(0.0, 1.0);
        (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let tattoo_glow = if t >= PHASELOCK_HAND_FX_NOTIFY_SEC
        && t < PHASELOCK_HAND_FX_NOTIFY_SEC + PHASELOCK_TATTOO_GLOW_DURATION_SEC
    {
        let u = ((t - PHASELOCK_HAND_FX_NOTIFY_SEC) / PHASELOCK_TATTOO_GLOW_DURATION_SEC)
            .clamp(0.0, 1.0);
        (0.8 * sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 0.8)
    } else {
        0.0
    };

    let light_intensity_factor = if !active {
        0.0
    } else if t < PHASELOCK_LIFT_DURATION_SEC {
        (t / PHASELOCK_LIFT_DURATION_SEC).clamp(0.0, 1.0)
    } else if t < outro_start_sec {
        1.0
    } else {
        ((skill_duration_sec - t) / PHASELOCK_LOCK_FADE_OUT_SEC).clamp(0.0, 1.0)
    };

    let bubble_visible = t >= PHASELOCK_LIFT_DURATION_SEC && active;
    let lock_duration = (skill_duration_sec - PHASELOCK_LIFT_DURATION_SEC).max(0.01);
    let remaining_lock = (skill_duration_sec - t).max(0.0);
    let sphere_collapse = if bubble_visible {
        evaluate_phaselock_sphere_collapse(remaining_lock, lock_duration)
    } else {
        0.0
    };

    let outro_elapsed = (t - outro_start_sec).max(0.0);
    let release_cyan_ring_weight = if active && t >= outro_start_sec && outro_elapsed <= 0.70 {
        let u = (outro_elapsed / 0.70).clamp(0.0, 1.0);
        (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let release_violet_halo_weight = if active && t >= outro_start_sec + 0.55 {
        let halo_span = (skill_duration_sec - (outro_start_sec + 0.55)).max(0.10);
        let u = ((t - (outro_start_sec + 0.55)) / halo_span).clamp(0.0, 1.0);
        (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let helios_window = modifiers.helios
        && t >= PHASELOCK_HELIOS_DELAY_SEC
        && t <= PHASELOCK_HELIOS_DELAY_SEC + 0.65;
    let converge_window = modifiers.converge
        && t >= PHASELOCK_CONVERGE_DELAY_SEC
        && t <= PHASELOCK_CONVERGE_DELAY_SEC + 0.55;
    let ruin_window = modifiers.ruin
        && t >= PHASELOCK_LIFT_DURATION_SEC
        && t <= PHASELOCK_LIFT_DURATION_SEC + PHASELOCK_RUIN_PULSE_INTERVAL_SEC * 2.0 + 0.65;
    let modifier_burst_active = active && (helios_window || converge_window || ruin_window);

    let stage = if t < PHASELOCK_LIFT_DURATION_SEC {
        PhaselockStage::CastFlash
    } else if t < PHASELOCK_LIFT_PEAK_SEC {
        PhaselockStage::LiftOrb
    } else if t >= outro_start_sec {
        PhaselockStage::ReleaseBurst
    } else if modifier_burst_active {
        PhaselockStage::SkillModifierBursts
    } else {
        PhaselockStage::HoldTether
    };

    PhaselockTimelineEval {
        stage,
        elapsed_sec: t,
        skill_duration_sec,
        outro_start_sec,
        total_end_sec,
        hand_orb_active,
        vignette_strength,
        screen_tint_strength,
        tattoo_glow,
        light_intensity_factor,
        bubble_visible,
        sphere_collapse,
        release_cyan_ring_weight,
        release_violet_halo_weight,
        modifier_burst_active,
        active,
    }
}

/// Active pool counts and configured hard capacities for [`VfxState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VfxBudgetSnapshot {
    pub tracers: usize,
    pub muzzle_flashes: usize,
    pub sparks: usize,
    pub casings: usize,
    pub burst_rings: usize,
    pub tendrils: usize,
    pub acid_clouds: usize,
    pub healing_orbs: usize,
    pub status_particles: usize,
    pub combat_alpha_particles: usize,
    pub impact_decals: usize,
    pub max_vfx_quads: usize,
}

/// Procedural 3D mesh buffers for Maya's Phaselock vortex (inner sphere, 2 tilted torus tether rings, outer bubble).
#[derive(Debug, Clone, PartialEq)]
pub struct PhaselockMeshData {
    /// Little-endian packed vertices (`vertex_count * PHASELOCK_VERTEX_BYTES` bytes).
    pub vertices: Vec<u8>,
    /// Triangle-list `u32` vertex indices (`index_count` elements, multiple of 3).
    pub indices: Vec<u32>,
    pub vertex_count: usize,
    pub index_count: usize,
}

impl PhaselockMeshData {
    /// Validates strict vertex/index bounds, byte-length alignment, index range, and finite floats
    /// across all vertices (**UNVERIFIED** host geometry invariant).
    pub fn is_valid(&self) -> bool {
        if self.vertex_count == 0
            || self.vertex_count > PHASELOCK_MAX_MESH_VERTICES
            || self.index_count == 0
            || self.index_count > PHASELOCK_MAX_MESH_INDICES
            || self.index_count % 3 != 0
            || self.vertices.len() != self.vertex_count.saturating_mul(PHASELOCK_VERTEX_BYTES)
            || self.indices.len() != self.index_count
        {
            return false;
        }
        let max_idx = self.vertex_count as u32;
        if self.indices.iter().any(|&idx| idx >= max_idx) {
            return false;
        }
        for chunk in self.vertices.chunks_exact(4) {
            let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
            if !v.is_finite() {
                return false;
            }
        }
        true
    }

    /// Computes the maximum Euclidean vertex radius in local mesh space (`0.0` if empty or invalid).
    pub fn bounding_radius(&self) -> f32 {
        let mut max_r2 = 0.0_f64;
        for chunk in self.vertices.chunks_exact(PHASELOCK_VERTEX_BYTES) {
            let x = f64::from(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            let y = f64::from(f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
            let z = f64::from(f32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]));
            let r2 = x * x + y * y + z * z;
            if r2.is_finite() && r2 > max_r2 {
                max_r2 = r2;
            }
        }
        sqrt_f64(max_r2) as f32
    }
}

fn push_phaselock_vertex(
    out: &mut Vec<u8>,
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    part: f32,
) {
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    for v in pos
        .into_iter()
        .chain(normal)
        .chain(uv)
        .chain([part])
    {
        out.extend_from_slice(&clean(v).to_le_bytes());
    }
}

fn append_uv_sphere(
    vertices: &mut Vec<u8>,
    indices: &mut Vec<u32>,
    vertex_count: &mut usize,
    radius: f64,
    lon_segments: usize,
    lat_segments: usize,
    part: f32,
) {
    let origin = [0.0, 0.0, 0.0];
    append_offset_uv_sphere(vertices, indices, vertex_count, origin, radius, lon_segments, lat_segments, part);
}

#[allow(clippy::too_many_arguments)]
fn append_offset_uv_sphere(
    vertices: &mut Vec<u8>,
    indices: &mut Vec<u32>,
    vertex_count: &mut usize,
    center: [f64; 3],
    radius: f64,
    lon_segments: usize,
    lat_segments: usize,
    part: f32,
) {
    if !radius.is_finite()
        || radius <= 0.0
        || !center.iter().all(|c| c.is_finite())
        || lon_segments < 3
        || lat_segments < 2
    {
        return;
    }
    let add_verts = (lat_segments + 1).saturating_mul(lon_segments + 1);
    let add_indices = lat_segments.saturating_mul(lon_segments).saturating_mul(6);
    if vertex_count.saturating_add(add_verts) > PHASELOCK_MAX_MESH_VERTICES
        || indices.len().saturating_add(add_indices) > PHASELOCK_MAX_MESH_INDICES
    {
        return;
    }
    let base = *vertex_count as u32;
    let stride = (lon_segments + 1) as u32;
    for lat in 0..=lat_segments {
        let v = lat as f64 / lat_segments as f64;
        let theta = v * std::f64::consts::PI;
        let st = sin_f64(theta);
        let ct = cos_f64(theta);
        for lon in 0..=lon_segments {
            let u = lon as f64 / lon_segments as f64;
            let phi = u * std::f64::consts::TAU;
            let sp = sin_f64(phi);
            let cp = cos_f64(phi);
            let nx = st * cp;
            let ny = st * sp;
            let nz = ct;
            push_phaselock_vertex(
                vertices,
                [
                    (center[0] + nx * radius) as f32,
                    (center[1] + ny * radius) as f32,
                    (center[2] + nz * radius) as f32,
                ],
                [nx as f32, ny as f32, nz as f32],
                [u as f32, v as f32],
                part,
            );
            *vertex_count += 1;
        }
    }
    for lat in 0..lat_segments as u32 {
        for lon in 0..lon_segments as u32 {
            let i00 = base + lat * stride + lon;
            let i10 = i00 + 1;
            let i01 = i00 + stride;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
        }
    }
}

fn rotate_xy_f64(v: [f64; 3], tilt_x: f64, tilt_y: f64) -> [f64; 3] {
    let (sx, cx) = (sin_f64(tilt_x), cos_f64(tilt_x));
    let a = [v[0], v[1] * cx - v[2] * sx, v[1] * sx + v[2] * cx];
    let (sy, cy) = (sin_f64(tilt_y), cos_f64(tilt_y));
    [a[0] * cy + a[2] * sy, a[1], -a[0] * sy + a[2] * cy]
}

#[allow(clippy::too_many_arguments)]
fn append_tilted_torus(
    vertices: &mut Vec<u8>,
    indices: &mut Vec<u32>,
    vertex_count: &mut usize,
    major_r: f64,
    minor_r: f64,
    major_segments: usize,
    minor_segments: usize,
    tilt_x_rad: f64,
    tilt_y_rad: f64,
    part: f32,
) {
    if !major_r.is_finite()
        || major_r <= 0.0
        || !minor_r.is_finite()
        || minor_r <= 0.0
        || !tilt_x_rad.is_finite()
        || !tilt_y_rad.is_finite()
        || major_segments < 3
        || minor_segments < 3
    {
        return;
    }
    let add_verts = (major_segments + 1).saturating_mul(minor_segments + 1);
    let add_indices = major_segments.saturating_mul(minor_segments).saturating_mul(6);
    if vertex_count.saturating_add(add_verts) > PHASELOCK_MAX_MESH_VERTICES
        || indices.len().saturating_add(add_indices) > PHASELOCK_MAX_MESH_INDICES
    {
        return;
    }
    let base = *vertex_count as u32;
    let stride = (minor_segments + 1) as u32;
    for maj in 0..=major_segments {
        let u = maj as f64 / major_segments as f64;
        let phi = u * std::f64::consts::TAU;
        let cp = cos_f64(phi);
        let sp = sin_f64(phi);
        for min in 0..=minor_segments {
            let v = min as f64 / minor_segments as f64;
            let theta = v * std::f64::consts::TAU;
            let ct = cos_f64(theta);
            let st = sin_f64(theta);
            let r = major_r + minor_r * ct;
            let p_raw = [r * cp, r * sp, minor_r * st];
            let n_raw = [ct * cp, ct * sp, st];
            let p = rotate_xy_f64(p_raw, tilt_x_rad, tilt_y_rad);
            let n = normalize_f64(rotate_xy_f64(n_raw, tilt_x_rad, tilt_y_rad))
                .unwrap_or([0.0, 0.0, 1.0]);
            push_phaselock_vertex(
                vertices,
                [p[0] as f32, p[1] as f32, p[2] as f32],
                [n[0] as f32, n[1] as f32, n[2] as f32],
                [u as f32, v as f32],
                part,
            );
            *vertex_count += 1;
        }
    }
    for maj in 0..major_segments as u32 {
        for min in 0..minor_segments as u32 {
            let i00 = base + maj * stride + min;
            let i10 = i00 + 1;
            let i01 = i00 + stride;
            let i11 = i01 + 1;
            indices.extend_from_slice(&[i00, i01, i10, i10, i01, i11]);
        }
    }
}

/// Builds the procedural unit-scale 3D Phaselock vortex mesh:
/// 1. Inner UV-sphere energy core (`r = 0.62`, 24x16)
/// 2. Tilted 3D toroidal energy tether ring A (`R = 1.12`, tube `r = 0.065`, 48x12)
/// 3. Counter-tilted 3D toroidal energy tether ring B (`R = 1.24`, tube `r = 0.055`, 48x12)
/// 4. Outer translucent containment bubble sphere (`r = 1.48`, 28x18)
pub fn build_phaselock_vortex_mesh() -> PhaselockMeshData {
    let mut vertices = Vec::with_capacity(2300 * PHASELOCK_VERTEX_BYTES);
    let mut indices = Vec::with_capacity(12_300);
    let mut vertex_count = 0usize;

    append_uv_sphere(&mut vertices, &mut indices, &mut vertex_count, 0.62, 24, 16, PART_CORE_SPHERE);
    append_tilted_torus(
        &mut vertices,
        &mut indices,
        &mut vertex_count,
        1.12,
        0.065,
        48,
        12,
        0.56,
        0.31,
        PART_RING_A,
    );
    append_tilted_torus(
        &mut vertices,
        &mut indices,
        &mut vertex_count,
        1.24,
        0.055,
        48,
        12,
        -0.66,
        -0.42,
        PART_RING_B,
    );
    append_uv_sphere(&mut vertices, &mut indices, &mut vertex_count, 1.48, 28, 18, PART_OUTER_BUBBLE);

    let index_count = indices.len();
    PhaselockMeshData {
        vertices,
        indices,
        vertex_count,
        index_count,
    }
}

/// Builds a strictly bounded, finite/NaN-safe 3D Phaselock vortex mesh augmented with geometry
/// for any active Maya skill augments (`Converge` pull vortex ring, `Ruin` 4-element tilted tendril
/// rings, `Helios` inner solar eruption corona shell, `Sweet Release` orbiting heal-orb satellites,
/// `Thoughtlock` psychic crown ring, `Sub-Sequence` outer re-seek halo ring; **UNVERIFIED** host tuning).
///
/// Always satisfies [`PhaselockMeshData::is_valid`] and `vertex_count <= PHASELOCK_MAX_MESH_VERTICES`
/// / `index_count <= PHASELOCK_MAX_MESH_INDICES` even with all 6 augments enabled simultaneously.
pub fn build_phaselock_augmented_mesh(augments: PhaselockAugmentVisuals) -> PhaselockMeshData {
    let mut mesh = build_phaselock_vortex_mesh();
    let mut vertex_count = mesh.vertex_count;

    if augments.converge {
        // Outer inward-pull vortex ring.
        append_tilted_torus(&mut mesh.vertices, &mut mesh.indices, &mut vertex_count, 1.62, 0.045, 32, 8, 0.22, -0.36, PART_RING_A);
    }
    if augments.ruin {
        // Four staggered multi-element tendril torus rings (Slag / Corrosive / Shock / Fire).
        let ruin_rings = [
            (1.34_f64, 0.92_f64, 0.18_f64, PART_RING_A),
            (1.38_f64, -0.88_f64, 0.44_f64, PART_RING_B),
            (1.42_f64, 0.34_f64, -0.96_f64, PART_RING_A),
            (1.45_f64, -0.38_f64, -0.84_f64, PART_RING_B),
        ];
        for (major_r, tx, ty, part) in ruin_rings {
            append_tilted_torus(&mut mesh.vertices, &mut mesh.indices, &mut vertex_count, major_r, 0.032, 24, 6, tx, ty, part);
        }
    }
    if augments.helios {
        // Inner solar-eruption corona shell.
        append_uv_sphere(&mut mesh.vertices, &mut mesh.indices, &mut vertex_count, 0.84, 16, 10, PART_CORE_SPHERE);
    }
    if augments.sweet_release {
        // Twin orbiting Sweet Release heal-orb satellites.
        let sat_a = [1.58, 0.0, 0.38];
        let sat_b = [-1.58, 0.0, -0.38];
        append_offset_uv_sphere(&mut mesh.vertices, &mut mesh.indices, &mut vertex_count, sat_a, 0.14, 10, 6, PART_RING_A);
        append_offset_uv_sphere(&mut mesh.vertices, &mut mesh.indices, &mut vertex_count, sat_b, 0.14, 10, 6, PART_RING_B);
    }
    if augments.thoughtlock {
        // Psychic magenta/violet Thoughtlock crown ring.
        append_tilted_torus(&mut mesh.vertices, &mut mesh.indices, &mut vertex_count, 1.56, 0.038, 28, 8, 0.12, 0.12, PART_RING_B);
    }
    if augments.sub_sequence {
        // Outer Sub-Sequence re-seek comet halo ring.
        append_tilted_torus(&mut mesh.vertices, &mut mesh.indices, &mut vertex_count, 1.70, 0.030, 28, 6, -0.28, 0.52, PART_RING_A);
    }

    mesh.vertex_count = vertex_count;
    mesh.index_count = mesh.indices.len();
    mesh
}

#[derive(Debug, Clone, Copy)]
struct TracerEffect {
    start: [f32; 3],
    end: [f32; 3],
    color: [f32; 3],
    half_width: f32,
    age: f32,
    duration: f32,
}

#[derive(Debug, Clone, Copy)]
struct MuzzleFlashEffect {
    position: [f32; 3],
    half_size: f32,
    color: [f32; 3],
    roll_rad: f32,
    age: f32,
    duration: f32,
}

#[derive(Debug, Clone, Copy)]
struct SparkEffect {
    position: [f32; 3],
    velocity: [f32; 3],
    half_size: f32,
    color: [f32; 3],
    shape: f32,
    age: f32,
    duration: f32,
}

/// Ballistic spinning brass shell casing ejected from a fired weapon (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy)]
struct ShellCasing {
    position: [f32; 3],
    velocity: [f32; 3],
    half_size: f32,
    color: [f32; 3],
    roll_rad: f32,
    angular_vel: f32,
    age: f32,
    duration: f32,
}

/// Expanding (or inward-contracting singularity) glowing shockwave ring for Phaselock / Converge /
/// Helios / Ruin / Explosive splashes and surface-aligned hexagonal shield hits (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy)]
struct BurstRingEffect {
    center: [f32; 3],
    max_radius: f32,
    color: [f32; 3],
    phase_seed: f32,
    age: f32,
    duration: f32,
    inward: bool,
    shape: f32,
    surface_normal: Option<[f32; 3]>,
}

/// Alpha-blended surface combat particle (crimson blood droplets & mist, snow/ice puffs & chips,
/// stone/wood/metal dust clouds, and Torgue rocket exhaust smoke; **UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy)]
struct CombatAlphaParticle {
    position: [f32; 3],
    velocity: [f32; 3],
    gravity_z: f32,
    drag: f32,
    start_half_size: f32,
    end_half_size: f32,
    color: [f32; 3],
    base_alpha: f32,
    roll_rad: f32,
    angular_vel: f32,
    shape: f32,
    phase_seed: f32,
    age: f32,
    duration: f32,
}

/// Persistent surface-oriented impact decal stored in [`ImpactDecalRing`] (**UNVERIFIED** host polish).
#[derive(Debug, Clone, Copy)]
struct ImpactDecal {
    position: [f32; 3],
    normal: [f32; 3],
    radius_uu: f32,
    kind: ImpactDecalKind,
    roll_rad: f32,
    phase_seed: f32,
    age: f32,
    duration: f32,
}

/// Fixed-capacity 64-slot ring buffer of persistent surface impact decals (**UNVERIFIED** host polish).
#[derive(Debug, Clone)]
struct ImpactDecalRing {
    slots: [Option<ImpactDecal>; MAX_IMPACT_DECALS],
    cursor: usize,
}

impl Default for ImpactDecalRing {
    fn default() -> Self {
        Self {
            slots: [None; MAX_IMPACT_DECALS],
            cursor: 0,
        }
    }
}

impl ImpactDecalRing {
    fn clear(&mut self) {
        self.slots = [None; MAX_IMPACT_DECALS];
        self.cursor = 0;
    }

    fn is_empty(&self) -> bool {
        self.slots.iter().all(Option::is_none)
    }

    fn len(&self) -> usize {
        self.slots.iter().filter(|s| s.is_some()).count()
    }

    fn push(&mut self, decal: ImpactDecal) {
        self.slots[self.cursor] = Some(decal);
        self.cursor = (self.cursor + 1) % MAX_IMPACT_DECALS;
    }

    fn step(&mut self, dt: f32) {
        for slot in &mut self.slots {
            if let Some(d) = slot.as_mut() {
                d.age += dt;
                if !d.age.is_finite() || d.age >= d.duration {
                    *slot = None;
                }
            }
        }
    }

    /// Iterates active decals from oldest slot to newest slot for deterministic back-to-front compositing.
    fn iter_oldest_first(&self) -> impl Iterator<Item = &ImpactDecal> {
        let start = self.cursor;
        (0..MAX_IMPACT_DECALS).filter_map(move |offset| {
            self.slots[(start + offset) % MAX_IMPACT_DECALS].as_ref()
        })
    }
}

/// Motion kind for a Siren energy tendril / arc ribbon (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TendrilMode {
    /// Orbits around `center` on a tilted ellipse (Phaselock swirling tendrils).
    Orbiting,
    /// Pulls inward from `start` toward `end` (Converge singularity pull arcs).
    ConvergePull,
    /// Crackling static / expanding arc between `start` and `end` (Ruin / Helios / miss fizzle).
    StaticArc,
}

/// Swirling or arcing Siren energy ribbon emitted by Phaselock, Converge, Helios, Ruin, Shock, and miss fizzles
/// (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy)]
struct TendrilArcEffect {
    mode: TendrilMode,
    start: [f32; 3],
    end: [f32; 3],
    orbit_radius: f32,
    orbit_angle: f32,
    orbit_speed: f32,
    orbit_tilt: f32,
    half_width: f32,
    color: [f32; 3],
    shape: f32,
    phase_seed: f32,
    age: f32,
    duration: f32,
}

/// Lingering acidic lime-green corrosive cloud spawned by Maya's Cloud Kill (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy)]
struct AcidCloudEffect {
    center: [f32; 3],
    radius: f32,
    color: [f32; 3],
    phase_seed: f32,
    age: f32,
    duration: f32,
}

/// Homing magenta-pink healing orb spawned by Maya's Sweet Release (**UNVERIFIED** host approximation).
#[derive(Debug, Clone, Copy)]
struct SweetReleaseOrbEffect {
    origin: [f32; 3],
    control: [f32; 3],
    target: [f32; 3],
    position: [f32; 3],
    prev_position: [f32; 3],
    half_size: f32,
    color: [f32; 3],
    phase_seed: f32,
    age: f32,
    duration: f32,
}

/// Drifting elemental status-tick particle around an afflicted target (**UNVERIFIED**).
#[derive(Debug, Clone, Copy)]
struct StatusParticleEffect {
    position: [f32; 3],
    velocity: [f32; 3],
    accel_z: f32,
    half_size: f32,
    color: [f32; 3],
    shape: f32,
    phase_seed: f32,
    age: f32,
    duration: f32,
}

/// Stateful per-cast Maya Phaselock multi-stage VFX timeline driver (zero heap allocations).
#[derive(Debug, Clone, Copy)]
struct PhaselockTimelineState {
    hand_world: [f32; 3],
    target_world: [f32; 3],
    target_bounds_radius_uu: f32,
    modifiers: PhaselockModifiers,
    elapsed_sec: f32,
    cast_flash_fired: bool,
    lift_burst_fired: bool,
    helios_fired: bool,
    converge_fired: bool,
    ruin_pulse_stage: u8,
    release_burst_fired: bool,
    next_hold_tether_sec: f32,
}

/// Per-frame world-space un-inked additive optical glow flare billboard (e.g. Claptrap's
/// emerald-cyan antenna beacon halo and eye lens bloom; **UNVERIFIED** host presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GlowFlareVisual {
    pub position: [f32; 3],
    pub radius_uu: f32,
    pub color_rgb: [f32; 3],
    pub alpha: f32,
}

impl GlowFlareVisual {
    pub fn is_valid(&self) -> bool {
        is_finite_3(self.position)
            && is_finite_3(self.color_rgb)
            && self.radius_uu.is_finite()
            && self.radius_uu > 0.0
            && self.alpha.is_finite()
            && self.alpha > 0.0
    }
}

/// Per-frame horizontal directional grounded contact shadow ellipse cast on the ground plane
/// beneath a story actor (**UNVERIFIED** host presentation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GroundShadowVisual {
    /// Center of the shadow ellipse in world space (slightly offset along `-sun_dir.xy`, `z + 1.5 uu`).
    pub center: [f32; 3],
    /// Unit horizontal shadow elongation axis `[dx, dy]` (pointing away from the sun).
    pub dir_xy: [f32; 2],
    /// Semi-major radius along `dir_xy` (uu).
    pub radius_major_uu: f32,
    /// Semi-minor radius perpendicular to `dir_xy` (uu).
    pub radius_minor_uu: f32,
    /// Linear RGB shadow tint (black for proportional attenuation in HDR).
    pub color_rgb: [f32; 3],
    /// Peak center opacity in `0.0..=1.0`.
    pub opacity: f32,
}

impl GroundShadowVisual {
    pub fn is_valid(&self) -> bool {
        is_finite_3(self.center)
            && self.dir_xy.iter().all(|c| c.is_finite())
            && is_finite_3(self.color_rgb)
            && self.radius_major_uu.is_finite()
            && self.radius_major_uu > 0.0
            && self.radius_minor_uu.is_finite()
            && self.radius_minor_uu > 0.0
            && self.opacity.is_finite()
            && self.opacity > 0.0
    }
}

/// Per-frame additive volumetric forward optic spotlight cone emitted from Claptrap's eye lens
/// along his live `Bone_Lens` / `SkelControlLookAt` aim direction (suppressed when
/// `claptrap_blinded == true` during Eye-Rip; drawn in Wave 8B's `post_ink_translucent` pass so
/// sky-depth fog and black ink never crush it).
///
/// **Status: UNVERIFIED** clean-room host visual presentation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeSpotlightConeVisual {
    /// World-space cone apex at Claptrap's eye lens (uu).
    pub origin: [f32; 3],
    /// World-space optic aim direction along Claptrap's live `Bone_Lens` forward axis.
    pub forward: [f32; 3],
    /// Volumetric cone length along `forward` in uu (**UNVERIFIED**).
    pub length_uu: f32,
    /// Cone flare half-angle in radians (`0 < half_angle_rad < PI / 2`; **UNVERIFIED**).
    pub half_angle_rad: f32,
    /// Linear HDR RGBA tint & subtle opacity `[r, g, b, a]` (**UNVERIFIED**).
    pub color_rgba: [f32; 4],
}

impl EyeSpotlightConeVisual {
    pub fn is_valid(&self) -> bool {
        if !is_finite_3(self.origin)
            || !is_finite_3(self.forward)
            || !self.length_uu.is_finite()
            || self.length_uu <= 0.0
            || !self.half_angle_rad.is_finite()
            || self.half_angle_rad <= 0.0
            || self.half_angle_rad >= std::f32::consts::FRAC_PI_2
            || !self.color_rgba.iter().all(|c| c.is_finite())
            || self.color_rgba[0] < 0.0
            || self.color_rgba[1] < 0.0
            || self.color_rgba[2] < 0.0
            || self.color_rgba[3] <= 0.0
        {
            return false;
        }
        let fwd_sq = f64::from(self.forward[0]) * f64::from(self.forward[0])
            + f64::from(self.forward[1]) * f64::from(self.forward[1])
            + f64::from(self.forward[2]) * f64::from(self.forward[2]);
        fwd_sq.is_finite() && fwd_sq > 1e-8
    }
}

/// Named parameter bundle for deterministic alpha-blended impact/fume cones (**UNVERIFIED**).
struct AlphaConeSpec {
    count: usize,
    shape: f32,
    colors: [[f32; 3]; 2],
    elev_range: (f64, f64),
    speed_range: (f64, f64),
    gravity_z: f32,
    drag: f32,
    start_sz_range: (f32, f32),
    end_sz_range: (f32, f32),
    base_alpha: f32,
    spin_range: f32,
    dur_range: (f32, f32),
}

/// Named parameter bundle for deterministic additive spark cones (**UNVERIFIED**).
struct SparkConeSpec {
    count: usize,
    colors: [[f32; 3]; 2],
    elev_range: (f64, f64),
    speed_range: (f64, f64),
    half_size_range: (f32, f32),
    dur_range: (f32, f32),
}

/// Deterministic CPU-side simulation state for active 3D gameplay VFX.
///
/// Enforces strict finite-float validation on every spawn/update call and bounds stored effects so neither memory nor
/// GPU quad uploads grow without limit.
#[derive(Debug, Clone, Default)]
pub struct VfxState {
    elapsed: f32,
    seed: u32,
    tracers: Vec<TracerEffect>,
    muzzle_flashes: Vec<MuzzleFlashEffect>,
    sparks: Vec<SparkEffect>,
    casings: Vec<ShellCasing>,
    burst_rings: Vec<BurstRingEffect>,
    tendrils: Vec<TendrilArcEffect>,
    acid_clouds: Vec<AcidCloudEffect>,
    healing_orbs: Vec<SweetReleaseOrbEffect>,
    status_particles: Vec<StatusParticleEffect>,
    combat_alpha_particles: Vec<CombatAlphaParticle>,
    impact_decals: ImpactDecalRing,
    phaselock: Option<PhaselockOrb>,
    phaselock_timeline: Option<PhaselockTimelineState>,
    loot_beams: Vec<LootBeamVisual>,
    cooked_particles: crate::cooked_particles::CookedParticleRuntime,
}

impl VfxState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a [`VfxState`] with pre-reserved per-category pool capacities so steady-state combat
    /// VFX spawning performs zero per-frame heap reallocations.
    pub fn with_preallocated_budgets() -> Self {
        Self {
            elapsed: 0.0,
            seed: 0,
            tracers: Vec::with_capacity(MAX_TRACERS),
            muzzle_flashes: Vec::with_capacity(MAX_MUZZLE_FLASHES),
            sparks: Vec::with_capacity(MAX_SPARKS),
            casings: Vec::with_capacity(MAX_CASINGS),
            burst_rings: Vec::with_capacity(MAX_BURST_RINGS),
            tendrils: Vec::with_capacity(MAX_TENDRILS),
            acid_clouds: Vec::with_capacity(MAX_ACID_CLOUDS),
            healing_orbs: Vec::with_capacity(MAX_HEALING_ORBS),
            status_particles: Vec::with_capacity(MAX_STATUS_PARTICLES),
            combat_alpha_particles: Vec::with_capacity(MAX_COMBAT_ALPHA_PARTICLES),
            impact_decals: ImpactDecalRing::default(),
            phaselock: None,
            phaselock_timeline: None,
            loot_beams: Vec::with_capacity(MAX_VFX_QUADS / 4),
            cooked_particles: crate::cooked_particles::CookedParticleRuntime::default(),
        }
    }

    /// Removes all active effects and resets elapsed time (preserving deterministic seed).
    pub fn clear(&mut self) {
        self.tracers.clear();
        self.muzzle_flashes.clear();
        self.sparks.clear();
        self.casings.clear();
        self.burst_rings.clear();
        self.tendrils.clear();
        self.acid_clouds.clear();
        self.healing_orbs.clear();
        self.status_particles.clear();
        self.combat_alpha_particles.clear();
        self.impact_decals.clear();
        self.phaselock = None;
        self.phaselock_timeline = None;
        self.loot_beams.clear();
        self.cooked_particles.clear();
        self.elapsed = 0.0;
    }

    /// Total simulated seconds elapsed via [`Self::step`].
    pub fn elapsed(&self) -> f32 {
        self.elapsed
    }

    /// True when no VFX are currently active.
    pub fn is_empty(&self) -> bool {
        self.tracers.is_empty()
            && self.muzzle_flashes.is_empty()
            && self.sparks.is_empty()
            && self.casings.is_empty()
            && self.burst_rings.is_empty()
            && self.tendrils.is_empty()
            && self.acid_clouds.is_empty()
            && self.healing_orbs.is_empty()
            && self.status_particles.is_empty()
            && self.combat_alpha_particles.is_empty()
            && self.impact_decals.is_empty()
            && self.phaselock.is_none()
            && self.phaselock_timeline.is_none()
            && self.loot_beams.is_empty()
            && self.cooked_particles.is_empty()
    }

    /// Spawns a cooked UE3 Cascade [`ow_assets::particle::ParticleSystemTemplate`] at `origin_uu`
    /// inside this [`VfxState`], returning the number of active emitters added.
    pub fn spawn_cooked_particle_system(
        &mut self,
        template: &ow_assets::particle::ParticleSystemTemplate,
        origin_uu: [f32; 3],
    ) -> usize {
        self.cooked_particles.spawn_system(template, origin_uu)
    }

    /// Spawns a cooked UE3 Cascade template at `origin_uu` and returns its allocated emitter slot
    /// indices so moving attachments can update emitter origins via [`Self::set_cooked_emitter_origin`].
    pub fn spawn_cooked_particle_system_slots(
        &mut self,
        template: &ow_assets::particle::ParticleSystemTemplate,
        origin_uu: [f32; 3],
    ) -> Vec<usize> {
        self.cooked_particles
            .spawn_system_returning_slots(template, origin_uu)
    }

    /// Updates the world origin (uu) of a previously spawned cooked emitter slot.
    pub fn set_cooked_emitter_origin(&mut self, slot: usize, origin_uu: [f32; 3]) {
        self.cooked_particles.set_emitter_origin(slot, origin_uu);
    }

    /// Number of currently live particles simulated by cooked Cascade emitters.
    pub fn cooked_particle_count(&self) -> usize {
        self.cooked_particles.live_particle_count()
    }

    /// Number of active cooked Cascade emitters attached to this [`VfxState`].
    pub fn cooked_emitter_count(&self) -> usize {
        self.cooked_particles.active_emitter_count()
    }

    /// Mutable access to the embedded cooked Cascade particle runtime.
    pub fn cooked_particles_mut(&mut self) -> &mut crate::cooked_particles::CookedParticleRuntime {
        &mut self.cooked_particles
    }

    /// Returns a snapshot of current per-category active counts and the hard quad cap.
    pub fn budget_snapshot(&self) -> VfxBudgetSnapshot {
        VfxBudgetSnapshot {
            tracers: self.tracers.len(),
            muzzle_flashes: self.muzzle_flashes.len(),
            sparks: self.sparks.len(),
            casings: self.casings.len(),
            burst_rings: self.burst_rings.len(),
            tendrils: self.tendrils.len(),
            acid_clouds: self.acid_clouds.len(),
            healing_orbs: self.healing_orbs.len(),
            status_particles: self.status_particles.len(),
            combat_alpha_particles: self.combat_alpha_particles.len(),
            impact_decals: self.impact_decals.len(),
            max_vfx_quads: MAX_VFX_QUADS,
        }
    }

    /// Current multi-stage Phaselock VFX timeline evaluation when a cast timeline is running.
    pub fn phaselock_timeline_eval(&self) -> Option<PhaselockTimelineEval> {
        let tl = self.phaselock_timeline.as_ref()?;
        Some(evaluate_phaselock_timeline(tl.elapsed_sec, tl.modifiers))
    }

    pub fn tracer_count(&self) -> usize {
        self.tracers.len()
    }

    pub fn muzzle_flash_count(&self) -> usize {
        self.muzzle_flashes.len()
    }

    pub fn spark_count(&self) -> usize {
        self.sparks.len()
    }

    pub fn casing_count(&self) -> usize {
        self.casings.len()
    }

    pub fn burst_ring_count(&self) -> usize {
        self.burst_rings.len()
    }

    pub fn tendril_count(&self) -> usize {
        self.tendrils.len()
    }

    pub fn acid_cloud_count(&self) -> usize {
        self.acid_clouds.len()
    }

    pub fn healing_orb_count(&self) -> usize {
        self.healing_orbs.len()
    }

    pub fn status_particle_count(&self) -> usize {
        self.status_particles.len()
    }

    /// Number of active alpha-blended surface impact & rocket smoke particles.
    pub fn combat_alpha_particle_count(&self) -> usize {
        self.combat_alpha_particles.len()
    }

    /// Number of active persistent surface impact decals in the 64-slot ring buffer.
    pub fn impact_decal_count(&self) -> usize {
        self.impact_decals.len()
    }

    pub fn phaselock_orb(&self) -> Option<&PhaselockOrb> {
        self.phaselock.as_ref()
    }

    pub fn loot_beam_count(&self) -> usize {
        self.loot_beams.len()
    }

    /// Replaces the active 3D Borderlands rarity loot beams (filtering non-finite/invalid entries cleanly).
    pub fn set_loot_beams(&mut self, beams: &[LootBeamVisual]) {
        self.loot_beams.clear();
        for b in beams.iter().filter(|b| b.is_valid()).take(MAX_VFX_QUADS / 4) {
            self.loot_beams.push(b.clone());
        }
    }

    /// Real-time 240 Hz frame-safe wrapper around [`Self::step`] that clamps positive finite `dt`
    /// spikes to [`VFX_MAX_FRAME_DT_S`] (`0.1 s`, `UNVERIFIED`) so pause hitches never skip short
    /// muzzle flashes, impact bursts, or boss explosions in a single frame.
    pub fn step_clamped(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        self.step(dt.min(VFX_MAX_FRAME_DT_S));
    }

    /// Deterministically advances all active effects by `dt` seconds and expires finished ones.
    /// Non-finite or non-positive `dt` values are ignored safely.
    pub fn step(&mut self, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let next_elapsed = self.elapsed + dt;
        self.elapsed = if next_elapsed.is_finite() {
            next_elapsed.rem_euclid(1_000_000.0)
        } else {
            0.0
        };

        self.tracers.retain_mut(|t| {
            t.age += dt;
            t.age.is_finite() && t.duration.is_finite() && t.duration > 0.0 && t.age < t.duration
        });
        self.muzzle_flashes.retain_mut(|m| {
            m.age += dt;
            m.age.is_finite() && m.duration.is_finite() && m.duration > 0.0 && m.age < m.duration
        });
        self.sparks.retain_mut(|s| {
            s.age += dt;
            if !s.age.is_finite()
                || !s.duration.is_finite()
                || s.duration <= 0.0
                || s.age >= s.duration
            {
                return false;
            }
            s.position[0] += s.velocity[0] * dt;
            s.position[1] += s.velocity[1] * dt;
            s.position[2] += s.velocity[2] * dt;
            s.velocity[2] -= SPARK_GRAVITY * dt;
            is_finite_3(s.position) && is_finite_3(s.velocity)
        });
        self.casings.retain_mut(|c| {
            c.age += dt;
            if !c.age.is_finite()
                || !c.duration.is_finite()
                || c.duration <= 0.0
                || c.age >= c.duration
            {
                return false;
            }
            c.position[0] += c.velocity[0] * dt;
            c.position[1] += c.velocity[1] * dt;
            c.position[2] += c.velocity[2] * dt;
            c.velocity[2] += CASING_GRAVITY_Z_UU_S2 * dt;
            c.roll_rad += c.angular_vel * dt;
            is_finite_3(c.position) && is_finite_3(c.velocity) && c.roll_rad.is_finite()
        });
        self.burst_rings.retain_mut(|r| {
            r.age += dt;
            r.age.is_finite() && r.duration.is_finite() && r.duration > 0.0 && r.age < r.duration
        });
        self.tendrils.retain_mut(|tr| {
            tr.age += dt;
            if !tr.age.is_finite()
                || !tr.duration.is_finite()
                || tr.duration <= 0.0
                || tr.age >= tr.duration
            {
                return false;
            }
            if tr.mode == TendrilMode::Orbiting {
                tr.orbit_angle += tr.orbit_speed * dt;
            }
            tr.orbit_angle.is_finite()
        });
        self.acid_clouds.retain_mut(|c| {
            c.age += dt;
            c.age.is_finite() && c.duration.is_finite() && c.duration > 0.0 && c.age < c.duration
        });
        self.healing_orbs.retain_mut(|o| {
            o.age += dt;
            if !o.age.is_finite()
                || !o.duration.is_finite()
                || o.duration <= 0.0
                || o.age >= o.duration
            {
                return false;
            }
            o.prev_position = o.position;
            let u = f64::from((o.age / o.duration).clamp(0.0, 1.0));
            // Smooth cubic-in-out progress so orbs fan out cleanly then accelerate into Maya.
            let t = u * u * (3.0 - 2.0 * u);
            let inv = 1.0 - t;
            let next = [0, 1, 2].map(|k| {
                (inv * inv * f64::from(o.origin[k])
                    + 2.0 * inv * t * f64::from(o.control[k])
                    + t * t * f64::from(o.target[k])) as f32
            });
            if !is_finite_3(next) {
                return false;
            }
            o.position = next;
            true
        });
        self.status_particles.retain_mut(|p| {
            p.age += dt;
            if !p.age.is_finite()
                || !p.duration.is_finite()
                || p.duration <= 0.0
                || p.age >= p.duration
            {
                return false;
            }
            p.position[0] += p.velocity[0] * dt;
            p.position[1] += p.velocity[1] * dt;
            p.position[2] += p.velocity[2] * dt;
            p.velocity[2] += p.accel_z * dt;
            is_finite_3(p.position) && is_finite_3(p.velocity)
        });
        self.combat_alpha_particles.retain_mut(|p| {
            p.age += dt;
            if !p.age.is_finite()
                || !p.duration.is_finite()
                || p.duration <= 0.0
                || p.age >= p.duration
            {
                return false;
            }
            let drag = if p.drag.is_finite() && p.drag > 0.0 {
                p.drag
            } else {
                0.0
            };
            let damping = (1.0 - drag * dt).clamp(0.0, 1.0);
            p.velocity[0] *= damping;
            p.velocity[1] *= damping;
            p.velocity[2] = p.velocity[2] * damping + p.gravity_z * dt;
            p.position[0] += p.velocity[0] * dt;
            p.position[1] += p.velocity[1] * dt;
            p.position[2] += p.velocity[2] * dt;
            p.roll_rad += p.angular_vel * dt;
            is_finite_3(p.position) && is_finite_3(p.velocity) && p.roll_rad.is_finite()
        });
        self.impact_decals.step(dt);
        if let Some(orb) = self.phaselock.as_mut() {
            orb.remaining -= dt;
            if !orb.remaining.is_finite() || orb.remaining <= 0.0 {
                self.phaselock = None;
            }
        }
        self.step_phaselock_timeline(dt);
        self.cooked_particles.step(dt);
    }

    fn step_phaselock_timeline(&mut self, dt: f32) {
        let Some(mut tl) = self.phaselock_timeline else {
            return;
        };
        tl.elapsed_sec += dt;
        if !tl.elapsed_sec.is_finite()
            || !tl.target_bounds_radius_uu.is_finite()
            || tl.target_bounds_radius_uu <= 0.0
            || !tl.next_hold_tether_sec.is_finite()
        {
            self.phaselock_timeline = None;
            return;
        }
        let eval = evaluate_phaselock_timeline(tl.elapsed_sec, tl.modifiers);
        let rim_radius = phaselock_visible_rim_radius_uu(tl.target_bounds_radius_uu)
            .unwrap_or(48.6)
            .clamp(22.0, 260.0);

        // Stage 1 (`CastFlash`, live-confirmed 0.25 s hand notify -> palm orb & swirls).
        if !tl.cast_flash_fired && tl.elapsed_sec >= PHASELOCK_HAND_FX_NOTIFY_SEC {
            tl.cast_flash_fired = true;
            let dir = [
                tl.target_world[0] - tl.hand_world[0],
                tl.target_world[1] - tl.hand_world[1],
                tl.target_world[2] - tl.hand_world[2],
            ];
            let _ = self.spawn_phaselock_hand_cast_flash(tl.hand_world, dir);
        }

        // Stage 2 (`LiftOrb`, live-confirmed 0.70 s LockTarget -> target burst + 3D vortex bubble).
        if !tl.lift_burst_fired && tl.elapsed_sec >= PHASELOCK_LIFT_DURATION_SEC {
            tl.lift_burst_fired = true;
            let lock_rem = (eval.skill_duration_sec - tl.elapsed_sec).max(0.1);
            self.set_phaselock_orb(PhaselockOrb::from_bounds_sphere(
                tl.target_world,
                tl.target_bounds_radius_uu,
                lock_rem,
            ));
            let _ = self.spawn_phaselock_target_burst(tl.target_world, rim_radius);
        }

        // Stage 4 (`SkillModifierBursts`): cooked delays Helios 0.75 s, Converge 1.25 s, Ruin staggered 0/1/2 s.
        if tl.modifiers.helios && !tl.helios_fired && tl.elapsed_sec >= PHASELOCK_HELIOS_DELAY_SEC {
            tl.helios_fired = true;
            let _ = self.spawn_helios_flare(tl.target_world, (rim_radius * 3.0).clamp(110.0, 280.0));
        }
        if tl.modifiers.converge
            && !tl.converge_fired
            && tl.elapsed_sec >= PHASELOCK_CONVERGE_DELAY_SEC
        {
            tl.converge_fired = true;
            let _ = self.spawn_converge_pull(
                tl.target_world,
                (rim_radius * 4.5).clamp(160.0, 420.0),
                &[],
            );
        }
        if tl.modifiers.ruin {
            if tl.ruin_pulse_stage == 0 && tl.elapsed_sec >= PHASELOCK_LIFT_DURATION_SEC {
                tl.ruin_pulse_stage = 1;
                let _ = self.spawn_ruin_burst(tl.target_world, (rim_radius * 2.8).clamp(110.0, 260.0));
                let _ = self.spawn_elemental_dot_aura(tl.target_world, rim_radius, VfxElement::Slag);
            }
            if tl.ruin_pulse_stage == 1
                && tl.elapsed_sec >= PHASELOCK_LIFT_DURATION_SEC + PHASELOCK_RUIN_PULSE_INTERVAL_SEC
            {
                tl.ruin_pulse_stage = 2;
                let _ = self.spawn_elemental_dot_aura(tl.target_world, rim_radius, VfxElement::Shock);
            }
            if tl.ruin_pulse_stage == 2
                && tl.elapsed_sec
                    >= PHASELOCK_LIFT_DURATION_SEC + PHASELOCK_RUIN_PULSE_INTERVAL_SEC * 2.0
            {
                tl.ruin_pulse_stage = 3;
                let _ = self.spawn_elemental_dot_aura(tl.target_world, rim_radius, VfxElement::Corrosive);
            }
        }

        // Stage 3 (`HoldTether`, 1.00 s..outro_start): bounded periodic blue-violet orbiting wisps.
        if tl.elapsed_sec >= PHASELOCK_LIFT_PEAK_SEC
            && tl.elapsed_sec < eval.outro_start_sec
            && tl.elapsed_sec >= tl.next_hold_tether_sec
        {
            tl.next_hold_tether_sec = tl.elapsed_sec + 0.48;
            for i in 0..2usize {
                let angle = self.next_unit() * std::f32::consts::TAU;
                let dir = if i == 0 { 1.0 } else { -1.0 };
                let color = if i == 0 {
                    PHASELOCK_TENDRIL_MAGENTA_RGB
                } else {
                    PHASELOCK_TENDRIL_CYAN_RGB
                };
                let phase_seed = self.next_unit() * std::f32::consts::TAU;
                let orbit_speed = dir * (3.2 + self.next_unit() * 1.4);
                self.push_tendril(TendrilArcEffect {
                    mode: TendrilMode::Orbiting,
                    start: tl.target_world,
                    end: tl.target_world,
                    orbit_radius: rim_radius * (0.88 + 0.18 * (i as f32)),
                    orbit_angle: angle,
                    orbit_speed,
                    orbit_tilt: 0.45 + 0.55 * (i as f32),
                    half_width: (rim_radius * 0.065).clamp(2.0, 8.5),
                    color,
                    shape: SHAPE_TENDRIL_ARC,
                    phase_seed,
                    age: 0.0,
                    duration: 0.56,
                });
            }
        }

        // Stage 5 (`ReleaseBurst`, outro_start..skill_duration_sec): bright cyan-white shrinking ring + violet halo.
        if !tl.release_burst_fired && tl.elapsed_sec >= eval.outro_start_sec {
            tl.release_burst_fired = true;
            let _ = self.spawn_phaselock_release_burst(tl.target_world, rim_radius);
        }

        // Sync active 3D Phaselock orb position & SphereCollapse with timeline state.
        if let Some(orb) = self.phaselock.as_mut() {
            orb.position = tl.target_world;
            orb.sphere_collapse = Some(eval.sphere_collapse);
        }

        if !eval.active {
            self.phaselock = None;
            self.phaselock_timeline = None;
        } else {
            self.phaselock_timeline = Some(tl);
        }
    }

    /// Starts a multi-stage Maya Phaselock VFX timeline (`CastFlash` -> `LiftOrb` -> `HoldTether` /
    /// `SkillModifierBursts` -> `ReleaseBurst`) calibrated to live-confirmed `0.25 s / 0.70 s / 1.00 s /
    /// 4.60 s / 5.70 s` anchors (`docs/verification/REALGAME_GROUND_TRUTH.md`,
    /// `docs/verification/PHASELOCK_STOCK_DATA.md`).
    ///
    /// Rejects non-finite coordinates or non-positive `target_bounds_radius_uu` (`false`).
    pub fn begin_phaselock_timeline(
        &mut self,
        hand_world: [f32; 3],
        target_world: [f32; 3],
        target_bounds_radius_uu: f32,
        modifiers: PhaselockModifiers,
    ) -> bool {
        if !is_finite_3(hand_world)
            || !is_finite_3(target_world)
            || !target_bounds_radius_uu.is_finite()
            || target_bounds_radius_uu <= 0.0
        {
            return false;
        }
        self.phaselock_timeline = Some(PhaselockTimelineState {
            hand_world,
            target_world,
            target_bounds_radius_uu: target_bounds_radius_uu.clamp(12.0, 500.0),
            modifiers,
            elapsed_sec: 0.0,
            cast_flash_fired: false,
            lift_burst_fired: false,
            helios_fired: false,
            converge_fired: false,
            ruin_pulse_stage: 0,
            release_burst_fired: false,
            next_hold_tether_sec: PHASELOCK_LIFT_PEAK_SEC,
        });
        true
    }

    /// Updates the lifted target position (and optionally Maya's hand position) for an active Phaselock
    /// VFX timeline, keeping the 3D vortex bubble anchored as the enemy lifts and bobs.
    pub fn update_phaselock_timeline_target(
        &mut self,
        target_world: [f32; 3],
        hand_world: Option<[f32; 3]>,
    ) -> bool {
        if !is_finite_3(target_world) {
            return false;
        }
        if let Some(hand) = hand_world
            && !is_finite_3(hand)
        {
            return false;
        }
        let Some(tl) = self.phaselock_timeline.as_mut() else {
            return false;
        };
        tl.target_world = target_world;
        if let Some(hand) = hand_world {
            tl.hand_world = hand;
        }
        if let Some(orb) = self.phaselock.as_mut() {
            orb.position = target_world;
        }
        true
    }

    /// Ends an active Phaselock timeline early (e.g. target killed inside bubble), firing the release burst
    /// and—when `modifiers.sub_sequence` is enabled and `next_target_world` is provided—launching a
    /// Sub-Sequence seeking orb toward the next enemy (**UNVERIFIED** host approximation).
    pub fn interrupt_phaselock_timeline_for_kill(
        &mut self,
        next_target_world: Option<[f32; 3]>,
    ) -> bool {
        let Some(tl) = self.phaselock_timeline.take() else {
            return false;
        };
        let rim_radius = phaselock_visible_rim_radius_uu(tl.target_bounds_radius_uu)
            .unwrap_or(48.6)
            .clamp(22.0, 260.0);
        self.phaselock = None;
        let _ = self.spawn_phaselock_release_burst(tl.target_world, rim_radius);
        if tl.modifiers.sub_sequence
            && let Some(next_pos) = next_target_world
            && is_finite_3(next_pos)
        {
            let _ = self.spawn_sub_sequence_seek(tl.target_world, next_pos);
        }
        true
    }

    /// Spawns a short warm-amber muzzle flash starburst at `position` (uu) with half-size `scale` (uu).
    /// Returns `false` if inputs are non-finite or `scale <= 0`.
    pub fn spawn_muzzle_flash(&mut self, position: [f32; 3], scale: f32) -> bool {
        if !is_finite_3(position) || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let roll_rad = self.next_unit() * std::f32::consts::TAU;
        if self.muzzle_flashes.len() >= MAX_MUZZLE_FLASHES {
            self.muzzle_flashes.remove(0);
        }
        self.muzzle_flashes.push(MuzzleFlashEffect {
            position,
            half_size: scale,
            color: DEFAULT_MUZZLE_FLASH_COLOR,
            roll_rad,
            age: 0.0,
            duration: DEFAULT_MUZZLE_FLASH_DURATION,
        });
        true
    }

    /// Spawns a glowing bullet tracer beam from `start` (muzzle) to `end` (impact) in linear RGB `color`.
    /// Returns `false` if any input is non-finite, `color` is negative, or `start` and `end` coincide.
    pub fn spawn_tracer(&mut self, start: [f32; 3], end: [f32; 3], color: [f32; 3]) -> bool {
        if !is_finite_3(start) || !is_finite_3(end) || !is_non_negative_3(color) {
            return false;
        }
        let dx = f64::from(end[0] - start[0]);
        let dy = f64::from(end[1] - start[1]);
        let dz = f64::from(end[2] - start[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() || dist_sq <= 1e-4 {
            return false;
        }
        if self.tracers.len() >= MAX_TRACERS {
            self.tracers.remove(0);
        }
        self.tracers.push(TracerEffect {
            start,
            end,
            color,
            half_width: DEFAULT_TRACER_HALF_WIDTH,
            age: 0.0,
            duration: DEFAULT_TRACER_DURATION,
        });
        true
    }

    /// Spawns a bullet tracer with [`DEFAULT_TRACER_COLOR`].
    pub fn spawn_tracer_default(&mut self, start: [f32; 3], end: [f32; 3]) -> bool {
        self.spawn_tracer(start, end, DEFAULT_TRACER_COLOR)
    }

    /// Spawns a deterministic burst of glowing impact sparks at `position` oriented around `normal`.
    /// A zero-length normal falls back to `+Z` (up); non-finite inputs are rejected (`false`).
    pub fn spawn_impact(&mut self, position: [f32; 3], normal: [f32; 3]) -> bool {
        self.spawn_impact_colored(position, normal, DEFAULT_SPARK_COLOR)
    }

    fn spawn_impact_colored(
        &mut self,
        position: [f32; 3],
        normal: [f32; 3],
        color: [f32; 3],
    ) -> bool {
        if !is_finite_3(position) || !is_finite_3(normal) || !is_non_negative_3(color) {
            return false;
        }
        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);

        for i in 0..SPARKS_PER_IMPACT {
            let az = (i as f64 / SPARKS_PER_IMPACT as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.45;
            let elev = 0.25 + f64::from(self.next_unit()) * 0.55;
            let speed = 85.0 + f64::from(self.next_unit()) * 135.0;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let radial = sqrt_f64((1.0 - elev * elev).max(0.0));
            let dir = [
                n[0] * elev + (t1[0] * ca + t2[0] * sa) * radial,
                n[1] * elev + (t1[1] * ca + t2[1] * sa) * radial,
                n[2] * elev + (t1[2] * ca + t2[2] * sa) * radial,
            ];
            let vel = [
                (dir[0] * speed) as f32,
                (dir[1] * speed) as f32,
                (dir[2] * speed) as f32,
            ];
            let dur = DEFAULT_SPARK_DURATION * (0.78 + self.next_unit() * 0.44);
            let half_size = 1.6 + self.next_unit() * 1.4;
            if self.sparks.len() >= MAX_SPARKS {
                self.sparks.remove(0);
            }
            self.sparks.push(SparkEffect {
                position,
                velocity: vel,
                half_size,
                color,
                shape: SHAPE_SPARK,
                age: 0.0,
                duration: dur,
            });
        }
        true
    }

    /// Spawns a complete elemental weapon shot (element-tinted muzzle flash, tracer beam, impact spark burst) and
    /// optionally ejects a spinning ballistic brass shell casing (`0.35 s` lifetime, strictly bounded within
    /// [`MAX_VFX_QUADS`]; **UNVERIFIED** host approximation).
    ///
    /// Rejects non-finite coordinates or coinciding `muzzle_world` and `impact_world` (`false`).
    pub fn spawn_elemental_shot_fx(
        &mut self,
        muzzle_world: [f32; 3],
        impact_world: [f32; 3],
        element: VfxElement,
        spawn_casing: bool,
    ) -> bool {
        if !is_finite_3(muzzle_world) || !is_finite_3(impact_world) {
            return false;
        }
        let dx = f64::from(impact_world[0] - muzzle_world[0]);
        let dy = f64::from(impact_world[1] - muzzle_world[1]);
        let dz = f64::from(impact_world[2] - muzzle_world[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() || dist_sq <= 1e-4 {
            return false;
        }
        let Some(shot_dir) = normalize_f64([dx, dy, dz]) else {
            return false;
        };

        let elem_color = element.element_color_rgb();
        let muzzle_color = element.muzzle_color_rgb();

        // 1. Tinted muzzle flash starburst (crisp 10.5 uu primary flash + subtle barrel smoke wisp;
        //    tighter 6.8 uu flash on secondary shotgun pellets so buckshot spreads read cleanly).
        let roll_rad = self.next_unit() * std::f32::consts::TAU;
        if self.muzzle_flashes.len() >= MAX_MUZZLE_FLASHES {
            self.muzzle_flashes.remove(0);
        }
        self.muzzle_flashes.push(MuzzleFlashEffect {
            position: muzzle_world,
            half_size: if spawn_casing { 10.5 } else { 6.8 },
            color: muzzle_color,
            roll_rad,
            age: 0.0,
            duration: 0.068,
        });
        if spawn_casing {
            let smoke_pos = [
                (f64::from(muzzle_world[0]) + shot_dir[0] * 3.5) as f32,
                (f64::from(muzzle_world[1]) + shot_dir[1] * 3.5) as f32,
                (f64::from(muzzle_world[2]) + shot_dir[2] * 3.5) as f32,
            ];
            let smoke_roll = self.next_unit() * std::f32::consts::TAU;
            let smoke_phase = self.next_unit() * std::f32::consts::TAU;
            let smoke_spin = (self.next_unit() - 0.5) * 2.2;
            self.push_combat_alpha_particle(CombatAlphaParticle {
                position: smoke_pos,
                velocity: [
                    (shot_dir[0] * 36.0) as f32,
                    (shot_dir[1] * 36.0) as f32,
                    (shot_dir[2] * 36.0 + 18.0) as f32,
                ],
                gravity_z: 24.0,
                drag: 3.2,
                start_half_size: 3.6,
                end_half_size: 11.5,
                color: [0.58, 0.56, 0.54],
                base_alpha: 0.34,
                roll_rad: smoke_roll,
                angular_vel: smoke_spin,
                shape: SHAPE_SMOKE_WISP,
                phase_seed: smoke_phase,
                age: 0.0,
                duration: 0.24,
            });
        }

        // 2. Tinted tracer beam.
        if self.tracers.len() >= MAX_TRACERS {
            self.tracers.remove(0);
        }
        self.tracers.push(TracerEffect {
            start: muzzle_world,
            end: impact_world,
            color: elem_color,
            half_width: DEFAULT_TRACER_HALF_WIDTH,
            age: 0.0,
            duration: 0.145,
        });

        // 3. Tinted impact spark burst pointing back toward the shooter.
        let back_normal = [-shot_dir[0] as f32, -shot_dir[1] as f32, -shot_dir[2] as f32];
        let _ = self.spawn_impact_colored(impact_world, back_normal, elem_color);

        // 4. Optional ballistic spinning brass shell casing ejected to the right-up of the breech.
        if spawn_casing {
            let world_up = if shot_dir[2].abs() < 0.92 {
                [0.0, 0.0, 1.0]
            } else {
                [1.0, 0.0, 0.0]
            };
            // UE3 left-handed world axes (+X forward, +Y right, +Z up):
            // right = normalize(world_up x shot_dir), up = normalize(shot_dir x right).
            let right = normalize_f64(cross(world_up, shot_dir)).unwrap_or([0.0, 1.0, 0.0]);
            let up = normalize_f64(cross(shot_dir, right)).unwrap_or([0.0, 0.0, 1.0]);

            let eject_pos = [
                (f64::from(muzzle_world[0]) - shot_dir[0] * 10.0 + right[0] * 4.0 + up[0] * 1.5)
                    as f32,
                (f64::from(muzzle_world[1]) - shot_dir[1] * 10.0 + right[1] * 4.0 + up[1] * 1.5)
                    as f32,
                (f64::from(muzzle_world[2]) - shot_dir[2] * 10.0 + right[2] * 4.0 + up[2] * 1.5)
                    as f32,
            ];
            // Cooked Assault_Shells start velocity (125..225, 100..140, 120..175) uu/s along
            // weapon (forward, right, up); socket orientation fit remains UNVERIFIED.
            let fwd_speed = f64::from(CASING_VEL_X_RANGE_UU_S.0)
                + f64::from(self.next_unit())
                    * f64::from(CASING_VEL_X_RANGE_UU_S.1 - CASING_VEL_X_RANGE_UU_S.0);
            let right_speed = f64::from(CASING_VEL_Y_RANGE_UU_S.0)
                + f64::from(self.next_unit())
                    * f64::from(CASING_VEL_Y_RANGE_UU_S.1 - CASING_VEL_Y_RANGE_UU_S.0);
            let up_speed = f64::from(CASING_VEL_Z_RANGE_UU_S.0)
                + f64::from(self.next_unit())
                    * f64::from(CASING_VEL_Z_RANGE_UU_S.1 - CASING_VEL_Z_RANGE_UU_S.0);
            let vel = [
                (shot_dir[0] * fwd_speed + right[0] * right_speed + up[0] * up_speed) as f32,
                (shot_dir[1] * fwd_speed + right[1] * right_speed + up[1] * up_speed) as f32,
                (shot_dir[2] * fwd_speed + right[2] * right_speed + up[2] * up_speed) as f32,
            ];
            let init_roll = self.next_unit() * std::f32::consts::TAU;
            let spin_sign = if self.next_unit() < 0.5 { -1.0 } else { 1.0 };
            let angular_vel = spin_sign * (18.0 + self.next_unit() * 16.0);
            let half_size = 1.9 + self.next_unit() * 0.4;
            if is_finite_3(eject_pos) && is_finite_3(vel) {
                if self.casings.len() >= MAX_CASINGS {
                    self.casings.remove(0);
                }
                self.casings.push(ShellCasing {
                    position: eject_pos,
                    velocity: vel,
                    half_size,
                    color: DEFAULT_CASING_COLOR,
                    roll_rad: init_roll,
                    angular_vel,
                    age: 0.0,
                    duration: DEFAULT_CASING_DURATION,
                });
            }
        }
        true
    }

    /// Spawns an expanding elemental nova burst (glowing shockwave ring + radial elemental embers/arcs) for
    /// Helios fire nova, Ruin multi-elemental explosion, and Explosive splashes (**UNVERIFIED** host approximation).
    ///
    /// Rejects non-finite `center_world`, non-finite `radius_uu`, or `radius_uu <= 0.0` (`false`).
    pub fn spawn_elemental_burst(
        &mut self,
        center_world: [f32; 3],
        element: VfxElement,
        radius_uu: f32,
    ) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let radius = radius_uu.clamp(12.0, 900.0);
        let color = element.element_color_rgb();
        let phase_seed = self.next_unit() * std::f32::consts::TAU;

        if self.burst_rings.len() >= MAX_BURST_RINGS {
            self.burst_rings.remove(0);
        }
        self.burst_rings.push(BurstRingEffect {
            center: center_world,
            max_radius: radius,
            color,
            phase_seed,
            age: 0.0,
            duration: DEFAULT_BURST_RING_DURATION,
            inward: false,
            shape: SHAPE_NOVA_RING,
            surface_normal: None,
        });

        let speed_base = (f64::from(radius) * 1.45).clamp(75.0, 520.0);
        for i in 0..SPARKS_PER_BURST {
            let az = (i as f64 / SPARKS_PER_BURST as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.35;
            let elev = -0.25 + f64::from(self.next_unit()) * 1.05;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let radial = sqrt_f64((1.0 - elev * elev).max(0.0));
            let speed = speed_base * (0.55 + f64::from(self.next_unit()) * 0.75);
            let vel = [
                (ca * radial * speed) as f32,
                (sa * radial * speed) as f32,
                (elev * speed) as f32,
            ];
            let dur = DEFAULT_BURST_RING_DURATION * (0.72 + self.next_unit() * 0.50);
            let half_size = (2.2 + self.next_unit() * 2.4) * (radius / 120.0).clamp(0.75, 2.2);
            if self.sparks.len() >= MAX_SPARKS {
                self.sparks.remove(0);
            }
            self.sparks.push(SparkEffect {
                position: center_world,
                velocity: vel,
                half_size,
                color,
                shape: SHAPE_SPARK,
                age: 0.0,
                duration: dur,
            });
        }
        true
    }

    /// Spawns a distinct, bounded elemental death FX burst for a killed enemy at `origin`
    /// scaled by `scale` (**UNVERIFIED** clean-room host timings, palettes, and particle counts).
    ///
    /// Strictly enforces pool caps via internal `push_*` helpers and rejects non-finite `origin`,
    /// non-finite `scale`, or `scale <= 0.0` (`false`).
    pub fn spawn_elemental_death_fx(
        &mut self,
        origin: [f32; 3],
        kind: ElementalDeathKind,
        scale: f32,
    ) -> bool {
        if !is_finite_3(origin) || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let s = scale.clamp(0.25, 4.0);
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);

        match kind {
            ElementalDeathKind::IncendiaryAsh => {
                let ember = [3.40, 1.05, 0.18];
                let hot = [3.85, 1.95, 0.42];
                let charcoal = [0.16, 0.12, 0.10];
                let soot = [0.34, 0.18, 0.11];
                self.push_burst_ring_shaped(
                    origin, 95.0 * s, ember, 0.42, false, SHAPE_NOVA_RING, Some([0.0, 0.0, 1.0]),
                );
                self.emit_spark_cone_spec(
                    origin, up, t1, t2,
                    SparkConeSpec {
                        count: 14, colors: [ember, hot], elev_range: (0.25, 0.96),
                        speed_range: (75.0 * f64::from(s), 195.0 * f64::from(s)),
                        half_size_range: (3.2 * s, 6.2 * s), dur_range: (0.45, 0.92),
                    },
                );
                self.emit_alpha_cone_spec(
                    origin, up, t1, t2,
                    AlphaConeSpec {
                        count: 10, shape: SHAPE_SMOKE_WISP, colors: [charcoal, soot],
                        elev_range: (0.45, 0.98),
                        speed_range: (38.0 * f64::from(s), 92.0 * f64::from(s)),
                        gravity_z: -55.0, drag: 1.6,
                        start_sz_range: (12.0 * s, 20.0 * s), end_sz_range: (30.0 * s, 48.0 * s),
                        base_alpha: 0.58, spin_range: 1.8, dur_range: (0.65, 1.25),
                    },
                );
            }
            ElementalDeathKind::ShockElectrocute => {
                let cyan = [0.30, 2.35, 3.85];
                let ozone = [0.85, 3.10, 4.00];
                self.push_spark(SparkEffect {
                    position: origin, velocity: [0.0, 0.0, 8.0], half_size: 26.0 * s,
                    color: ozone, shape: SHAPE_BEACON_FLARE, age: 0.0, duration: 0.22,
                });
                self.push_burst_ring_shaped(
                    origin, 110.0 * s, cyan, 0.30, false, SHAPE_SHIELD_RING, Some([0.0, 0.0, 1.0]),
                );
                let arc_reach = f64::from((92.0 * s).clamp(24.0, 320.0));
                for i in 0..8usize {
                    let az = (i as f64 / 8.0) * std::f64::consts::TAU
                        + f64::from(self.next_unit()) * 0.45;
                    let elev = -0.25 + f64::from(self.next_unit()) * 1.10;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let (se, ce) = (sin_f64(elev), cos_f64(elev));
                    let reach = arc_reach * (0.60 + f64::from(self.next_unit()) * 0.55);
                    let end = [
                        (f64::from(origin[0]) + ca * ce * reach) as f32,
                        (f64::from(origin[1]) + sa * ce * reach) as f32,
                        (f64::from(origin[2]) + se * reach) as f32,
                    ];
                    let color = if i % 2 == 0 { cyan } else { ozone };
                    let phase_seed = self.next_unit() * std::f32::consts::TAU;
                    self.push_tendril(TendrilArcEffect {
                        mode: TendrilMode::StaticArc, start: origin, end,
                        orbit_radius: 0.0, orbit_angle: 0.0, orbit_speed: 0.0, orbit_tilt: 0.0,
                        half_width: 2.8 * s, color, shape: SHAPE_SHOCK_ARC,
                        phase_seed, age: 0.0, duration: 0.28,
                    });
                }
                self.emit_spark_cone_spec(
                    origin, up, t1, t2,
                    SparkConeSpec {
                        count: 10, colors: [cyan, ozone], elev_range: (-0.15, 0.90),
                        speed_range: (110.0 * f64::from(s), 260.0 * f64::from(s)),
                        half_size_range: (2.0 * s, 3.8 * s), dur_range: (0.18, 0.36),
                    },
                );
            }
            ElementalDeathKind::CorrosiveMelt => {
                let acid = [0.85, 3.20, 0.24];
                let mist = [0.38, 1.35, 0.14];
                self.push_burst_ring_shaped(
                    origin, 105.0 * s, acid, 0.55, false, SHAPE_ACID_CLOUD, Some([0.0, 0.0, 1.0]),
                );
                self.emit_alpha_cone_spec(
                    origin, up, t1, t2,
                    AlphaConeSpec {
                        count: 12, shape: SHAPE_SMOKE_WISP, colors: [acid, mist],
                        elev_range: (0.12, 0.85),
                        speed_range: (28.0 * f64::from(s), 86.0 * f64::from(s)),
                        gravity_z: -24.0, drag: 1.9,
                        start_sz_range: (14.0 * s, 22.0 * s), end_sz_range: (32.0 * s, 52.0 * s),
                        base_alpha: 0.54, spin_range: 1.4, dur_range: (0.75, 1.45),
                    },
                );
                self.emit_alpha_cone_spec(
                    origin, up, t1, t2,
                    AlphaConeSpec {
                        count: 8, shape: SHAPE_DRIP, colors: [acid, [1.45, 3.45, 0.42]],
                        elev_range: (0.20, 0.88),
                        speed_range: (65.0 * f64::from(s), 155.0 * f64::from(s)),
                        gravity_z: 220.0, drag: 0.6,
                        start_sz_range: (2.6 * s, 4.4 * s), end_sz_range: (1.6 * s, 2.8 * s),
                        base_alpha: 0.82, spin_range: 0.8, dur_range: (0.42, 0.78),
                    },
                );
            }
            ElementalDeathKind::SlagShatter => {
                let violet = [2.15, 0.38, 3.55];
                let crystal = [2.95, 0.72, 3.95];
                let dark_smoke = [0.22, 0.08, 0.30];
                self.push_burst_ring_shaped(
                    origin, 108.0 * s, violet, 0.36, false, SHAPE_NOVA_RING, Some([0.0, 0.0, 1.0]),
                );
                self.emit_spark_cone_spec(
                    origin, up, t1, t2,
                    SparkConeSpec {
                        count: 16, colors: [violet, crystal], elev_range: (0.05, 0.92),
                        speed_range: (120.0 * f64::from(s), 290.0 * f64::from(s)),
                        half_size_range: (3.2 * s, 6.4 * s), dur_range: (0.34, 0.68),
                    },
                );
                // Crystalline shard accents riding outward.
                for i in 0..6usize {
                    let az = (i as f64 / 6.0) * std::f64::consts::TAU
                        + f64::from(self.next_unit()) * 0.55;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let spd = 95.0 * f64::from(s) + f64::from(self.next_unit()) * 110.0 * f64::from(s);
                    let vz = (85.0 + self.next_unit() * 95.0) * s;
                    let half_size = (4.6 + self.next_unit() * 2.8) * s;
                    let duration = 0.45 + self.next_unit() * 0.25;
                    self.push_spark(SparkEffect {
                        position: origin, velocity: [(ca * spd) as f32, (sa * spd) as f32, vz],
                        half_size,
                        color: if i % 2 == 0 { crystal } else { violet },
                        shape: SHAPE_SLAG_CRYSTAL, age: 0.0, duration,
                    });
                }
                self.emit_alpha_cone_spec(
                    origin, up, t1, t2,
                    AlphaConeSpec {
                        count: 8, shape: SHAPE_SMOKE_WISP, colors: [dark_smoke, [0.42, 0.14, 0.56]],
                        elev_range: (0.18, 0.85),
                        speed_range: (36.0 * f64::from(s), 94.0 * f64::from(s)),
                        gravity_z: -28.0, drag: 1.7,
                        start_sz_range: (12.0 * s, 20.0 * s), end_sz_range: (30.0 * s, 46.0 * s),
                        base_alpha: 0.56, spin_range: 1.5, dur_range: (0.60, 1.18),
                    },
                );
            }
            ElementalDeathKind::ExplosiveGib => {
                let blast = [3.65, 2.25, 0.36];
                let hot = [3.95, 2.85, 0.72];
                let debris_smoke = [0.28, 0.22, 0.18];
                let _ = self.spawn_muzzle_flash(origin, 34.0 * s);
                self.push_burst_ring(origin, 130.0 * s, blast, 0.36, false);
                self.emit_spark_cone_spec(
                    origin, up, t1, t2,
                    SparkConeSpec {
                        count: 14, colors: [blast, hot], elev_range: (-0.10, 0.90),
                        speed_range: (140.0 * f64::from(s), 320.0 * f64::from(s)),
                        half_size_range: (2.8 * s, 5.4 * s), dur_range: (0.26, 0.54),
                    },
                );
                self.emit_alpha_cone_spec(
                    origin, up, t1, t2,
                    AlphaConeSpec {
                        count: 10, shape: SHAPE_SMOKE_WISP, colors: [debris_smoke, [0.44, 0.30, 0.18]],
                        elev_range: (0.15, 0.92),
                        speed_range: (48.0 * f64::from(s), 130.0 * f64::from(s)),
                        gravity_z: -42.0, drag: 1.6,
                        start_sz_range: (14.0 * s, 24.0 * s), end_sz_range: (36.0 * s, 58.0 * s),
                        base_alpha: 0.64, spin_range: 2.0, dur_range: (0.55, 1.15),
                    },
                );
            }
        }
        true
    }

    /// Spawns drifting Burn / Shock / Corrode / Slag status-tick particles around an afflicted enemy's centre
    /// (**UNVERIFIED** host approximation). Rejects non-finite coordinates (`false`).
    pub fn spawn_status_tick_fx(
        &mut self,
        target_center_world: [f32; 3],
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(target_center_world) {
            return false;
        }
        let color = element.element_color_rgb();
        for i in 0..STATUS_PARTICLES_PER_TICK {
            let az = (i as f64 / STATUS_PARTICLES_PER_TICK as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.9;
            let ring_r = 12.0 + f64::from(self.next_unit()) * 18.0;
            let z_off = -14.0 + f64::from(self.next_unit()) * 28.0;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let pos = [
                (f64::from(target_center_world[0]) + ca * ring_r) as f32,
                (f64::from(target_center_world[1]) + sa * ring_r) as f32,
                (f64::from(target_center_world[2]) + z_off) as f32,
            ];
            let (vel, accel_z, half_size, dur_scale) = match element {
                VfxElement::Fire => (
                    [(ca * 14.0) as f32, (sa * 14.0) as f32, 42.0 + self.next_unit() * 28.0],
                    45.0,
                    3.0 + self.next_unit() * 1.8,
                    1.0,
                ),
                VfxElement::Shock => (
                    [(ca * 72.0) as f32, (sa * 72.0) as f32, -25.0 + self.next_unit() * 50.0],
                    0.0,
                    2.6 + self.next_unit() * 1.4,
                    0.70,
                ),
                VfxElement::Corrosive => (
                    [(ca * 22.0) as f32, (sa * 22.0) as f32, 12.0 + self.next_unit() * 18.0],
                    -140.0,
                    2.8 + self.next_unit() * 1.6,
                    1.05,
                ),
                VfxElement::Slag => (
                    [(-sa * 24.0) as f32, (ca * 24.0) as f32, 24.0 + self.next_unit() * 22.0],
                    20.0,
                    3.4 + self.next_unit() * 1.8,
                    1.15,
                ),
                VfxElement::Explosive | VfxElement::Kinetic => (
                    [(ca * 36.0) as f32, (sa * 36.0) as f32, 22.0 + self.next_unit() * 26.0],
                    -90.0,
                    2.5 + self.next_unit() * 1.4,
                    0.85,
                ),
            };
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let duration = DEFAULT_STATUS_PARTICLE_DURATION * dur_scale * (0.82 + self.next_unit() * 0.36);
            let shape = match element {
                VfxElement::Fire => SHAPE_FLAME_WISP,
                VfxElement::Corrosive => SHAPE_DRIP,
                VfxElement::Slag => SHAPE_SLAG_CRYSTAL,
                VfxElement::Shock | VfxElement::Explosive | VfxElement::Kinetic => SHAPE_STATUS,
            };
            if !is_finite_3(pos) || !is_finite_3(vel) {
                continue;
            }
            if self.status_particles.len() >= MAX_STATUS_PARTICLES {
                self.status_particles.remove(0);
            }
            self.status_particles.push(StatusParticleEffect {
                position: pos,
                velocity: vel,
                accel_z,
                half_size,
                color,
                shape,
                phase_seed,
                age: 0.0,
                duration,
            });
        }
        true
    }

    /// Sets or clears Maya's active Phaselock orb. Invalid (non-finite or non-positive) orbs are ignored and clear
    /// any stale orb cleanly.
    pub fn set_phaselock_orb(&mut self, orb: Option<PhaselockOrb>) {
        match orb {
            Some(o) if o.is_valid() => self.phaselock = Some(o),
            _ => self.phaselock = None,
        }
    }

    fn push_burst_ring_shaped(
        &mut self,
        center: [f32; 3],
        max_radius: f32,
        color: [f32; 3],
        duration: f32,
        inward: bool,
        shape: f32,
        surface_normal: Option<[f32; 3]>,
    ) {
        if !is_finite_3(center)
            || !max_radius.is_finite()
            || max_radius <= 0.0
            || !is_non_negative_3(color)
            || !duration.is_finite()
            || duration <= 0.0
            || !shape.is_finite()
        {
            return;
        }
        let phase_seed = self.next_unit() * std::f32::consts::TAU;
        if self.burst_rings.len() >= MAX_BURST_RINGS {
            self.burst_rings.remove(0);
        }
        self.burst_rings.push(BurstRingEffect {
            center,
            max_radius,
            color,
            phase_seed,
            age: 0.0,
            duration,
            inward,
            shape,
            surface_normal,
        });
    }

    fn push_burst_ring(
        &mut self,
        center: [f32; 3],
        max_radius: f32,
        color: [f32; 3],
        duration: f32,
        inward: bool,
    ) {
        self.push_burst_ring_shaped(center, max_radius, color, duration, inward, SHAPE_NOVA_RING, None);
    }

    fn push_combat_alpha_particle(&mut self, particle: CombatAlphaParticle) {
        if !is_finite_3(particle.position)
            || !is_finite_3(particle.velocity)
            || !is_non_negative_3(particle.color)
            || !particle.gravity_z.is_finite()
            || !particle.drag.is_finite()
            || !particle.start_half_size.is_finite()
            || particle.start_half_size <= 0.0
            || !particle.end_half_size.is_finite()
            || particle.end_half_size <= 0.0
            || !particle.base_alpha.is_finite()
            || particle.base_alpha <= 0.0
            || !particle.roll_rad.is_finite()
            || !particle.angular_vel.is_finite()
            || !particle.shape.is_finite()
            || !particle.phase_seed.is_finite()
            || !particle.duration.is_finite()
            || particle.duration <= 0.0
        {
            return;
        }
        if self.combat_alpha_particles.len() >= MAX_COMBAT_ALPHA_PARTICLES {
            self.combat_alpha_particles.remove(0);
        }
        self.combat_alpha_particles.push(particle);
    }

    fn push_spark(&mut self, spark: SparkEffect) {
        if !is_finite_3(spark.position)
            || !is_finite_3(spark.velocity)
            || !is_non_negative_3(spark.color)
            || !spark.half_size.is_finite()
            || spark.half_size <= 0.0
            || !spark.shape.is_finite()
            || !spark.duration.is_finite()
            || spark.duration <= 0.0
        {
            return;
        }
        if self.sparks.len() >= MAX_SPARKS {
            self.sparks.remove(0);
        }
        self.sparks.push(spark);
    }

    /// Emits a deterministic cone of alpha-blended surface impact particles (`[colors[0], colors[1]]` alternating).
    #[allow(clippy::too_many_arguments)]
    fn emit_alpha_cone(
        &mut self,
        pos: [f32; 3],
        n: [f64; 3],
        t1: [f64; 3],
        t2: [f64; 3],
        count: usize,
        shape: f32,
        colors: [[f32; 3]; 2],
        elev_range: (f64, f64),
        speed_range: (f64, f64),
        gravity_z: f32,
        drag: f32,
        start_sz_range: (f32, f32),
        end_sz_range: (f32, f32),
        base_alpha: f32,
        spin_range: f32,
        dur_range: (f32, f32),
    ) {
        if count == 0 {
            return;
        }
        for i in 0..count {
            let az = (i as f64 / count as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.60;
            let elev = elev_range.0 + f64::from(self.next_unit()) * (elev_range.1 - elev_range.0);
            let speed = speed_range.0 + f64::from(self.next_unit()) * (speed_range.1 - speed_range.0);
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let radial = sqrt_f64((1.0 - elev * elev).max(0.0));
            let d = [
                n[0] * elev + (t1[0] * ca + t2[0] * sa) * radial,
                n[1] * elev + (t1[1] * ca + t2[1] * sa) * radial,
                n[2] * elev + (t1[2] * ca + t2[2] * sa) * radial,
            ];
            let start_sz = start_sz_range.0 + self.next_unit() * (start_sz_range.1 - start_sz_range.0);
            let end_sz = end_sz_range.0 + self.next_unit() * (end_sz_range.1 - end_sz_range.0);
            let roll = self.next_unit() * std::f32::consts::TAU;
            let spin = (self.next_unit() - 0.5) * spin_range;
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let duration = dur_range.0 + self.next_unit() * (dur_range.1 - dur_range.0);
            self.push_combat_alpha_particle(CombatAlphaParticle {
                position: pos,
                velocity: [
                    (d[0] * speed) as f32,
                    (d[1] * speed) as f32,
                    (d[2] * speed) as f32,
                ],
                gravity_z,
                drag,
                start_half_size: start_sz,
                end_half_size: end_sz,
                color: colors[i % 2],
                base_alpha,
                roll_rad: roll,
                angular_vel: spin,
                shape,
                phase_seed,
                age: 0.0,
                duration,
            });
        }
    }

    fn emit_alpha_cone_spec(
        &mut self,
        pos: [f32; 3],
        n: [f64; 3],
        t1: [f64; 3],
        t2: [f64; 3],
        spec: AlphaConeSpec,
    ) {
        self.emit_alpha_cone(
            pos,
            n,
            t1,
            t2,
            spec.count,
            spec.shape,
            spec.colors,
            spec.elev_range,
            spec.speed_range,
            spec.gravity_z,
            spec.drag,
            spec.start_sz_range,
            spec.end_sz_range,
            spec.base_alpha,
            spec.spin_range,
            spec.dur_range,
        );
    }

    fn emit_spark_cone_spec(
        &mut self,
        pos: [f32; 3],
        n: [f64; 3],
        t1: [f64; 3],
        t2: [f64; 3],
        spec: SparkConeSpec,
    ) {
        self.emit_spark_cone(
            pos,
            n,
            t1,
            t2,
            spec.count,
            spec.colors,
            spec.elev_range,
            spec.speed_range,
            spec.half_size_range,
            spec.dur_range,
        );
    }

    /// Emits a deterministic cone of additive impact sparks (`[colors[0], colors[1]]` alternating).
    #[allow(clippy::too_many_arguments)]
    fn emit_spark_cone(
        &mut self,
        pos: [f32; 3],
        n: [f64; 3],
        t1: [f64; 3],
        t2: [f64; 3],
        count: usize,
        colors: [[f32; 3]; 2],
        elev_range: (f64, f64),
        speed_range: (f64, f64),
        half_size_range: (f32, f32),
        dur_range: (f32, f32),
    ) {
        if count == 0 {
            return;
        }
        for i in 0..count {
            let az = (i as f64 / count as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.50;
            let elev = elev_range.0 + f64::from(self.next_unit()) * (elev_range.1 - elev_range.0);
            let speed = speed_range.0 + f64::from(self.next_unit()) * (speed_range.1 - speed_range.0);
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let radial = sqrt_f64((1.0 - elev * elev).max(0.0));
            let d = [
                n[0] * elev + (t1[0] * ca + t2[0] * sa) * radial,
                n[1] * elev + (t1[1] * ca + t2[1] * sa) * radial,
                n[2] * elev + (t1[2] * ca + t2[2] * sa) * radial,
            ];
            let dur = dur_range.0 + self.next_unit() * (dur_range.1 - dur_range.0);
            let half_size =
                half_size_range.0 + self.next_unit() * (half_size_range.1 - half_size_range.0);
            self.push_spark(SparkEffect {
                position: pos,
                velocity: [
                    (d[0] * speed) as f32,
                    (d[1] * speed) as f32,
                    (d[2] * speed) as f32,
                ],
                half_size,
                color: colors[i % 2],
                shape: SHAPE_SPARK,
                age: 0.0,
                duration: dur,
            });
        }
    }

    /// Spawns surface-aware combat impact particles at `pos` oriented around `normal`:
    /// - [`ImpactSurfaceKind::Flesh`]: directional crimson/dark-red blood droplets + fine mist burst
    ///   (`SHAPE_BLOOD_SPLATTER`) arcing outward with gravity;
    /// - [`ImpactSurfaceKind::Snow`] / [`ImpactSurfaceKind::Ice`]: powdery white-cyan snow/ice puff plumes
    ///   + crystalline chips instead of yellow metallic sparks;
    /// - [`ImpactSurfaceKind::Shield`]: crackling electric-cyan hexagonal ripple ring (`SHAPE_SHIELD_RING`)
    ///   + electric spark burst;
    /// - [`ImpactSurfaceKind::Armor`]: bright orange-white high-velocity armor ricochet sparks + scorch wisps;
    /// - [`ImpactSurfaceKind::Metal`] / [`ImpactSurfaceKind::Stone`] / [`ImpactSurfaceKind::Wood`]: crisp
    ///   material-appropriate dust plumes & spark bursts.
    ///
    /// Optional `element_color_rgb` tints elemental sparks / adds subtle elemental accent sparks without
    /// erasing surface identity. Rejects non-finite coordinates/normals or negative/non-finite
    /// `element_color_rgb` (`false`). A zero-length normal falls back to `+Z` (**UNVERIFIED** host approximation).
    pub fn spawn_surface_impact(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        surface: ImpactSurfaceKind,
        element_color_rgb: Option<[f32; 3]>,
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(normal) {
            return false;
        }
        if let Some(elem) = element_color_rgb
            && !is_non_negative_3(elem)
        {
            return false;
        }
        let elem_bright = element_color_rgb.filter(|c| c[0].max(c[1]).max(c[2]) > 0.005);

        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let n_f32 = [n[0] as f32, n[1] as f32, n[2] as f32];

        match surface {
            ImpactSurfaceKind::Flesh => {
                // Directional crimson/dark-red blood droplets arcing under gravity + fine crimson mist
                // + crisp short-lived crimson hit-flash burst (alpha channel so kinetic flesh never emits
                // metallic sparks; **UNVERIFIED** host approximation).
                self.emit_alpha_cone(
                    pos, n, t1, t2, 6, SHAPE_BLOOD_SPLATTER,
                    [[0.78, 0.045, 0.035], [0.44, 0.022, 0.020]],
                    (0.25, 0.85), (95.0, 235.0), -560.0, 0.55,
                    (2.6, 4.8), (4.2, 6.8), 0.92, 9.0, (0.28, 0.44),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 2, SHAPE_BLOOD_SPLATTER,
                    [[0.50, 0.025, 0.024], [0.42, 0.020, 0.020]],
                    (0.35, 0.85), (35.0, 80.0), -90.0, 3.2,
                    (4.8, 6.8), (13.5, 17.5), 0.54, 2.8, (0.30, 0.46),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 2, SHAPE_BLOOD_SPLATTER,
                    [[1.25, 0.07, 0.06], [0.95, 0.05, 0.04]],
                    (0.35, 0.90), (20.0, 55.0), -40.0, 4.0,
                    (5.5, 7.5), (11.0, 14.5), 0.86, 4.0, (0.09, 0.14),
                );
                if let Some(elem) = elem_bright {
                    self.emit_spark_cone(
                        pos, n, t1, t2, 3, [elem, elem], (0.30, 0.85), (75.0, 160.0), (1.6, 2.7), (0.16, 0.24),
                    );
                }
            }
            ImpactSurfaceKind::Snow => {
                // Powdery white-cyan snow puff plumes + crystalline chips (zero yellow metallic sparks).
                self.emit_alpha_cone(
                    pos, n, t1, t2, 5, SHAPE_SMOKE_WISP,
                    [[0.76, 0.88, 0.96], [0.85, 0.93, 0.98]],
                    (0.40, 0.90), (45.0, 115.0), -110.0, 2.8,
                    (4.5, 7.0), (14.0, 22.0), 0.68, 2.4, (0.36, 0.58),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 5, SHAPE_SNOWFLAKE,
                    [[0.72, 0.92, 1.00], [0.82, 0.95, 1.00]],
                    (0.30, 0.85), (85.0, 185.0), -380.0, 0.9,
                    (2.0, 3.6), (1.6, 2.8), 0.88, 11.0, (0.26, 0.42),
                );
                if let Some(elem) = elem_bright {
                    self.emit_spark_cone(
                        pos, n, t1, t2, 3, [elem, elem], (0.35, 0.85), (75.0, 150.0), (1.5, 2.5), (0.15, 0.23),
                    );
                }
            }
            ImpactSurfaceKind::Ice => {
                // Shattering glacial cyan crystal chips + frosted vapor puffs + cyan specular glints.
                self.emit_alpha_cone(
                    pos, n, t1, t2, 7, SHAPE_SNOWFLAKE,
                    [[0.55, 0.92, 1.05], [0.80, 0.96, 1.05]],
                    (0.22, 0.84), (110.0, 240.0), -480.0, 0.45,
                    (2.2, 3.8), (1.8, 3.0), 0.94, 14.0, (0.26, 0.44),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 3, SHAPE_SMOKE_WISP,
                    [[0.62, 0.86, 0.98], [0.72, 0.90, 1.00]],
                    (0.35, 0.85), (35.0, 85.0), -75.0, 2.6,
                    (4.0, 6.0), (13.0, 17.0), 0.56, 2.0, (0.34, 0.50),
                );
                let glint = elem_bright.unwrap_or([0.55, 1.45, 2.20]);
                self.emit_spark_cone(
                    pos, n, t1, t2, 3, [glint, glint], (0.30, 0.85), (95.0, 185.0), (1.4, 2.3), (0.14, 0.22),
                );
            }
            ImpactSurfaceKind::Shield => {
                // Crackling electric-cyan hexagonal energy ring aligned to hit normal + electric sparks.
                let shield_cyan = [0.32, 2.25, 3.65];
                let ring_rgb = match elem_bright {
                    Some(elem) => blend_rgb(shield_cyan, elem, 0.35),
                    None => shield_cyan,
                };
                let phase_seed = self.next_unit() * std::f32::consts::TAU;
                if self.burst_rings.len() >= MAX_BURST_RINGS {
                    self.burst_rings.remove(0);
                }
                self.burst_rings.push(BurstRingEffect {
                    center: pos,
                    max_radius: 28.0,
                    color: ring_rgb,
                    phase_seed,
                    age: 0.0,
                    duration: 0.28,
                    inward: false,
                    shape: SHAPE_SHIELD_RING,
                    surface_normal: Some(n_f32),
                });
                self.emit_spark_cone(
                    pos, n, t1, t2, 8, [ring_rgb, [0.70, 2.75, 3.90]],
                    (0.15, 0.75), (105.0, 245.0), (1.8, 3.2), (0.16, 0.28),
                );
            }
            ImpactSurfaceKind::Armor => {
                // Bright orange-white high-velocity armor ricochet sparks + metallic scorch wisps.
                let c0 = match elem_bright {
                    Some(elem) => blend_rgb([3.85, 2.95, 1.65], elem, 0.45),
                    None => [3.85, 2.95, 1.65],
                };
                let c1 = match elem_bright {
                    Some(elem) => blend_rgb([3.65, 1.65, 0.32], elem, 0.45),
                    None => [3.65, 1.65, 0.32],
                };
                self.emit_spark_cone(
                    pos, n, t1, t2, 10, [c0, c1], (0.12, 0.70), (135.0, 290.0), (1.9, 3.4), (0.16, 0.27),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 2, SHAPE_SMOKE_WISP,
                    [[0.24, 0.22, 0.20], [0.28, 0.25, 0.22]],
                    (0.40, 0.85), (28.0, 66.0), -60.0, 2.8,
                    (3.2, 4.0), (9.5, 11.5), 0.42, 3.0, (0.24, 0.36),
                );
            }
            ImpactSurfaceKind::Metal => {
                // Crisp golden-steel metallic spark burst + fine steel-grey smoke wisps.
                let colors = match elem_bright {
                    Some(elem) => [elem, elem],
                    None => [[3.20, 2.15, 0.78], [3.50, 2.65, 1.25]],
                };
                self.emit_spark_cone(
                    pos, n, t1, t2, 8, colors, (0.20, 0.75), (100.0, 240.0), (1.6, 3.0),
                    (DEFAULT_SPARK_DURATION * 0.78, DEFAULT_SPARK_DURATION * 1.22),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 2, SHAPE_SMOKE_WISP,
                    [[0.32, 0.34, 0.38], [0.28, 0.30, 0.34]],
                    (0.35, 0.85), (30.0, 72.0), -70.0, 2.8,
                    (3.5, 4.2), (10.5, 12.5), 0.38, 2.5, (0.26, 0.38),
                );
            }
            ImpactSurfaceKind::Stone | ImpactSurfaceKind::Rock => {
                // Warm dusty mineral plumes + short gritty flint sparks.
                self.emit_alpha_cone(
                    pos, n, t1, t2, 5, SHAPE_SMOKE_WISP,
                    [[0.54, 0.50, 0.44], [0.38, 0.35, 0.31]],
                    (0.32, 0.87), (35.0, 95.0), -125.0, 2.7,
                    (4.0, 6.2), (13.5, 18.5), 0.62, 2.6, (0.34, 0.52),
                );
                let spark = elem_bright.unwrap_or([2.20, 1.55, 0.75]);
                self.emit_spark_cone(
                    pos, n, t1, t2, 4, [spark, spark], (0.25, 0.80), (80.0, 175.0), (1.4, 2.5), (0.14, 0.22),
                );
            }
            ImpactSurfaceKind::Wood => {
                // Warm ochre/timber sawdust plumes + tumbling wood splinters + small friction sparks
                // (2 sawdust + 3 splinters = 5 alpha particles; **UNVERIFIED** host approximation).
                self.emit_alpha_cone(
                    pos, n, t1, t2, 2, SHAPE_SMOKE_WISP,
                    [[0.56, 0.38, 0.20], [0.38, 0.24, 0.12]],
                    (0.30, 0.85), (35.0, 95.0), -140.0, 2.6,
                    (3.5, 5.6), (12.0, 16.5), 0.58, 3.2, (0.32, 0.48),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 3, SHAPE_SLAG_CRYSTAL,
                    [[0.74, 0.48, 0.22], [0.46, 0.28, 0.12]],
                    (0.22, 0.82), (95.0, 210.0), -500.0, 0.50,
                    (2.0, 3.6), (1.8, 3.0), 0.90, 12.0, (0.26, 0.44),
                );
                let spark = elem_bright.unwrap_or([2.10, 1.35, 0.48]);
                self.emit_spark_cone(
                    pos, n, t1, t2, 3, [spark, spark], (0.25, 0.80), (70.0, 150.0), (1.3, 2.2), (0.13, 0.21),
                );
            }
        }
        true
    }

    /// Inserts a persistent surface-oriented impact decal into the bounded 64-slot ring buffer
    /// ([`MAX_IMPACT_DECALS`] slots, [`DECAY_LIFETIME_SEC`] lifetime with smooth [`IMPACT_DECAL_FADE_OUT_SEC`]
    /// fade-out tail; **UNVERIFIED** host polish).
    ///
    /// Rejects non-finite coordinates/normals or non-positive/non-finite `radius_uu` (`false`). A zero-length
    /// `normal` falls back cleanly to `+Z`.
    pub fn spawn_impact_decal(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        radius_uu: f32,
        kind: ImpactDecalKind,
    ) -> bool {
        if !is_finite_3(pos)
            || !is_finite_3(normal)
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
        {
            return false;
        }
        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let unit_normal = [n[0] as f32, n[1] as f32, n[2] as f32];
        if !is_finite_3(unit_normal) {
            return false;
        }
        let roll_rad = self.next_unit() * std::f32::consts::TAU;
        let phase_seed = self.next_unit() * std::f32::consts::TAU;
        let duration = match kind {
            ImpactDecalKind::SnowFootprint => SNOW_FOOTPRINT_LIFETIME_SEC,
            _ => DECAY_LIFETIME_SEC,
        };
        self.impact_decals.push(ImpactDecal {
            position: pos,
            normal: unit_normal,
            radius_uu: radius_uu.clamp(1.0, 260.0),
            kind,
            roll_rad,
            phase_seed,
            age: 0.0,
            duration,
        });
        true
    }

    /// Spawns an alternating left/right snow footprint indent decal at ground position `pos`
    /// oriented along walking heading `yaw_rad` (UE3 `+X` forward, `+Y` right, `+Z` up) inside
    /// the bounded 64-slot [`ImpactDecalRing`], fading smoothly over ~[`SNOW_FOOTPRINT_LIFETIME_SEC`]
    /// (`12.0 s`; **UNVERIFIED** host polish).
    ///
    /// Rejects non-finite `pos` or `yaw_rad` cleanly (`false`) with zero unbounded growth.
    pub fn spawn_snow_footprint(&mut self, pos: [f32; 3], yaw_rad: f32, is_left: bool) -> bool {
        if !is_finite_3(pos) || !yaw_rad.is_finite() {
            return false;
        }
        let yaw = f64::from(yaw_rad);
        let (sy, cy) = (sin_f64(yaw), cos_f64(yaw));
        // UE3 left-handed world axes (+X forward, +Y right, +Z up):
        // forward = (cos(yaw), sin(yaw)), left = (sin(yaw), -cos(yaw)).
        let side_sign = if is_left { 1.0_f64 } else { -1.0_f64 };
        let stance = f64::from(SNOW_FOOTPRINT_STANCE_HALF_WIDTH_UU) * side_sign;
        let foot_pos = [
            (f64::from(pos[0]) + sy * stance) as f32,
            (f64::from(pos[1]) - cy * stance) as f32,
            pos[2],
        ];
        if !is_finite_3(foot_pos) {
            return false;
        }
        self.impact_decals.push(ImpactDecal {
            position: foot_pos,
            normal: [0.0, 0.0, 1.0],
            radius_uu: SNOW_FOOTPRINT_RADIUS_UU,
            kind: ImpactDecalKind::SnowFootprint,
            roll_rad: yaw_rad,
            phase_seed: if is_left { 1.0 } else { -1.0 },
            age: 0.0,
            duration: SNOW_FOOTPRINT_LIFETIME_SEC,
        });
        true
    }

    /// Spawns a bounded tumbling ballistic brass casing or crimson shotgun hull from weapon
    /// ejection port `eject_pos` oriented against weapon `forward_dir` for `family` (emitting a
    /// bounded rear backblast smoke puff for [`WeaponFamily::Launcher`] since launchers do not
    /// eject brass casings; **UNVERIFIED** host polish).
    ///
    /// Strictly bounded by [`MAX_CASINGS`] / [`MAX_COMBAT_ALPHA_PARTICLES`]; rejects non-finite
    /// `eject_pos` or `forward_dir` (`false`). A zero-length `forward_dir` falls back cleanly to `+X`.
    pub fn spawn_shell_casing(
        &mut self,
        eject_pos: [f32; 3],
        forward_dir: [f32; 3],
        family: WeaponFamily,
    ) -> bool {
        if !is_finite_3(eject_pos) || !is_finite_3(forward_dir) {
            return false;
        }
        let shot_dir = normalize_or_default(forward_dir, [1.0, 0.0, 0.0]);
        let world_up = if shot_dir[2].abs() < 0.92 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
        let right = normalize_f64(cross(world_up, shot_dir)).unwrap_or([0.0, 1.0, 0.0]);
        let up = normalize_f64(cross(shot_dir, right)).unwrap_or([0.0, 0.0, 1.0]);

        let (color, half_size_base, size_span, speed_scale, duration) = match family {
            WeaponFamily::Pistol => (DEFAULT_CASING_COLOR, 1.55_f32, 0.40_f32, 0.88_f64, 0.34_f32),
            WeaponFamily::Smg => (DEFAULT_CASING_COLOR, 1.45_f32, 0.35_f32, 0.96_f64, 0.32_f32),
            WeaponFamily::Shotgun => (SHOTGUN_HULL_COLOR, 2.60_f32, 0.50_f32, 0.92_f64, 0.42_f32),
            WeaponFamily::AssaultRifle => (
                DEFAULT_CASING_COLOR,
                1.90_f32,
                0.40_f32,
                1.00_f64,
                DEFAULT_CASING_DURATION,
            ),
            WeaponFamily::SniperRifle => (SNIPER_CASING_COLOR, 2.30_f32, 0.40_f32, 0.94_f64, 0.40_f32),
            WeaponFamily::Launcher => {
                // Rocket launchers vent rear exhaust smoke instead of ejecting brass shell casings.
                let roll = self.next_unit() * std::f32::consts::TAU;
                let phase = self.next_unit() * std::f32::consts::TAU;
                let spin = (self.next_unit() - 0.5) * 3.0;
                self.push_combat_alpha_particle(CombatAlphaParticle {
                    position: eject_pos,
                    velocity: [
                        (-shot_dir[0] * 65.0 + right[0] * 14.0) as f32,
                        (-shot_dir[1] * 65.0 + right[1] * 14.0) as f32,
                        (-shot_dir[2] * 65.0 + up[2] * 22.0) as f32,
                    ],
                    gravity_z: 28.0,
                    drag: 2.8,
                    start_half_size: 4.5,
                    end_half_size: 16.5,
                    color: [0.58, 0.52, 0.46],
                    base_alpha: 0.42,
                    roll_rad: roll,
                    angular_vel: spin,
                    shape: SHAPE_SMOKE_WISP,
                    phase_seed: phase,
                    age: 0.0,
                    duration: 0.45,
                });
                return true;
            }
        };

        let fwd_speed = (f64::from(CASING_VEL_X_RANGE_UU_S.0)
            + f64::from(self.next_unit())
                * f64::from(CASING_VEL_X_RANGE_UU_S.1 - CASING_VEL_X_RANGE_UU_S.0))
            * speed_scale;
        let right_speed = (f64::from(CASING_VEL_Y_RANGE_UU_S.0)
            + f64::from(self.next_unit())
                * f64::from(CASING_VEL_Y_RANGE_UU_S.1 - CASING_VEL_Y_RANGE_UU_S.0))
            * speed_scale;
        let up_speed = (f64::from(CASING_VEL_Z_RANGE_UU_S.0)
            + f64::from(self.next_unit())
                * f64::from(CASING_VEL_Z_RANGE_UU_S.1 - CASING_VEL_Z_RANGE_UU_S.0))
            * speed_scale;
        let vel = [
            (shot_dir[0] * fwd_speed + right[0] * right_speed + up[0] * up_speed) as f32,
            (shot_dir[1] * fwd_speed + right[1] * right_speed + up[1] * up_speed) as f32,
            (shot_dir[2] * fwd_speed + right[2] * right_speed + up[2] * up_speed) as f32,
        ];
        let init_roll = self.next_unit() * std::f32::consts::TAU;
        let spin_sign = if self.next_unit() < 0.5 { -1.0_f32 } else { 1.0_f32 };
        let angular_vel = spin_sign * (18.0 + self.next_unit() * 18.0);
        let half_size = half_size_base + self.next_unit() * size_span;
        if !is_finite_3(vel) || !init_roll.is_finite() || !angular_vel.is_finite() {
            return false;
        }
        if self.casings.len() >= MAX_CASINGS {
            self.casings.remove(0);
        }
        self.casings.push(ShellCasing {
            position: eject_pos,
            velocity: vel,
            half_size,
            color,
            roll_rad: init_roll,
            angular_vel,
            age: 0.0,
            duration,
        });
        true
    }

    /// Spawns wispy rising barrel heat smoke from `muzzle_pos` after sustained firing, scaling
    /// wisp density and opacity gently with `heat_intensity` (`0.0..=1.0`; **UNVERIFIED** host
    /// polish).
    ///
    /// Strictly bounded by [`MAX_COMBAT_ALPHA_PARTICLES`]; rejects non-finite inputs or
    /// `heat_intensity <= 0.0` (`false`). A zero-length `forward_dir` falls back cleanly to `+X`.
    pub fn spawn_barrel_heat_smoke(
        &mut self,
        muzzle_pos: [f32; 3],
        forward_dir: [f32; 3],
        heat_intensity: f32,
    ) -> bool {
        if !is_finite_3(muzzle_pos)
            || !is_finite_3(forward_dir)
            || !heat_intensity.is_finite()
            || heat_intensity <= 0.0
        {
            return false;
        }
        let heat = heat_intensity.clamp(0.0, 1.0);
        let dir = normalize_or_default(forward_dir, [1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(dir);
        let wisp_count = if heat >= 0.55 { 2usize } else { 1usize };

        for i in 0..wisp_count {
            let fwd_off = 2.5 + (i as f64) * 2.2 + f64::from(self.next_unit()) * 1.8;
            let lat_a = (f64::from(self.next_unit()) - 0.5) * 2.4;
            let lat_b = (f64::from(self.next_unit()) - 0.5) * 2.4;
            let pos = [
                (f64::from(muzzle_pos[0]) + dir[0] * fwd_off + t1[0] * lat_a + t2[0] * lat_b)
                    as f32,
                (f64::from(muzzle_pos[1]) + dir[1] * fwd_off + t1[1] * lat_a + t2[1] * lat_b)
                    as f32,
                (f64::from(muzzle_pos[2]) + dir[2] * fwd_off + t1[2] * lat_a + t2[2] * lat_b)
                    as f32,
            ];
            let drift_fwd = 8.0 + f64::from(self.next_unit()) * 14.0;
            let drift_lat = (f64::from(self.next_unit()) - 0.5) * 10.0;
            let rise_z = 18.0 + f64::from(heat) * 14.0 + f64::from(self.next_unit()) * 8.0;
            let vel = [
                (dir[0] * drift_fwd + t1[0] * drift_lat) as f32,
                (dir[1] * drift_fwd + t1[1] * drift_lat) as f32,
                (dir[2] * drift_fwd + rise_z) as f32,
            ];
            let roll = self.next_unit() * std::f32::consts::TAU;
            let phase = self.next_unit() * std::f32::consts::TAU;
            let spin = (self.next_unit() - 0.5) * 2.0;
            let start_half = 2.2 + heat * 1.1 + self.next_unit() * 0.5;
            let end_half = 8.5 + heat * 4.5 + self.next_unit() * 2.0;
            let base_alpha = (0.14 + heat * 0.20).clamp(0.10, 0.34);
            let dur = 0.55 + heat * 0.30 + self.next_unit() * 0.15;
            self.push_combat_alpha_particle(CombatAlphaParticle {
                position: pos,
                velocity: vel,
                gravity_z: 26.0,
                drag: 2.6,
                start_half_size: start_half,
                end_half_size: end_half,
                color: [0.64, 0.65, 0.68],
                base_alpha,
                roll_rad: roll,
                angular_vel: spin,
                shape: SHAPE_SMOKE_WISP,
                phase_seed: phase,
                age: 0.0,
                duration: dur,
            });
        }
        true
    }

    /// Spawns a Torgue gyrojet / rocket launcher thruster trail sample at `pos` traveling along `vel_dir`,
    /// emitting a glowing HDR amber/elemental exhaust core + trailing ember (additive) and expanding
    /// smoky-grey drift puffs (alpha-blended) behind the thruster nozzle (**UNVERIFIED** host approximation).
    ///
    /// Rejects non-finite coordinates/directions or negative/non-finite `flame_rgb` (`false`). A zero-length
    /// `vel_dir` falls back cleanly to `+X`; a dark/zero `flame_rgb` defaults to warm Torgue amber.
    pub fn spawn_rocket_smoke_puff(
        &mut self,
        pos: [f32; 3],
        vel_dir: [f32; 3],
        flame_rgb: [f32; 3],
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(vel_dir) || !is_non_negative_3(flame_rgb) {
            return false;
        }
        let dir = normalize_or_default(vel_dir, [1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(dir);
        let core_rgb = if flame_rgb[0].max(flame_rgb[1]).max(flame_rgb[2]) > 0.005 {
            flame_rgb
        } else {
            DEFAULT_ROCKET_FLAME_RGB
        };

        let behind = |dist: f64| -> [f32; 3] {
            [
                (f64::from(pos[0]) - dir[0] * dist) as f32,
                (f64::from(pos[1]) - dir[1] * dist) as f32,
                (f64::from(pos[2]) - dir[2] * dist) as f32,
            ]
        };

        // 1. Glowing amber/elemental exhaust core right behind the nozzle.
        let core_pos = behind(2.5);
        let core_size = 6.2 + self.next_unit() * 1.8;
        let core_dur = 0.09 + self.next_unit() * 0.04;
        self.push_spark(SparkEffect {
            position: core_pos,
            velocity: [
                (-dir[0] * 35.0) as f32,
                (-dir[1] * 35.0) as f32,
                (-dir[2] * 35.0) as f32,
            ],
            half_size: core_size,
            color: core_rgb,
            shape: SHAPE_SPARK,
            age: 0.0,
            duration: core_dur,
        });

        // 2. Trailing hot thruster ember spark.
        let ember_ang = f64::from(self.next_unit()) * std::f64::consts::TAU;
        let (es, ec) = (sin_f64(ember_ang), cos_f64(ember_ang));
        let ember_back = 65.0 + f64::from(self.next_unit()) * 55.0;
        let ember_lat = 12.0 + f64::from(self.next_unit()) * 22.0;
        let ember_size = 2.0 + self.next_unit() * 1.0;
        let ember_dur = 0.14 + self.next_unit() * 0.08;
        self.push_spark(SparkEffect {
            position: behind(4.0),
            velocity: [
                (-dir[0] * ember_back + (t1[0] * ec + t2[0] * es) * ember_lat) as f32,
                (-dir[1] * ember_back + (t1[1] * ec + t2[1] * es) * ember_lat) as f32,
                (-dir[2] * ember_back + (t1[2] * ec + t2[2] * es) * ember_lat) as f32,
            ],
            half_size: ember_size,
            color: core_rgb,
            shape: SHAPE_SPARK,
            age: 0.0,
            duration: ember_dur,
        });

        // 3. Expanding smoky-grey drift puffs (near exhaust-lit plume + trailing contrail billow).
        let smoke_tint_warm = [
            (0.42 + core_rgb[0].min(4.0) * 0.03).clamp(0.0, 0.72),
            (0.43 + core_rgb[1].min(4.0) * 0.025).clamp(0.0, 0.72),
            (0.46 + core_rgb[2].min(4.0) * 0.02).clamp(0.0, 0.72),
        ];
        for (idx, (back_dist, start_sz, end_sz, dur_base, alpha, color, rise_z, drag)) in [
            (6.0_f64, 6.5_f32, 22.0_f32, 0.60_f32, 0.60_f32, smoke_tint_warm, 36.0_f32, 2.3_f32),
            (11.0_f64, 8.2_f32, 27.0_f32, 0.78_f32, 0.44_f32, [0.38, 0.39, 0.42], 28.0_f32, 2.6_f32),
        ]
        .into_iter()
        .enumerate()
        {
            let ang = f64::from(self.next_unit()) * std::f64::consts::TAU + idx as f64 * 2.1;
            let (sa, ca) = (sin_f64(ang), cos_f64(ang));
            let back_spd = 22.0 + f64::from(self.next_unit()) * 26.0;
            let lat_spd = 10.0 + f64::from(self.next_unit()) * 14.0;
            let roll = self.next_unit() * std::f32::consts::TAU;
            let spin = (self.next_unit() - 0.5) * 2.8;
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let duration = dur_base + self.next_unit() * 0.28;
            let sz0 = start_sz + self.next_unit() * 1.8;
            let sz1 = end_sz + self.next_unit() * 5.0;
            self.push_combat_alpha_particle(CombatAlphaParticle {
                position: behind(back_dist),
                velocity: [
                    (-dir[0] * back_spd + (t1[0] * ca + t2[0] * sa) * lat_spd) as f32,
                    (-dir[1] * back_spd + (t1[1] * ca + t2[1] * sa) * lat_spd) as f32,
                    (-dir[2] * back_spd + (t1[2] * ca + t2[2] * sa) * lat_spd) as f32,
                ],
                gravity_z: rise_z,
                drag,
                start_half_size: sz0,
                end_half_size: sz1,
                color,
                base_alpha: alpha,
                roll_rad: roll,
                angular_vel: spin,
                shape: SHAPE_SMOKE_WISP,
                phase_seed,
                age: 0.0,
                duration,
            });
        }
        true
    }

    fn push_tracer_with_width(
        &mut self,
        start: [f32; 3],
        end: [f32; 3],
        color: [f32; 3],
        half_width: f32,
        duration: f32,
    ) {
        if !is_finite_3(start)
            || !is_finite_3(end)
            || !is_non_negative_3(color)
            || !half_width.is_finite()
            || half_width <= 0.0
            || !duration.is_finite()
            || duration <= 0.0
        {
            return;
        }
        let dx = f64::from(end[0] - start[0]);
        let dy = f64::from(end[1] - start[1]);
        let dz = f64::from(end[2] - start[2]);
        let d2 = dx * dx + dy * dy + dz * dz;
        if !d2.is_finite() || d2 <= 1e-4 {
            return;
        }
        if self.tracers.len() >= MAX_TRACERS {
            self.tracers.remove(0);
        }
        self.tracers.push(TracerEffect {
            start,
            end,
            color,
            half_width,
            age: 0.0,
            duration,
        });
    }

    /// Spawns a vivid in-flight projectile core & trail sample for any physical projectile archetype
    /// (`TorgueGyrojet`, `Rocket`, `Grenade`, `TedioreThrow`, `EtechPlasma`, `BulletTracer`), ensuring
    /// unmistakable glowing camera-facing cores + trailing smoke/elemental wisps even when fired directly
    /// down the player's sightline (**UNVERIFIED** host approximation).
    ///
    /// Rejects non-finite coordinates or directions (`false`).
    pub fn spawn_projectile_trail_fx(
        &mut self,
        pos: [f32; 3],
        prev_pos: [f32; 3],
        vel_dir: [f32; 3],
        kind: ProjectileVfxKind,
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(prev_pos) || !is_finite_3(vel_dir) {
            return false;
        }
        let delta = [
            f64::from(pos[0] - prev_pos[0]),
            f64::from(pos[1] - prev_pos[1]),
            f64::from(pos[2] - prev_pos[2]),
        ];
        let step_len = sqrt_f64(delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2]);
        let dir = normalize_f64([f64::from(vel_dir[0]), f64::from(vel_dir[1]), f64::from(vel_dir[2])])
            .or_else(|| normalize_f64(delta))
            .unwrap_or([1.0, 0.0, 0.0]);
        let dir_f32 = [dir[0] as f32, dir[1] as f32, dir[2] as f32];

        let tail_at = |len: f64| -> [f32; 3] {
            [
                (f64::from(pos[0]) - dir[0] * len) as f32,
                (f64::from(pos[1]) - dir[1] * len) as f32,
                (f64::from(pos[2]) - dir[2] * len) as f32,
            ]
        };

        let elem_color = match (kind, element) {
            (ProjectileVfxKind::TorgueGyrojet, VfxElement::Kinetic) => {
                VfxElement::Explosive.element_color_rgb()
            }
            _ => element.element_color_rgb(),
        };

        match kind {
            ProjectileVfxKind::TorgueGyrojet => {
                // Blazing yellow-orange gyrojet fiery core + glowing exhaust streak + billowing smoke puffs.
                let core_rgb = if element == VfxElement::Kinetic || element == VfxElement::Explosive {
                    [3.95, 2.55, 0.42]
                } else {
                    elem_color
                };
                let tail = tail_at(step_len.clamp(64.0, 190.0));
                self.push_tracer_with_width(tail, pos, core_rgb, 3.2, 0.13);
                self.push_spark(SparkEffect {
                    position: pos,
                    velocity: [(dir[0] * 18.0) as f32, (dir[1] * 18.0) as f32, (dir[2] * 18.0) as f32],
                    half_size: 9.2,
                    color: core_rgb,
                    shape: SHAPE_SPARK,
                    age: 0.0,
                    duration: 0.10,
                });
                let roll_rad = self.next_unit() * std::f32::consts::TAU;
                if self.muzzle_flashes.len() >= MAX_MUZZLE_FLASHES {
                    self.muzzle_flashes.remove(0);
                }
                self.muzzle_flashes.push(MuzzleFlashEffect {
                    position: pos,
                    half_size: 10.0,
                    color: core_rgb,
                    roll_rad,
                    age: 0.0,
                    duration: 0.085,
                });
                let _ = self.spawn_rocket_smoke_puff(pos, dir_f32, core_rgb);
            }
            ProjectileVfxKind::Rocket => {
                let tail = tail_at(step_len.clamp(80.0, 220.0));
                self.push_tracer_with_width(tail, pos, elem_color, 3.6, 0.14);
                let roll_rad = self.next_unit() * std::f32::consts::TAU;
                if self.muzzle_flashes.len() >= MAX_MUZZLE_FLASHES {
                    self.muzzle_flashes.remove(0);
                }
                self.muzzle_flashes.push(MuzzleFlashEffect {
                    position: pos,
                    half_size: 11.5,
                    color: elem_color,
                    roll_rad,
                    age: 0.0,
                    duration: 0.09,
                });
                let _ = self.spawn_rocket_smoke_puff(pos, dir_f32, elem_color);
            }
            ProjectileVfxKind::Grenade => {
                let tail = tail_at(step_len.clamp(22.0, 64.0));
                self.push_tracer_with_width(tail, pos, elem_color, 1.8, 0.08);
                self.push_spark(SparkEffect {
                    position: pos,
                    velocity: [0.0, 0.0, 0.0],
                    half_size: 5.8,
                    color: elem_color,
                    shape: SHAPE_HEALING_ORB,
                    age: 0.0,
                    duration: 0.09,
                });
                let roll = self.next_unit() * std::f32::consts::TAU;
                let phase_seed = self.next_unit() * std::f32::consts::TAU;
                self.push_combat_alpha_particle(CombatAlphaParticle {
                    position: tail_at(4.0),
                    velocity: [(-dir[0] * 18.0) as f32, (-dir[1] * 18.0) as f32, 22.0],
                    gravity_z: 18.0,
                    drag: 2.4,
                    start_half_size: 4.0,
                    end_half_size: 13.0,
                    color: [0.42, 0.44, 0.48],
                    base_alpha: 0.40,
                    roll_rad: roll,
                    angular_vel: 1.5,
                    shape: SHAPE_SMOKE_WISP,
                    phase_seed,
                    age: 0.0,
                    duration: 0.42,
                });
            }
            ProjectileVfxKind::TedioreThrow => {
                let tail = tail_at(step_len.clamp(28.0, 72.0));
                self.push_tracer_with_width(tail, pos, elem_color, 2.0, 0.09);
                let (u, v) = orthonormal_basis(dir);
                let ang = f64::from(self.elapsed) * 18.0;
                let (sa, ca) = (sin_f64(ang), cos_f64(ang));
                let arm = 18.0;
                let ax = [
                    (u[0] * ca + v[0] * sa) * arm,
                    (u[1] * ca + v[1] * sa) * arm,
                    (u[2] * ca + v[2] * sa) * arm,
                ];
                let bx = [
                    (-u[0] * sa + v[0] * ca) * arm,
                    (-u[1] * sa + v[1] * ca) * arm,
                    (-u[2] * sa + v[2] * ca) * arm,
                ];
                let a0 = [(f64::from(pos[0]) - ax[0]) as f32, (f64::from(pos[1]) - ax[1]) as f32, (f64::from(pos[2]) - ax[2]) as f32];
                let a1 = [(f64::from(pos[0]) + ax[0]) as f32, (f64::from(pos[1]) + ax[1]) as f32, (f64::from(pos[2]) + ax[2]) as f32];
                let b0 = [(f64::from(pos[0]) - bx[0]) as f32, (f64::from(pos[1]) - bx[1]) as f32, (f64::from(pos[2]) - bx[2]) as f32];
                let b1 = [(f64::from(pos[0]) + bx[0]) as f32, (f64::from(pos[1]) + bx[1]) as f32, (f64::from(pos[2]) + bx[2]) as f32];
                self.push_tracer_with_width(a0, a1, elem_color, 1.8, 0.08);
                self.push_tracer_with_width(b0, b1, elem_color, 1.8, 0.08);
                let _ = self.spawn_muzzle_flash(pos, 7.8);
                let _ = self.spawn_rocket_smoke_puff(pos, dir_f32, elem_color);
            }
            ProjectileVfxKind::EtechPlasma => {
                let tail = tail_at(step_len.clamp(42.0, 140.0));
                self.push_tracer_with_width(tail, pos, elem_color, 2.2, 0.09);
                self.push_spark(SparkEffect {
                    position: pos,
                    velocity: [(dir[0] * 14.0) as f32, (dir[1] * 14.0) as f32, (dir[2] * 14.0) as f32],
                    half_size: 6.4,
                    color: elem_color,
                    shape: SHAPE_HEALING_ORB,
                    age: 0.0,
                    duration: 0.09,
                });
                self.push_spark(SparkEffect {
                    position: tail_at(8.0),
                    velocity: [(-dir[0] * 35.0) as f32, (-dir[1] * 35.0) as f32, (-dir[2] * 35.0) as f32],
                    half_size: 2.6,
                    color: elem_color,
                    shape: SHAPE_SPARK,
                    age: 0.0,
                    duration: 0.14,
                });
            }
            ProjectileVfxKind::BulletTracer => {
                let tail = tail_at(step_len.clamp(42.0, 160.0));
                self.push_tracer_with_width(tail, pos, elem_color, DEFAULT_TRACER_HALF_WIDTH, DEFAULT_TRACER_DURATION);
                self.push_spark(SparkEffect {
                    position: pos,
                    velocity: [(dir[0] * 10.0) as f32, (dir[1] * 10.0) as f32, (dir[2] * 10.0) as f32],
                    half_size: 3.8,
                    color: elem_color,
                    shape: SHAPE_SPARK,
                    age: 0.0,
                    duration: 0.08,
                });
            }
        }
        true
    }

    /// Spawns a complete concussive projectile impact detonation (bright blast flash + expanding
    /// elemental/explosive shockwave ring + radial embers + billowing charred smoke + persistent
    /// `ScorchRing` surface decal; **UNVERIFIED** host approximation).
    ///
    /// Rejects non-finite coordinates/normals or non-positive/non-finite `radius_uu` (`false`).
    pub fn spawn_projectile_explosion_fx(
        &mut self,
        origin: [f32; 3],
        normal: [f32; 3],
        radius_uu: f32,
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(origin)
            || !is_finite_3(normal)
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
        {
            return false;
        }
        let clamped_r = radius_uu.clamp(24.0, 900.0);
        let flash_size = (clamped_r * 0.35).clamp(18.0, 96.0);
        let scorch_r = (clamped_r * 0.16).clamp(18.0, 64.0);
        let _ = self.spawn_muzzle_flash(origin, flash_size);
        let _ = self.spawn_elemental_burst(origin, element, clamped_r);
        let _ = self.spawn_elemental_impact(origin, normal, element);
        let _ = self.spawn_impact_decal(origin, normal, scorch_r, ImpactDecalKind::ScorchRing);
        true
    }

    /// Spawns Boom & Bewm's heavy cannonball detonation burst: bright amber blast flash, double
    /// staggered explosive shockwave rings, high-velocity radial shrapnel sparks, billowing dark
    /// cannon smoke plumes, and a wide `ScorchRing` surface decal (**UNVERIFIED** host approximation).
    ///
    /// Rejects non-finite coordinates/normals or non-positive/non-finite `radius_uu` (`false`).
    pub fn spawn_boom_bewm_cannonball_burst(
        &mut self,
        origin: [f32; 3],
        normal: [f32; 3],
        radius_uu: f32,
    ) -> bool {
        if !is_finite_3(origin)
            || !is_finite_3(normal)
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
        {
            return false;
        }
        let r = radius_uu.clamp(60.0, 900.0);
        let _ = self.spawn_projectile_explosion_fx(origin, normal, r, VfxElement::Explosive);
        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let n_f32 = [n[0] as f32, n[1] as f32, n[2] as f32];
        // Secondary ground-hugging shockwave ring + heavy charred artillery smoke.
        self.push_burst_ring_shaped(
            origin,
            (r * 1.18).clamp(80.0, 960.0),
            [3.80, 1.95, 0.35],
            0.46,
            false,
            SHAPE_NOVA_RING,
            Some(n_f32),
        );
        self.emit_alpha_cone_spec(
            origin,
            n,
            t1,
            t2,
            AlphaConeSpec {
                count: 8,
                shape: SHAPE_SMOKE_WISP,
                colors: [[0.18, 0.16, 0.14], [0.28, 0.22, 0.18]],
                elev_range: (0.20, 0.90),
                speed_range: (65.0, 165.0),
                gravity_z: 36.0,
                drag: 2.0,
                start_sz_range: (12.0, 18.0),
                end_sz_range: (44.0, 68.0),
                base_alpha: 0.72,
                spin_range: 2.5,
                dur_range: (0.55, 0.95),
            },
        );
        true
    }

    /// Spawns Captain Flynt's sweeping incendiary fire-wave burst: expanding `VfxElement::Fire` nova
    /// ring, forward-sweeping flame wisps (`SHAPE_FLAME_WISP`), blazing ember spray, charred heat
    /// smoke, and a `ScorchRing` surface decal (**UNVERIFIED** host approximation).
    ///
    /// Rejects non-finite coordinates/directions or non-positive/non-finite `radius_uu` (`false`).
    pub fn spawn_flynt_fire_wave_burst(
        &mut self,
        origin: [f32; 3],
        forward: [f32; 3],
        radius_uu: f32,
    ) -> bool {
        if !is_finite_3(origin)
            || !is_finite_3(forward)
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
        {
            return false;
        }
        let r = radius_uu.clamp(60.0, 900.0);
        let fwd = normalize_or_default(forward, [1.0, 0.0, 0.0]);
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(fwd);
        let fire_rgb = VfxElement::Fire.element_color_rgb();

        let _ = self.spawn_muzzle_flash(origin, (r * 0.30).clamp(24.0, 88.0));
        let _ = self.spawn_elemental_burst(origin, VfxElement::Fire, r);
        let _ = self.spawn_impact_decal(origin, [0.0, 0.0, 1.0], (r * 0.20).clamp(22.0, 72.0), ImpactDecalKind::ScorchRing);

        // Sweeping directional fire-wave flame plumes along `forward` + upward lift.
        for i in 0..8usize {
            let spread = ((i as f64 / 7.0) - 0.5) * 1.15;
            let (sa, ca) = (sin_f64(spread), cos_f64(spread));
            let speed = 130.0 + f64::from(self.next_unit()) * 140.0;
            let vel = [
                ((fwd[0] * ca + t1[0] * sa) * speed) as f32,
                ((fwd[1] * ca + t1[1] * sa) * speed) as f32,
                (55.0 + f64::from(self.next_unit()) * 75.0 + t2[2] * sa * 25.0) as f32,
            ];
            let half_size = 7.5 + self.next_unit() * 4.5;
            let dur = 0.34 + self.next_unit() * 0.22;
            self.push_spark(SparkEffect {
                position: origin,
                velocity: vel,
                half_size,
                color: fire_rgb,
                shape: SHAPE_FLAME_WISP,
                age: 0.0,
                duration: dur,
            });
        }
        let (ut1, ut2) = orthonormal_basis(up);
        self.emit_alpha_cone_spec(
            origin,
            up,
            ut1,
            ut2,
            AlphaConeSpec {
                count: 6,
                shape: SHAPE_SMOKE_WISP,
                colors: [[0.24, 0.16, 0.12], [0.34, 0.22, 0.15]],
                elev_range: (0.25, 0.90),
                speed_range: (45.0, 120.0),
                gravity_z: 55.0,
                drag: 2.2,
                start_sz_range: (9.0, 14.0),
                end_sz_range: (32.0, 48.0),
                base_alpha: 0.58,
                spin_range: 2.8,
                dur_range: (0.48, 0.80),
            },
        );
        true
    }

    /// Spawns Bad Maw's frontal riot-shield deflection VFX: bright metallic steel/white impact
    /// flash, tight directional spark fan away from `shield_normal`, and glancing ricochet tracer
    /// streaks (**UNVERIFIED** clean-room host approximation).
    ///
    /// Rejects non-finite `hit_pos` or `shield_normal` (`false`); a zero-length normal falls back
    /// safely to `+Z`.
    pub fn spawn_riot_shield_deflect_fx(
        &mut self,
        hit_pos: [f32; 3],
        shield_normal: [f32; 3],
    ) -> bool {
        if !is_finite_3(hit_pos) || !is_finite_3(shield_normal) {
            return false;
        }
        let n = normalize_or_default(shield_normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let steel_rgb = [2.85, 3.05, 3.35];
        let hot_white = [3.90, 3.85, 3.65];

        // Crisp metallic impact flash pushed slightly off the shield face.
        let flash_vel = [(n[0] * 14.0) as f32, (n[1] * 14.0) as f32, (n[2] * 14.0) as f32];
        self.push_spark(SparkEffect {
            position: hit_pos, velocity: flash_vel, half_size: 7.5, color: hot_white,
            shape: SHAPE_BEACON_FLARE, age: 0.0, duration: 0.11,
        });
        // Tight directional steel/white spark fan deflecting away from the shield surface.
        self.emit_spark_cone_spec(
            hit_pos, n, t1, t2,
            SparkConeSpec {
                count: 10, colors: [steel_rgb, hot_white], elev_range: (0.18, 0.82),
                speed_range: (150.0, 320.0), half_size_range: (1.5, 2.6), dur_range: (0.12, 0.24),
            },
        );
        // Glancing metallic ricochet streaks skimming outward away from the shield normal.
        for i in 0..3usize {
            let az = (i as f64 / 3.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.7;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let reach = 42.0 + f64::from(self.next_unit()) * 34.0;
            let lift = 18.0 + f64::from(self.next_unit()) * 20.0;
            let end = [
                (f64::from(hit_pos[0]) + (t1[0] * ca + t2[0] * sa) * reach + n[0] * lift) as f32,
                (f64::from(hit_pos[1]) + (t1[1] * ca + t2[1] * sa) * reach + n[1] * lift) as f32,
                (f64::from(hit_pos[2]) + (t1[2] * ca + t2[2] * sa) * reach + n[2] * lift) as f32,
            ];
            let _ = self.spawn_tracer(hit_pos, end, hot_white);
        }
        true
    }

    /// Spawns a Tesla grenade periodic pulse VFX: bright cyan-white core shock flash, expanding
    /// electric ring, crackling `SHAPE_SHOCK_ARC` tendrils, and radial shock sparks
    /// (**UNVERIFIED** clean-room host approximation).
    ///
    /// Rejects non-finite `center` or non-finite / non-positive `radius_uu` (`false`).
    pub fn spawn_tesla_arc_pulse_fx(&mut self, center: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(center) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let r = radius_uu.clamp(24.0, 900.0);
        let shock_rgb = VfxElement::Shock.element_color_rgb();
        let arc_hot = [0.78, 2.95, 4.0];

        // Core shock flash.
        self.push_spark(SparkEffect {
            position: center, velocity: [0.0, 0.0, 6.0], half_size: (r * 0.18).clamp(12.0, 48.0),
            color: arc_hot, shape: SHAPE_BEACON_FLARE, age: 0.0, duration: 0.16,
        });
        // Expanding cyan-blue electric pulse ring.
        self.push_burst_ring_shaped(
            center, (r * 0.85).clamp(28.0, 480.0), shock_rgb, 0.26, false,
            SHAPE_SHIELD_RING, Some([0.0, 0.0, 1.0]),
        );
        // Crackling radial electric arc streaks.
        let arc_reach = f64::from((r * 0.72).clamp(26.0, 320.0));
        for i in 0..6usize {
            let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.55;
            let elev = (f64::from(self.next_unit()) - 0.35) * 0.95;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let (se, ce) = (sin_f64(elev), cos_f64(elev));
            let reach = arc_reach * (0.65 + f64::from(self.next_unit()) * 0.45);
            let end = [
                (f64::from(center[0]) + ca * ce * reach) as f32,
                (f64::from(center[1]) + sa * ce * reach) as f32,
                (f64::from(center[2]) + se * reach) as f32,
            ];
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let color = if i % 2 == 0 { shock_rgb } else { arc_hot };
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc, start: center, end,
                orbit_radius: 0.0, orbit_angle: 0.0, orbit_speed: 0.0, orbit_tilt: 0.0,
                half_width: 2.6, color, shape: SHAPE_SHOCK_ARC, phase_seed, age: 0.0, duration: 0.22,
            });
        }
        // Electric discharge motes.
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);
        self.emit_spark_cone_spec(
            center, up, t1, t2,
            SparkConeSpec {
                count: 8, colors: [shock_rgb, arc_hot], elev_range: (-0.25, 0.85),
                speed_range: (90.0, 230.0), half_size_range: (1.6, 2.8), dur_range: (0.14, 0.26),
            },
        );
        true
    }

    /// Spawns a MIRV grenade mid-air cluster-split burst VFX: bright separation flash, compact
    /// expanding cluster ring, and radial outward ember streaks matching the clamped child count
    /// (`1..=16`; **UNVERIFIED** clean-room host approximation).
    ///
    /// Rejects non-finite `apex_pos` or `child_count == 0` (`false`).
    pub fn spawn_mirv_split_burst_fx(&mut self, apex_pos: [f32; 3], child_count: usize) -> bool {
        if !is_finite_3(apex_pos) || child_count == 0 {
            return false;
        }
        let count = child_count.min(16);
        let flash_rgb = [3.85, 2.45, 0.55];
        let ember_rgb = VfxElement::Explosive.element_color_rgb();

        let _ = self.spawn_muzzle_flash(apex_pos, 24.0 + (count as f32) * 1.5);
        self.push_burst_ring(apex_pos, 68.0 + (count as f32) * 8.0, flash_rgb, 0.22, false);
        for i in 0..count {
            let az = (i as f64 / count as f64) * std::f64::consts::TAU
                + f64::from(self.next_unit()) * 0.22;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let streak_len = 52.0 + f64::from(self.next_unit()) * 28.0;
            let rise = 16.0 + f64::from(self.next_unit()) * 18.0;
            let end = [
                (f64::from(apex_pos[0]) + ca * streak_len) as f32,
                (f64::from(apex_pos[1]) + sa * streak_len) as f32,
                (f64::from(apex_pos[2]) + rise) as f32,
            ];
            let _ = self.spawn_tracer(apex_pos, end, ember_rgb);

            let speed = 135.0 + f64::from(self.next_unit()) * 85.0;
            let vz = (65.0 + f64::from(self.next_unit()) * 55.0) as f32;
            let half_size = 2.8 + self.next_unit() * 1.6;
            let duration = 0.20 + self.next_unit() * 0.14;
            let color = if i % 2 == 0 { flash_rgb } else { ember_rgb };
            self.push_spark(SparkEffect {
                position: apex_pos, velocity: [(ca * speed) as f32, (sa * speed) as f32, vz],
                half_size, color, shape: SHAPE_SPARK, age: 0.0, duration,
            });
        }
        true
    }

    /// Spawns a Bouncing Betty spinning 360-degree horizontal pulse VFX: ground-aligned elemental
    /// sweep ring plus rotating radial flash streaks around `yaw_rad` (**UNVERIFIED** clean-room
    /// host approximation).
    ///
    /// Rejects non-finite `center` or non-finite `yaw_rad` (`false`).
    pub fn spawn_bouncing_betty_pulse_fx(
        &mut self,
        center: [f32; 3],
        yaw_rad: f32,
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(center) || !yaw_rad.is_finite() {
            return false;
        }
        let rgb = element.element_color_rgb();
        let hot_rgb = element.muzzle_color_rgb();
        let base_yaw = f64::from(yaw_rad);

        // Horizontal 360-degree ground-sweep ring.
        self.push_burst_ring_shaped(
            center, 150.0, rgb, 0.28, false, SHAPE_NOVA_RING, Some([0.0, 0.0, 1.0]),
        );

        let sweep_shape = match element {
            VfxElement::Fire | VfxElement::Explosive => SHAPE_FLAME_WISP,
            _ => SHAPE_SPARK,
        };
        let spoke_count = 6usize;
        for i in 0..spoke_count {
            let az = base_yaw + (i as f64 / spoke_count as f64) * std::f64::consts::TAU;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let streak_len = 86.0 + f64::from(self.next_unit()) * 28.0;
            let end = [
                (f64::from(center[0]) + ca * streak_len) as f32,
                (f64::from(center[1]) + sa * streak_len) as f32,
                center[2] + 6.0,
            ];
            let _ = self.spawn_tracer(center, end, hot_rgb);

            let speed = 165.0 + f64::from(self.next_unit()) * 75.0;
            let vz = (18.0 + f64::from(self.next_unit()) * 24.0) as f32;
            let half_size = 4.5 + self.next_unit() * 2.2;
            let duration = 0.22 + self.next_unit() * 0.12;
            let color = if i % 2 == 0 { rgb } else { hot_rgb };
            self.push_spark(SparkEffect {
                position: center, velocity: [(ca * speed) as f32, (sa * speed) as f32, vz],
                half_size, color, shape: sweep_shape, age: 0.0, duration,
            });

            if element == VfxElement::Shock {
                let phase_seed = self.next_unit() * std::f32::consts::TAU;
                self.push_tendril(TendrilArcEffect {
                    mode: TendrilMode::StaticArc, start: center, end,
                    orbit_radius: 0.0, orbit_angle: 0.0, orbit_speed: 0.0, orbit_tilt: 0.0,
                    half_width: 2.1, color: rgb, shape: SHAPE_SHOCK_ARC, phase_seed, age: 0.0, duration: 0.20,
                });
            }
        }
        true
    }

    fn push_tendril(&mut self, tendril: TendrilArcEffect) {
        if !is_finite_3(tendril.start)
            || !is_finite_3(tendril.end)
            || !is_non_negative_3(tendril.color)
            || !tendril.half_width.is_finite()
            || tendril.half_width <= 0.0
            || !tendril.shape.is_finite()
            || !tendril.duration.is_finite()
            || tendril.duration <= 0.0
        {
            return;
        }
        if self.tendrils.len() >= MAX_TENDRILS {
            self.tendrils.remove(0);
        }
        self.tendrils.push(tendril);
    }

    /// Spawns Phaselock cast shockwave ring, orbiting swirling magenta-cyan energy tendrils, and cast sparks
    /// around a newly Phaselocked target (**UNVERIFIED** host approximation).
    pub fn spawn_phaselock_cast_fx(&mut self, center_world: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let radius = radius_uu.clamp(18.0, 600.0);
        self.push_burst_ring(center_world, radius * 1.45, PHASELOCK_TENDRIL_MAGENTA_RGB, 0.36, false);

        for i in 0..6usize {
            let angle = (i as f32 / 6.0) * std::f32::consts::TAU + self.next_unit() * 0.35;
            let color = if i % 2 == 0 {
                PHASELOCK_TENDRIL_MAGENTA_RGB
            } else {
                PHASELOCK_TENDRIL_CYAN_RGB
            };
            let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let orbit_speed = dir * (4.2 + self.next_unit() * 2.2);
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::Orbiting,
                start: center_world,
                end: center_world,
                orbit_radius: radius * (0.92 + 0.16 * (i as f32 % 3.0)),
                orbit_angle: angle,
                orbit_speed,
                orbit_tilt: 0.38 + (i as f32) * 0.24,
                half_width: (radius * 0.085).clamp(2.2, 11.0),
                color,
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.65,
            });
        }

        let _ = self.spawn_impact_colored(center_world, [0.0, 0.0, 1.0], PHASELOCK_TENDRIL_CYAN_RGB);
        true
    }

    /// Spawns Maya's first-person Phaselock hand cast flash (`CastFlash` stage at live-confirmed
    /// `0.25-0.49 s`: saturated blue palm orb + white/blue hand energy swirls;
    /// `docs/verification/REALGAME_GROUND_TRUTH.md`, shader/palette tuning **UNVERIFIED**).
    pub fn spawn_phaselock_hand_cast_flash(
        &mut self,
        hand_world: [f32; 3],
        forward_dir: [f32; 3],
    ) -> bool {
        if !is_finite_3(hand_world) || !is_finite_3(forward_dir) {
            return false;
        }
        let fwd = normalize_or_default(forward_dir, [1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(fwd);
        let palm_blue = [0.38, 1.88, 3.85];
        let swirl_white_blue = [1.45, 2.35, 3.85];

        // 1. Saturated blue palm orb glow (`~0.35 s` lifetime spanning `0.25-0.60 s`).
        self.push_spark(SparkEffect {
            position: hand_world,
            velocity: [(fwd[0] * 12.0) as f32, (fwd[1] * 12.0) as f32, (fwd[2] * 12.0) as f32],
            half_size: 11.5,
            color: palm_blue,
            shape: SHAPE_BEACON_FLARE,
            age: 0.0,
            duration: 0.36,
        });

        // 2. Four swirling white-blue hand cast energy ribbons (`0.25 s`).
        for i in 0..4usize {
            let az = (i as f64 / 4.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.35;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let spread = 14.0 + f64::from(self.next_unit()) * 10.0;
            let reach = 18.0 + f64::from(self.next_unit()) * 16.0;
            let end = [
                (f64::from(hand_world[0]) + fwd[0] * reach + (t1[0] * ca + t2[0] * sa) * spread) as f32,
                (f64::from(hand_world[1]) + fwd[1] * reach + (t1[1] * ca + t2[1] * sa) * spread) as f32,
                (f64::from(hand_world[2]) + fwd[2] * reach + (t1[2] * ca + t2[2] * sa) * spread) as f32,
            ];
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc,
                start: hand_world,
                end,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: 2.8,
                color: if i % 2 == 0 { swirl_white_blue } else { palm_blue },
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: PHASELOCK_INTRO_LIFETIME_SEC,
            });
        }

        self.emit_spark_cone_spec(
            hand_world,
            fwd,
            t1,
            t2,
            SparkConeSpec {
                count: 4,
                colors: [palm_blue, swirl_white_blue],
                elev_range: (0.25, 0.85),
                speed_range: (45.0, 110.0),
                half_size_range: (1.6, 2.8),
                dur_range: (0.18, 0.28),
            },
        );
        true
    }

    /// Spawns Maya's Phaselock target lock-on burst (`LiftOrb` stage at live-confirmed `0.70-1.00 s`:
    /// large blue-white target burst + vertical energy streaks + orbiting lock wisps;
    /// `docs/verification/REALGAME_GROUND_TRUTH.md` & cooked `Part_SirenASEnemyOrbBegin` `0.30 s`;
    /// visual parameters **UNVERIFIED**).
    pub fn spawn_phaselock_target_burst(&mut self, center_world: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let radius = radius_uu.clamp(20.0, 500.0);
        let burst_blue_white = [1.35, 2.65, 3.95];

        // 1. Expanding blue-white target activation shockwave (`0.30 s` matching Part_SirenASEnemyOrbBegin).
        self.push_burst_ring(center_world, radius * 1.55, burst_blue_white, 0.30, false);

        // 2. Four vertical blue-white energy streaks framing the lifted enemy.
        for i in 0..4usize {
            let az = (i as f64 / 4.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.25;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let offset_r = f64::from(radius) * (0.45 + 0.25 * f64::from(self.next_unit()));
            let half_h = f64::from(radius) * 1.45;
            let x = (f64::from(center_world[0]) + ca * offset_r) as f32;
            let y = (f64::from(center_world[1]) + sa * offset_r) as f32;
            let start = [x, y, (f64::from(center_world[2]) - half_h * 0.65) as f32];
            let end = [x, y, (f64::from(center_world[2]) + half_h) as f32];
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc,
                start,
                end,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: (radius * 0.07).clamp(2.4, 9.0),
                color: if i % 2 == 0 {
                    burst_blue_white
                } else {
                    PHASELOCK_TENDRIL_CYAN_RGB
                },
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.34,
            });
        }

        // 3. Orbiting violet-cyan hold wisps seeded immediately into the lift transition.
        let _ = self.spawn_phaselock_cast_fx(center_world, radius);
        true
    }

    /// Spawns Maya's Phaselock outro & release burst (`ReleaseBurst` stage at live-confirmed `4.60-5.70 s`:
    /// bright cyan-white shrinking ring at `4.7-5.2 s` followed by faint wider violet halo at `5.3-5.5 s`;
    /// `docs/verification/REALGAME_GROUND_TRUTH.md` & cooked `Part_SirenASEnemyOrbEnd`; tuning **UNVERIFIED**).
    pub fn spawn_phaselock_release_burst(&mut self, center_world: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let radius = radius_uu.clamp(20.0, 500.0);
        // 1. Bright cyan-white shrinking ring (`inward = true`, `0.65 s`).
        let cyan_dur = 0.65;
        let halo_dur = 0.95;
        self.push_burst_ring_shaped(
            center_world,
            radius * 1.25,
            PHASELOCK_RELEASE_CYAN_RGB,
            cyan_dur,
            true,
            SHAPE_PHASELOCK_RELEASE_RING,
            None,
        );
        // 2. Faint wider violet outer halo (`inward = false`, `0.95 s`).
        self.push_burst_ring_shaped(
            center_world,
            radius * 1.65,
            PHASELOCK_RELEASE_HALO_VIOLET_RGB,
            halo_dur,
            false,
            SHAPE_PHASELOCK_RELEASE_RING,
            None,
        );
        // 3. Dispersing violet-cyan release sparks.
        let n = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(n);
        self.emit_spark_cone_spec(
            center_world,
            n,
            t1,
            t2,
            SparkConeSpec {
                count: 8,
                colors: [PHASELOCK_RELEASE_CYAN_RGB, PHASELOCK_RELEASE_HALO_VIOLET_RGB],
                elev_range: (-0.35, 0.85),
                speed_range: (65.0, 175.0),
                half_size_range: (2.0, 3.6),
                dur_range: (0.28, 0.48),
            },
        );
        true
    }

    /// Spawns Maya's **Thoughtlock** magenta/violet psychic mind-control shift rings, orbiting
    /// psychic tendrils, and violet sparks (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `center_world` or non-finite / non-positive `radius_uu` (`false`).
    pub fn spawn_thoughtlock_shift_fx(&mut self, center_world: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let r = radius_uu.clamp(24.0, 600.0);
        let magenta_shift = [2.95, 0.34, 2.75];
        let deep_violet = [1.65, 0.22, 3.10];
        self.push_burst_ring(center_world, r * 1.25, magenta_shift, 0.38, false);
        self.push_burst_ring(center_world, r * 0.82, deep_violet, 0.28, true);
        for i in 0..4usize {
            let angle = (i as f32 / 4.0) * std::f32::consts::TAU + self.next_unit() * 0.3;
            let dir = if i % 2 == 0 { 1.0 } else { -1.0 };
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let orbit_speed = dir * (3.6 + self.next_unit() * 1.5);
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::Orbiting,
                start: center_world,
                end: center_world,
                orbit_radius: r * (0.85 + 0.12 * (i as f32 % 2.0)),
                orbit_angle: angle,
                orbit_speed,
                orbit_tilt: 0.28 + (i as f32) * 0.22,
                half_width: (r * 0.075).clamp(2.2, 9.5),
                color: if i % 2 == 0 { magenta_shift } else { deep_violet },
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.58,
            });
        }
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);
        self.emit_spark_cone_spec(
            center_world,
            up,
            t1,
            t2,
            SparkConeSpec {
                count: 8,
                colors: [magenta_shift, deep_violet],
                elev_range: (0.20, 0.92),
                speed_range: (55.0, 150.0),
                half_size_range: (2.0, 4.0),
                dur_range: (0.26, 0.52),
            },
        );
        true
    }

    /// Spawns Maya's **Sub-Sequence** seeking violet-cobalt orb flying from a killed Phaselock target to
    /// `next_target_world` (informed by cooked `Part_Subsequence` in `GD_Siren_Streaming_SF.upk`,
    /// **UNVERIFIED** host approximation).
    pub fn spawn_sub_sequence_seek(
        &mut self,
        origin_world: [f32; 3],
        next_target_world: [f32; 3],
    ) -> bool {
        if !is_finite_3(origin_world) || !is_finite_3(next_target_world) {
            return false;
        }
        let dir = [
            f64::from(next_target_world[0] - origin_world[0]),
            f64::from(next_target_world[1] - origin_world[1]),
            f64::from(next_target_world[2] - origin_world[2]),
        ];
        let fwd = normalize_f64(dir).unwrap_or([1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(fwd);
        let mid = [
            (f64::from(origin_world[0]) + f64::from(next_target_world[0])) * 0.5,
            (f64::from(origin_world[1]) + f64::from(next_target_world[1])) * 0.5,
            (f64::from(origin_world[2]) + f64::from(next_target_world[2])) * 0.5,
        ];
        let control = [
            (mid[0] + t1[0] * 38.0 + t2[0] * 24.0) as f32,
            (mid[1] + t1[1] * 38.0 + t2[1] * 24.0) as f32,
            (mid[2] + t1[2] * 38.0 + t2[2] * 24.0 + 58.0) as f32,
        ];
        if !is_finite_3(control) {
            return false;
        }
        // Launch cobalt-cyan flash ring at origin.
        self.push_burst_ring(origin_world, 56.0, SUB_SEQUENCE_ORB_RGB, 0.28, false);
        if self.healing_orbs.len() >= MAX_HEALING_ORBS {
            self.healing_orbs.remove(0);
        }
        let phase_seed = self.next_unit() * std::f32::consts::TAU;
        self.healing_orbs.push(SweetReleaseOrbEffect {
            origin: origin_world,
            control,
            target: next_target_world,
            position: origin_world,
            prev_position: origin_world,
            half_size: 13.5,
            color: SUB_SEQUENCE_ORB_RGB,
            phase_seed,
            age: 0.0,
            duration: 0.62,
        });
        // Two cobalt swirl ribbons leaping toward the next target.
        for i in 0..2usize {
            let phase = self.next_unit() * std::f32::consts::TAU;
            let reach = 64.0 + f64::from(self.next_unit()) * 32.0;
            let sign = if i == 0 { 1.0 } else { -1.0 };
            let end = [
                (f64::from(origin_world[0]) + fwd[0] * reach + t1[0] * sign * 22.0) as f32,
                (f64::from(origin_world[1]) + fwd[1] * reach + t1[1] * sign * 22.0) as f32,
                (f64::from(origin_world[2]) + fwd[2] * reach + t1[2] * sign * 22.0 + 18.0) as f32,
            ];
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc,
                start: origin_world,
                end,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: 4.2,
                color: if i == 0 {
                    SUB_SEQUENCE_ORB_RGB
                } else {
                    PHASELOCK_TENDRIL_CYAN_RGB
                },
                shape: SHAPE_TENDRIL_ARC,
                phase_seed: phase,
                age: 0.0,
                duration: 0.38,
            });
        }
        true
    }

    /// Spawns a distinct element-typed combat impact effect at `pos` oriented around `normal`:
    /// - [`VfxElement::Slag`]: faceted purple-violet crystalline shards (`SHAPE_SLAG_CRYSTAL`) +
    ///   deep purple plumes (informed by cooked `Part_WEP_SlagExplosionSmall`, **UNVERIFIED**);
    /// - [`VfxElement::Shock`]: high-frequency jagged cyan-blue arcs (`SHAPE_SHOCK_ARC`) + crisp
    ///   electric flash sparks (`0.10-0.16 s`, informed by `Part_WEP_ShockExplosionSmall`, **UNVERIFIED**);
    /// - [`VfxElement::Fire`]: rising incendiary flames (`SHAPE_FLAME_WISP`), embers, and warm soot;
    /// - [`VfxElement::Corrosive`]: dripping acid droplets (`SHAPE_DRIP`) + toxic green fumes;
    /// - [`VfxElement::Explosive`]: expanding concussive shockwave ring (`SHAPE_NOVA_RING`) + hot
    ///   blast flash + billowing charred smoke;
    /// - [`VfxElement::Kinetic`]: golden sparks + crisp dust puffs.
    pub fn spawn_elemental_impact(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(normal) {
            return false;
        }
        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let n_f32 = [n[0] as f32, n[1] as f32, n[2] as f32];
        let elem_rgb = element.element_color_rgb();

        match element {
            VfxElement::Slag => {
                // Purple-violet crystalline shards + deep purple plumes + violet splash ring.
                self.push_burst_ring_shaped(pos, 32.0, elem_rgb, 0.28, false, SHAPE_NOVA_RING, Some(n_f32));
                for i in 0..6usize {
                    let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.4;
                    let elev = 0.20 + f64::from(self.next_unit()) * 0.65;
                    let speed = 70.0 + f64::from(self.next_unit()) * 115.0;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let rad = sqrt_f64((1.0 - elev * elev).max(0.0));
                    let d = [
                        n[0] * elev + (t1[0] * ca + t2[0] * sa) * rad,
                        n[1] * elev + (t1[1] * ca + t2[1] * sa) * rad,
                        n[2] * elev + (t1[2] * ca + t2[2] * sa) * rad,
                    ];
                    let dur = 0.28 + self.next_unit() * 0.16;
                    let half_size = 3.0 + self.next_unit() * 1.8;
                    self.push_spark(SparkEffect {
                        position: pos,
                        velocity: [(d[0] * speed) as f32, (d[1] * speed) as f32, (d[2] * speed) as f32],
                        half_size,
                        color: elem_rgb,
                        shape: SHAPE_SLAG_CRYSTAL,
                        age: 0.0,
                        duration: dur,
                    });
                }
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 4,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.46, 0.06, 0.72], [0.28, 0.03, 0.48]],
                        elev_range: (0.30, 0.85),
                        speed_range: (30.0, 82.0),
                        gravity_z: -60.0,
                        drag: 2.6,
                        start_sz_range: (4.5, 6.5),
                        end_sz_range: (14.5, 20.0),
                        base_alpha: 0.64,
                        spin_range: 3.0,
                        dur_range: (0.38, 0.56),
                    },
                );
            }
            VfxElement::Shock => {
                // Jagged electric arcs + short brilliant electric cyan sparks + tight shock ring.
                self.push_burst_ring_shaped(pos, 26.0, elem_rgb, 0.18, false, SHAPE_NOVA_RING, Some(n_f32));
                for i in 0..4usize {
                    let az = (i as f64 / 4.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.45;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let reach = 20.0 + f64::from(self.next_unit()) * 22.0;
                    let lift = 8.0 + f64::from(self.next_unit()) * 14.0;
                    let end = [
                        (f64::from(pos[0]) + n[0] * lift + (t1[0] * ca + t2[0] * sa) * reach) as f32,
                        (f64::from(pos[1]) + n[1] * lift + (t1[1] * ca + t2[1] * sa) * reach) as f32,
                        (f64::from(pos[2]) + n[2] * lift + (t1[2] * ca + t2[2] * sa) * reach) as f32,
                    ];
                    let phase_seed = self.next_unit() * std::f32::consts::TAU;
                    self.push_tendril(TendrilArcEffect {
                        mode: TendrilMode::StaticArc,
                        start: pos,
                        end,
                        orbit_radius: 0.0,
                        orbit_angle: 0.0,
                        orbit_speed: 0.0,
                        orbit_tilt: 0.0,
                        half_width: 2.6,
                        color: elem_rgb,
                        shape: SHAPE_SHOCK_ARC,
                        phase_seed,
                        age: 0.0,
                        duration: 0.16,
                    });
                }
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 8,
                        colors: [elem_rgb, [0.85, 2.95, 4.00]],
                        elev_range: (0.15, 0.85),
                        speed_range: (120.0, 260.0),
                        half_size_range: (1.7, 3.0),
                        dur_range: (0.10, 0.18),
                    },
                );
            }
            VfxElement::Fire => {
                // Rising incendiary flame wisps + glowing embers + warm soot smoke.
                for i in 0..4usize {
                    let az = (i as f64 / 4.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.5;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let vel = [
                        (n[0] * 35.0 + (t1[0] * ca + t2[0] * sa) * 28.0) as f32,
                        (n[1] * 35.0 + (t1[1] * ca + t2[1] * sa) * 28.0) as f32,
                        (n[2] * 35.0 + 75.0 + f64::from(self.next_unit()) * 45.0) as f32,
                    ];
                    let half_size = 4.2 + self.next_unit() * 2.2;
                    let dur = 0.24 + self.next_unit() * 0.14;
                    self.push_spark(SparkEffect {
                        position: pos,
                        velocity: vel,
                        half_size,
                        color: elem_rgb,
                        shape: SHAPE_FLAME_WISP,
                        age: 0.0,
                        duration: dur,
                    });
                }
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 8,
                        colors: [elem_rgb, [3.85, 2.20, 0.45]],
                        elev_range: (0.25, 0.88),
                        speed_range: (80.0, 195.0),
                        half_size_range: (1.6, 2.8),
                        dur_range: (0.20, 0.34),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 3,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.22, 0.18, 0.16], [0.30, 0.24, 0.20]],
                        elev_range: (0.35, 0.90),
                        speed_range: (28.0, 72.0),
                        gravity_z: 42.0,
                        drag: 2.4,
                        start_sz_range: (4.5, 6.2),
                        end_sz_range: (14.0, 19.0),
                        base_alpha: 0.52,
                        spin_range: 2.6,
                        dur_range: (0.38, 0.58),
                    },
                );
            }
            VfxElement::Corrosive => {
                // Dripping acid droplets + lingering toxic mist + fizzle sparks.
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 6,
                        shape: SHAPE_DRIP,
                        colors: [[0.62, 2.20, 0.18], [0.44, 1.65, 0.14]],
                        elev_range: (0.20, 0.82),
                        speed_range: (75.0, 185.0),
                        gravity_z: -540.0,
                        drag: 0.55,
                        start_sz_range: (2.4, 4.0),
                        end_sz_range: (2.2, 3.6),
                        base_alpha: 0.92,
                        spin_range: 4.0,
                        dur_range: (0.30, 0.48),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 4,
                        shape: SHAPE_ACID_CLOUD,
                        colors: [[0.55, 1.85, 0.18], [0.38, 1.35, 0.14]],
                        elev_range: (0.30, 0.85),
                        speed_range: (25.0, 68.0),
                        gravity_z: 22.0,
                        drag: 2.8,
                        start_sz_range: (5.0, 7.2),
                        end_sz_range: (14.5, 20.0),
                        base_alpha: 0.56,
                        spin_range: 2.4,
                        dur_range: (0.42, 0.64),
                    },
                );
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 4,
                        colors: [elem_rgb, [1.40, 3.45, 0.42]],
                        elev_range: (0.25, 0.85),
                        speed_range: (65.0, 150.0),
                        half_size_range: (1.5, 2.6),
                        dur_range: (0.16, 0.26),
                    },
                );
            }
            VfxElement::Explosive => {
                // Concussive shockwave ring + hot amber blast sparks + charred explosion smoke.
                self.push_burst_ring_shaped(pos, 58.0, elem_rgb, 0.30, false, SHAPE_NOVA_RING, None);
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 10,
                        colors: [elem_rgb, [3.95, 2.85, 0.72]],
                        elev_range: (0.15, 0.90),
                        speed_range: (125.0, 295.0),
                        half_size_range: (2.2, 4.0),
                        dur_range: (0.18, 0.30),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 5,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.26, 0.22, 0.18], [0.18, 0.16, 0.15]],
                        elev_range: (0.25, 0.90),
                        speed_range: (45.0, 120.0),
                        gravity_z: 48.0,
                        drag: 2.6,
                        start_sz_range: (6.5, 9.5),
                        end_sz_range: (22.0, 30.0),
                        base_alpha: 0.68,
                        spin_range: 3.2,
                        dur_range: (0.45, 0.72),
                    },
                );
            }
            VfxElement::Kinetic => {
                self.emit_spark_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 6,
                        colors: [elem_rgb, [3.45, 2.55, 1.15]],
                        elev_range: (0.20, 0.80),
                        speed_range: (90.0, 220.0),
                        half_size_range: (1.5, 2.8),
                        dur_range: (0.15, 0.24),
                    },
                );
                self.emit_alpha_cone_spec(
                    pos,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 3,
                        shape: SHAPE_SMOKE_WISP,
                        colors: [[0.46, 0.44, 0.40], [0.36, 0.34, 0.32]],
                        elev_range: (0.35, 0.85),
                        speed_range: (25.0, 68.0),
                        gravity_z: -60.0,
                        drag: 2.8,
                        start_sz_range: (3.5, 5.2),
                        end_sz_range: (11.0, 15.0),
                        base_alpha: 0.48,
                        spin_range: 2.4,
                        dur_range: (0.28, 0.42),
                    },
                );
            }
        }
        true
    }

    /// Spawns a sustained element-distinct DoT / status visual aura around an afflicted target
    /// (Slag purple-crystalline coat, Shock surface arcs, Incendiary rising flames/embers, Corrosive
    /// acid drips & fumes, Explosive concussive embers; **UNVERIFIED** host approximation).
    pub fn spawn_elemental_dot_aura(
        &mut self,
        target_center_world: [f32; 3],
        target_radius_uu: f32,
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(target_center_world)
            || !target_radius_uu.is_finite()
            || target_radius_uu <= 0.0
        {
            return false;
        }
        let rad = target_radius_uu.clamp(12.0, 240.0);
        let elem_rgb = element.element_color_rgb();

        // Always feed the bounded status particle channel with element-specific shapes.
        let _ = self.spawn_status_tick_fx(target_center_world, element);

        match element {
            VfxElement::Slag => {
                // Crystalline purple-violet coat shards orbiting close to the target body.
                for i in 0..4usize {
                    let az = (i as f64 / 4.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.6;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let r = f64::from(rad) * (0.65 + 0.35 * f64::from(self.next_unit()));
                    let z = (-0.5 + f64::from(self.next_unit())) * f64::from(rad);
                    let p = [
                        (f64::from(target_center_world[0]) + ca * r) as f32,
                        (f64::from(target_center_world[1]) + sa * r) as f32,
                        (f64::from(target_center_world[2]) + z) as f32,
                    ];
                    let phase_seed = self.next_unit() * std::f32::consts::TAU;
                    let vz = 12.0 + self.next_unit() * 14.0;
                    let half_size = 4.0 + self.next_unit() * 2.0;
                    if self.status_particles.len() >= MAX_STATUS_PARTICLES {
                        self.status_particles.remove(0);
                    }
                    self.status_particles.push(StatusParticleEffect {
                        position: p,
                        velocity: [(-sa * 16.0) as f32, (ca * 16.0) as f32, vz],
                        accel_z: 10.0,
                        half_size,
                        color: elem_rgb,
                        shape: SHAPE_SLAG_CRYSTAL,
                        phase_seed,
                        age: 0.0,
                        duration: 0.56,
                    });
                }
            }
            VfxElement::Shock => {
                // Three jagged electric cyan arcs crawling across the target silhouette.
                for i in 0..3usize {
                    let a0 = (i as f64 / 3.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.5;
                    let a1 = a0 + 1.1 + f64::from(self.next_unit()) * 0.5;
                    let r = f64::from(rad) * 0.92;
                    let (s0, c0) = (sin_f64(a0), cos_f64(a0));
                    let (s1, c1) = (sin_f64(a1), cos_f64(a1));
                    let z0 = (-0.45 + f64::from(self.next_unit()) * 0.9) * f64::from(rad);
                    let z1 = (-0.45 + f64::from(self.next_unit()) * 0.9) * f64::from(rad);
                    let start = [
                        (f64::from(target_center_world[0]) + c0 * r) as f32,
                        (f64::from(target_center_world[1]) + s0 * r) as f32,
                        (f64::from(target_center_world[2]) + z0) as f32,
                    ];
                    let end = [
                        (f64::from(target_center_world[0]) + c1 * r) as f32,
                        (f64::from(target_center_world[1]) + s1 * r) as f32,
                        (f64::from(target_center_world[2]) + z1) as f32,
                    ];
                    let phase_seed = self.next_unit() * std::f32::consts::TAU;
                    self.push_tendril(TendrilArcEffect {
                        mode: TendrilMode::StaticArc,
                        start,
                        end,
                        orbit_radius: 0.0,
                        orbit_angle: 0.0,
                        orbit_speed: 0.0,
                        orbit_tilt: 0.0,
                        half_width: (rad * 0.065).clamp(2.2, 6.5),
                        color: elem_rgb,
                        shape: SHAPE_SHOCK_ARC,
                        phase_seed,
                        age: 0.0,
                        duration: 0.24,
                    });
                }
            }
            VfxElement::Fire => {
                // Rising incandescent flame wisps + glowing embers.
                let n = [0.0, 0.0, 1.0];
                let (t1, t2) = orthonormal_basis(n);
                self.emit_spark_cone_spec(
                    target_center_world,
                    n,
                    t1,
                    t2,
                    SparkConeSpec {
                        count: 4,
                        colors: [elem_rgb, [3.85, 2.25, 0.45]],
                        elev_range: (0.45, 0.95),
                        speed_range: (50.0, 115.0),
                        half_size_range: (1.8, 3.0),
                        dur_range: (0.28, 0.42),
                    },
                );
            }
            VfxElement::Corrosive => {
                // Heavy corrosive acid drips + toxic lime-green fume puffs.
                let n = [0.0, 0.0, 1.0];
                let (t1, t2) = orthonormal_basis(n);
                self.emit_alpha_cone_spec(
                    target_center_world,
                    n,
                    t1,
                    t2,
                    AlphaConeSpec {
                        count: 3,
                        shape: SHAPE_ACID_CLOUD,
                        colors: [[0.52, 1.80, 0.16], [0.38, 1.40, 0.14]],
                        elev_range: (0.15, 0.75),
                        speed_range: (18.0, 48.0),
                        gravity_z: 16.0,
                        drag: 2.4,
                        start_sz_range: (5.5, 8.0),
                        end_sz_range: (14.0, 20.0),
                        base_alpha: 0.50,
                        spin_range: 2.0,
                        dur_range: (0.42, 0.62),
                    },
                );
            }
            VfxElement::Explosive | VfxElement::Kinetic => {
                self.push_burst_ring(target_center_world, rad * 1.15, elem_rgb, 0.22, false);
            }
        }
        true
    }

    /// Spawns a shield-hit hexagonal ripple, cyan optical lens flare, and crackling shield arcs
    /// (informed by cooked `Part_Impact_Shield_Impact` in `Startup.upk`: cyan flares + `0.15-0.20 s`
    /// lens flash + digi-pane sparks; visual tuning **UNVERIFIED**).
    pub fn spawn_shield_hit_ripple(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(normal) {
            return false;
        }
        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let n_f32 = [n[0] as f32, n[1] as f32, n[2] as f32];
        let shield_cyan = [0.32, 2.35, 3.75];
        let ring_rgb = if element == VfxElement::Kinetic {
            shield_cyan
        } else {
            blend_rgb(shield_cyan, element.element_color_rgb(), 0.30)
        };

        // 1. Surface-aligned hexagonal shield ripple (`0.24 s`).
        self.push_burst_ring_shaped(pos, 30.0, ring_rgb, 0.24, false, SHAPE_SHIELD_RING, Some(n_f32));
        // 2. Brief optical cyan lens flash (`0.16 s`, matching cooked `0.15-0.20 s` flare).
        self.push_spark(SparkEffect {
            position: pos,
            velocity: [(n[0] * 10.0) as f32, (n[1] * 10.0) as f32, (n[2] * 10.0) as f32],
            half_size: 9.5,
            color: [0.40, 3.25, 3.85],
            shape: SHAPE_BEACON_FLARE,
            age: 0.0,
            duration: 0.16,
        });
        // 3. Two crackling surface-tangent shield arcs.
        for i in 0..2usize {
            let az = (i as f64) * std::f64::consts::PI + f64::from(self.next_unit()) * 0.9;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let reach = 18.0 + f64::from(self.next_unit()) * 14.0;
            let end = [
                (f64::from(pos[0]) + (t1[0] * ca + t2[0] * sa) * reach + n[0] * 3.0) as f32,
                (f64::from(pos[1]) + (t1[1] * ca + t2[1] * sa) * reach + n[1] * 3.0) as f32,
                (f64::from(pos[2]) + (t1[2] * ca + t2[2] * sa) * reach + n[2] * 3.0) as f32,
            ];
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc,
                start: pos,
                end,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: 2.2,
                color: ring_rgb,
                shape: SHAPE_SHOCK_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.18,
            });
        }
        // 4. Six crisp cyan digi-pane sparks.
        self.emit_spark_cone_spec(
            pos,
            n,
            t1,
            t2,
            SparkConeSpec {
                count: 6,
                colors: [ring_rgb, [0.75, 2.95, 3.95]],
                elev_range: (0.15, 0.78),
                speed_range: (95.0, 225.0),
                half_size_range: (1.6, 2.8),
                dur_range: (0.14, 0.24),
            },
        );
        true
    }

    /// Spawns a full-body shield-depletion shatter burst (dual expanding hexagonal shield rings +
    /// radial electric discharge arcs + shattering shards; optional `nova_element` tints the outer
    /// Nova wave per `docs/verification/NATIVE_RESET_AI_AND_SHIELD_DEPLETED.md` & cooked
    /// `Part_Explosive_Nova_Shield_Explosion`, visual tuning **UNVERIFIED**).
    pub fn spawn_shield_break_burst(
        &mut self,
        center_world: [f32; 3],
        radius_uu: f32,
        nova_element: Option<VfxElement>,
    ) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let radius = radius_uu.clamp(24.0, 600.0);
        let shield_cyan = [0.35, 2.45, 3.85];
        let outer_rgb = nova_element
            .map(VfxElement::element_color_rgb)
            .unwrap_or([0.65, 2.95, 4.00]);

        // 1. Inner hexagonal shield shatter ring + outer nova discharge ring.
        let inner_dur = 0.30;
        let outer_dur = 0.36;
        self.push_burst_ring_shaped(
            center_world,
            radius * 1.15,
            shield_cyan,
            inner_dur,
            false,
            SHAPE_SHIELD_RING,
            None,
        );
        self.push_burst_ring_shaped(
            center_world,
            radius * 1.65,
            outer_rgb,
            outer_dur,
            false,
            SHAPE_NOVA_RING,
            None,
        );

        // 2. Six radial jagged electric shatter arcs.
        for i in 0..6usize {
            let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.3;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let elev = -0.25 + f64::from(self.next_unit()) * 0.70;
            let horiz = sqrt_f64((1.0 - elev * elev).max(0.0));
            let reach = f64::from(radius) * (0.80 + f64::from(self.next_unit()) * 0.35);
            let end = [
                (f64::from(center_world[0]) + ca * horiz * reach) as f32,
                (f64::from(center_world[1]) + sa * horiz * reach) as f32,
                (f64::from(center_world[2]) + elev * reach) as f32,
            ];
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc,
                start: center_world,
                end,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: (radius * 0.055).clamp(2.4, 8.5),
                color: if i % 2 == 0 { shield_cyan } else { outer_rgb },
                shape: SHAPE_SHOCK_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.28,
            });
        }

        // 3. Twelve shattering shield shards radiating outward.
        let n = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(n);
        self.emit_spark_cone_spec(
            center_world,
            n,
            t1,
            t2,
            SparkConeSpec {
                count: 12,
                colors: [shield_cyan, outer_rgb],
                elev_range: (-0.30, 0.85),
                speed_range: (110.0, 260.0),
                half_size_range: (2.0, 3.6),
                dur_range: (0.22, 0.36),
            },
        );
        true
    }

    /// Spawns a razor-sharp golden-white critical-hit starburst flare (`SHAPE_CRIT_STAR`), crisp gold ring,
    /// and radial critical sparks at `pos` oriented around `normal` (**UNVERIFIED** host approximation).
    pub fn spawn_crit_spark(
        &mut self,
        pos: [f32; 3],
        normal: [f32; 3],
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(pos) || !is_finite_3(normal) {
            return false;
        }
        let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let crit_gold = [3.95, 3.25, 1.10];
        let kinetic_accent = [3.85, 2.35, 0.55];
        let accent = if element == VfxElement::Kinetic {
            kinetic_accent
        } else {
            blend_rgb(crit_gold, element.element_color_rgb(), 0.40)
        };

        // 1. Central 8-point critical starburst flare.
        self.push_spark(SparkEffect {
            position: pos,
            velocity: [(n[0] * 18.0) as f32, (n[1] * 18.0) as f32, (n[2] * 18.0) as f32],
            half_size: 13.0,
            color: crit_gold,
            shape: SHAPE_CRIT_STAR,
            age: 0.0,
            duration: 0.18,
        });
        // 2. Tight crisp golden shock ring.
        self.push_burst_ring(pos, 24.0, crit_gold, 0.16, false);
        // 3. Eight high-velocity critical sparks.
        self.emit_spark_cone_spec(
            pos,
            n,
            t1,
            t2,
            SparkConeSpec {
                count: 8,
                colors: [crit_gold, accent],
                elev_range: (0.18, 0.85),
                speed_range: (130.0, 290.0),
                half_size_range: (1.8, 3.4),
                dur_range: (0.16, 0.28),
            },
        );
        true
    }

    /// Spawns a loot-container open dust & rarity shimmer burst at `pos` (6 rising dust puffs matching
    /// cooked `Part_ChestDust` count in `Sanctuary_P.upk` + upward rarity shimmer sparks & reveal flash;
    /// visual parameters **UNVERIFIED**).
    pub fn spawn_loot_open_fx(&mut self, pos: [f32; 3], rarity_color_rgb: [f32; 3]) -> bool {
        if !is_finite_3(pos) || !is_non_negative_3(rarity_color_rgb) {
            return false;
        }
        let default_shimmer = [2.4, 2.2, 1.8];
        let shimmer_rgb = if rarity_color_rgb[0].max(rarity_color_rgb[1]).max(rarity_color_rgb[2]) > 0.005 {
            [
                (rarity_color_rgb[0] * 2.4).clamp(0.05, 4.0),
                (rarity_color_rgb[1] * 2.4).clamp(0.05, 4.0),
                (rarity_color_rgb[2] * 2.4).clamp(0.05, 4.0),
            ]
        } else {
            default_shimmer
        };
        let n = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(n);

        // 1. Six warm rising chest-opening dust puffs (6-particle burst matching Part_ChestDust).
        self.emit_alpha_cone_spec(
            pos,
            n,
            t1,
            t2,
            AlphaConeSpec {
                count: 6,
                shape: SHAPE_SMOKE_WISP,
                colors: [[0.58, 0.48, 0.36], [0.46, 0.38, 0.28]],
                elev_range: (0.35, 0.90),
                speed_range: (24.0, 68.0),
                gravity_z: 26.0,
                drag: 2.2,
                start_sz_range: (5.5, 8.5),
                end_sz_range: (16.0, 24.0),
                base_alpha: 0.52,
                spin_range: 2.2,
                dur_range: (0.95, 1.45),
            },
        );
        // 2. Soft rarity reveal beacon flare rising out of the chest.
        self.push_spark(SparkEffect {
            position: [pos[0], pos[1], pos[2] + 6.0],
            velocity: [0.0, 0.0, 48.0],
            half_size: 14.0,
            color: shimmer_rgb,
            shape: SHAPE_BEACON_FLARE,
            age: 0.0,
            duration: 0.42,
        });
        // 3. Six upward rarity shimmer sparks.
        self.emit_spark_cone_spec(
            pos,
            n,
            t1,
            t2,
            SparkConeSpec {
                count: 6,
                colors: [shimmer_rgb, [3.20, 3.00, 2.40]],
                elev_range: (0.45, 0.95),
                speed_range: (55.0, 135.0),
                half_size_range: (1.6, 3.0),
                dur_range: (0.34, 0.56),
            },
        );
        true
    }

    /// Spawns Maya's Phaselock miss-fizzle dissipation burst (contracting violet ring + scattered fizzle
    /// tendrils and sparks; **UNVERIFIED** host stand-in for `Part_PhaseLock_Miss_Impact` /
    /// `Part_SirenASHandFizzle`).
    pub fn spawn_phaselock_miss_fizzle(
        &mut self,
        position_world: [f32; 3],
        forward_dir: [f32; 3],
    ) -> bool {
        if !is_finite_3(position_world) || !is_finite_3(forward_dir) {
            return false;
        }
        let fwd = normalize_or_default(forward_dir, [1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(fwd);
        self.push_burst_ring(position_world, 52.0, [1.55, 0.38, 2.45], 0.28, true);

        for i in 0..4usize {
            let az = (i as f64 / 4.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.5;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let spread = 24.0 + f64::from(self.next_unit()) * 22.0;
            let fwd_reach = 14.0 + f64::from(self.next_unit()) * 18.0;
            let end = [
                (f64::from(position_world[0]) + fwd[0] * fwd_reach + (t1[0] * ca + t2[0] * sa) * spread) as f32,
                (f64::from(position_world[1]) + fwd[1] * fwd_reach + (t1[1] * ca + t2[1] * sa) * spread) as f32,
                (f64::from(position_world[2]) + fwd[2] * fwd_reach + (t1[2] * ca + t2[2] * sa) * spread) as f32,
            ];
            let color = if i % 2 == 0 {
                PHASELOCK_TENDRIL_MAGENTA_RGB
            } else {
                PHASELOCK_TENDRIL_CYAN_RGB
            };
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc,
                start: position_world,
                end,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: 3.4,
                color,
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.32,
            });
        }

        let _ = self.spawn_impact_colored(
            position_world,
            [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32],
            PHASELOCK_TENDRIL_MAGENTA_RGB,
        );
        true
    }

    /// Spawns Maya's **Converge** inward purple-cyan singularity pull arcs and imploding vortex ring
    /// (**UNVERIFIED** host approximation). Accepts optional pulled enemy world positions; always adds
    /// perimeter singularity pull streams so the implosion reads cleanly even when `pulled_positions` is empty.
    pub fn spawn_converge_pull(
        &mut self,
        center_world: [f32; 3],
        pull_radius_uu: f32,
        pulled_positions: &[[f32; 3]],
    ) -> bool {
        if !is_finite_3(center_world) || !pull_radius_uu.is_finite() || pull_radius_uu <= 0.0 {
            return false;
        }
        let radius = pull_radius_uu.clamp(40.0, 900.0);
        self.push_burst_ring(center_world, radius, CONVERGE_PULL_RGB, 0.42, true);

        // 1. Dedicated inward singularity pull arcs from each pulled enemy into the Phaselock center.
        for (idx, &src) in pulled_positions
            .iter()
            .filter(|p| is_finite_3(**p))
            .take(12)
            .enumerate()
        {
            let dx = f64::from(center_world[0] - src[0]);
            let dy = f64::from(center_world[1] - src[1]);
            let dz = f64::from(center_world[2] - src[2]);
            if dx * dx + dy * dy + dz * dz <= 4.0 {
                continue;
            }
            let color = if idx % 2 == 0 {
                CONVERGE_PULL_RGB
            } else {
                PHASELOCK_TENDRIL_CYAN_RGB
            };
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::ConvergePull,
                start: src,
                end: center_world,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: 5.5,
                color,
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.40,
            });
        }

        // 2. Six radial perimeter pull arcs converging inward from the singularity rim.
        for i in 0..6usize {
            let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.25;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let z_off = (-0.25 + f64::from(self.next_unit()) * 0.55) * f64::from(radius) * 0.45;
            let src = [
                (f64::from(center_world[0]) + ca * f64::from(radius)) as f32,
                (f64::from(center_world[1]) + sa * f64::from(radius)) as f32,
                (f64::from(center_world[2]) + z_off) as f32,
            ];
            let color = if i % 2 == 0 {
                PHASELOCK_TENDRIL_CYAN_RGB
            } else {
                CONVERGE_PULL_RGB
            };
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::ConvergePull,
                start: src,
                end: center_world,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: 4.2,
                color,
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.38,
            });
        }

        // 3. Inward-drawn cyan-violet sparks collapsing into the singularity core.
        for i in 0..8usize {
            let az = (i as f64 / 8.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.4;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let start_r = f64::from(radius) * (0.55 + f64::from(self.next_unit()) * 0.40);
            let z_off = -24.0 + f64::from(self.next_unit()) * 48.0;
            let pos = [
                (f64::from(center_world[0]) + ca * start_r) as f32,
                (f64::from(center_world[1]) + sa * start_r) as f32,
                (f64::from(center_world[2]) + z_off) as f32,
            ];
            let dur = 0.34;
            let vel = [
                ((f64::from(center_world[0]) - f64::from(pos[0])) / f64::from(dur)) as f32,
                ((f64::from(center_world[1]) - f64::from(pos[1])) / f64::from(dur)) as f32,
                ((f64::from(center_world[2]) - f64::from(pos[2])) / f64::from(dur)
                    + 0.5 * f64::from(SPARK_GRAVITY) * f64::from(dur)) as f32,
            ];
            if is_finite_3(pos) && is_finite_3(vel) {
                let half_size = 2.6 + self.next_unit() * 1.4;
                if self.sparks.len() >= MAX_SPARKS {
                    self.sparks.remove(0);
                }
                self.sparks.push(SparkEffect {
                    position: pos,
                    velocity: vel,
                    half_size,
                    color: if i % 2 == 0 {
                        CONVERGE_PULL_RGB
                    } else {
                        PHASELOCK_TENDRIL_CYAN_RGB
                    },
                    shape: SHAPE_SPARK,
                    age: 0.0,
                    duration: dur,
                });
            }
        }
        true
    }

    /// Spawns Maya's **Helios** fiery solar ignition flare (dual solar shockwaves, rising fire prominence
    /// arcs, fiery embers, and rising burn particles; **UNVERIFIED** host approximation).
    pub fn spawn_helios_flare(&mut self, center_world: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let radius = radius_uu.clamp(24.0, 900.0);
        let fire_rgb = VfxElement::Fire.element_color_rgb();
        let solar_core_rgb = [3.80, 2.15, 0.55];
        self.push_burst_ring(center_world, radius, fire_rgb, 0.38, false);
        self.push_burst_ring(center_world, radius * 0.62, solar_core_rgb, 0.24, false);

        for i in 0..6usize {
            let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.35;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let reach = f64::from(radius) * (0.65 + f64::from(self.next_unit()) * 0.35);
            let rise = f64::from(radius) * (0.35 + f64::from(self.next_unit()) * 0.45);
            let end = [
                (f64::from(center_world[0]) + ca * reach) as f32,
                (f64::from(center_world[1]) + sa * reach) as f32,
                (f64::from(center_world[2]) + rise) as f32,
            ];
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::StaticArc,
                start: center_world,
                end,
                orbit_radius: 0.0,
                orbit_angle: 0.0,
                orbit_speed: 0.0,
                orbit_tilt: 0.0,
                half_width: (radius * 0.065).clamp(3.0, 12.0),
                color: if i % 2 == 0 { fire_rgb } else { solar_core_rgb },
                shape: SHAPE_TENDRIL_ARC,
                phase_seed,
                age: 0.0,
                duration: 0.42,
            });
        }

        let _ = self.spawn_impact_colored(center_world, [0.0, 0.0, 1.0], fire_rgb);
        let _ = self.spawn_status_tick_fx(center_world, VfxElement::Fire);
        true
    }

    /// Spawns Maya's **Cloud Kill** lingering acidic lime-green corrosive cloud (`duration_sec` must be
    /// finite and `> 0.0`, clamped to `0.25..=12.0 s`; **UNVERIFIED** host approximation).
    pub fn spawn_cloud_kill(
        &mut self,
        center_world: [f32; 3],
        radius_uu: f32,
        duration_sec: f32,
    ) -> bool {
        if !is_finite_3(center_world)
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !duration_sec.is_finite()
            || duration_sec <= 0.0
        {
            return false;
        }
        let radius = radius_uu.clamp(24.0, 480.0);
        let duration = duration_sec.clamp(0.25, 12.0);
        let phase_seed = self.next_unit() * std::f32::consts::TAU;
        if self.acid_clouds.len() >= MAX_ACID_CLOUDS {
            self.acid_clouds.remove(0);
        }
        self.acid_clouds.push(AcidCloudEffect {
            center: center_world,
            radius,
            color: CLOUD_KILL_ACID_RGB,
            phase_seed,
            age: 0.0,
            duration,
        });
        let _ = self.spawn_status_tick_fx(center_world, VfxElement::Corrosive);
        true
    }

    /// Spawns Maya's **Ruin** multi-elemental capstone detonation combining **Slag purple**,
    /// **Shock blue**, **Corrosive green**, and **Fire orange** rings, crackling arcs, and embers
    /// (**UNVERIFIED** host approximation).
    pub fn spawn_ruin_burst(&mut self, center_world: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(center_world) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let radius = radius_uu.clamp(32.0, 900.0);
        let layers: [(VfxElement, f32, f32); 4] = [
            (VfxElement::Slag, 1.00, 0.42),
            (VfxElement::Shock, 0.88, 0.36),
            (VfxElement::Corrosive, 0.76, 0.38),
            (VfxElement::Fire, 0.66, 0.34),
        ];

        for (layer_idx, (elem, r_mul, dur)) in layers.into_iter().enumerate() {
            let color = elem.element_color_rgb();
            self.push_burst_ring(center_world, radius * r_mul, color, dur, false);

            // 2 crackling elemental arcs per Ruin element (8 total).
            let arc_shape = if elem == VfxElement::Shock {
                SHAPE_SHOCK_ARC
            } else {
                SHAPE_TENDRIL_ARC
            };
            for arc in 0..2usize {
                let az = ((layer_idx * 2 + arc) as f64 / 8.0) * std::f64::consts::TAU
                    + f64::from(self.next_unit()) * 0.3;
                let (sa, ca) = (sin_f64(az), cos_f64(az));
                let elev = -0.20 + f64::from(self.next_unit()) * 0.75;
                let horiz = sqrt_f64((1.0 - elev * elev).max(0.0));
                let reach = f64::from(radius) * (0.72 + f64::from(self.next_unit()) * 0.32);
                let end = [
                    (f64::from(center_world[0]) + ca * horiz * reach) as f32,
                    (f64::from(center_world[1]) + sa * horiz * reach) as f32,
                    (f64::from(center_world[2]) + elev * reach) as f32,
                ];
                let phase_seed = self.next_unit() * std::f32::consts::TAU;
                self.push_tendril(TendrilArcEffect {
                    mode: TendrilMode::StaticArc,
                    start: center_world,
                    end,
                    orbit_radius: 0.0,
                    orbit_angle: 0.0,
                    orbit_speed: 0.0,
                    orbit_tilt: 0.0,
                    half_width: (radius * 0.055).clamp(2.8, 10.5),
                    color,
                    shape: arc_shape,
                    phase_seed,
                    age: 0.0,
                    duration: dur,
                });
            }

            // 4 radial sparks per Ruin element (16 total).
            let spark_shape = match elem {
                VfxElement::Slag => SHAPE_SLAG_CRYSTAL,
                VfxElement::Corrosive => SHAPE_DRIP,
                VfxElement::Fire => SHAPE_FLAME_WISP,
                _ => SHAPE_SPARK,
            };
            for s in 0..4usize {
                let az = ((layer_idx * 4 + s) as f64 / 16.0) * std::f64::consts::TAU
                    + f64::from(self.next_unit()) * 0.3;
                let elev = -0.15 + f64::from(self.next_unit()) * 0.90;
                let (sa, ca) = (sin_f64(az), cos_f64(az));
                let radial = sqrt_f64((1.0 - elev * elev).max(0.0));
                let speed = (f64::from(radius) * 1.35).clamp(90.0, 480.0)
                    * (0.65 + f64::from(self.next_unit()) * 0.55);
                let vel = [
                    (ca * radial * speed) as f32,
                    (sa * radial * speed) as f32,
                    (elev * speed) as f32,
                ];
                let half_size = 2.6 + self.next_unit() * 2.0;
                let spark_dur = dur * (0.85 + self.next_unit() * 0.35);
                if self.sparks.len() >= MAX_SPARKS {
                    self.sparks.remove(0);
                }
                self.sparks.push(SparkEffect {
                    position: center_world,
                    velocity: vel,
                    half_size,
                    color,
                    shape: spark_shape,
                    age: 0.0,
                    duration: spark_dur,
                });
            }
        }
        true
    }

    /// Spawns Maya's **Sweet Release** homing magenta-pink healing orbs (`orb_count` clamped to
    /// `1..=MAX_SWEET_RELEASE_ORBS`; returns `false` on `orb_count == 0` or non-finite inputs;
    /// **UNVERIFIED** host approximation).
    pub fn spawn_sweet_release_orbs(
        &mut self,
        origin_world: [f32; 3],
        target_world: [f32; 3],
        orb_count: usize,
    ) -> bool {
        if orb_count == 0 || !is_finite_3(origin_world) || !is_finite_3(target_world) {
            return false;
        }
        let count = orb_count.min(MAX_SWEET_RELEASE_ORBS);
        let dir = [
            f64::from(target_world[0] - origin_world[0]),
            f64::from(target_world[1] - origin_world[1]),
            f64::from(target_world[2] - origin_world[2]),
        ];
        let fwd = normalize_f64(dir).unwrap_or([1.0, 0.0, 0.0]);
        let (t1, t2) = orthonormal_basis(fwd);

        for i in 0..count {
            let fan_angle = if count == 1 {
                0.35
            } else {
                ((i as f64 / (count - 1) as f64) - 0.5) * 2.2
            };
            let (sa, ca) = (sin_f64(fan_angle), cos_f64(fan_angle));
            let mid = [
                (f64::from(origin_world[0]) + f64::from(target_world[0])) * 0.5,
                (f64::from(origin_world[1]) + f64::from(target_world[1])) * 0.5,
                (f64::from(origin_world[2]) + f64::from(target_world[2])) * 0.5,
            ];
            let arc_spread = 55.0 + f64::from(self.next_unit()) * 40.0;
            let arc_lift = 48.0 + f64::from(self.next_unit()) * 36.0;
            let control = [
                (mid[0] + (t1[0] * sa + t2[0] * ca) * arc_spread) as f32,
                (mid[1] + (t1[1] * sa + t2[1] * ca) * arc_spread) as f32,
                (mid[2] + (t1[2] * sa + t2[2] * ca) * arc_spread + arc_lift) as f32,
            ];
            if !is_finite_3(control) {
                continue;
            }
            if self.healing_orbs.len() >= MAX_HEALING_ORBS {
                self.healing_orbs.remove(0);
            }
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let duration = 0.90 + self.next_unit() * 0.30;
            let half_size = 9.5 + self.next_unit() * 2.5;
            let tint = if i % 2 == 0 {
                SWEET_RELEASE_ORB_RGB
            } else {
                [3.10, 0.72, 2.40]
            };
            self.healing_orbs.push(SweetReleaseOrbEffect {
                origin: origin_world,
                control,
                target: target_world,
                position: origin_world,
                prev_position: origin_world,
                half_size,
                color: tint,
                phase_seed,
                age: 0.0,
                duration,
            });
        }
        true
    }

    /// Updates the homing target position for all active Sweet Release healing orbs.
    /// Non-finite targets are rejected safely (`false`).
    pub fn update_sweet_release_target(&mut self, target_world: [f32; 3]) -> bool {
        if !is_finite_3(target_world) {
            return false;
        }
        for orb in &mut self.healing_orbs {
            orb.target = target_world;
        }
        true
    }

    /// Spawns Maya's pulsing cyan/magenta Siren Phaselock orb burst plus orbiting plasma tendrils
    /// and rising rune sparks (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or non-finite / non-positive `scale` (`false`).
    pub fn spawn_phaselock_orb_fx(&mut self, origin: [f32; 3], scale: f32) -> bool {
        if !is_finite_3(origin) || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let s = scale.clamp(0.25, 4.0);
        let cyan = PHASELOCK_TENDRIL_CYAN_RGB;
        let magenta = PHASELOCK_TENDRIL_MAGENTA_RGB;
        self.push_spark(SparkEffect {
            position: origin, velocity: [0.0, 0.0, 12.0 * s], half_size: 22.0 * s,
            color: cyan, shape: SHAPE_BEACON_FLARE, age: 0.0, duration: 0.42,
        });
        self.push_burst_ring(origin, 72.0 * s, magenta, 0.44, false);
        self.push_burst_ring(origin, 52.0 * s, cyan, 0.34, false);
        for i in 0..4usize {
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let orbit_angle = (i as f32) * std::f32::consts::FRAC_PI_2;
            let orbit_speed = if i % 2 == 0 { 4.2 } else { -3.8 };
            let orbit_tilt = if i % 2 == 0 { 0.48 } else { -0.52 };
            let color = if i % 2 == 0 { magenta } else { cyan };
            self.push_tendril(TendrilArcEffect {
                mode: TendrilMode::Orbiting, start: origin, end: origin,
                orbit_radius: 42.0 * s, orbit_angle, orbit_speed, orbit_tilt,
                half_width: (3.8 * s).clamp(2.0, 10.0), color, shape: SHAPE_TENDRIL_ARC,
                phase_seed, age: 0.0, duration: 0.65,
            });
        }
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);
        self.emit_spark_cone_spec(
            origin, up, t1, t2,
            SparkConeSpec {
                count: 10, colors: [magenta, cyan], elev_range: (0.35, 0.96),
                speed_range: (65.0 * f64::from(s), 175.0 * f64::from(s)),
                half_size_range: (2.2 * s, 4.6 * s), dur_range: (0.32, 0.64),
            },
        );
        true
    }

    /// Spawns Maya's **Converge** inward radial singularity pull streaks and imploding vortex rings
    /// (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or non-finite / non-positive `radius_uu` (`false`).
    pub fn spawn_converge_singularity_fx(&mut self, origin: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(origin) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let r = radius_uu.clamp(32.0, 900.0);
        if !self.spawn_converge_pull(origin, r, &[]) {
            return false;
        }
        self.push_burst_ring(origin, r * 0.68, PHASELOCK_TENDRIL_CYAN_RGB, 0.32, true);
        self.push_spark(SparkEffect {
            position: origin, velocity: [0.0, 0.0, 6.0], half_size: (r * 0.14).clamp(10.0, 42.0),
            color: CONVERGE_PULL_RGB, shape: SHAPE_BEACON_FLARE, age: 0.0, duration: 0.28,
        });
        true
    }

    /// Spawns Maya's **Helios** fiery orange fireball burst and expanding ember wave
    /// (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or non-finite / non-positive `scale` (`false`).
    pub fn spawn_helios_fireball_fx(&mut self, origin: [f32; 3], scale: f32) -> bool {
        if !is_finite_3(origin) || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let s = scale.clamp(0.25, 4.0);
        let fire_rgb = VfxElement::Fire.element_color_rgb();
        let solar_rgb = [3.85, 2.05, 0.42];
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);

        let _ = self.spawn_muzzle_flash(origin, 32.0 * s);
        self.push_burst_ring(origin, 125.0 * s, fire_rgb, 0.40, false);
        self.push_burst_ring(origin, 78.0 * s, solar_rgb, 0.26, false);
        for i in 0..6usize {
            let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.4;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let spd = (95.0 + f64::from(self.next_unit()) * 115.0) * f64::from(s);
            let vz = (75.0 + self.next_unit() * 90.0) * s;
            let half_size = (6.5 + self.next_unit() * 4.0) * s;
            let dur = 0.34 + self.next_unit() * 0.22;
            self.push_spark(SparkEffect {
                position: origin, velocity: [(ca * spd) as f32, (sa * spd) as f32, vz],
                half_size, color: if i % 2 == 0 { fire_rgb } else { solar_rgb },
                shape: SHAPE_FLAME_WISP, age: 0.0, duration: dur,
            });
        }
        self.emit_spark_cone_spec(
            origin, up, t1, t2,
            SparkConeSpec {
                count: 14, colors: [fire_rgb, solar_rgb], elev_range: (0.05, 0.92),
                speed_range: (95.0 * f64::from(s), 245.0 * f64::from(s)),
                half_size_range: (2.8 * s, 5.6 * s), dur_range: (0.34, 0.68),
            },
        );
        self.emit_alpha_cone_spec(
            origin, up, t1, t2,
            AlphaConeSpec {
                count: 8, shape: SHAPE_SMOKE_WISP, colors: [[0.24, 0.14, 0.10], [0.42, 0.20, 0.10]],
                elev_range: (0.30, 0.95), speed_range: (35.0 * f64::from(s), 95.0 * f64::from(s)),
                gravity_z: -48.0, drag: 1.6, start_sz_range: (12.0 * s, 20.0 * s),
                end_sz_range: (28.0 * s, 46.0 * s), base_alpha: 0.54, spin_range: 1.8, dur_range: (0.55, 1.05),
            },
        );
        true
    }

    /// Spawns Maya's **Ruin** simultaneous tri-elemental capstone detonation combining Slag violet,
    /// Shock cyan, and Corrosive acid green rings, arcs, and shards (**UNVERIFIED** clean-room host
    /// palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or non-finite / non-positive `scale` (`false`).
    pub fn spawn_ruin_tri_element_fx(&mut self, origin: [f32; 3], scale: f32) -> bool {
        if !is_finite_3(origin) || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let s = scale.clamp(0.25, 4.0);
        let radius = (115.0 * s).clamp(32.0, 640.0);
        let tri: [(VfxElement, f32, f32); 3] = [
            (VfxElement::Slag, 1.00, 0.44),
            (VfxElement::Shock, 0.86, 0.36),
            (VfxElement::Corrosive, 0.72, 0.40),
        ];

        for (layer_idx, (elem, r_mul, dur)) in tri.into_iter().enumerate() {
            let color = elem.element_color_rgb();
            self.push_burst_ring(origin, radius * r_mul, color, dur, false);
            let arc_shape = if elem == VfxElement::Shock { SHAPE_SHOCK_ARC } else { SHAPE_TENDRIL_ARC };
            for arc in 0..2usize {
                let az = ((layer_idx * 2 + arc) as f64 / 6.0) * std::f64::consts::TAU
                    + f64::from(self.next_unit()) * 0.35;
                let elev = -0.15 + f64::from(self.next_unit()) * 0.70;
                let (sa, ca) = (sin_f64(az), cos_f64(az));
                let horiz = sqrt_f64((1.0 - elev * elev).max(0.0));
                let reach = f64::from(radius) * (0.70 + f64::from(self.next_unit()) * 0.35);
                let end = [
                    (f64::from(origin[0]) + ca * horiz * reach) as f32,
                    (f64::from(origin[1]) + sa * horiz * reach) as f32,
                    (f64::from(origin[2]) + elev * reach) as f32,
                ];
                let phase_seed = self.next_unit() * std::f32::consts::TAU;
                self.push_tendril(TendrilArcEffect {
                    mode: TendrilMode::StaticArc, start: origin, end,
                    orbit_radius: 0.0, orbit_angle: 0.0, orbit_speed: 0.0, orbit_tilt: 0.0,
                    half_width: (3.2 * s).clamp(2.2, 10.5), color, shape: arc_shape,
                    phase_seed, age: 0.0, duration: dur,
                });
            }
            let spark_shape = match elem {
                VfxElement::Slag => SHAPE_SLAG_CRYSTAL,
                VfxElement::Corrosive => SHAPE_DRIP,
                _ => SHAPE_SPARK,
            };
            for k in 0..4usize {
                let az = ((layer_idx * 4 + k) as f64 / 12.0) * std::f64::consts::TAU
                    + f64::from(self.next_unit()) * 0.3;
                let elev = -0.10 + f64::from(self.next_unit()) * 0.85;
                let (sa, ca) = (sin_f64(az), cos_f64(az));
                let radial = sqrt_f64((1.0 - elev * elev).max(0.0));
                let spd = (f64::from(radius) * 1.45).clamp(95.0, 440.0)
                    * (0.65 + f64::from(self.next_unit()) * 0.50);
                let half_size = (3.0 + self.next_unit() * 2.2) * s;
                let spark_dur = dur * (0.85 + self.next_unit() * 0.35);
                self.push_spark(SparkEffect {
                    position: origin,
                    velocity: [(ca * radial * spd) as f32, (sa * radial * spd) as f32, (elev * spd) as f32],
                    half_size, color, shape: spark_shape, age: 0.0, duration: spark_dur,
                });
            }
        }
        true
    }

    /// Spawns Maya's **Sweet Release** glowing emerald-cyan healing orbs and rising healing motes
    /// (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or non-finite `target_hint` (`false`). When `target_hint` is
    /// `None`, orbs arc cleanly upward above `origin`.
    pub fn spawn_sweet_release_orb_fx(
        &mut self,
        origin: [f32; 3],
        target_hint: Option<[f32; 3]>,
    ) -> bool {
        if !is_finite_3(origin) {
            return false;
        }
        let target = match target_hint {
            Some(t) if is_finite_3(t) => t,
            Some(_) => return false,
            None => [origin[0], origin[1], origin[2] + 96.0],
        };
        if !is_finite_3(target) {
            return false;
        }
        let emerald_rgb = [0.35, 3.25, 1.85];
        let cyan_mote_rgb = [0.42, 2.95, 3.35];
        let dir = [
            f64::from(target[0] - origin[0]),
            f64::from(target[1] - origin[1]),
            f64::from(target[2] - origin[2]),
        ];
        let fwd = normalize_f64(dir).unwrap_or([0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(fwd);

        for i in 0..3usize {
            let fan = ((i as f64 / 2.0) - 0.5) * 1.8;
            let (sa, ca) = (sin_f64(fan), cos_f64(fan));
            let spread = 48.0 + f64::from(self.next_unit()) * 32.0;
            let lift = 42.0 + f64::from(self.next_unit()) * 28.0;
            let mid = [
                (f64::from(origin[0]) + f64::from(target[0])) * 0.5,
                (f64::from(origin[1]) + f64::from(target[1])) * 0.5,
                (f64::from(origin[2]) + f64::from(target[2])) * 0.5,
            ];
            let control = [
                (mid[0] + (t1[0] * sa + t2[0] * ca) * spread) as f32,
                (mid[1] + (t1[1] * sa + t2[1] * ca) * spread) as f32,
                (mid[2] + (t1[2] * sa + t2[2] * ca) * spread + lift) as f32,
            ];
            if !is_finite_3(control) {
                continue;
            }
            if self.healing_orbs.len() >= MAX_HEALING_ORBS {
                self.healing_orbs.remove(0);
            }
            let phase_seed = self.next_unit() * std::f32::consts::TAU;
            let duration = 0.85 + self.next_unit() * 0.25;
            let half_size = 8.5 + self.next_unit() * 2.2;
            self.healing_orbs.push(SweetReleaseOrbEffect {
                origin, control, target, position: origin, prev_position: origin,
                half_size, color: if i % 2 == 0 { emerald_rgb } else { cyan_mote_rgb },
                phase_seed, age: 0.0, duration,
            });
        }
        self.push_burst_ring(origin, 54.0, emerald_rgb, 0.32, false);
        let up = [0.0, 0.0, 1.0];
        let (u1, u2) = orthonormal_basis(up);
        self.emit_spark_cone_spec(
            origin, up, u1, u2,
            SparkConeSpec {
                count: 8, colors: [emerald_rgb, cyan_mote_rgb], elev_range: (0.35, 0.96),
                speed_range: (50.0, 135.0), half_size_range: (2.4, 4.4), dur_range: (0.35, 0.68),
            },
        );
        true
    }

    /// Spawns Maya's **Cloud Kill** bubbling lingering corrosive acid cloud (**UNVERIFIED**
    /// clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or non-finite / non-positive `radius_uu` (`false`).
    pub fn spawn_cloud_kill_acid_fx(&mut self, origin: [f32; 3], radius_uu: f32) -> bool {
        if !is_finite_3(origin) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let r = radius_uu.clamp(24.0, 480.0);
        if !self.spawn_cloud_kill(origin, r, 5.0) {
            return false;
        }
        let acid = CLOUD_KILL_ACID_RGB;
        let mist = [0.36, 1.45, 0.16];
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);
        self.push_burst_ring_shaped(
            origin, r, acid, 0.65, false, SHAPE_ACID_CLOUD, Some([0.0, 0.0, 1.0]),
        );
        self.emit_alpha_cone_spec(
            origin, up, t1, t2,
            AlphaConeSpec {
                count: 8, shape: SHAPE_DRIP, colors: [acid, [1.40, 3.40, 0.38]],
                elev_range: (0.25, 0.92), speed_range: (45.0, 130.0),
                gravity_z: 185.0, drag: 0.7, start_sz_range: (2.6, 4.6), end_sz_range: (1.6, 2.8),
                base_alpha: 0.80, spin_range: 0.8, dur_range: (0.40, 0.75),
            },
        );
        self.emit_alpha_cone_spec(
            origin, up, t1, t2,
            AlphaConeSpec {
                count: 6, shape: SHAPE_SMOKE_WISP, colors: [acid, mist],
                elev_range: (0.15, 0.80), speed_range: (22.0, 68.0),
                gravity_z: -22.0, drag: 1.8, start_sz_range: (14.0, 24.0), end_sz_range: (34.0, 56.0),
                base_alpha: 0.52, spin_range: 1.2, dur_range: (0.80, 1.50),
            },
        );
        true
    }

    /// Spawns a pressurized hissing elemental barrel leak jet along `dir` (**UNVERIFIED**
    /// clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or `dir` (`false`); a zero-length `dir` falls back safely to `+Z`.
    pub fn spawn_barrel_leak_jet_fx(
        &mut self,
        origin: [f32; 3],
        dir: [f32; 3],
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(origin) || !is_finite_3(dir) {
            return false;
        }
        let n = normalize_or_default(dir, [0.0, 0.0, 1.0]);
        let (t1, t2) = orthonormal_basis(n);
        let rgb = element.element_color_rgb();
        let hot = element.muzzle_color_rgb();
        let jet_end = [
            (f64::from(origin[0]) + n[0] * 74.0) as f32,
            (f64::from(origin[1]) + n[1] * 74.0) as f32,
            (f64::from(origin[2]) + n[2] * 74.0) as f32,
        ];
        let _ = self.spawn_tracer(origin, jet_end, hot);
        self.emit_spark_cone_spec(
            origin, n, t1, t2,
            SparkConeSpec {
                count: 8, colors: [rgb, hot], elev_range: (0.76, 0.99),
                speed_range: (170.0, 340.0), half_size_range: (2.0, 3.8), dur_range: (0.16, 0.30),
            },
        );
        let plume_shape = if element == VfxElement::Corrosive { SHAPE_DRIP } else { SHAPE_SMOKE_WISP };
        self.emit_alpha_cone_spec(
            origin, n, t1, t2,
            AlphaConeSpec {
                count: 6, shape: plume_shape, colors: [rgb, hot],
                elev_range: (0.72, 0.98), speed_range: (110.0, 220.0),
                gravity_z: if element == VfxElement::Corrosive { 140.0 } else { -30.0 },
                drag: 1.5, start_sz_range: (5.0, 9.0), end_sz_range: (16.0, 26.0),
                base_alpha: 0.56, spin_range: 1.6, dur_range: (0.24, 0.46),
            },
        );
        if element == VfxElement::Shock {
            for i in 0..2usize {
                let jitter = (i as f64 - 0.5) * 14.0;
                let arc_end = [
                    (f64::from(jet_end[0]) + t1[0] * jitter) as f32,
                    (f64::from(jet_end[1]) + t1[1] * jitter) as f32,
                    (f64::from(jet_end[2]) + t1[2] * jitter) as f32,
                ];
                let phase_seed = self.next_unit() * std::f32::consts::TAU;
                self.push_tendril(TendrilArcEffect {
                    mode: TendrilMode::StaticArc, start: origin, end: arc_end,
                    orbit_radius: 0.0, orbit_angle: 0.0, orbit_speed: 0.0, orbit_tilt: 0.0,
                    half_width: 2.2, color: rgb, shape: SHAPE_SHOCK_ARC,
                    phase_seed, age: 0.0, duration: 0.18,
                });
            }
        }
        true
    }

    /// Spawns a per-element barrel detonation blast, shockwave ring, and element-distinct accents
    /// (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` or non-finite / non-positive `radius_uu` (`false`).
    pub fn spawn_barrel_detonation_fx(
        &mut self,
        origin: [f32; 3],
        radius_uu: f32,
        element: VfxElement,
    ) -> bool {
        if !is_finite_3(origin) || !radius_uu.is_finite() || radius_uu <= 0.0 {
            return false;
        }
        let r = radius_uu.clamp(32.0, 960.0);
        let s = (r / 220.0).clamp(0.4, 3.0);
        let rgb = element.element_color_rgb();
        let hot = element.muzzle_color_rgb();
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);

        let _ = self.spawn_muzzle_flash(origin, 36.0 * s);
        let ring_shape = match element {
            VfxElement::Shock => SHAPE_SHIELD_RING,
            VfxElement::Corrosive => SHAPE_ACID_CLOUD,
            _ => SHAPE_NOVA_RING,
        };
        self.push_burst_ring_shaped(origin, r, rgb, 0.42, false, ring_shape, Some([0.0, 0.0, 1.0]));
        self.push_burst_ring(origin, r * 0.58, hot, 0.24, false);

        self.emit_spark_cone_spec(
            origin, up, t1, t2,
            SparkConeSpec {
                count: 16, colors: [rgb, hot], elev_range: (-0.10, 0.92),
                speed_range: (120.0 * f64::from(s), 310.0 * f64::from(s)),
                half_size_range: (2.8 * s, 5.6 * s), dur_range: (0.28, 0.58),
            },
        );
        self.emit_alpha_cone_spec(
            origin, up, t1, t2,
            AlphaConeSpec {
                count: 10, shape: SHAPE_SMOKE_WISP, colors: [blend_rgb([0.22, 0.20, 0.20], rgb, 0.25), [0.30, 0.26, 0.24]],
                elev_range: (0.15, 0.92), speed_range: (45.0 * f64::from(s), 135.0 * f64::from(s)),
                gravity_z: -42.0, drag: 1.6, start_sz_range: (14.0 * s, 24.0 * s),
                end_sz_range: (36.0 * s, 62.0 * s), base_alpha: 0.62, spin_range: 1.9, dur_range: (0.55, 1.15),
            },
        );
        match element {
            VfxElement::Shock => {
                let reach = f64::from((r * 0.72).clamp(28.0, 340.0));
                for i in 0..6usize {
                    let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.45;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let end = [
                        (f64::from(origin[0]) + ca * reach) as f32,
                        (f64::from(origin[1]) + sa * reach) as f32,
                        origin[2] + (18.0 + self.next_unit() * 44.0) * s,
                    ];
                    let phase_seed = self.next_unit() * std::f32::consts::TAU;
                    self.push_tendril(TendrilArcEffect {
                        mode: TendrilMode::StaticArc, start: origin, end,
                        orbit_radius: 0.0, orbit_angle: 0.0, orbit_speed: 0.0, orbit_tilt: 0.0,
                        half_width: 2.8 * s, color: rgb, shape: SHAPE_SHOCK_ARC,
                        phase_seed, age: 0.0, duration: 0.28,
                    });
                }
            }
            VfxElement::Corrosive => {
                let _ = self.spawn_cloud_kill(origin, (r * 0.72).clamp(24.0, 360.0), 2.5);
                self.emit_alpha_cone_spec(
                    origin, up, t1, t2,
                    AlphaConeSpec {
                        count: 6, shape: SHAPE_DRIP, colors: [rgb, hot],
                        elev_range: (0.20, 0.88), speed_range: (65.0 * f64::from(s), 160.0 * f64::from(s)),
                        gravity_z: 210.0, drag: 0.65, start_sz_range: (2.8 * s, 4.6 * s),
                        end_sz_range: (1.6 * s, 2.8 * s), base_alpha: 0.82, spin_range: 0.8, dur_range: (0.40, 0.72),
                    },
                );
            }
            VfxElement::Slag => {
                for i in 0..6usize {
                    let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.45;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let spd = (105.0 + f64::from(self.next_unit()) * 120.0) * f64::from(s);
                    let vz = (85.0 + self.next_unit() * 95.0) * s;
                    let half_size = (4.4 + self.next_unit() * 2.6) * s;
                    let duration = 0.44 + self.next_unit() * 0.22;
                    self.push_spark(SparkEffect {
                        position: origin, velocity: [(ca * spd) as f32, (sa * spd) as f32, vz],
                        half_size, color: if i % 2 == 0 { rgb } else { hot },
                        shape: SHAPE_SLAG_CRYSTAL, age: 0.0, duration,
                    });
                }
            }
            VfxElement::Fire | VfxElement::Explosive => {
                for i in 0..6usize {
                    let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.45;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let spd = (90.0 + f64::from(self.next_unit()) * 115.0) * f64::from(s);
                    let vz = (90.0 + self.next_unit() * 95.0) * s;
                    let half_size = (6.0 + self.next_unit() * 3.8) * s;
                    let duration = 0.36 + self.next_unit() * 0.22;
                    self.push_spark(SparkEffect {
                        position: origin, velocity: [(ca * spd) as f32, (sa * spd) as f32, vz],
                        half_size, color: if i % 2 == 0 { rgb } else { hot },
                        shape: SHAPE_FLAME_WISP, age: 0.0, duration,
                    });
                }
            }
            VfxElement::Kinetic => {
                for i in 0..4usize {
                    let az = (i as f64 / 4.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.4;
                    let (sa, ca) = (sin_f64(az), cos_f64(az));
                    let reach = f64::from((r * 0.65).clamp(28.0, 260.0));
                    let end = [
                        (f64::from(origin[0]) + ca * reach) as f32,
                        (f64::from(origin[1]) + sa * reach) as f32,
                        origin[2] + (20.0 + self.next_unit() * 35.0) * s,
                    ];
                    let _ = self.spawn_tracer(origin, end, hot);
                }
            }
        }
        true
    }

    /// Spawns destructible pile smash debris VFX: `0` = ice shards, `1` = bone chunks, `_` = rock
    /// puffs (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` (`false`).
    pub fn spawn_pile_smash_debris_fx(&mut self, origin: [f32; 3], pile_kind_idx: u8) -> bool {
        if !is_finite_3(origin) {
            return false;
        }
        let (primary, accent, puff, shard_shape) = match pile_kind_idx {
            0 => ([0.78, 2.35, 3.40], [1.85, 2.85, 3.60], [0.72, 0.88, 1.05], SHAPE_SLAG_CRYSTAL),
            1 => ([2.45, 2.15, 1.65], [1.75, 1.45, 1.02], [0.58, 0.50, 0.40], SHAPE_SPARK),
            _ => ([1.45, 1.25, 1.02], [0.92, 0.78, 0.64], [0.46, 0.40, 0.34], SHAPE_SPARK),
        };
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);

        self.push_burst_ring_shaped(
            origin, 64.0, primary, 0.28, false, SHAPE_NOVA_RING, Some([0.0, 0.0, 1.0]),
        );
        for i in 0..6usize {
            let az = (i as f64 / 6.0) * std::f64::consts::TAU + f64::from(self.next_unit()) * 0.5;
            let (sa, ca) = (sin_f64(az), cos_f64(az));
            let spd = 85.0 + f64::from(self.next_unit()) * 115.0;
            let vz = 95.0 + self.next_unit() * 90.0;
            let half_size = 3.8 + self.next_unit() * 2.4;
            let duration = 0.36 + self.next_unit() * 0.24;
            self.push_spark(SparkEffect {
                position: origin, velocity: [(ca * spd) as f32, (sa * spd) as f32, vz],
                half_size, color: if i % 2 == 0 { primary } else { accent },
                shape: shard_shape, age: 0.0, duration,
            });
        }
        self.emit_spark_cone_spec(
            origin, up, t1, t2,
            SparkConeSpec {
                count: 8, colors: [primary, accent], elev_range: (0.15, 0.90),
                speed_range: (70.0, 195.0), half_size_range: (2.0, 3.8), dur_range: (0.24, 0.48),
            },
        );
        self.emit_alpha_cone_spec(
            origin, up, t1, t2,
            AlphaConeSpec {
                count: 8, shape: SHAPE_SMOKE_WISP, colors: [puff, accent],
                elev_range: (0.20, 0.92), speed_range: (30.0, 92.0),
                gravity_z: -24.0, drag: 1.8, start_sz_range: (10.0, 18.0), end_sz_range: (26.0, 44.0),
                base_alpha: 0.55, spin_range: 1.5, dur_range: (0.45, 0.90),
            },
        );
        true
    }

    /// Spawns Suicide Psycho pulsing red-orange warning fuse sparks and thin charcoal fuse smoke
    /// (**UNVERIFIED** clean-room host palette/counts/timings).
    ///
    /// Rejects non-finite `origin` (`false`).
    pub fn spawn_suicide_psycho_fuse_fx(&mut self, origin: [f32; 3]) -> bool {
        if !is_finite_3(origin) {
            return false;
        }
        let red_warn = [3.90, 0.42, 0.12];
        let orange_spark = [3.85, 1.65, 0.22];
        let up = [0.0, 0.0, 1.0];
        let (t1, t2) = orthonormal_basis(up);

        self.push_spark(SparkEffect {
            position: origin, velocity: [0.0, 0.0, 10.0], half_size: 12.0,
            color: red_warn, shape: SHAPE_BEACON_FLARE, age: 0.0, duration: 0.20,
        });
        self.push_burst_ring(origin, 44.0, red_warn, 0.24, false);
        self.emit_spark_cone_spec(
            origin, up, t1, t2,
            SparkConeSpec {
                count: 10, colors: [red_warn, orange_spark], elev_range: (0.25, 0.96),
                speed_range: (90.0, 225.0), half_size_range: (1.8, 3.4), dur_range: (0.16, 0.34),
            },
        );
        self.emit_alpha_cone_spec(
            origin, up, t1, t2,
            AlphaConeSpec {
                count: 4, shape: SHAPE_SMOKE_WISP, colors: [[0.20, 0.16, 0.14], [0.32, 0.18, 0.12]],
                elev_range: (0.55, 0.98), speed_range: (28.0, 68.0),
                gravity_z: -32.0, drag: 1.7, start_sz_range: (5.0, 9.0), end_sz_range: (14.0, 24.0),
                base_alpha: 0.48, spin_range: 1.4, dur_range: (0.30, 0.58),
            },
        );
        true
    }

    /// Deterministic xorshift32 step returning a value in `[0.0, 1.0)`.
    fn next_unit(&mut self) -> f32 {
        let mut x = self.seed.wrapping_add(0x9E37_79B9);
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 * (1.0 / 16_777_216.0)
    }
}

/// Per-frame live Phaselock snapshot passed from `play/drawer/` into [`sync_live_phaselock_vfx_frame`]
/// to synchronize the 3D Phaselock orb, Thoughtlock tint shift, and augment bursts in one call
/// (**UNVERIFIED** host presentation bridge).
#[derive(Debug, Clone, Copy)]
pub struct LivePhaselockVfxFrame<'a> {
    pub active: bool,
    pub target_world: [f32; 3],
    pub hand_world: Option<[f32; 3]>,
    pub target_bounds_radius_uu: f32,
    pub remaining_sec: f32,
    pub duration_sec: f32,
    pub augments: PhaselockAugmentVisuals,
    pub trigger_cast_bursts: bool,
    pub pulled_targets: &'a [[f32; 3]],
    pub sweet_release_target: Option<[f32; 3]>,
    pub sweet_release_orb_count: usize,
    pub sub_sequence_next_target: Option<[f32; 3]>,
}

impl Default for LivePhaselockVfxFrame<'_> {
    fn default() -> Self {
        Self {
            active: false,
            target_world: [0.0; 3],
            hand_world: None,
            target_bounds_radius_uu: PHASELOCK_BUBBLE_BASE_RADIUS_UU,
            remaining_sec: 0.0,
            duration_sec: PHASELOCK_BASE_LOCK_ATTRIBUTE_SEC,
            augments: PhaselockAugmentVisuals::default(),
            trigger_cast_bursts: false,
            pulled_targets: &[],
            sweet_release_target: None,
            sweet_release_orb_count: 0,
            sub_sequence_next_target: None,
        }
    }
}

/// Summary returned by [`sync_live_phaselock_vfx_frame`] for HUD/drawer telemetry and testing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockFrameSyncReport {
    pub orb_active: bool,
    pub anim: Option<PhaselockAnimState>,
    pub orb_tint_rgb: [f32; 3],
    pub spawned_augment_bursts: u32,
}

/// Single-call live Phaselock VFX synchronizer ready for `play/drawer/`: validates finite inputs,
/// updates or clears `vfx`'s 3D [`PhaselockOrb`] (applying Thoughtlock's magenta/violet shift when
/// enabled), keeps Sweet Release homing targets updated, and triggers bounded augment bursts on cast
/// (**UNVERIFIED** host presentation bridge).
pub fn sync_live_phaselock_vfx_frame(
    vfx: &mut VfxState,
    frame: &LivePhaselockVfxFrame<'_>,
) -> PhaselockFrameSyncReport {
    let tint = frame.augments.orb_tint_rgb();
    if !frame.active
        || !is_finite_3(frame.target_world)
        || !frame.remaining_sec.is_finite()
        || frame.remaining_sec <= 0.0
        || !frame.duration_sec.is_finite()
        || frame.duration_sec <= 0.0
    {
        vfx.set_phaselock_orb(None);
        return PhaselockFrameSyncReport {
            orb_active: false,
            anim: None,
            orb_tint_rgb: tint,
            spawned_augment_bursts: 0,
        };
    }

    let bounds = if frame.target_bounds_radius_uu.is_finite() && frame.target_bounds_radius_uu > 0.0
    {
        frame.target_bounds_radius_uu.clamp(12.0, 500.0)
    } else {
        PHASELOCK_BUBBLE_BASE_RADIUS_UU
    };
    let duration = frame.duration_sec.clamp(0.05, 60.0);
    let remaining = frame.remaining_sec.clamp(0.0, duration);
    let collapse = evaluate_phaselock_sphere_collapse(remaining, duration);

    let Some(mut orb) = PhaselockOrb::from_bounds_sphere(frame.target_world, bounds, duration) else {
        vfx.set_phaselock_orb(None);
        return PhaselockFrameSyncReport {
            orb_active: false,
            anim: None,
            orb_tint_rgb: tint,
            spawned_augment_bursts: 0,
        };
    };
    orb.remaining = remaining;
    orb = orb.with_color(tint).with_sphere_collapse(Some(collapse));
    vfx.set_phaselock_orb(Some(orb));

    let hand_clean = frame.hand_world.filter(|h| is_finite_3(*h));
    let _ = vfx.update_phaselock_timeline_target(frame.target_world, hand_clean);

    let mut spawned = 0u32;
    if frame.trigger_cast_bursts {
        let rim = orb.visible_rim_radius_uu().clamp(22.0, 260.0);
        if frame.augments.converge
            && vfx.spawn_converge_pull(
                frame.target_world,
                (rim * 4.5).clamp(160.0, 420.0),
                frame.pulled_targets,
            )
        {
            spawned += 1;
        }
        if frame.augments.ruin
            && vfx.spawn_ruin_burst(frame.target_world, (rim * 2.8).clamp(110.0, 260.0))
        {
            spawned += 1;
        }
        if frame.augments.helios
            && vfx.spawn_helios_flare(frame.target_world, (rim * 3.0).clamp(110.0, 280.0))
        {
            spawned += 1;
        }
        if frame.augments.sweet_release {
            let count = frame.sweet_release_orb_count.clamp(1, MAX_SWEET_RELEASE_ORBS);
            let heal_target = frame
                .sweet_release_target
                .filter(|p| is_finite_3(*p))
                .or(hand_clean)
                .unwrap_or([
                    frame.target_world[0],
                    frame.target_world[1],
                    frame.target_world[2] + 96.0,
                ]);
            if vfx.spawn_sweet_release_orbs(frame.target_world, heal_target, count) {
                spawned += 1;
            }
        }
        if frame.augments.thoughtlock && vfx.spawn_thoughtlock_shift_fx(frame.target_world, rim) {
            spawned += 1;
        }
        if frame.augments.sub_sequence
            && let Some(next_target) = frame.sub_sequence_next_target.filter(|p| is_finite_3(*p))
            && vfx.spawn_sub_sequence_seek(frame.target_world, next_target)
        {
            spawned += 1;
        }
    }

    if let Some(heal_target) = frame.sweet_release_target.filter(|p| is_finite_3(*p)) {
        let _ = vfx.update_sweet_release_target(heal_target);
    }

    let anim = evaluate_phaselock_anim(&orb, vfx.elapsed());
    PhaselockFrameSyncReport {
        orb_active: true,
        anim: Some(anim),
        orb_tint_rgb: tint,
        spawned_augment_bursts: spawned,
    }
}

fn is_finite_3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn is_non_negative_3(v: [f32; 3]) -> bool {
    v[0].is_finite()
        && v[1].is_finite()
        && v[2].is_finite()
        && v[0] >= 0.0
        && v[1] >= 0.0
        && v[2] >= 0.0
}

fn blend_rgb(base: [f32; 3], accent: [f32; 3], factor: f32) -> [f32; 3] {
    let t = factor.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        base[0] * inv + accent[0] * t,
        base[1] * inv + accent[1] * t,
        base[2] * inv + accent[2] * t,
    ]
}

fn normalize_f64(v: [f64; 3]) -> Option<[f64; 3]> {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return None;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    let out = [v[0] * inv, v[1] * inv, v[2] * inv];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

fn normalize_or_default(v: [f32; 3], fallback: [f64; 3]) -> [f64; 3] {
    normalize_f64([f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]).unwrap_or(fallback)
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn orthonormal_basis(n: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let helper = if n[2].abs() < 0.9 {
        [0.0, 0.0, 1.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let t1 = normalize_f64(cross(helper, n)).unwrap_or([1.0, 0.0, 0.0]);
    let t2 = normalize_f64(cross(n, t1)).unwrap_or([0.0, 1.0, 0.0]);
    (t1, t2)
}

fn push_vertex(
    out: &mut Vec<u8>,
    pos: [f32; 3],
    uv: [f32; 2],
    color: [f32; 4],
    style: [f32; 2],
) {
    for v in pos
        .into_iter()
        .chain(uv)
        .chain(color)
        .chain(style)
    {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn sanitize_glow_color(color: [f32; 4]) -> Option<[f32; 4]> {
    if !color.iter().all(|c| c.is_finite())
        || color[0] < 0.0
        || color[1] < 0.0
        || color[2] < 0.0
        || color[3] < 0.0
        || color[0].max(color[1]).max(color[2]) <= 0.005
    {
        return None;
    }
    Some([color[0], color[1], color[2], color[3].clamp(0.0, 1.0)])
}

#[allow(clippy::too_many_arguments)]
fn push_billboard(
    out: &mut Vec<u8>,
    quads: &mut usize,
    center: [f32; 3],
    half_size: f32,
    right: [f64; 3],
    up: [f64; 3],
    roll_rad: f32,
    color: [f32; 4],
    style: [f32; 2],
) {
    if *quads >= MAX_VFX_QUADS
        || !half_size.is_finite()
        || half_size <= 0.0
        || !roll_rad.is_finite()
        || !style[0].is_finite()
        || !style[1].is_finite()
    {
        return;
    }
    let Some(color) = sanitize_glow_color(color) else {
        return;
    };
    let (sr, cr) = (sin_f64(f64::from(roll_rad)), cos_f64(f64::from(roll_rad)));
    let r = [
        (right[0] * cr + up[0] * sr) * f64::from(half_size),
        (right[1] * cr + up[1] * sr) * f64::from(half_size),
        (right[2] * cr + up[2] * sr) * f64::from(half_size),
    ];
    let u = [
        (-right[0] * sr + up[0] * cr) * f64::from(half_size),
        (-right[1] * sr + up[1] * cr) * f64::from(half_size),
        (-right[2] * sr + up[2] * cr) * f64::from(half_size),
    ];
    let c = [
        f64::from(center[0]),
        f64::from(center[1]),
        f64::from(center[2]),
    ];
    let corner = |sx: f64, sy: f64| -> [f32; 3] {
        [
            (c[0] + r[0] * sx + u[0] * sy) as f32,
            (c[1] + r[1] * sx + u[1] * sy) as f32,
            (c[2] + r[2] * sx + u[2] * sy) as f32,
        ]
    };
    let corners = [
        (corner(-1.0, -1.0), [-1.0, -1.0]),
        (corner(1.0, -1.0), [1.0, -1.0]),
        (corner(1.0, 1.0), [1.0, 1.0]),
        (corner(-1.0, 1.0), [-1.0, 1.0]),
    ];
    if corners.iter().any(|(p, _)| !is_finite_3(*p)) {
        return;
    }
    for (p, uv) in corners {
        push_vertex(out, p, uv, color, style);
    }
    *quads += 1;
}

/// Emits a camera-facing billboard with optional `PSA_Velocity` velocity-vector alignment and
/// anisotropic stretch (`stretch > 1.02` elongates the sprite along the screen-projected velocity
/// direction so snow streaks naturally when sprinting or turning into the blizzard).
#[allow(clippy::too_many_arguments)]
fn push_billboard_psa_velocity(
    out: &mut Vec<u8>,
    quads: &mut usize,
    center: [f32; 3],
    half_size: f32,
    right: [f64; 3],
    up: [f64; 3],
    roll_rad: f32,
    velocity: [f32; 3],
    stretch: f32,
    color: [f32; 4],
    style: [f32; 2],
) {
    if *quads >= MAX_VFX_QUADS
        || !half_size.is_finite()
        || half_size <= 0.0
        || !roll_rad.is_finite()
        || !style[0].is_finite()
        || !style[1].is_finite()
    {
        return;
    }
    let eff_stretch = if stretch.is_finite() {
        stretch.clamp(1.0, 3.5)
    } else {
        1.0
    };
    if eff_stretch <= 1.02 {
        push_billboard(out, quads, center, half_size, right, up, roll_rad, color, style);
        return;
    }
    let Some(color) = sanitize_glow_color(color) else {
        return;
    };
    let eff_roll = if velocity.iter().all(|v| v.is_finite()) {
        let vx = f64::from(velocity[0]) * right[0]
            + f64::from(velocity[1]) * right[1]
            + f64::from(velocity[2]) * right[2];
        let vy = f64::from(velocity[0]) * up[0]
            + f64::from(velocity[1]) * up[1]
            + f64::from(velocity[2]) * up[2];
        if vx * vx + vy * vy > 1.0 {
            atan2_f64(vy, vx)
        } else {
            f64::from(roll_rad)
        }
    } else {
        f64::from(roll_rad)
    };
    let (sr, cr) = (sin_f64(eff_roll), cos_f64(eff_roll));
    let half_len = f64::from(half_size) * f64::from(eff_stretch);
    let half_wid = f64::from(half_size);
    let r = [
        (right[0] * cr + up[0] * sr) * half_len,
        (right[1] * cr + up[1] * sr) * half_len,
        (right[2] * cr + up[2] * sr) * half_len,
    ];
    let u = [
        (-right[0] * sr + up[0] * cr) * half_wid,
        (-right[1] * sr + up[1] * cr) * half_wid,
        (-right[2] * sr + up[2] * cr) * half_wid,
    ];
    let c = [
        f64::from(center[0]),
        f64::from(center[1]),
        f64::from(center[2]),
    ];
    let corner = |sx: f64, sy: f64| -> [f32; 3] {
        [
            (c[0] + r[0] * sx + u[0] * sy) as f32,
            (c[1] + r[1] * sx + u[1] * sy) as f32,
            (c[2] + r[2] * sx + u[2] * sy) as f32,
        ]
    };
    let corners = [
        (corner(-1.0, -1.0), [-1.0, -1.0]),
        (corner(1.0, -1.0), [1.0, -1.0]),
        (corner(1.0, 1.0), [1.0, 1.0]),
        (corner(-1.0, 1.0), [-1.0, 1.0]),
    ];
    if corners.iter().any(|(p, _)| !is_finite_3(*p)) {
        return;
    }
    for (p, uv) in corners {
        push_vertex(out, p, uv, color, style);
    }
    *quads += 1;
}

/// Minimum distance ahead of the camera (uu) used to clamp tracer tails that start behind or
/// inside the near clip plane (`camera::NEAR = 10.0 uu`) so newly fired projectiles never wrap
/// behind `clip.w <= 0` (**UNVERIFIED** host visibility guard).
const TRACER_NEAR_CLAMP_UU: f64 = 12.0;

#[allow(clippy::too_many_arguments)]
fn push_beam(
    out: &mut Vec<u8>,
    quads: &mut usize,
    start: [f32; 3],
    end: [f32; 3],
    half_width: f32,
    camera_pos: [f64; 3],
    camera_right: [f64; 3],
    camera_up: [f64; 3],
    color: [f32; 4],
    style: [f32; 2],
) {
    if *quads >= MAX_VFX_QUADS
        || !half_width.is_finite()
        || half_width <= 0.0
        || !style[0].is_finite()
        || !style[1].is_finite()
    {
        return;
    }
    let Some(color) = sanitize_glow_color(color) else {
        return;
    };
    let mut s = [
        f64::from(start[0]),
        f64::from(start[1]),
        f64::from(start[2]),
    ];
    let e = [f64::from(end[0]), f64::from(end[1]), f64::from(end[2])];
    let is_tracer = style[0] < 0.5;
    let cam_fwd = normalize_f64(cross(camera_right, camera_up));
    if is_tracer && let Some(fwd) = cam_fwd {
        let zs = (s[0] - camera_pos[0]) * fwd[0]
            + (s[1] - camera_pos[1]) * fwd[1]
            + (s[2] - camera_pos[2]) * fwd[2];
        let ze = (e[0] - camera_pos[0]) * fwd[0]
            + (e[1] - camera_pos[1]) * fwd[1]
            + (e[2] - camera_pos[2]) * fwd[2];
        if ze > TRACER_NEAR_CLAMP_UU && zs < TRACER_NEAR_CLAMP_UU {
            let t_clip = ((TRACER_NEAR_CLAMP_UU - zs) / (ze - zs)).clamp(0.0, 0.92);
            s = [
                s[0] + (e[0] - s[0]) * t_clip,
                s[1] + (e[1] - s[1]) * t_clip,
                s[2] + (e[2] - s[2]) * t_clip,
            ];
        }
    }
    let dir = [e[0] - s[0], e[1] - s[1], e[2] - s[2]];
    let seg_len = sqrt_f64(dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]);
    let Some(unit_dir) = normalize_f64(dir) else {
        return;
    };
    let mid = [
        (s[0] + e[0]) * 0.5,
        (s[1] + e[1]) * 0.5,
        (s[2] + e[2]) * 0.5,
    ];
    let to_cam = [
        camera_pos[0] - mid[0],
        camera_pos[1] - mid[1],
        camera_pos[2] - mid[2],
    ];
    let to_cam_dir = normalize_f64(to_cam);
    if is_tracer && let Some(view_dir) = to_cam_dir {
        let cr = cross(unit_dir, view_dir);
        let sin_theta = sqrt_f64(cr[0] * cr[0] + cr[1] * cr[1] + cr[2] * cr[2]);
        let projected_len = seg_len * sin_theta;
        let min_projected_span = (f64::from(half_width) * 4.5).max(8.0);
        // Projectiles spawned from the camera eye along the view ray lie nearly end-on
        // (`sin_theta -> 0`), causing a bare ribbon quad to collapse to ~0 screen pixels.
        // Expand end-on tracers into a camera-facing glowing projectile orb/streak at `end`
        // (1 single `SHAPE_TRACER` quad; `UNVERIFIED` host visibility fix).
        if projected_len < min_projected_span {
            let dot_uv = unit_dir[0] * view_dir[0]
                + unit_dir[1] * view_dir[1]
                + unit_dir[2] * view_dir[2];
            let perp = [
                unit_dir[0] - view_dir[0] * dot_uv,
                unit_dir[1] - view_dir[1] * dot_uv,
                unit_dir[2] - view_dir[2] * dot_uv,
            ];
            let axis_len = normalize_f64(perp).unwrap_or(camera_up);
            let axis_side = normalize_f64(cross(axis_len, view_dir)).unwrap_or(camera_right);
            let core_r = (f64::from(half_width) * 2.6).max(3.4);
            let half_l = core_r.max(projected_len * 0.5);
            let base_s = [
                e[0] - axis_len[0] * half_l,
                e[1] - axis_len[1] * half_l,
                e[2] - axis_len[2] * half_l,
            ];
            let base_e = [
                e[0] + axis_len[0] * half_l,
                e[1] + axis_len[1] * half_l,
                e[2] + axis_len[2] * half_l,
            ];
            let off = [
                axis_side[0] * core_r,
                axis_side[1] * core_r,
                axis_side[2] * core_r,
            ];
            let pt = |base: [f64; 3], sign: f64| -> [f32; 3] {
                [
                    (base[0] + off[0] * sign) as f32,
                    (base[1] + off[1] * sign) as f32,
                    (base[2] + off[2] * sign) as f32,
                ]
            };
            let corners = [
                (pt(base_s, -1.0), [-1.0, -1.0]),
                (pt(base_s, 1.0), [1.0, -1.0]),
                (pt(base_e, 1.0), [1.0, 1.0]),
                (pt(base_e, -1.0), [-1.0, 1.0]),
            ];
            if corners.iter().any(|(p, _)| !is_finite_3(*p)) {
                return;
            }
            for (p, uv) in corners {
                push_vertex(out, p, uv, color, style);
            }
            *quads += 1;
            return;
        }
    }
    let side = normalize_f64(cross(unit_dir, to_cam))
        .or_else(|| normalize_f64(cross(unit_dir, camera_up)))
        .or_else(|| normalize_f64(cross(unit_dir, camera_right)))
        .unwrap_or(camera_right);
    let cam_dist = sqrt_f64(to_cam[0] * to_cam[0] + to_cam[1] * to_cam[1] + to_cam[2] * to_cam[2]);
    let w = if is_tracer && cam_dist.is_finite() {
        f64::from(half_width).max((cam_dist * 0.0022).clamp(0.0, 6.0))
    } else {
        f64::from(half_width)
    };
    let off = [side[0] * w, side[1] * w, side[2] * w];
    let pt = |base: [f64; 3], sign: f64| -> [f32; 3] {
        [
            (base[0] + off[0] * sign) as f32,
            (base[1] + off[1] * sign) as f32,
            (base[2] + off[2] * sign) as f32,
        ]
    };
    let corners = [
        (pt(s, -1.0), [-1.0, -1.0]),
        (pt(s, 1.0), [1.0, -1.0]),
        (pt(e, 1.0), [1.0, 1.0]),
        (pt(e, -1.0), [-1.0, 1.0]),
    ];
    if corners.iter().any(|(p, _)| !is_finite_3(*p)) {
        return;
    }
    for (p, uv) in corners {
        push_vertex(out, p, uv, color, style);
    }
    *quads += 1;
}

#[allow(clippy::too_many_arguments)]
fn push_horizontal_quad(
    out: &mut Vec<u8>,
    quads: &mut usize,
    center: [f32; 3],
    half_size: f32,
    color: [f32; 4],
    style: [f32; 2],
) {
    if *quads >= MAX_VFX_QUADS
        || !half_size.is_finite()
        || half_size <= 0.0
        || !is_finite_3(center)
        || !style[0].is_finite()
        || !style[1].is_finite()
    {
        return;
    }
    let Some(color) = sanitize_glow_color(color) else {
        return;
    };
    let r = f64::from(half_size);
    let cx = f64::from(center[0]);
    let cy = f64::from(center[1]);
    let cz = f64::from(center[2]) + 2.0;
    let corners = [
        ([(cx - r) as f32, (cy - r) as f32, cz as f32], [-1.0, -1.0]),
        ([(cx + r) as f32, (cy - r) as f32, cz as f32], [1.0, -1.0]),
        ([(cx + r) as f32, (cy + r) as f32, cz as f32], [1.0, 1.0]),
        ([(cx - r) as f32, (cy + r) as f32, cz as f32], [-1.0, 1.0]),
    ];
    if corners.iter().any(|(p, _)| !is_finite_3(*p)) {
        return;
    }
    for (p, uv) in corners {
        push_vertex(out, p, uv, color, style);
    }
    *quads += 1;
}

/// Pushes a quad oriented onto the plane perpendicular to `normal`, displaced by
/// `pos + normalize(normal) * normal_bias_uu`, with deterministic orthonormal tangent/bitangent basis
/// (safe for vertical normals `(0, 0, ±1)` and zero-length fallback; **UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
fn push_surface_quad(
    out: &mut Vec<u8>,
    quads: &mut usize,
    cap: usize,
    position: [f32; 3],
    normal: [f32; 3],
    normal_bias_uu: f32,
    radius_uu: f32,
    roll_rad: f32,
    color: [f32; 4],
    style: [f32; 2],
) {
    if *quads >= cap
        || !is_finite_3(position)
        || !is_finite_3(normal)
        || !normal_bias_uu.is_finite()
        || !radius_uu.is_finite()
        || radius_uu <= 0.0
        || !roll_rad.is_finite()
        || !style[0].is_finite()
        || !style[1].is_finite()
    {
        return;
    }
    let Some(color) = sanitize_glow_color(color) else {
        return;
    };
    let n = normalize_or_default(normal, [0.0, 0.0, 1.0]);
    let (t1, t2) = orthonormal_basis(n);
    let (sr, cr) = (sin_f64(f64::from(roll_rad)), cos_f64(f64::from(roll_rad)));
    let r = f64::from(radius_uu);
    let axis_u = [
        (t1[0] * cr + t2[0] * sr) * r,
        (t1[1] * cr + t2[1] * sr) * r,
        (t1[2] * cr + t2[2] * sr) * r,
    ];
    let axis_v = [
        (-t1[0] * sr + t2[0] * cr) * r,
        (-t1[1] * sr + t2[1] * cr) * r,
        (-t1[2] * sr + t2[2] * cr) * r,
    ];
    let bias = f64::from(normal_bias_uu);
    let c = [
        f64::from(position[0]) + n[0] * bias,
        f64::from(position[1]) + n[1] * bias,
        f64::from(position[2]) + n[2] * bias,
    ];
    let corner = |sx: f64, sy: f64| -> [f32; 3] {
        [
            (c[0] + axis_u[0] * sx + axis_v[0] * sy) as f32,
            (c[1] + axis_u[1] * sx + axis_v[1] * sy) as f32,
            (c[2] + axis_u[2] * sx + axis_v[2] * sy) as f32,
        ]
    };
    let corners = [
        (corner(-1.0, -1.0), [-1.0, -1.0]),
        (corner(1.0, -1.0), [1.0, -1.0]),
        (corner(1.0, 1.0), [1.0, 1.0]),
        (corner(-1.0, 1.0), [-1.0, 1.0]),
    ];
    if corners.iter().any(|(p, _)| !is_finite_3(*p)) {
        return;
    }
    for (p, uv) in corners {
        push_vertex(out, p, uv, color, style);
    }
    *quads += 1;
}

/// Zero-allocation variant of [`build_vfx_vertices`] writing packed vertex bytes into `out` (cleared
/// without shrinking capacity) and returning the packed quad count, strictly capped at [`MAX_VFX_QUADS`].
pub fn build_vfx_vertices_into(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    state: &VfxState,
    out: &mut Vec<u8>,
) -> Result<usize, String> {
    out.clear();
    if !is_finite_3(camera_pos) || !is_finite_3(camera_right) || !is_finite_3(camera_up) {
        return Err("VFX camera vectors must be finite".into());
    }
    let cam_pos = [
        f64::from(camera_pos[0]),
        f64::from(camera_pos[1]),
        f64::from(camera_pos[2]),
    ];
    let right = normalize_f64([
        f64::from(camera_right[0]),
        f64::from(camera_right[1]),
        f64::from(camera_right[2]),
    ])
    .ok_or_else(|| "VFX camera_right must be non-zero".to_string())?;
    let up = normalize_f64([
        f64::from(camera_up[0]),
        f64::from(camera_up[1]),
        f64::from(camera_up[2]),
    ])
    .ok_or_else(|| "VFX camera_up must be non-zero".to_string())?;

    let quad_effects_total = state
        .muzzle_flashes
        .len()
        .saturating_add(state.tracers.len())
        .saturating_add(state.burst_rings.len().saturating_mul(2))
        .saturating_add(state.tendrils.len())
        .saturating_add(state.healing_orbs.len().saturating_mul(2))
        .saturating_add(state.acid_clouds.len().saturating_mul(ACID_CLOUD_BILLBOARDS))
        .saturating_add(state.casings.len())
        .saturating_add(state.status_particles.len())
        .saturating_add(state.sparks.len())
        .saturating_add(state.loot_beams.len())
        .saturating_add(state.cooked_particles.live_particle_count());
    if quad_effects_total == 0 {
        return Ok(0);
    }

    let est_bytes = quad_effects_total.min(MAX_VFX_QUADS) * 4 * VFX_VERTEX_BYTES;
    if out.capacity() < est_bytes {
        out.reserve(est_bytes - out.len());
    }
    let mut quads = 0usize;

    // 1. Muzzle flashes (highest quad priority).
    for m in &state.muzzle_flashes {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (m.age / m.duration).clamp(0.0, 1.0);
        let alpha = (1.0 - t) * (1.0 - t);
        let grow = 0.85 + 0.35 * t;
        push_billboard(
            out,
            &mut quads,
            m.position,
            m.half_size * grow,
            right,
            up,
            m.roll_rad,
            [m.color[0], m.color[1], m.color[2], alpha],
            [SHAPE_MUZZLE, m.roll_rad],
        );
    }

    // 2. Bullet tracers.
    for tr in &state.tracers {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (tr.age / tr.duration).clamp(0.0, 1.0);
        let alpha = 1.0 - t;
        let width = tr.half_width * (1.0 - 0.35 * t);
        push_beam(
            out,
            &mut quads,
            tr.start,
            tr.end,
            width,
            cam_pos,
            right,
            up,
            [tr.color[0], tr.color[1], tr.color[2], alpha],
            [SHAPE_TRACER, t],
        );
    }

    // 3. Expanding (or inward-contracting singularity) shockwave rings.
    for ring in &state.burst_rings {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (ring.age / ring.duration).clamp(0.0, 1.0);
        let inv = 1.0 - t;
        let ease_out = 1.0 - inv * inv * inv;
        let radius = if ring.inward {
            ring.max_radius * (1.0 - 0.84 * ease_out)
        } else {
            ring.max_radius * (0.18 + 0.82 * ease_out)
        };
        let alpha = if ring.inward {
            (sin_f64(f64::from(t) * std::f64::consts::PI) as f32).clamp(0.0, 1.0)
        } else {
            (inv * inv).clamp(0.0, 1.0)
        };
        let phase = ring.phase_seed + state.elapsed * 3.0;
        if let Some(surface_n) = ring.surface_normal {
            push_surface_quad(
                out,
                &mut quads,
                MAX_VFX_QUADS,
                ring.center,
                surface_n,
                IMPACT_DECAL_NORMAL_BIAS_UU,
                radius,
                ring.phase_seed,
                [ring.color[0], ring.color[1], ring.color[2], alpha * 0.95],
                [ring.shape, phase],
            );
        } else {
            push_horizontal_quad(
                out,
                &mut quads,
                ring.center,
                radius,
                [ring.color[0], ring.color[1], ring.color[2], alpha * 0.95],
                [ring.shape, phase],
            );
        }
        if quads >= MAX_VFX_QUADS {
            break;
        }
        push_billboard(
            out,
            &mut quads,
            ring.center,
            radius * 0.85,
            right,
            up,
            ring.phase_seed,
            [ring.color[0], ring.color[1], ring.color[2], alpha * 0.62],
            [ring.shape, phase + 1.1],
        );
    }

    // 3b. Swirling Phaselock energy tendrils, Converge singularity pull arcs, Shock lightning & Ruin/Helios arcs.
    for tr in &state.tendrils {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (tr.age / tr.duration).clamp(0.0, 1.0);
        let fade_in = (t / 0.14).clamp(0.0, 1.0);
        let fade_out = (1.0 - t) * (1.0 - t * 0.35);
        let alpha = (fade_in * fade_out * 0.94).clamp(0.0, 1.0);
        let phase = tr.phase_seed + state.elapsed * 4.5;
        let (seg_start, seg_end) = match tr.mode {
            TendrilMode::Orbiting => {
                let a0 = f64::from(tr.orbit_angle);
                let a1 = a0 + 1.15;
                let r = f64::from(tr.orbit_radius);
                let tilt = f64::from(tr.orbit_tilt);
                let (st, ct) = (sin_f64(tilt), cos_f64(tilt));
                let orbit_pt = |a: f64| -> [f32; 3] {
                    let (sa, ca) = (sin_f64(a), cos_f64(a));
                    [
                        (f64::from(tr.start[0]) + r * ca) as f32,
                        (f64::from(tr.start[1]) + r * sa * ct) as f32,
                        (f64::from(tr.start[2]) + r * sa * st) as f32,
                    ]
                };
                (orbit_pt(a0), orbit_pt(a1))
            }
            TendrilMode::ConvergePull => {
                // Pull head stays anchored at center while the tail slides inward with `t`.
                let tail_t = (t * 0.78).clamp(0.0, 0.78);
                let tail = [0, 1, 2].map(|k| tr.start[k] + (tr.end[k] - tr.start[k]) * tail_t);
                (tail, tr.end)
            }
            TendrilMode::StaticArc => (tr.start, tr.end),
        };
        push_beam(
            out,
            &mut quads,
            seg_start,
            seg_end,
            tr.half_width * (0.85 + 0.30 * (1.0 - t)),
            cam_pos,
            right,
            up,
            [tr.color[0], tr.color[1], tr.color[2], alpha],
            [tr.shape, phase],
        );
    }

    // 3c. Sweet Release homing magenta-pink healing orbs & Sub-Sequence seeking comet orbs + trailing ribbons.
    for orb in &state.healing_orbs {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (orb.age / orb.duration).clamp(0.0, 1.0);
        let fade_in = (t / 0.12).clamp(0.0, 1.0);
        let fade_out = ((1.0 - t) / 0.14).clamp(0.0, 1.0);
        let alpha = (fade_in * fade_out * 0.96).clamp(0.0, 1.0);
        let phase = orb.phase_seed + state.elapsed * 3.5;
        push_billboard(
            out,
            &mut quads,
            orb.position,
            orb.half_size * (0.85 + 0.25 * (1.0 - t)),
            right,
            up,
            0.0,
            [orb.color[0], orb.color[1], orb.color[2], alpha],
            [SHAPE_HEALING_ORB, phase],
        );
        if quads >= MAX_VFX_QUADS {
            break;
        }
        // Trailing ribbon behind the moving orb (falls back to origin->position on frame 0).
        let dx = f64::from(orb.position[0] - orb.prev_position[0]);
        let dy = f64::from(orb.position[1] - orb.prev_position[1]);
        let dz = f64::from(orb.position[2] - orb.prev_position[2]);
        let trail_dir = normalize_f64([dx, dy, dz]).or_else(|| {
            normalize_f64([
                f64::from(orb.control[0] - orb.origin[0]),
                f64::from(orb.control[1] - orb.origin[1]),
                f64::from(orb.control[2] - orb.origin[2]),
            ])
        });
        if let Some(td) = trail_dir {
            let trail_len = f64::from(orb.half_size) * 2.8;
            let tail = [
                (f64::from(orb.position[0]) - td[0] * trail_len) as f32,
                (f64::from(orb.position[1]) - td[1] * trail_len) as f32,
                (f64::from(orb.position[2]) - td[2] * trail_len) as f32,
            ];
            push_beam(
                out,
                &mut quads,
                tail,
                orb.position,
                (orb.half_size * 0.42).clamp(2.0, 6.0),
                cam_pos,
                right,
                up,
                [orb.color[0], orb.color[1], orb.color[2], alpha * 0.72],
                [SHAPE_TENDRIL_ARC, phase + 0.9],
            );
        }
    }

    // 3d. Cloud Kill lingering acidic lime-green corrosive mist billows.
    for cloud in &state.acid_clouds {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (cloud.age / cloud.duration).clamp(0.0, 1.0);
        let fade_in = (cloud.age / 0.25).clamp(0.0, 1.0);
        let fade_out = ((cloud.duration - cloud.age) / 0.85).clamp(0.0, 1.0);
        let alpha = (fade_in * fade_out * 0.62).clamp(0.0, 1.0);
        for b in 0..ACID_CLOUD_BILLBOARDS {
            if quads >= MAX_VFX_QUADS {
                break;
            }
            let frac = b as f64 / ACID_CLOUD_BILLBOARDS as f64;
            let ang = frac * std::f64::consts::TAU
                + f64::from(cloud.phase_seed)
                + f64::from(state.elapsed) * (0.45 + 0.15 * (b % 2) as f64);
            let (sa, ca) = (sin_f64(ang), cos_f64(ang));
            let ring_r = f64::from(cloud.radius) * (0.28 + 0.36 * ((b % 3) as f64 / 2.0));
            let rise = sin_f64(f64::from(state.elapsed) * 1.4 + frac * std::f64::consts::TAU) * 14.0
                + (b as f64 * 4.5);
            let pos = [
                (f64::from(cloud.center[0]) + ca * ring_r) as f32,
                (f64::from(cloud.center[1]) + sa * ring_r) as f32,
                (f64::from(cloud.center[2]) + rise) as f32,
            ];
            let half_sz = (cloud.radius * (0.46 + 0.12 * (b % 2) as f32) * (0.85 + 0.20 * t))
                .clamp(16.0, 220.0);
            push_billboard(
                out,
                &mut quads,
                pos,
                half_sz,
                right,
                up,
                cloud.phase_seed + (b as f32) * 0.9 + state.elapsed * 0.35,
                [cloud.color[0], cloud.color[1], cloud.color[2], alpha],
                [SHAPE_ACID_CLOUD, cloud.phase_seed + state.elapsed + (b as f32) * 0.7],
            );
        }
    }

    // 4. Spinning ballistic brass shell casings.
    for c in &state.casings {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (c.age / c.duration).clamp(0.0, 1.0);
        let alpha = if t < 0.75 {
            0.95
        } else {
            ((1.0 - t) / 0.25 * 0.95).clamp(0.0, 0.95)
        };
        push_billboard(
            out,
            &mut quads,
            c.position,
            c.half_size,
            right,
            up,
            c.roll_rad,
            [c.color[0], c.color[1], c.color[2], alpha],
            [SHAPE_CASING, c.roll_rad],
        );
    }

    // 5. Elemental status-tick particles drifting around afflicted enemies (per-element distinct shapes).
    for p in &state.status_particles {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (p.age / p.duration).clamp(0.0, 1.0);
        let fade_in = (t / 0.15).clamp(0.0, 1.0);
        let fade_out = (1.0 - t) * (1.0 - t * 0.35);
        let alpha = (fade_in * fade_out).clamp(0.0, 1.0);
        let size = p.half_size * (0.75 + 0.45 * (1.0 - t));
        push_billboard(
            out,
            &mut quads,
            p.position,
            size,
            right,
            up,
            p.phase_seed + state.elapsed * 2.5,
            [p.color[0], p.color[1], p.color[2], alpha],
            [p.shape, p.phase_seed + state.elapsed],
        );
    }

    // 6. Impact sparks, crit flares, slag crystals, flame licks, and optical flashes.
    for s in &state.sparks {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (s.age / s.duration).clamp(0.0, 1.0);
        let alpha = (1.0 - t) * (1.0 - t * 0.4);
        let size = s.half_size * (1.0 - 0.45 * t);
        push_billboard(
            out,
            &mut quads,
            s.position,
            size,
            right,
            up,
            0.0,
            [s.color[0], s.color[1], s.color[2], alpha],
            [s.shape, t + state.elapsed * 2.0],
        );
    }

    // 7. Borderlands thin, crisp, tapered vertical rarity loot spires (no floating gem billboard; UNVERIFIED).
    for (idx, beam) in state.loot_beams.iter().enumerate() {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let phase = state.elapsed + (idx as f32) * 0.73;
        let top = [beam.position[0], beam.position[1], beam.position[2] + beam.height];
        let pillar_half_width = (beam.radius * 0.72).clamp(1.2, 4.2);
        push_beam(
            out,
            &mut quads,
            beam.position,
            top,
            pillar_half_width,
            cam_pos,
            right,
            up,
            [beam.color_rgb[0], beam.color_rgb[1], beam.color_rgb[2], 0.78],
            [SHAPE_LOOT_BEAM, phase],
        );
    }

    // 8. Live cooked UE3 Cascade `ParticleSystemTemplate` billboard particles (`ow_assets::particle`
    //    + `cooked_particles::CookedParticleRuntime`; UNVERIFIED host rendering).
    if state.cooked_particles.live_particle_count() > 0 && quads < MAX_VFX_QUADS {
        let mut cooked_quads = Vec::with_capacity(state.cooked_particles.live_particle_count());
        state.cooked_particles.collect_quads(&mut cooked_quads);
        for q in &cooked_quads {
            if quads >= MAX_VFX_QUADS {
                break;
            }
            if !is_finite_3(q.world_pos_uu)
                || !q.size_uu.iter().all(|v| v.is_finite())
                || !q.color_rgba.iter().all(|v| v.is_finite())
            {
                continue;
            }
            let alpha = q.color_rgba[3].clamp(0.0, 1.0);
            if alpha <= 1e-4 {
                continue;
            }
            let half_size = (0.5 * q.size_uu[0].abs().max(q.size_uu[1].abs())).clamp(0.5, 256.0);
            let color = [
                q.color_rgba[0].clamp(0.0, 8.0),
                q.color_rgba[1].clamp(0.0, 8.0),
                q.color_rgba[2].clamp(0.0, 8.0),
                alpha,
            ];
            push_billboard(
                out,
                &mut quads,
                q.world_pos_uu,
                half_size,
                right,
                up,
                0.0,
                color,
                [SHAPE_SPARK, q.age_frac.clamp(0.0, 1.0)],
            );
        }
    }

    Ok(quads)
}

/// Deterministically builds little-endian GPU vertex bytes and quad count for active quad VFX in `state`
/// (muzzle flashes, bullet tracers, elemental nova rings, brass shell casings, status particles, impact sparks,
/// and Borderlands rarity loot beams), strictly capped at [`MAX_VFX_QUADS`].
///
/// Maya's Phaselock effect is rendered via the dedicated 3D procedural mesh pipeline in [`VfxRenderer`],
/// not as flat 2D billboard quads.
pub fn build_vfx_vertices(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    state: &VfxState,
) -> Result<(Vec<u8>, usize), String> {
    let mut bytes = Vec::new();
    let quads = build_vfx_vertices_into(camera_pos, camera_right, camera_up, state, &mut bytes)?;
    Ok((bytes, quads))
}

/// Zero-allocation variant of [`build_combat_alpha_vfx_vertices`] writing packed vertex bytes into `out`.
pub fn build_combat_alpha_vfx_vertices_into(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    state: &VfxState,
    out: &mut Vec<u8>,
) -> Result<usize, String> {
    out.clear();
    if !is_finite_3(camera_pos) || !is_finite_3(camera_right) || !is_finite_3(camera_up) {
        return Err("combat alpha VFX camera vectors must be finite".into());
    }
    let right = normalize_f64([
        f64::from(camera_right[0]),
        f64::from(camera_right[1]),
        f64::from(camera_right[2]),
    ])
    .ok_or_else(|| "combat alpha VFX camera_right must be non-zero".to_string())?;
    let up = normalize_f64([
        f64::from(camera_up[0]),
        f64::from(camera_up[1]),
        f64::from(camera_up[2]),
    ])
    .ok_or_else(|| "combat alpha VFX camera_up must be non-zero".to_string())?;

    if state.combat_alpha_particles.is_empty() {
        return Ok(0);
    }

    let est_bytes = state.combat_alpha_particles.len().min(MAX_VFX_QUADS) * 4 * VFX_VERTEX_BYTES;
    if out.capacity() < est_bytes {
        out.reserve(est_bytes - out.len());
    }
    let mut quads = 0usize;

    for p in &state.combat_alpha_particles {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (p.age / p.duration).clamp(0.0, 1.0);
        let fade_in = (t / 0.08).clamp(0.0, 1.0);
        let inv = 1.0 - t;
        let fade_out = inv * sqrt_f64(f64::from(inv.max(0.0))) as f32;
        let alpha = (p.base_alpha * fade_in * fade_out).clamp(0.0, 1.0);
        let half_size = p.start_half_size + (p.end_half_size - p.start_half_size) * t;
        let phase = p.phase_seed + state.elapsed * 1.8;
        push_billboard(
            out,
            &mut quads,
            p.position,
            half_size,
            right,
            up,
            p.roll_rad,
            [p.color[0], p.color[1], p.color[2], alpha],
            [p.shape, phase],
        );
    }

    Ok(quads)
}

/// Deterministically builds little-endian GPU vertex bytes and quad count for active alpha-blended surface
/// combat VFX in `state` (blood splatter droplets & mist, snow/ice puffs & chips, stone/wood/metal dust,
/// and Torgue rocket smoke puffs), strictly capped at [`MAX_VFX_QUADS`].
pub fn build_combat_alpha_vfx_vertices(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    state: &VfxState,
) -> Result<(Vec<u8>, usize), String> {
    let mut bytes = Vec::new();
    let quads =
        build_combat_alpha_vfx_vertices_into(camera_pos, camera_right, camera_up, state, &mut bytes)?;
    Ok((bytes, quads))
}

/// Zero-allocation variant of [`build_impact_decal_vertices`] writing packed vertex bytes into `out`.
pub fn build_impact_decal_vertices_into(state: &VfxState, out: &mut Vec<u8>) -> usize {
    out.clear();
    if state.impact_decals.is_empty() {
        return 0;
    }
    let est_bytes = state.impact_decals.len() * 4 * VFX_VERTEX_BYTES;
    if out.capacity() < est_bytes {
        out.reserve(est_bytes - out.len());
    }
    let mut quads = 0usize;

    for d in state.impact_decals.iter_oldest_first() {
        if quads >= MAX_IMPACT_DECALS {
            break;
        }
        let remaining = (d.duration - d.age).max(0.0);
        let fade_window = match d.kind {
            ImpactDecalKind::SnowFootprint => d.duration.max(1e-4),
            _ => IMPACT_DECAL_FADE_OUT_SEC,
        };
        let fade_t = (remaining / fade_window).clamp(0.0, 1.0);
        let fade = fade_t * fade_t * (3.0 - 2.0 * fade_t);
        let color_rgb = surface_decal_base_rgb(d.kind);
        let (shape, base_alpha) = match d.kind {
            ImpactDecalKind::BulletHole => (SHAPE_DECAL_BULLET_HOLE, 0.94_f32),
            ImpactDecalKind::ScorchRing => (SHAPE_DECAL_SCORCH_RING, 0.92_f32),
            ImpactDecalKind::BloodSplat => (SHAPE_DECAL_BLOOD_SPLAT, 0.90_f32),
            ImpactDecalKind::IceCrack => (SHAPE_DECAL_ICE_CRACK, 0.88_f32),
            ImpactDecalKind::SnowFootprint => (SHAPE_DECAL_SNOW_FOOTPRINT, 0.48_f32),
        };
        let alpha = (base_alpha * fade).clamp(0.0, 1.0);
        push_surface_quad(
            out,
            &mut quads,
            MAX_IMPACT_DECALS,
            d.position,
            d.normal,
            IMPACT_DECAL_NORMAL_BIAS_UU,
            d.radius_uu,
            d.roll_rad,
            [color_rgb[0], color_rgb[1], color_rgb[2], alpha],
            [shape, d.phase_seed],
        );
    }

    quads
}

/// Deterministically builds little-endian GPU vertex bytes and quad count for active persistent surface
/// impact decals in `state`'s 64-slot ring buffer, oriented onto each hit surface normal at
/// `pos + normal * 1.5` uu with smooth fade-out over the final `3.0 s` (**UNVERIFIED** host polish).
pub fn build_impact_decal_vertices(state: &VfxState) -> (Vec<u8>, usize) {
    let mut bytes = Vec::new();
    let quads = build_impact_decal_vertices_into(state, &mut bytes);
    (bytes, quads)
}

/// Zero-allocation, view-frustum & crosshair-clear-zone filtered variant of [`build_ambient_vfx_vertices`].
#[allow(clippy::too_many_arguments)]
pub fn build_ambient_vfx_vertices_into(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    ambient: &AmbientVfxState,
    alpha_quads_scratch: &mut Vec<AmbientQuad>,
    add_quads_scratch: &mut Vec<AmbientQuad>,
    alpha_out: &mut Vec<u8>,
    add_out: &mut Vec<u8>,
) -> Result<(usize, usize), String> {
    alpha_out.clear();
    add_out.clear();
    if !is_finite_3(camera_pos) || !is_finite_3(camera_right) || !is_finite_3(camera_up) {
        return Err("ambient VFX camera vectors must be finite".into());
    }
    let right = normalize_f64([
        f64::from(camera_right[0]),
        f64::from(camera_right[1]),
        f64::from(camera_right[2]),
    ])
    .ok_or_else(|| "ambient VFX camera_right must be non-zero".to_string())?;
    let up = normalize_f64([
        f64::from(camera_up[0]),
        f64::from(camera_up[1]),
        f64::from(camera_up[2]),
    ])
    .ok_or_else(|| "ambient VFX camera_up must be non-zero".to_string())?;

    if ambient.is_empty() {
        return Ok((0, 0));
    }

    let view = CameraViewFilter::from_camera_basis(camera_pos, camera_right, camera_up)
        .with_ads_blend(ambient.ads_blend());
    ambient.collect_quads_for_view_into(&view, alpha_quads_scratch, add_quads_scratch);

    let shape_id = |s: AmbientQuadShape| -> f32 {
        match s {
            AmbientQuadShape::SmokeWisp => SHAPE_SMOKE_WISP,
            AmbientQuadShape::Spark => SHAPE_SPARK,
            AmbientQuadShape::DustMote => SHAPE_DUST_MOTE,
            AmbientQuadShape::HoloWisp => SHAPE_HOLO_WISP,
            AmbientQuadShape::Snowflake => SHAPE_SNOWFLAKE,
            AmbientQuadShape::SnowGust => SHAPE_SNOW_GUST,
            AmbientQuadShape::FlameWisp => SHAPE_FLAME_WISP,
            AmbientQuadShape::Drip => SHAPE_DRIP,
        }
    };

    let pack_list_into = |list: &[AmbientQuad], cap: usize, out: &mut Vec<u8>| -> usize {
        let take_n = list.len().min(cap);
        let need = take_n * 4 * VFX_VERTEX_BYTES;
        if out.capacity() < need {
            out.reserve(need - out.len());
        }
        let mut count = 0usize;
        for q in list.iter().take(take_n) {
            if !q.color.iter().all(|v| v.is_finite())
                || q.color[0] < 0.0
                || q.color[1] < 0.0
                || q.color[2] < 0.0
                || q.color[3] <= 0.002
                || q.color[0].max(q.color[1]).max(q.color[2]) <= 0.005
            {
                continue;
            }
            push_billboard_psa_velocity(
                out,
                &mut count,
                q.position,
                q.half_size,
                right,
                up,
                q.roll_rad,
                q.velocity,
                q.stretch,
                q.color,
                [shape_id(q.shape), q.phase],
            );
        }
        count
    };

    let alpha_quads = pack_list_into(alpha_quads_scratch, MAX_AMBIENT_QUADS, alpha_out);
    let add_cap = MAX_AMBIENT_QUADS.saturating_sub(alpha_quads);
    let add_quads = pack_list_into(add_quads_scratch, add_cap, add_out);

    Ok((alpha_quads, add_quads))
}

/// Deterministically builds little-endian GPU vertex bytes and quad counts for active ambient particles in
/// `ambient` split into `(alpha_bytes, alpha_quads, additive_bytes, additive_quads)`, strictly bounded by
/// [`MAX_AMBIENT_QUADS`], applying view-frustum culling and the near-camera crosshair clear-zone.
pub fn build_ambient_vfx_vertices(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    ambient: &AmbientVfxState,
) -> Result<(Vec<u8>, usize, Vec<u8>, usize), String> {
    let mut alpha_quads_scratch = Vec::new();
    let mut add_quads_scratch = Vec::new();
    let mut alpha_bytes = Vec::new();
    let mut add_bytes = Vec::new();
    let (alpha_quads, add_quads) = build_ambient_vfx_vertices_into(
        camera_pos,
        camera_right,
        camera_up,
        ambient,
        &mut alpha_quads_scratch,
        &mut add_quads_scratch,
        &mut alpha_bytes,
        &mut add_bytes,
    )?;
    Ok((alpha_bytes, alpha_quads, add_bytes, add_quads))
}

/// Builds screen-space NDC vertex bytes for active `Part_Snow_Screen` camera-lens melting snow
/// splats into `out` (strictly capped at [`MAX_SCREEN_SNOW_SPLATS`]).
pub fn build_screen_splat_vertices_into(
    splats: &[ScreenSnowSplat],
    textured: bool,
    out: &mut Vec<u8>,
) -> usize {
    out.clear();
    let mode = if textured { 2.0_f32 } else { 3.0_f32 };
    let mut count = 0usize;
    for s in splats.iter().take(MAX_SCREEN_SNOW_SPLATS) {
        if !s.ndc_pos.iter().all(|v| v.is_finite())
            || !s.half_extent_ndc.iter().all(|v| v.is_finite() && *v > 0.0)
            || !s.roll_rad.is_finite()
            || !s.alpha.is_finite()
            || s.alpha <= 0.004
        {
            continue;
        }
        let (sr, cr) = (sin_f64(f64::from(s.roll_rad)), cos_f64(f64::from(s.roll_rad)));
        let cx = f64::from(s.ndc_pos[0]);
        let cy = f64::from(s.ndc_pos[1]);
        // Rotate `(u * local_w, v * local_h)` rigidly in isotropic Y-NDC space FIRST, then divide X
        // by `viewport_aspect` so rotated lens splats remain strictly rectangular in pixel space
        // with zero aspect-ratio parallelogram shear.
        let local_w = f64::from(s.half_extent_ndc[0]);
        let local_h = f64::from(s.half_extent_ndc[1]);
        let aspect = if s.viewport_aspect.is_finite() && s.viewport_aspect > 0.25 {
            f64::from(s.viewport_aspect.clamp(0.5, 4.0))
        } else {
            16.0 / 9.0
        };
        let color = [0.84_f32, 0.91, 0.98, s.alpha.clamp(0.0, 0.14)];
        let melt = if s.melt.is_finite() { s.melt.clamp(0.0, 1.0) } else { 0.0 };
        let packed_style_y = f32::from(s.subuv_tile % 16) + melt * 0.98;
        let style = [mode, packed_style_y];
        let corners = [(-1.0_f64, -1.0_f64), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        for (u, v) in corners {
            let lx = u * local_w;
            let ly = v * local_h;
            let rx = (lx * cr - ly * sr) / aspect;
            let ry = lx * sr + ly * cr;
            push_vertex(
                out,
                [(cx + rx) as f32, (cy + ry) as f32, 0.0],
                [u as f32, v as f32],
                color,
                style,
            );
        }
        count += 1;
    }
    count
}

/// Convenience helper returning packed screen-space vertex bytes and quad count for active
/// `Part_Snow_Screen` camera-lens melting snow splats.
pub fn build_screen_splat_vertices(ambient: &AmbientVfxState, textured: bool) -> (Vec<u8>, usize) {
    let splats = ambient.collect_screen_snow_splats();
    let mut bytes = Vec::with_capacity(splats.len() * 4 * VFX_VERTEX_BYTES);
    let count = build_screen_splat_vertices_into(&splats, textured, &mut bytes);
    (bytes, count)
}

/// Splits `ambient` alpha quads into non-weather procedural quads (`alpha_out`) and cooked SubUV
/// weather sprite quads (`weather_out`, sampling 4×4 `Snow_Flakes_Dif` and 8×4 `Snow_Panner_Dif`
/// with `PSA_Velocity` stretching), returning `(analytic_alpha_quads, weather_subuv_quads, add_quads)`.
#[allow(clippy::too_many_arguments)]
fn build_ambient_vfx_vertices_with_weather_into(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    ambient: &AmbientVfxState,
    use_cooked_weather_subuv: bool,
    alpha_quads_scratch: &mut Vec<AmbientQuad>,
    add_quads_scratch: &mut Vec<AmbientQuad>,
    alpha_out: &mut Vec<u8>,
    weather_out: &mut Vec<u8>,
    add_out: &mut Vec<u8>,
) -> Result<(usize, usize, usize), String> {
    weather_out.clear();
    if !use_cooked_weather_subuv {
        let (a, add) = build_ambient_vfx_vertices_into(
            camera_pos,
            camera_right,
            camera_up,
            ambient,
            alpha_quads_scratch,
            add_quads_scratch,
            alpha_out,
            add_out,
        )?;
        return Ok((a, 0, add));
    }

    alpha_out.clear();
    add_out.clear();
    if !is_finite_3(camera_pos) || !is_finite_3(camera_right) || !is_finite_3(camera_up) {
        return Err("ambient VFX camera vectors must be finite".into());
    }
    let right = normalize_f64([
        f64::from(camera_right[0]),
        f64::from(camera_right[1]),
        f64::from(camera_right[2]),
    ])
    .ok_or_else(|| "ambient VFX camera_right must be non-zero".to_string())?;
    let up = normalize_f64([
        f64::from(camera_up[0]),
        f64::from(camera_up[1]),
        f64::from(camera_up[2]),
    ])
    .ok_or_else(|| "ambient VFX camera_up must be non-zero".to_string())?;

    if ambient.is_empty() {
        return Ok((0, 0, 0));
    }

    let view = CameraViewFilter::from_camera_basis(camera_pos, camera_right, camera_up)
        .with_ads_blend(ambient.ads_blend());
    ambient.collect_quads_for_view_into(&view, alpha_quads_scratch, add_quads_scratch);

    let shape_id = |s: AmbientQuadShape| -> f32 {
        match s {
            AmbientQuadShape::SmokeWisp => SHAPE_SMOKE_WISP,
            AmbientQuadShape::Spark => SHAPE_SPARK,
            AmbientQuadShape::DustMote => SHAPE_DUST_MOTE,
            AmbientQuadShape::HoloWisp => SHAPE_HOLO_WISP,
            AmbientQuadShape::Snowflake => SHAPE_SNOWFLAKE,
            AmbientQuadShape::SnowGust => SHAPE_SNOW_GUST,
            AmbientQuadShape::FlameWisp => SHAPE_FLAME_WISP,
            AmbientQuadShape::Drip => SHAPE_DRIP,
        }
    };

    let mut analytic_alpha = 0usize;
    let mut weather_subuv = 0usize;
    for q in alpha_quads_scratch.iter().take(MAX_AMBIENT_QUADS) {
        if !q.color.iter().all(|v| v.is_finite())
            || q.color[0] < 0.0
            || q.color[1] < 0.0
            || q.color[2] < 0.0
            || q.color[3] <= 0.002
            || q.color[0].max(q.color[1]).max(q.color[2]) <= 0.005
        {
            continue;
        }
        match q.shape {
            AmbientQuadShape::Snowflake => {
                push_billboard_psa_velocity(
                    weather_out,
                    &mut weather_subuv,
                    q.position,
                    q.half_size,
                    right,
                    up,
                    q.roll_rad,
                    q.velocity,
                    q.stretch,
                    q.color,
                    [0.0, q.subuv_frame],
                );
            }
            AmbientQuadShape::SnowGust => {
                push_billboard_psa_velocity(
                    weather_out,
                    &mut weather_subuv,
                    q.position,
                    q.half_size,
                    right,
                    up,
                    q.roll_rad,
                    q.velocity,
                    q.stretch,
                    q.color,
                    [1.0, q.subuv_frame],
                );
            }
            other => {
                push_billboard_psa_velocity(
                    alpha_out,
                    &mut analytic_alpha,
                    q.position,
                    q.half_size,
                    right,
                    up,
                    q.roll_rad,
                    q.velocity,
                    q.stretch,
                    q.color,
                    [shape_id(other), q.phase],
                );
            }
        }
    }

    let add_cap = MAX_AMBIENT_QUADS.saturating_sub(analytic_alpha + weather_subuv);
    let mut add_count = 0usize;
    for q in add_quads_scratch.iter().take(add_cap) {
        if !q.color.iter().all(|v| v.is_finite())
            || q.color[0] < 0.0
            || q.color[1] < 0.0
            || q.color[2] < 0.0
            || q.color[3] <= 0.002
            || q.color[0].max(q.color[1]).max(q.color[2]) <= 0.005
        {
            continue;
        }
        push_billboard_psa_velocity(
            add_out,
            &mut add_count,
            q.position,
            q.half_size,
            right,
            up,
            q.roll_rad,
            q.velocity,
            q.stretch,
            q.color,
            [shape_id(q.shape), q.phase],
        );
    }

    Ok((analytic_alpha, weather_subuv, add_count))
}

fn create_rgba_texture(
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
            bytes_per_row: Some(width.saturating_mul(4)),
            rows_per_image: Some(height),
        },
        size,
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn create_fallback_weather_texture(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

fn build_weather_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    flakes_view: &wgpu::TextureView,
    panner_view: &wgpu::TextureView,
    screen_view: &wgpu::TextureView,
    dissipate_view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("vfx weather subuv textures"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(flakes_view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(panner_view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(screen_view),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(dissipate_view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn upload_weather_tex_or_fallback(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    opt: Option<&CookedWeatherTexture>,
    format: wgpu::TextureFormat,
) -> (wgpu::Texture, wgpu::TextureView, bool) {
    if let Some(tex) = opt
        && tex.is_valid()
    {
        let (t, v) = create_rgba_texture(device, queue, label, tex.width, tex.height, &tex.rgba, format);
        return (t, v, true);
    }
    let (t, v) = create_rgba_texture(device, queue, label, 1, 1, &[255, 255, 255, 255], format);
    (t, v, false)
}

/// Encodes the 192-byte 16-byte-aligned `Globals` uniform buffer shared by `QUAD_SHADER` and
/// `WEATHER_SUBUV_SHADER`, including atmospheric HeightFog, persistent decal sun/sky lighting, and
/// optional soft-particle feathering parameters (all finite-guarded; default structs yield exact
/// identity no-ops).
pub fn encode_quad_globals_full_bytes(
    view_proj: &Mat4,
    camera_pos: [f32; 3],
    fog: &VfxAtmosphereFog,
    decal_lighting: &VfxDecalLighting,
    soft_range_uu: f32,
    soft_near_fade_start_uu: f32,
) -> [u8; GLOBALS_BYTES as usize] {
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    let clean_pos = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let reserved = 0.0_f32;
    let fog_s = fog.sanitized();
    let decal_s = decal_lighting.sanitized();
    let mut out = [0u8; GLOBALS_BYTES as usize];
    let mut idx = 0usize;
    for v in view_proj.cols.iter().flatten() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&clean(*v).to_le_bytes());
        idx += 1;
    }
    for v in [
        // camera_fog_start (offset 64)
        camera_pos[0],
        camera_pos[1],
        camera_pos[2],
        fog_s.start_distance,
        // fog_color_max (offset 80)
        fog_s.color_rgb[0],
        fog_s.color_rgb[1],
        fog_s.color_rgb[2],
        fog_s.max_opacity,
        // fog_params (offset 96)
        fog_s.density,
        fog_s.height_z,
        fog_s.height_falloff,
        fog_s.extinction_distance,
        // flags_decal (offset 112)
        if fog_s.is_slab { 1.0 } else { 0.0 },
        if decal_s.enabled { 1.0 } else { 0.0 },
        decal_s.shadow_visibility,
        decal_s.min_ambient_floor,
        // sun_dir_soft (offset 128)
        decal_s.sun_dir[0],
        decal_s.sun_dir[1],
        decal_s.sun_dir[2],
        clean_pos(soft_range_uu),
        // decal_sun_rgb (offset 144)
        decal_s.sun_color_rgb[0],
        decal_s.sun_color_rgb[1],
        decal_s.sun_color_rgb[2],
        clean_pos(soft_near_fade_start_uu),
        // decal_sky_rgb (offset 160)
        decal_s.sky_color_rgb[0],
        decal_s.sky_color_rgb[1],
        decal_s.sky_color_rgb[2],
        reserved,
        // decal_ground_rgb (offset 176)
        decal_s.ground_color_rgb[0],
        decal_s.ground_color_rgb[1],
        decal_s.ground_color_rgb[2],
        reserved,
    ] {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&clean(v).to_le_bytes());
        idx += 1;
    }
    out
}

#[allow(dead_code)]
fn encode_quad_globals_bytes(view_proj: &Mat4) -> [u8; GLOBALS_BYTES as usize] {
    let origin = [0.0_f32; 3];
    let default_fog = VfxAtmosphereFog::default();
    let default_decal = VfxDecalLighting::default();
    encode_quad_globals_full_bytes(view_proj, origin, &default_fog, &default_decal, 0.0_f32, 0.0_f32)
}

/// Encodes the 176-byte 16-byte-aligned `PhaselockUniform` buffer including atmospheric HeightFog
/// parameters (finite-guarded; default [`VfxAtmosphereFog`] yields exact `T = 1.0` identity).
pub fn encode_phaselock_uniform_full_bytes(
    view_proj: &Mat4,
    camera_pos: [f32; 3],
    orb: &PhaselockOrb,
    anim: &PhaselockAnimState,
    fog: &VfxAtmosphereFog,
    soft_range_uu: f32,
) -> [u8; PHASELOCK_UNIFORM_BYTES as usize] {
    let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
    let clean_pos = |v: f32| if v.is_finite() && v > 0.0 { v } else { 0.0 };
    let reserved = 0.0_f32;
    let fog_s = fog.sanitized();
    let mut out = [0u8; PHASELOCK_UNIFORM_BYTES as usize];
    let mut idx = 0usize;
    for v in view_proj.cols.iter().flatten() {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&clean(*v).to_le_bytes());
        idx += 1;
    }
    for v in [
        orb.position[0],
        orb.position[1],
        orb.position[2],
        anim.effective_radius,
        camera_pos[0],
        camera_pos[1],
        camera_pos[2],
        anim.sim_time,
        orb.color[0],
        orb.color[1],
        orb.color[2],
        anim.alpha,
        anim.scale_in,
        anim.fade_out,
        anim.sphere_collapse,
        anim.pulse,
        // fog_color_max (offset 128)
        fog_s.color_rgb[0],
        fog_s.color_rgb[1],
        fog_s.color_rgb[2],
        fog_s.max_opacity,
        // fog_params (offset 144)
        fog_s.density,
        fog_s.height_z,
        fog_s.height_falloff,
        fog_s.extinction_distance,
        // fog_extra (offset 160)
        fog_s.start_distance,
        if fog_s.is_slab { 1.0 } else { 0.0 },
        clean_pos(soft_range_uu),
        reserved,
    ] {
        out[idx * 4..idx * 4 + 4].copy_from_slice(&clean(v).to_le_bytes());
        idx += 1;
    }
    out
}

#[allow(dead_code)]
fn encode_phaselock_uniform_bytes(
    view_proj: &Mat4,
    camera_pos: [f32; 3],
    orb: &PhaselockOrb,
    anim: &PhaselockAnimState,
) -> [u8; PHASELOCK_UNIFORM_BYTES as usize] {
    let default_fog = VfxAtmosphereFog::default();
    encode_phaselock_uniform_full_bytes(view_proj, camera_pos, orb, anim, &default_fog, 0.0_f32)
}

/// Appends horizontal ground-plane directional contact shadow ellipses into an alpha-blended VFX
/// vertex byte buffer (strictly capped at [`MAX_AMBIENT_QUADS`]).
fn append_ground_shadow_vertices(
    alpha_bytes: &mut Vec<u8>,
    alpha_quads: &mut usize,
    shadows: &[GroundShadowVisual],
) {
    // At the particle cap, surrender the last (lowest priority) ambient quads
    // instead of dropping every actor shadow during dense weather.
    let reserve = shadows
        .iter()
        .filter(|s| s.is_valid())
        .take(MAX_AMBIENT_QUADS)
        .count();
    *alpha_quads = (*alpha_quads).min(MAX_AMBIENT_QUADS - reserve);
    alpha_bytes.truncate(*alpha_quads * 4 * VFX_VERTEX_BYTES);
    for sh in shadows {
        if *alpha_quads >= MAX_AMBIENT_QUADS {
            break;
        }
        if !sh.is_valid() {
            continue;
        }
        let len_sq = f64::from(sh.dir_xy[0]) * f64::from(sh.dir_xy[0])
            + f64::from(sh.dir_xy[1]) * f64::from(sh.dir_xy[1]);
        let (dx, dy) = if len_sq > 1e-8 {
            let inv = 1.0 / sqrt_f64(len_sq);
            (f64::from(sh.dir_xy[0]) * inv, f64::from(sh.dir_xy[1]) * inv)
        } else {
            (1.0, 0.0)
        };
        let major_axis = [dx, dy, 0.0];
        let minor_axis = [-dy, dx, 0.0];
        let r_maj = f64::from(sh.radius_major_uu.clamp(4.0, 260.0));
        let r_min = f64::from(sh.radius_minor_uu.clamp(4.0, 180.0));
        let c = [
            f64::from(sh.center[0]),
            f64::from(sh.center[1]),
            f64::from(sh.center[2]),
        ];
        let color = [
            sh.color_rgb[0].clamp(0.0, 1.0),
            sh.color_rgb[1].clamp(0.0, 1.0),
            sh.color_rgb[2].clamp(0.0, 1.0),
            sh.opacity.clamp(0.0, 0.85),
        ];
        let style = [SHAPE_GROUND_SHADOW, 0.0];
        let corners = [(-1.0f64, -1.0f64), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        let corner_positions: [[f32; 3]; 4] = corners.map(|(u, v)| {
            [
                (c[0] + major_axis[0] * (u * r_maj) + minor_axis[0] * (v * r_min)) as f32,
                (c[1] + major_axis[1] * (u * r_maj) + minor_axis[1] * (v * r_min)) as f32,
                c[2] as f32,
            ]
        });
        if !corner_positions.iter().all(|p| is_finite_3(*p)) {
            continue;
        }
        for ((u, v), pos) in corners.into_iter().zip(corner_positions) {
            push_vertex(alpha_bytes, pos, [u as f32, v as f32], color, style);
        }
        *alpha_quads += 1;
    }
}

/// Appends un-inked additive optical glow flare billboards into an additive VFX vertex buffer
/// (strictly capped at [`MAX_AMBIENT_QUADS`]).
fn append_glow_flare_vertices(
    add_bytes: &mut Vec<u8>,
    add_quads: &mut usize,
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    flares: &[GlowFlareVisual],
) -> Result<(), String> {
    if flares.is_empty() {
        return Ok(());
    }
    let right = normalize_f64([
        f64::from(camera_right[0]),
        f64::from(camera_right[1]),
        f64::from(camera_right[2]),
    ])
    .ok_or_else(|| "VFX camera_right must be non-zero".to_string())?;
    let up = normalize_f64([
        f64::from(camera_up[0]),
        f64::from(camera_up[1]),
        f64::from(camera_up[2]),
    ])
    .ok_or_else(|| "VFX camera_up must be non-zero".to_string())?;
    for f in flares {
        if *add_quads >= MAX_AMBIENT_QUADS {
            break;
        }
        if !f.is_valid() {
            continue;
        }
        push_billboard(
            add_bytes,
            add_quads,
            f.position,
            f.radius_uu.clamp(1.0, 120.0),
            right,
            up,
            0.0,
            [
                f.color_rgb[0].clamp(0.0, 12.0),
                f.color_rgb[1].clamp(0.0, 12.0),
                f.color_rgb[2].clamp(0.0, 12.0),
                f.alpha.clamp(0.0, 1.0),
            ],
            [SHAPE_BEACON_FLARE, 0.0],
        );
    }
    Ok(())
}

/// Appends subtle additive volumetric eye spotlight cone quads into an additive VFX vertex buffer
/// (strictly capped at [`MAX_AMBIENT_QUADS`], drawn in Wave 8B's `post_ink_translucent` pass so
/// sky-depth fog and comic ink outlines never crush the beam; **UNVERIFIED** host presentation).
fn append_eye_spotlight_cone_vertices(
    add_bytes: &mut Vec<u8>,
    add_quads: &mut usize,
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    cones: &[EyeSpotlightConeVisual],
) -> Result<usize, String> {
    if cones.is_empty() {
        return Ok(0);
    }
    if !is_finite_3(camera_pos) || !is_finite_3(camera_right) || !is_finite_3(camera_up) {
        return Err("VFX spotlight cone camera vectors must be finite".into());
    }
    let cam = [
        f64::from(camera_pos[0]),
        f64::from(camera_pos[1]),
        f64::from(camera_pos[2]),
    ];
    let right = normalize_f64([
        f64::from(camera_right[0]),
        f64::from(camera_right[1]),
        f64::from(camera_right[2]),
    ])
    .ok_or_else(|| "VFX camera_right must be non-zero".to_string())?;
    let up = normalize_f64([
        f64::from(camera_up[0]),
        f64::from(camera_up[1]),
        f64::from(camera_up[2]),
    ])
    .ok_or_else(|| "VFX camera_up must be non-zero".to_string())?;

    let mut emitted = 0usize;
    for cone in cones {
        if *add_quads >= MAX_AMBIENT_QUADS {
            break;
        }
        if !cone.is_valid() {
            continue;
        }
        let Some(fwd) = normalize_f64([
            f64::from(cone.forward[0]),
            f64::from(cone.forward[1]),
            f64::from(cone.forward[2]),
        ]) else {
            continue;
        };
        let len = f64::from(cone.length_uu.clamp(8.0, 1200.0));
        let half_ang = f64::from(cone.half_angle_rad.clamp(0.02, 1.35));
        let tan_a = tan_f64(half_ang);
        if !tan_a.is_finite() || tan_a <= 0.0 {
            continue;
        }
        let r_near = (len * tan_a * 0.08).clamp(2.2, 8.0);
        let r_far = (len * tan_a).clamp(r_near + 2.0, 480.0);
        let apex = [
            f64::from(cone.origin[0]),
            f64::from(cone.origin[1]),
            f64::from(cone.origin[2]),
        ];
        let far_pt = [
            apex[0] + fwd[0] * len,
            apex[1] + fwd[1] * len,
            apex[2] + fwd[2] * len,
        ];
        let mid = [
            (apex[0] + far_pt[0]) * 0.5,
            (apex[1] + far_pt[1]) * 0.5,
            (apex[2] + far_pt[2]) * 0.5,
        ];
        let to_cam = [cam[0] - mid[0], cam[1] - mid[1], cam[2] - mid[2]];
        let side = normalize_f64(cross(fwd, to_cam))
            .or_else(|| normalize_f64(cross(fwd, up)))
            .or_else(|| normalize_f64(cross(fwd, right)))
            .unwrap_or(right);
        let Some(color) = sanitize_glow_color([
            cone.color_rgba[0].clamp(0.0, 8.0),
            cone.color_rgba[1].clamp(0.0, 8.0),
            cone.color_rgba[2].clamp(0.0, 8.0),
            cone.color_rgba[3].clamp(0.0, 1.0),
        ]) else {
            continue;
        };
        let style = [SHAPE_SPOTLIGHT_CONE, 0.0];
        let pt = |base: [f64; 3], radius: f64, sign: f64| -> [f32; 3] {
            [
                (base[0] + side[0] * (radius * sign)) as f32,
                (base[1] + side[1] * (radius * sign)) as f32,
                (base[2] + side[2] * (radius * sign)) as f32,
            ]
        };
        let corners = [
            (pt(apex, r_near, -1.0), [-1.0_f32, -1.0_f32]),
            (pt(apex, r_near, 1.0), [1.0, -1.0]),
            (pt(far_pt, r_far, 1.0), [1.0, 1.0]),
            (pt(far_pt, r_far, -1.0), [-1.0, 1.0]),
        ];
        if corners.iter().any(|(p, _)| !is_finite_3(*p)) {
            continue;
        }
        for (p, uv) in corners {
            push_vertex(add_bytes, p, uv, color, style);
        }
        *add_quads += 1;
        emitted += 1;
    }
    Ok(emitted)
}

/// Deterministically builds little-endian GPU vertex bytes and quad count for additive volumetric
/// eye spotlight cones (strictly capped at [`MAX_AMBIENT_QUADS`]; **UNVERIFIED** host presentation).
pub fn build_eye_spotlight_cone_vertices(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    cones: &[EyeSpotlightConeVisual],
) -> Result<(Vec<u8>, usize), String> {
    let mut bytes = Vec::with_capacity(cones.len().min(MAX_AMBIENT_QUADS) * 4 * VFX_VERTEX_BYTES);
    let mut quads = 0usize;
    let emitted = append_eye_spotlight_cone_vertices(
        &mut bytes,
        &mut quads,
        camera_pos,
        camera_right,
        camera_up,
        cones,
    )?;
    Ok((bytes, emitted))
}

/// Self-contained `wgpu 30.0.1` renderer for glowing 3D VFX drawn inside the scene's reverse-Z render pass
/// (quad tracers/muzzle/sparks + procedural 3D Phaselock vortex mesh).
pub struct VfxRenderer {
    quad_pipeline: wgpu::RenderPipeline,
    alpha_quad_pipeline: wgpu::RenderPipeline,
    quad_globals: wgpu::Buffer,
    quad_globals_group: wgpu::BindGroup,
    quad_vertex_buffer: wgpu::Buffer,
    quad_index_buffer: wgpu::Buffer,
    active_quad_index_count: u32,
    combat_alpha_vertex_buffer: wgpu::Buffer,
    active_combat_alpha_index_count: u32,
    decal_vertex_buffer: wgpu::Buffer,
    active_decal_index_count: u32,
    ambient_alpha_vertex_buffer: wgpu::Buffer,
    ambient_add_vertex_buffer: wgpu::Buffer,
    active_ambient_alpha_index_count: u32,
    active_ambient_add_index_count: u32,
    active_eye_cone_quad_count: usize,

    weather_world_pipeline: wgpu::RenderPipeline,
    weather_screen_pipeline: wgpu::RenderPipeline,
    weather_tex_layout: wgpu::BindGroupLayout,
    weather_sampler: wgpu::Sampler,
    weather_tex_group: wgpu::BindGroup,
    _weather_flakes_tex: wgpu::Texture,
    _weather_panner_tex: wgpu::Texture,
    _weather_screen_tex: wgpu::Texture,
    _weather_dissipate_tex: wgpu::Texture,
    has_cooked_weather_textures: bool,
    has_cooked_screen_textures: bool,
    weather_alpha_vertex_buffer: wgpu::Buffer,
    active_weather_alpha_index_count: u32,
    screen_splat_vertex_buffer: wgpu::Buffer,
    active_screen_splat_index_count: u32,

    phaselock_pipeline: wgpu::RenderPipeline,
    phaselock_uniform: wgpu::Buffer,
    phaselock_group: wgpu::BindGroup,
    phaselock_vertex_buffer: wgpu::Buffer,
    phaselock_index_buffer: wgpu::Buffer,
    phaselock_index_count: u32,
    phaselock_vertex_count: usize,
    phaselock_active: bool,

    // Pre-allocated CPU staging scratch buffers reused across frames (zero per-frame heap churn).
    quad_scratch: Vec<u8>,
    combat_alpha_scratch: Vec<u8>,
    decal_scratch: Vec<u8>,
    ambient_alpha_scratch: Vec<u8>,
    ambient_add_scratch: Vec<u8>,
    weather_alpha_scratch: Vec<u8>,
    screen_splat_scratch: Vec<u8>,
    screen_splats_list: Vec<ScreenSnowSplat>,
    ambient_alpha_quads: Vec<AmbientQuad>,
    ambient_add_quads: Vec<AmbientQuad>,

    // Wave 38 atmospheric HeightFog, surface decal sun/sky lighting, and soft-particle state
    // (defaulting to disabled/identity so existing callers observe zero behavior change).
    atmosphere_fog: VfxAtmosphereFog,
    decal_lighting: VfxDecalLighting,
    soft_particle_range_uu: f32,
    soft_near_fade_start_uu: f32,
}

impl VfxRenderer {
    /// Creates both the quad VFX pipeline and the procedural 3D Phaselock vortex pipeline for `format`
    /// targets with reverse-Z `Depth32Float` depth testing (depth-write OFF, additive blending).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self, String> {
        if !supports_scene_target(format) {
            return Err(format!(
                "VFX renderer targets 8-bit RGBA/BGRA or HDR Rgba16Float formats, not {format:?}"
            ));
        }

        // 1. Quad VFX pipeline (tracers, muzzle flashes, sparks).
        let quad_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vfx quad shader"),
            source: wgpu::ShaderSource::Wgsl(QUAD_SHADER.into()),
        });

        let quad_globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let quad_globals_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("vfx globals"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
        let quad_globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx globals"),
            layout: &quad_globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: quad_globals.as_entire_binding(),
            }],
        });

        let quad_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("vfx quad pipeline"),
                bind_group_layouts: &[Some(&quad_globals_layout)],
                immediate_size: 0,
            });

        let additive_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };

        let quad_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vfx quad pipeline"),
            layout: Some(&quad_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &quad_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VFX_VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32x2
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: FRONT_FACE,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &quad_shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(additive_blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let alpha_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::SrcAlpha,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };

        let alpha_quad_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vfx alpha smoke quad pipeline"),
            layout: Some(&quad_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &quad_shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: VFX_VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x2,
                        2 => Float32x4,
                        3 => Float32x2
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: FRONT_FACE,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &quad_shader,
                entry_point: Some("fs_alpha"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(alpha_blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let quad_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx quad vertices"),
            size: (MAX_VFX_VERTICES * VFX_VERTEX_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let combat_alpha_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx combat alpha quad vertices"),
            size: (MAX_VFX_VERTICES * VFX_VERTEX_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let decal_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx impact decal vertices"),
            size: (MAX_IMPACT_DECALS * 4 * VFX_VERTEX_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let ambient_buf_bytes = (MAX_AMBIENT_QUADS * 4 * VFX_VERTEX_BYTES) as u64;
        let ambient_alpha_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx ambient alpha quad vertices"),
            size: ambient_buf_bytes,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ambient_add_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx ambient additive quad vertices"),
            size: ambient_buf_bytes,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let weather_alpha_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx weather subuv quad vertices"),
            size: ambient_buf_bytes,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let screen_splat_vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx screen snow splat vertices"),
            size: (MAX_SCREEN_SNOW_SPLATS * 4 * VFX_VERTEX_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let weather_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vfx weather subuv shader"),
            source: wgpu::ShaderSource::Wgsl(WEATHER_SUBUV_SHADER.into()),
        });
        let weather_tex_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("vfx weather subuv textures"),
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
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
        let weather_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("vfx weather subuv sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });
        let (weather_flakes_tex, weather_flakes_view) = create_fallback_weather_texture(
            device,
            "vfx snow_flakes fallback",
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let (weather_panner_tex, weather_panner_view) = create_fallback_weather_texture(
            device,
            "vfx snow_panner fallback",
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let (weather_screen_tex, weather_screen_view) = create_fallback_weather_texture(
            device,
            "vfx snow_screen fallback",
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let (weather_dissipate_tex, weather_dissipate_view) = create_fallback_weather_texture(
            device,
            "vfx snow_dissipate fallback",
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let weather_tex_group = build_weather_bind_group(
            device,
            &weather_tex_layout,
            &weather_flakes_view,
            &weather_panner_view,
            &weather_screen_view,
            &weather_dissipate_view,
            &weather_sampler,
        );
        let weather_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("vfx weather subuv pipeline"),
                bind_group_layouts: &[Some(&quad_globals_layout), Some(&weather_tex_layout)],
                immediate_size: 0,
            });
        let weather_world_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("vfx weather subuv world pipeline"),
                layout: Some(&weather_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &weather_shader,
                    entry_point: Some("vs_world"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VFX_VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3,
                            1 => Float32x2,
                            2 => Float32x4,
                            3 => Float32x2
                        ],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &weather_shader,
                    entry_point: Some("fs_weather"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(alpha_blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        let weather_screen_pipeline =
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("vfx weather screen splat pipeline"),
                layout: Some(&weather_pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &weather_shader,
                    entry_point: Some("vs_screen"),
                    compilation_options: Default::default(),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VFX_VERTEX_BYTES as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![
                            0 => Float32x3,
                            1 => Float32x2,
                            2 => Float32x4,
                            3 => Float32x2
                        ],
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    front_face: FRONT_FACE,
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &weather_shader,
                    entry_point: Some("fs_screen_splat"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(alpha_blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });

        let mut quad_indices = Vec::with_capacity(MAX_VFX_INDICES * 4);
        for q in 0..MAX_VFX_QUADS as u32 {
            let base = q * 4;
            for idx in [base, base + 1, base + 2, base, base + 2, base + 3] {
                quad_indices.extend_from_slice(&idx.to_le_bytes());
            }
        }
        let quad_index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vfx quad indices"),
            contents: &quad_indices,
            usage: wgpu::BufferUsages::INDEX,
        });

        // 2. Procedural 3D Phaselock vortex pipeline (inner sphere + 2 counter-rotating rings + outer bubble).
        let phaselock_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vfx phaselock 3d shader"),
            source: wgpu::ShaderSource::Wgsl(PHASELOCK_SHADER.into()),
        });

        let phaselock_uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx phaselock 3d uniform"),
            size: PHASELOCK_UNIFORM_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let phaselock_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("vfx phaselock 3d uniform"),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                }],
            });
        let phaselock_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx phaselock 3d uniform"),
            layout: &phaselock_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: phaselock_uniform.as_entire_binding(),
            }],
        });

        let phaselock_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("vfx phaselock 3d pipeline"),
                bind_group_layouts: &[Some(&phaselock_layout)],
                immediate_size: 0,
            });

        let phaselock_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vfx phaselock 3d pipeline"),
            layout: Some(&phaselock_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &phaselock_shader,
                entry_point: Some("vs_phaselock"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: PHASELOCK_VERTEX_BYTES as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![
                        0 => Float32x3,
                        1 => Float32x3,
                        2 => Float32x2,
                        3 => Float32
                    ],
                })],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: FRONT_FACE,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &phaselock_shader,
                entry_point: Some("fs_phaselock"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(additive_blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let mesh = build_phaselock_vortex_mesh();
        let phaselock_vertex_buffer =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("vfx phaselock 3d vertices"),
                contents: &mesh.vertices,
                usage: wgpu::BufferUsages::VERTEX,
            });
        let mut pl_idx_bytes = Vec::with_capacity(mesh.indices.len() * 4);
        for idx in &mesh.indices {
            pl_idx_bytes.extend_from_slice(&idx.to_le_bytes());
        }
        let phaselock_index_buffer =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("vfx phaselock 3d indices"),
                contents: &pl_idx_bytes,
                usage: wgpu::BufferUsages::INDEX,
            });

        Ok(Self {
            quad_pipeline,
            alpha_quad_pipeline,
            quad_globals,
            quad_globals_group,
            quad_vertex_buffer,
            quad_index_buffer,
            active_quad_index_count: 0,
            combat_alpha_vertex_buffer,
            active_combat_alpha_index_count: 0,
            decal_vertex_buffer,
            active_decal_index_count: 0,
            ambient_alpha_vertex_buffer,
            ambient_add_vertex_buffer,
            active_ambient_alpha_index_count: 0,
            active_ambient_add_index_count: 0,
            active_eye_cone_quad_count: 0,
            weather_world_pipeline,
            weather_screen_pipeline,
            weather_tex_layout,
            weather_sampler,
            weather_tex_group,
            _weather_flakes_tex: weather_flakes_tex,
            _weather_panner_tex: weather_panner_tex,
            _weather_screen_tex: weather_screen_tex,
            _weather_dissipate_tex: weather_dissipate_tex,
            has_cooked_weather_textures: false,
            has_cooked_screen_textures: false,
            weather_alpha_vertex_buffer,
            active_weather_alpha_index_count: 0,
            screen_splat_vertex_buffer,
            active_screen_splat_index_count: 0,
            phaselock_pipeline,
            phaselock_uniform,
            phaselock_group,
            phaselock_vertex_buffer,
            phaselock_index_buffer,
            phaselock_index_count: u32::try_from(mesh.index_count).unwrap_or(0),
            phaselock_vertex_count: mesh.vertex_count,
            phaselock_active: false,
            quad_scratch: Vec::with_capacity(MAX_VFX_VERTICES * VFX_VERTEX_BYTES),
            combat_alpha_scratch: Vec::with_capacity(MAX_VFX_VERTICES * VFX_VERTEX_BYTES),
            decal_scratch: Vec::with_capacity(MAX_IMPACT_DECALS * 4 * VFX_VERTEX_BYTES),
            ambient_alpha_scratch: Vec::with_capacity(MAX_AMBIENT_QUADS * 4 * VFX_VERTEX_BYTES),
            ambient_add_scratch: Vec::with_capacity(MAX_AMBIENT_QUADS * 4 * VFX_VERTEX_BYTES),
            weather_alpha_scratch: Vec::with_capacity(MAX_AMBIENT_QUADS * 4 * VFX_VERTEX_BYTES),
            screen_splat_scratch: Vec::with_capacity(MAX_SCREEN_SNOW_SPLATS * 4 * VFX_VERTEX_BYTES),
            screen_splats_list: Vec::with_capacity(MAX_SCREEN_SNOW_SPLATS),
            ambient_alpha_quads: Vec::with_capacity(MAX_AMBIENT_QUADS),
            ambient_add_quads: Vec::with_capacity(MAX_AMBIENT_QUADS),
            atmosphere_fog: VfxAtmosphereFog::default(),
            decal_lighting: VfxDecalLighting::default(),
            soft_particle_range_uu: 0.0,
            soft_near_fade_start_uu: 0.0,
        })
    }

    /// Configures atmospheric HeightFog parameters applied to world-space additive VFX, alpha-blended
    /// VFX/weather/decals, and the 3D Phaselock vortex. Passing [`VfxAtmosphereFog::default()`]
    /// restores exact identity (`T = 1.0`).
    pub fn set_atmosphere_fog(&mut self, fog: VfxAtmosphereFog) {
        self.atmosphere_fog = fog.sanitized();
    }

    /// Returns the currently configured atmospheric HeightFog parameters.
    pub fn atmosphere_fog(&self) -> VfxAtmosphereFog {
        self.atmosphere_fog
    }

    /// Configures local sun/sky hemisphere lighting and directional shadow visibility for persistent
    /// surface decals (`BulletHole`, `ScorchRing`, `BloodSplat`, `IceCrack`, `SnowFootprint`;
    /// **UNVERIFIED** host-side tuning). Passing [`VfxDecalLighting::default()`] restores exact
    /// identity (`[1.0, 1.0, 1.0]`).
    pub fn set_decal_lighting(&mut self, lighting: VfxDecalLighting) {
        self.decal_lighting = lighting.sanitized();
    }

    /// Returns the currently configured surface decal lighting parameters.
    pub fn decal_lighting(&self) -> VfxDecalLighting {
        self.decal_lighting
    }

    /// Configures optional soft-particle feathering range (`soft_range_uu`) and camera-near fade start
    /// (`near_fade_start_uu`, **UNVERIFIED** host approximation). Values `<= 0.0` or non-finite disable
    /// soft-particle fading cleanly (exact `1.0` identity).
    pub fn set_soft_particle_range(&mut self, soft_range_uu: f32, near_fade_start_uu: f32) {
        self.soft_particle_range_uu = if soft_range_uu.is_finite() && soft_range_uu > 0.0 { soft_range_uu } else { 0.0 };
        self.soft_near_fade_start_uu = if near_fade_start_uu.is_finite() && near_fade_start_uu > 0.0 { near_fade_start_uu } else { 0.0 };
    }

    /// Returns the currently configured soft-particle feathering range in uu (`0.0` = disabled).
    pub fn soft_particle_range_uu(&self) -> f32 {
        self.soft_particle_range_uu
    }

    /// Uploads cooked `Glacial_P.upk` Cascade SubUV weather textures (`Snow_Flakes_Dif` 4×4,
    /// `Snow_Panner_Dif` 8×4, `Snow_FlakesScreen_Dif` 4×4, `Snow_Dissipate_Mask`) to GPU texture
    /// bindings so snowflakes, blowing snow gusts, and `Part_Snow_Screen` camera-lens splats sample
    /// real cooked textures (falling back automatically to analytic quads when absent).
    ///
    /// Returns the number of cooked textures uploaded (`0..=4`).
    pub fn upload_cooked_weather_textures(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        textures: &CookedGlacialWeatherTextures,
    ) -> usize {
        let (flakes_tex, flakes_view, has_flakes) = upload_weather_tex_or_fallback(
            device,
            queue,
            "vfx Snow_Flakes_Dif",
            textures.snow_flakes.as_ref(),
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let (panner_tex, panner_view, has_panner) = upload_weather_tex_or_fallback(
            device,
            queue,
            "vfx Snow_Panner_Dif",
            textures.snow_panner.as_ref(),
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let (screen_tex, screen_view, has_screen) = upload_weather_tex_or_fallback(
            device,
            queue,
            "vfx Snow_FlakesScreen_Dif",
            textures.snow_screen.as_ref(),
            wgpu::TextureFormat::Rgba8UnormSrgb,
        );
        let (diss_tex, diss_view, has_diss) = upload_weather_tex_or_fallback(
            device,
            queue,
            "vfx Snow_Dissipate_Mask",
            textures.snow_dissipate_mask.as_ref(),
            wgpu::TextureFormat::Rgba8Unorm,
        );
        self.weather_tex_group = build_weather_bind_group(
            device,
            &self.weather_tex_layout,
            &flakes_view,
            &panner_view,
            &screen_view,
            &diss_view,
            &self.weather_sampler,
        );
        self._weather_flakes_tex = flakes_tex;
        self._weather_panner_tex = panner_tex;
        self._weather_screen_tex = screen_tex;
        self._weather_dissipate_tex = diss_tex;
        self.has_cooked_weather_textures = has_flakes && has_panner;
        self.has_cooked_screen_textures = has_screen && has_diss;
        usize::from(has_flakes)
            + usize::from(has_panner)
            + usize::from(has_screen)
            + usize::from(has_diss)
    }

    /// True when cooked `Snow_Flakes_Dif` and `Snow_Panner_Dif` SubUV weather atlases are uploaded.
    pub fn has_cooked_weather_textures(&self) -> bool {
        self.has_cooked_weather_textures
    }

    /// True when cooked `Snow_FlakesScreen_Dif` and `Snow_Dissipate_Mask` lens splat textures are uploaded.
    pub fn has_cooked_screen_textures(&self) -> bool {
        self.has_cooked_screen_textures
    }

    /// Number of active cooked SubUV weather sprite quads staged for [`Self::draw`].
    pub fn active_weather_subuv_quad_count(&self) -> usize {
        (self.active_weather_alpha_index_count / 6) as usize
    }

    /// Number of active `Part_Snow_Screen` camera-lens snow splat quads staged for [`Self::draw`].
    pub fn active_screen_splat_quad_count(&self) -> usize {
        (self.active_screen_splat_index_count / 6) as usize
    }

    /// Number of active quad VFX (tracers, muzzle flashes, sparks) currently staged for [`Self::draw`].
    pub fn active_quad_count(&self) -> usize {
        (self.active_quad_index_count / 6) as usize
    }

    /// Number of active alpha-blended surface impact & rocket smoke quads currently staged for [`Self::draw`].
    pub fn active_combat_alpha_quad_count(&self) -> usize {
        (self.active_combat_alpha_index_count / 6) as usize
    }

    /// Number of active persistent surface impact decal quads currently staged for [`Self::draw`].
    pub fn active_impact_decal_count(&self) -> usize {
        (self.active_decal_index_count / 6) as usize
    }

    /// Number of active alpha-blended ambient steam/smoke quads currently staged for [`Self::draw`].
    pub fn active_ambient_alpha_quad_count(&self) -> usize {
        (self.active_ambient_alpha_index_count / 6) as usize
    }

    /// Number of active additive ambient quads (sparks, dust motes, hologram wisps, flares, eye cones)
    /// currently staged for [`Self::draw`].
    pub fn active_ambient_additive_quad_count(&self) -> usize {
        (self.active_ambient_add_index_count / 6) as usize
    }

    /// Number of active additive volumetric eye spotlight cone quads currently staged for [`Self::draw`].
    pub fn active_eye_cone_quad_count(&self) -> usize {
        self.active_eye_cone_quad_count
    }

    /// True when the 3D Phaselock vortex mesh is staged for [`Self::draw`].
    pub fn has_active_phaselock(&self) -> bool {
        self.phaselock_active
    }

    /// `(vertex_count, index_count)` of the static procedural 3D Phaselock vortex mesh.
    pub fn phaselock_mesh_counts(&self) -> (usize, usize) {
        (self.phaselock_vertex_count, self.phaselock_index_count as usize)
    }

    /// Validates camera parameters, stages quad VFX vertices and the 3D Phaselock vortex uniform on the GPU,
    /// and returns the total number of active staged draw items (`quad_count + 1` when 3D Phaselock is active,
    /// `0` when `state` is empty).
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        queue: &wgpu::Queue,
        view_proj: &Mat4,
        camera_pos: [f32; 3],
        camera_right: [f32; 3],
        camera_up: [f32; 3],
        state: &VfxState,
    ) -> Result<usize, String> {
        self.update_with_ambient(queue, view_proj, camera_pos, camera_right, camera_up, state, None)
    }

    /// Like [`Self::update`], additionally staging bounded alpha-blended steam/smoke wisps and HDR additive
    /// ambient particles from `ambient` with zero per-frame GPU buffer reallocation.
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_ambient(
        &mut self,
        queue: &wgpu::Queue,
        view_proj: &Mat4,
        camera_pos: [f32; 3],
        camera_right: [f32; 3],
        camera_up: [f32; 3],
        state: &VfxState,
        ambient: Option<&AmbientVfxState>,
    ) -> Result<usize, String> {
        self.update_with_ambient_and_actor_fx(
            queue,
            view_proj,
            camera_pos,
            camera_right,
            camera_up,
            state,
            ambient,
            &[],
            &[],
        )
    }

    /// Like [`Self::update_with_ambient`], additionally staging un-inked additive optical glow flares
    /// (e.g. Claptrap's antenna beacon aura) and directional ground contact shadows into the existing
    /// alpha and additive VFX vertex buffers with zero GPU reallocation.
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_ambient_and_actor_fx(
        &mut self,
        queue: &wgpu::Queue,
        view_proj: &Mat4,
        camera_pos: [f32; 3],
        camera_right: [f32; 3],
        camera_up: [f32; 3],
        state: &VfxState,
        ambient: Option<&AmbientVfxState>,
        glow_flares: &[GlowFlareVisual],
        ground_shadows: &[GroundShadowVisual],
    ) -> Result<usize, String> {
        self.update_with_ambient_actor_fx_and_cones(
            queue,
            view_proj,
            camera_pos,
            camera_right,
            camera_up,
            state,
            ambient,
            glow_flares,
            ground_shadows,
            &[],
        )
    }

    /// Like [`Self::update_with_ambient_and_actor_fx`], additionally staging subtle additive
    /// volumetric Claptrap eye spotlight cones (`eye_cones`) into the additive VFX buffer drawn
    /// inside Wave 8B's `post_ink_translucent` pass (zero GPU reallocation; **UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub fn update_with_ambient_actor_fx_and_cones(
        &mut self,
        queue: &wgpu::Queue,
        view_proj: &Mat4,
        camera_pos: [f32; 3],
        camera_right: [f32; 3],
        camera_up: [f32; 3],
        state: &VfxState,
        ambient: Option<&AmbientVfxState>,
        glow_flares: &[GlowFlareVisual],
        ground_shadows: &[GroundShadowVisual],
        eye_cones: &[EyeSpotlightConeVisual],
    ) -> Result<usize, String> {
        if !view_proj.is_finite() {
            return Err("VFX view_proj matrix is not finite".into());
        }
        let quad_count = build_vfx_vertices_into(
            camera_pos,
            camera_right,
            camera_up,
            state,
            &mut self.quad_scratch,
        )?;
        let combat_alpha_quads = build_combat_alpha_vfx_vertices_into(
            camera_pos,
            camera_right,
            camera_up,
            state,
            &mut self.combat_alpha_scratch,
        )?;
        let decal_quads = build_impact_decal_vertices_into(state, &mut self.decal_scratch);

        let mat_bytes = encode_quad_globals_full_bytes(
            view_proj,
            camera_pos,
            &self.atmosphere_fog,
            &self.decal_lighting,
            self.soft_particle_range_uu,
            self.soft_near_fade_start_uu,
        );
        queue.write_buffer(&self.quad_globals, 0, &mat_bytes);
        if !self.quad_scratch.is_empty() {
            queue.write_buffer(&self.quad_vertex_buffer, 0, &self.quad_scratch);
        }
        self.active_quad_index_count = u32::try_from(quad_count * 6).unwrap_or(0);
        if !self.combat_alpha_scratch.is_empty() {
            queue.write_buffer(&self.combat_alpha_vertex_buffer, 0, &self.combat_alpha_scratch);
        }
        self.active_combat_alpha_index_count = u32::try_from(combat_alpha_quads * 6).unwrap_or(0);
        if !self.decal_scratch.is_empty() {
            queue.write_buffer(&self.decal_vertex_buffer, 0, &self.decal_scratch);
        }
        self.active_decal_index_count = u32::try_from(decal_quads * 6).unwrap_or(0);

        self.ambient_alpha_scratch.clear();
        self.ambient_add_scratch.clear();
        self.weather_alpha_scratch.clear();
        self.screen_splat_scratch.clear();
        let (mut alpha_n, weather_subuv_n, mut add_n, screen_splat_n) = if let Some(amb) = ambient {
            let (a_n, w_n, ad_n) = if !amb.is_empty() {
                build_ambient_vfx_vertices_with_weather_into(
                    camera_pos,
                    camera_right,
                    camera_up,
                    amb,
                    self.has_cooked_weather_textures,
                    &mut self.ambient_alpha_quads,
                    &mut self.ambient_add_quads,
                    &mut self.ambient_alpha_scratch,
                    &mut self.weather_alpha_scratch,
                    &mut self.ambient_add_scratch,
                )?
            } else {
                (0usize, 0usize, 0usize)
            };
            // Always drain remaining melting `Part_Snow_Screen` splats even if world weather cleared
            // indoors so active lens droplets finish melting smoothly instead of popping off.
            amb.collect_screen_snow_splats_into(&mut self.screen_splats_list);
            let s_n = build_screen_splat_vertices_into(
                &self.screen_splats_list,
                self.has_cooked_screen_textures,
                &mut self.screen_splat_scratch,
            );
            (a_n, w_n, ad_n, s_n)
        } else {
            (0usize, 0usize, 0usize, 0usize)
        };
        if !ground_shadows.is_empty() {
            append_ground_shadow_vertices(&mut self.ambient_alpha_scratch, &mut alpha_n, ground_shadows);
        }
        if !glow_flares.is_empty() {
            append_glow_flare_vertices(
                &mut self.ambient_add_scratch,
                &mut add_n,
                camera_right,
                camera_up,
                glow_flares,
            )?;
        }
        self.active_eye_cone_quad_count = if eye_cones.is_empty() {
            0usize
        } else {
            append_eye_spotlight_cone_vertices(
                &mut self.ambient_add_scratch,
                &mut add_n,
                camera_pos,
                camera_right,
                camera_up,
                eye_cones,
            )?
        };
        if !self.ambient_alpha_scratch.is_empty() {
            queue.write_buffer(
                &self.ambient_alpha_vertex_buffer,
                0,
                &self.ambient_alpha_scratch,
            );
        }
        if !self.weather_alpha_scratch.is_empty() {
            queue.write_buffer(
                &self.weather_alpha_vertex_buffer,
                0,
                &self.weather_alpha_scratch,
            );
        }
        if !self.screen_splat_scratch.is_empty() {
            queue.write_buffer(
                &self.screen_splat_vertex_buffer,
                0,
                &self.screen_splat_scratch,
            );
        }
        if !self.ambient_add_scratch.is_empty() {
            queue.write_buffer(
                &self.ambient_add_vertex_buffer,
                0,
                &self.ambient_add_scratch,
            );
        }
        self.active_ambient_alpha_index_count = u32::try_from(alpha_n * 6).unwrap_or(0);
        self.active_weather_alpha_index_count = u32::try_from(weather_subuv_n * 6).unwrap_or(0);
        self.active_screen_splat_index_count = u32::try_from(screen_splat_n * 6).unwrap_or(0);
        self.active_ambient_add_index_count = u32::try_from(add_n * 6).unwrap_or(0);
        let (ambient_alpha_quads, ambient_add_quads) =
            (alpha_n + weather_subuv_n + screen_splat_n, add_n);

        if let Some(orb) = &state.phaselock
            && orb.is_valid()
            && orb.remaining > 0.0
        {
            let anim = evaluate_phaselock_anim(orb, state.elapsed);
            if anim.alpha.is_finite()
                && anim.alpha > 0.001
                && anim.effective_radius.is_finite()
                && anim.effective_radius > 0.0
            {
                let uniform_bytes = encode_phaselock_uniform_full_bytes(
                    view_proj,
                    camera_pos,
                    orb,
                    &anim,
                    &self.atmosphere_fog,
                    self.soft_particle_range_uu,
                );
                queue.write_buffer(&self.phaselock_uniform, 0, &uniform_bytes);
                self.phaselock_active = true;
            } else {
                self.phaselock_active = false;
            }
        } else {
            self.phaselock_active = false;
        }

        Ok(quad_count
            + combat_alpha_quads
            + decal_quads
            + usize::from(self.phaselock_active)
            + ambient_alpha_quads
            + ambient_add_quads)
    }

    /// True when any staged world VFX, 3D Phaselock vortex, or camera-lens splat draw is active.
    pub fn has_active_draws(&self) -> bool {
        self.active_decal_index_count > 0
            || self.active_ambient_alpha_index_count > 0
            || self.active_weather_alpha_index_count > 0
            || self.active_combat_alpha_index_count > 0
            || (self.phaselock_active && self.phaselock_index_count > 0)
            || self.active_ambient_add_index_count > 0
            || self.active_quad_index_count > 0
            || self.active_screen_splat_index_count > 0
    }

    /// Draws all staged world-space translucent VFX (impact decals, ambient atmospheric wisps,
    /// cooked SubUV snowfall/gusts, alpha-blended surface impact plumes, 3D Phaselock vortex, and
    /// additive combat/ambient quad VFX) into a reverse-Z depth-tested render pass (depth-write OFF;
    /// intended for `post_ink_translucent` with read-only scene depth). Safe no-op when empty.
    pub fn draw_world_vfx(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.active_decal_index_count > 0 {
            pass.set_pipeline(&self.alpha_quad_pipeline);
            pass.set_bind_group(0, &self.quad_globals_group, &[]);
            pass.set_vertex_buffer(0, self.decal_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.quad_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.active_decal_index_count, 0, 0..1);
        }
        if self.active_ambient_alpha_index_count > 0 {
            pass.set_pipeline(&self.alpha_quad_pipeline);
            pass.set_bind_group(0, &self.quad_globals_group, &[]);
            pass.set_vertex_buffer(0, self.ambient_alpha_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.quad_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.active_ambient_alpha_index_count, 0, 0..1);
        }
        if self.active_weather_alpha_index_count > 0 {
            pass.set_pipeline(&self.weather_world_pipeline);
            pass.set_bind_group(0, &self.quad_globals_group, &[]);
            pass.set_bind_group(1, &self.weather_tex_group, &[]);
            pass.set_vertex_buffer(0, self.weather_alpha_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.quad_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.active_weather_alpha_index_count, 0, 0..1);
        }
        if self.active_combat_alpha_index_count > 0 {
            pass.set_pipeline(&self.alpha_quad_pipeline);
            pass.set_bind_group(0, &self.quad_globals_group, &[]);
            pass.set_vertex_buffer(0, self.combat_alpha_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.quad_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.active_combat_alpha_index_count, 0, 0..1);
        }
        if self.phaselock_active && self.phaselock_index_count > 0 {
            pass.set_pipeline(&self.phaselock_pipeline);
            pass.set_bind_group(0, &self.phaselock_group, &[]);
            pass.set_vertex_buffer(0, self.phaselock_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.phaselock_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.phaselock_index_count, 0, 0..1);
        }
        if self.active_ambient_add_index_count > 0 {
            pass.set_pipeline(&self.quad_pipeline);
            pass.set_bind_group(0, &self.quad_globals_group, &[]);
            pass.set_vertex_buffer(0, self.ambient_add_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.quad_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.active_ambient_add_index_count, 0, 0..1);
        }
        if self.active_quad_index_count > 0 {
            pass.set_pipeline(&self.quad_pipeline);
            pass.set_bind_group(0, &self.quad_globals_group, &[]);
            pass.set_vertex_buffer(0, self.quad_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.quad_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.active_quad_index_count, 0, 0..1);
        }
    }

    /// Draws staged `Part_Snow_Screen` camera-lens melting snow splats (`CompareFunction::Always`,
    /// depth-write OFF, `z = 0.999` reverse-Z near clip; **UNVERIFIED** host depth mapping).
    /// Safe no-op when empty.
    pub fn draw_screen_splats(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.active_screen_splat_index_count > 0 {
            pass.set_pipeline(&self.weather_screen_pipeline);
            pass.set_bind_group(0, &self.quad_globals_group, &[]);
            pass.set_bind_group(1, &self.weather_tex_group, &[]);
            pass.set_vertex_buffer(0, self.screen_splat_vertex_buffer.slice(..));
            pass.set_index_buffer(
                self.quad_index_buffer.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.active_screen_splat_index_count, 0, 0..1);
        }
    }

    /// Draws all staged world-space translucent VFX followed by `Part_Snow_Screen` camera-lens
    /// splats into an active HDR scene render pass (`Depth32Float`, reverse-Z, depth-write OFF;
    /// intended for `SceneRenderer`'s post-fog / post-ink `post_ink_translucent` pass). Safe no-op
    /// when nothing is staged.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_world_vfx(pass);
        self.draw_screen_splats(pass);
    }
}

mod surface_impacts;
pub use surface_impacts::surface_decal_base_rgb;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod glacial_vfx_tests {
    use super::*;
    use crate::ambient_vfx::{AmbientEmitter, AmbientEmitterKind};
    use ow_core::units::Rotator;

    #[test]
    fn build_ambient_vfx_vertices_packs_drip_snowflake_and_snow_gust_shapes() {
        let mut state = AmbientVfxState::from_emitters(
            vec![
                AmbientEmitter {
                    level: "SynthSnow_P".into(),
                    path: "TheWorld.PersistentLevel.Emitter_Drip".into(),
                    template: "FX_ENV_Snow.Particles.Part_IcicleMelt_OneOff".into(),
                    kind: AmbientEmitterKind::Drip,
                    location: [260.0, 0.0, 90.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    seed: 7,
                },
                AmbientEmitter {
                    level: "SynthSnow_P".into(),
                    path: "TheWorld.PersistentLevel.Emitter_Snow".into(),
                    template: "FX_ENV_Weather.Particles.Snow.WeatherSystem_Snow_IceP".into(),
                    kind: AmbientEmitterKind::Snowfall,
                    location: [320.0, 20.0, 120.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    seed: 11,
                },
            ],
            true,
        );
        state.step(0.25);
        let (alpha_bytes, alpha_quads, add_bytes, add_quads) = build_ambient_vfx_vertices(
            [0.0, 0.0, 60.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &state,
        )
        .expect("ambient vertex packing must succeed");

        assert!(alpha_quads > 0);
        assert_eq!(alpha_bytes.len(), alpha_quads * 4 * VFX_VERTEX_BYTES);
        assert_eq!(add_bytes.len(), add_quads * 4 * VFX_VERTEX_BYTES);
        assert!(alpha_quads + add_quads <= MAX_AMBIENT_QUADS);

        let mut saw_drip = false;
        let mut saw_flake = false;
        let mut saw_gust = false;
        for q in 0..alpha_quads {
            let off = q * 4 * VFX_VERTEX_BYTES + 36; // style.x offset inside 44-byte vertex
            let shape = f32::from_le_bytes(alpha_bytes[off..off + 4].try_into().unwrap());
            if (shape - SHAPE_DRIP).abs() < 1e-4 {
                saw_drip = true;
            } else if (shape - SHAPE_SNOWFLAKE).abs() < 1e-4 {
                saw_flake = true;
            } else if (shape - SHAPE_SNOW_GUST).abs() < 1e-4 {
                saw_gust = true;
            }
        }
        assert!(saw_drip, "expected SHAPE_DRIP in packed alpha vertices");
        assert!(saw_flake, "expected SHAPE_SNOWFLAKE in packed alpha vertices");
        assert!(saw_gust, "expected SHAPE_SNOW_GUST in packed alpha vertices");
    }

    #[test]
    fn glow_flare_and_ground_shadow_pack_into_additive_and_alpha_quads() {
        let flares = [GlowFlareVisual {
            position: [120.0, 0.0, 80.0],
            radius_uu: 12.0,
            color_rgb: [0.2, 2.5, 2.2],
            alpha: 0.9,
        }];
        let shadows = [GroundShadowVisual {
            center: [120.0, 0.0, 0.0],
            radius_major_uu: 45.0,
            radius_minor_uu: 30.0,
            dir_xy: [0.8, 0.6],
            color_rgb: [0.02, 0.05, 0.10],
            opacity: 0.55,
        }];
        let mut alpha_bytes = Vec::new();
        let mut alpha_quads = 0usize;
        append_ground_shadow_vertices(&mut alpha_bytes, &mut alpha_quads, &shadows);

        let mut add_bytes = Vec::new();
        let mut add_quads = 0usize;
        append_glow_flare_vertices(
            &mut add_bytes,
            &mut add_quads,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &flares,
        )
        .expect("glow flare packing must succeed");

        assert_eq!(alpha_quads, 1);
        assert_eq!(add_quads, 1);
        let shadow_shape = f32::from_le_bytes(alpha_bytes[36..40].try_into().unwrap());
        let flare_shape = f32::from_le_bytes(add_bytes[36..40].try_into().unwrap());
        assert!((shadow_shape - SHAPE_GROUND_SHADOW).abs() < 1e-4);
        assert!((flare_shape - SHAPE_BEACON_FLARE).abs() < 1e-4);

        let stride = 4 * VFX_VERTEX_BYTES;
        alpha_bytes.resize(MAX_AMBIENT_QUADS * stride, 0);
        alpha_quads = MAX_AMBIENT_QUADS;
        append_ground_shadow_vertices(&mut alpha_bytes, &mut alpha_quads, &shadows);
        assert_eq!(alpha_quads, MAX_AMBIENT_QUADS);
        assert_eq!(
            &alpha_bytes[(MAX_AMBIENT_QUADS - 1) * stride..],
            &alpha_bytes[..stride]
        );
    }

    #[test]
    fn quad_shader_softens_snow_gust_and_guards_against_pitch_black_quads() {
        assert!(
            QUAD_SHADER.contains("pow(max(radial, 1e-6), 1.85)"),
            "SHAPE_SNOW_GUST must use guarded pow(max(radial, 1e-6), 1.85) falloff"
        );
        assert!(
            QUAD_SHADER.contains("shape < 15.5 && peak_rgb <= 0.005"),
            "QUAD_SHADER must discard pitch-black non-shadow quads"
        );
    }

    #[test]
    fn shell_casing_ballistics_match_cooked_lifetime_velocity_and_gravity() {
        assert_eq!(DEFAULT_CASING_DURATION, 0.35);
        assert_eq!(CASING_GRAVITY_Z_UU_S2, -525.0);
        assert_eq!(CASING_VEL_X_RANGE_UU_S, (125.0, 225.0));
        assert_eq!(CASING_VEL_Y_RANGE_UU_S, (100.0, 140.0));
        assert_eq!(CASING_VEL_Z_RANGE_UU_S, (120.0, 175.0));

        // Pure +X shot so local (forward, right, up) align cleanly with world (+X, +Y, +Z).
        let mut state = VfxState::new();
        for _ in 0..16 {
            assert!(state.spawn_elemental_shot_fx(
                [0.0, 0.0, 50.0],
                [200.0, 0.0, 50.0],
                VfxElement::Kinetic,
                true,
            ));
        }
        assert_eq!(state.casing_count(), 16);
        for c in &state.casings {
            assert!((c.duration - 0.35).abs() < 1e-6);
            assert!(
                (125.0..=225.0).contains(&c.velocity[0]),
                "casing vx {} outside 125..=225 uu/s",
                c.velocity[0]
            );
            assert!(
                (100.0..=140.0).contains(&c.velocity[1]),
                "casing vy {} outside 100..=140 uu/s",
                c.velocity[1]
            );
            assert!(
                (120.0..=175.0).contains(&c.velocity[2]),
                "casing vz {} outside 120..=175 uu/s",
                c.velocity[2]
            );
        }

        // Verify -525 uu/s^2 vertical gravity acceleration over dt = 0.10 s and expiration at 0.35 s.
        let vz0 = state.casings[0].velocity[2];
        state.step(0.10);
        assert_eq!(state.casing_count(), 16);
        let vz1 = state.casings[0].velocity[2];
        assert!(
            ((vz1 - vz0) - (-525.0 * 0.10)).abs() < 1e-3,
            "expected dvz = -52.5, got {}",
            vz1 - vz0
        );
        state.step(0.24);
        assert_eq!(state.casing_count(), 16, "casings should survive at age 0.34 s (< 0.35 s)");
        state.step(0.02);
        assert_eq!(state.casing_count(), 0, "casings must expire at age >= 0.35 s");
    }

    #[test]
    fn phaselock_bubble_scale_and_sphere_collapse_ramp_over_final_two_seconds() {
        assert!((PHASELOCK_BUBBLE_BASE_RADIUS_UU - 66.7).abs() < 1e-5);
        assert_eq!(phaselock_bubble_draw_scale(0.0), None);
        assert_eq!(phaselock_bubble_draw_scale(-10.0), None);
        assert_eq!(phaselock_bubble_draw_scale(f32::NAN), None);

        let scale_unit = phaselock_bubble_draw_scale(66.7).unwrap();
        assert!((scale_unit - 1.0).abs() < 1e-5);
        let scale_large = phaselock_bubble_draw_scale(133.4).unwrap();
        assert!((scale_large - 2.0).abs() < 1e-5);

        let mut orb = PhaselockOrb::from_bounds_sphere([100.0, 0.0, 40.0], 133.4, 5.0).unwrap();
        assert!((orb.bubble_draw_scale() - 2.0).abs() < 1e-4);

        // Before the final 2.0 s window: sphere_collapse == 0.0.
        orb.remaining = 3.0;
        let pre = evaluate_phaselock_anim(&orb, 2.0);
        assert_eq!(pre.sphere_collapse, 0.0);

        orb.remaining = 2.0;
        let at_start = evaluate_phaselock_anim(&orb, 3.0);
        assert_eq!(at_start.sphere_collapse, 0.0);

        // Halfway through the final 2.0 s window: sphere_collapse == 0.375 and radius contracts.
        orb.remaining = 1.0;
        let mid = evaluate_phaselock_anim(&orb, 4.0);
        assert!((mid.sphere_collapse - 0.375).abs() < 1e-5);
        assert!(mid.effective_radius < pre.effective_radius);

        // At release (remaining == 0.0): sphere_collapse == 0.75.
        orb.remaining = 0.0;
        let end = evaluate_phaselock_anim(&orb, 5.0);
        assert!((end.sphere_collapse - 0.75).abs() < 1e-5);

        // Explicit optional sphere_collapse override works and clamps cleanly to 0.0..=0.75.
        let forced = orb.with_sphere_collapse(Some(0.50));
        let forced_anim = evaluate_phaselock_anim(&forced, 2.0);
        assert!((forced_anim.sphere_collapse - 0.50).abs() < 1e-5);
    }
}

#[cfg(test)]
mod phaselock_vfx_tests {
    use super::*;
    use crate::anim::arms::capture_with;
    use crate::anim::gpu::tests::headless;
    use crate::camera::FlyCamera;
    use crate::render::SCENE_HDR_FORMAT;
    use ow_core::units::Rotator;

    fn read_f32_le(bytes: &[u8], off: usize) -> f32 {
        f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    }

    #[test]
    fn phaselock_stock_bubble_sizing_cylinder_lift_and_harmonic_bob_curve() {
        // 1. Confirmed DrawScale = Bounds.SphereRadius / 66.7 and visible rim = 48.6 * DrawScale.
        assert!((PHASELOCK_BUBBLE_BASE_RADIUS_UU - 66.7).abs() < 1e-5);
        assert!((PHASELOCK_RIM_RADIUS_PER_DRAW_SCALE_UU - 48.6).abs() < 1e-5);
        let bounds = 109.4_f32;
        let rim = phaselock_visible_rim_radius_uu(bounds).expect("valid visible rim");
        assert!((rim - 79.71).abs() < 0.05, "expected ~79.71 uu rim, got {rim}");
        assert_eq!(phaselock_visible_rim_radius_uu(0.0), None);
        assert_eq!(phaselock_visible_rim_radius_uu(f32::NAN), None);

        // 2. Cylinder circumsphere proxy sqrt(r^2 + hh^2) scales PhaselockOrb cleanly & rejects bad inputs.
        let cyl_bounds = phaselock_cylinder_bounds_radius(30.0, 40.0).unwrap();
        assert!((cyl_bounds - 50.0).abs() < 1e-4);
        assert_eq!(phaselock_cylinder_bounds_radius(0.0, 40.0), None);
        assert_eq!(phaselock_cylinder_bounds_radius(30.0, -1.0), None);
        assert_eq!(phaselock_cylinder_bounds_radius(f32::INFINITY, 40.0), None);

        let cyl_orb = PhaselockOrb::from_target_cylinder([50.0, 0.0, 100.0], 30.0, 40.0, 5.0).unwrap();
        assert!((cyl_orb.bubble_draw_scale() - (50.0 / 66.7)).abs() < 1e-4);
        assert!((cyl_orb.visible_rim_radius_uu() - (50.0 / 66.7 * 48.6)).abs() < 1e-3);

        // 3. Lift end height: ground + collision_half_height + 200, ceiling-clamped cleanly.
        let end_z = evaluate_phaselock_lift_end_z(100.0, 50.0, PHASELOCK_HEIGHT_FROM_GROUND_UU, None).unwrap();
        assert!((end_z - 350.0).abs() < 1e-4);
        let clamped_z =
            evaluate_phaselock_lift_end_z(100.0, 50.0, PHASELOCK_HEIGHT_FROM_GROUND_UU, Some(300.0)).unwrap();
        assert!((clamped_z - 250.0).abs() < 1e-4);
        assert_eq!(evaluate_phaselock_lift_end_z(f32::NAN, 50.0, 200.0, None), None);
        assert_eq!(evaluate_phaselock_lift_end_z(100.0, -10.0, 200.0, None), None);

        // 4. Lift snap curve: 0% at t=0, 50% at t=0.35s, 100% at t=0.70s, strictly monotonic.
        let start_z = 150.0_f32;
        let z_0 = evaluate_phaselock_lift_z(start_z, end_z, 0.0);
        let z_snap = evaluate_phaselock_lift_z(start_z, end_z, 0.35);
        let z_end = evaluate_phaselock_lift_z(start_z, end_z, 0.70);
        assert!((z_0 - start_z).abs() < 1e-5);
        assert!((z_snap - 250.0).abs() < 1e-4, "expected 50% lift at 0.35 s, got {z_snap}");
        assert!((z_end - end_z).abs() < 1e-4);
        assert!(evaluate_phaselock_lift_z(start_z, end_z, 0.15) < z_snap);
        assert!(z_snap < evaluate_phaselock_lift_z(start_z, end_z, 0.55));
        assert!(evaluate_phaselock_lift_z(start_z, end_z, 0.55) < z_end);

        // 5. Stock VInterpTo-smoothed harmonic bob (confirmed live 2026-10-02: ~16 uu visible amplitude, 4 s period).
        let dt = 1.0_f32 / 60.0;
        let mut z = end_z;
        let mut max_delta = 0.0_f32;
        let mut min_delta = 0.0_f32;
        for step_i in 0..300 {
            let t = PHASELOCK_LIFT_DURATION_SEC + (step_i as f32) * dt;
            z = step_phaselock_bob_z(z, end_z, t, dt);
            let d = z - end_z;
            max_delta = max_delta.max(d);
            min_delta = min_delta.min(d);
        }
        assert!(
            (14.5..=17.5).contains(&max_delta),
            "expected VInterpTo bob peak ~16 uu, got {max_delta}"
        );
        assert!(
            (-17.5..=-14.5).contains(&min_delta),
            "expected VInterpTo bob trough ~-16 uu, got {min_delta}"
        );
        // Non-finite bob inputs stay finite.
        assert!(step_phaselock_bob_z(f32::NAN, end_z, 1.0, dt).is_finite());
        assert!(step_phaselock_bob_z(z, end_z, f32::NAN, -1.0).is_finite());
    }

    #[test]
    fn phaselock_cast_miss_and_capstone_emitters_enforce_budgets_colors_and_non_finite_guards() {
        // Non-finite and invalid inputs are rejected across all new emitters.
        let mut bad = VfxState::new();
        assert!(!bad.spawn_phaselock_cast_fx([f32::NAN, 0.0, 0.0], 45.0));
        assert!(!bad.spawn_phaselock_cast_fx([10.0, 0.0, 0.0], 0.0));
        assert!(!bad.spawn_phaselock_miss_fizzle([f32::INFINITY, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!bad.spawn_converge_pull([0.0; 3], -20.0, &[]));
        assert!(!bad.spawn_helios_flare([0.0; 3], f32::NAN));
        assert!(!bad.spawn_cloud_kill([0.0; 3], 100.0, 0.0));
        assert!(!bad.spawn_cloud_kill([0.0; 3], 0.0, 4.0));
        assert!(!bad.spawn_ruin_burst([0.0; 3], -10.0));
        assert!(!bad.spawn_sweet_release_orbs([0.0; 3], [50.0, 0.0, 0.0], 0));
        assert!(!bad.spawn_sweet_release_orbs([f32::NAN, 0.0, 0.0], [50.0, 0.0, 0.0], 3));
        assert!(!bad.update_sweet_release_target([0.0, f32::INFINITY, 0.0]));
        assert!(bad.is_empty());

        // CPU non-black & NaN color guard blocks pitch-black, negative, and non-finite quads.
        assert!(sanitize_glow_color([0.0, 0.0, 0.0, 1.0]).is_none());
        assert!(sanitize_glow_color([0.002, 0.002, 0.002, 1.0]).is_none());
        assert!(sanitize_glow_color([f32::NAN, 1.0, 1.0, 1.0]).is_none());
        assert!(sanitize_glow_color([-0.1, 1.0, 1.0, 1.0]).is_none());
        assert!(sanitize_glow_color([1.0, 0.2, 1.5, -0.1]).is_none());
        assert_eq!(sanitize_glow_color([1.0, 0.2, 1.5, 0.0]), Some([1.0, 0.2, 1.5, 0.0]));
        assert_eq!(sanitize_glow_color([1.0, 0.2, 1.5, 1.8]), Some([1.0, 0.2, 1.5, 1.0]));

        // Deterministic cast + miss + Converge + Helios + Cloud Kill + Ruin + Sweet Release check.
        let mut a = VfxState::new();
        let mut b = VfxState::new();
        for s in [&mut a, &mut b] {
            assert!(s.spawn_phaselock_cast_fx([140.0, 0.0, 80.0], 48.0));
            assert!(s.spawn_phaselock_miss_fizzle([120.0, 30.0, 60.0], [1.0, 0.0, 0.0]));
            assert!(s.spawn_converge_pull(
                [140.0, 0.0, 80.0],
                220.0,
                &[[260.0, 60.0, 50.0], [80.0, -90.0, 45.0]],
            ));
            assert!(s.spawn_helios_flare([160.0, -25.0, 75.0], 180.0));
            assert!(s.spawn_cloud_kill([190.0, 20.0, 40.0], 110.0, 5.0));
            assert!(s.spawn_ruin_burst([150.0, 10.0, 85.0], 170.0));
            // Requesting 9 orbs clamps cleanly to MAX_SWEET_RELEASE_ORBS (5).
            assert!(s.spawn_sweet_release_orbs([150.0, 10.0, 85.0], [10.0, 0.0, 55.0], 9));
        }
        assert_eq!(a.healing_orb_count(), MAX_SWEET_RELEASE_ORBS);
        assert_eq!(a.acid_cloud_count(), 1);
        assert!(a.tendril_count() >= 30);

        a.step(0.08);
        b.step(0.08);
        let (va, qa) = build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &a).unwrap();
        let (vb, qb) = build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &b).unwrap();
        assert_eq!((qa, va.as_slice()), (qb, vb.as_slice()));
        assert!(qa > 80 && qa <= MAX_VFX_QUADS);
        assert_eq!(va.len(), qa * 4 * VFX_VERTEX_BYTES);

        // Verify all packed floats are finite, non-black, and contain all new shape IDs & elemental palettes.
        let mut saw_tendril = false;
        let mut saw_acid = false;
        let mut saw_healing = false;
        let mut saw_fire = false;
        let mut saw_shock = false;
        let mut saw_corrosive = false;
        let mut saw_slag = false;
        for q in 0..qa {
            let base = q * 4 * VFX_VERTEX_BYTES;
            for f_i in 0..(4 * VFX_VERTEX_BYTES / 4) {
                assert!(read_f32_le(&va, base + f_i * 4).is_finite());
            }
            let rgb = [
                read_f32_le(&va, base + 20),
                read_f32_le(&va, base + 24),
                read_f32_le(&va, base + 28),
            ];
            let shape = read_f32_le(&va, base + 36);
            assert!(rgb[0].max(rgb[1]).max(rgb[2]) > 0.005, "emitted pitch-black quad rgb={rgb:?}");
            if (shape - SHAPE_TENDRIL_ARC).abs() < 1e-4 {
                saw_tendril = true;
            } else if (shape - SHAPE_ACID_CLOUD).abs() < 1e-4 {
                saw_acid = true;
                assert!(rgb[1] > rgb[0] && rgb[1] > rgb[2], "Cloud Kill must be lime-green: {rgb:?}");
            } else if (shape - SHAPE_HEALING_ORB).abs() < 1e-4 {
                saw_healing = true;
                assert!(rgb[0] > rgb[1] && rgb[2] > rgb[1], "Sweet Release must be magenta-pink: {rgb:?}");
            }
            if rgb == VfxElement::Fire.element_color_rgb() {
                saw_fire = true;
            } else if rgb == VfxElement::Shock.element_color_rgb() {
                saw_shock = true;
            } else if rgb == VfxElement::Corrosive.element_color_rgb() {
                saw_corrosive = true;
            } else if rgb == VfxElement::Slag.element_color_rgb() {
                saw_slag = true;
            }
        }
        assert!(saw_tendril, "expected SHAPE_TENDRIL_ARC quads");
        assert!(saw_acid, "expected SHAPE_ACID_CLOUD quads");
        assert!(saw_healing, "expected SHAPE_HEALING_ORB quads");
        assert!(saw_fire && saw_shock && saw_corrosive && saw_slag, "Ruin must emit all 4 elemental palettes");

        // Sweet Release orbs home smoothly toward updated target and expire cleanly.
        let mut heal = VfxState::new();
        assert!(heal.spawn_sweet_release_orbs([200.0, 0.0, 80.0], [0.0, 0.0, 50.0], 3));
        assert!(heal.update_sweet_release_target([20.0, 10.0, 55.0]));
        heal.step(0.55);
        assert_eq!(heal.healing_orb_count(), 3);
        let mid_x = heal.healing_orbs[0].position[0];
        assert!(mid_x < 160.0 && mid_x > 20.0, "healing orb must home toward target: x={mid_x}");
        heal.step(0.85);
        assert_eq!(heal.healing_orb_count(), 0);
        assert!(heal.is_empty());

        // Cloud Kill lingers across multiple seconds then decays cleanly.
        let mut ck = VfxState::new();
        assert!(ck.spawn_cloud_kill([120.0, 0.0, 40.0], 95.0, 2.5));
        ck.step(1.2);
        assert_eq!(ck.acid_cloud_count(), 1);
        ck.step(1.5);
        assert_eq!(ck.acid_cloud_count(), 0);
        assert!(ck.is_empty());
    }

    #[test]
    fn phaselock_and_capstone_shaders_smoke_render_without_wgpu_errors() {
        let Some((device, queue, errors)) = headless() else {
            return;
        };
        let mut hdr_renderer = VfxRenderer::new(&device, SCENE_HDR_FORMAT).unwrap();
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut srgb_renderer = VfxRenderer::new(&device, format).unwrap();

        let camera = FlyCamera::at([0.0, 0.0, 60.0], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();
        let cam_pos = [0.0, 0.0, 60.0];
        let cam_right = [0.0, 1.0, 0.0];
        let cam_up = [0.0, 0.0, 1.0];

        let mut state = VfxState::new();
        state.set_phaselock_orb(PhaselockOrb::from_target_cylinder([110.0, 0.0, 65.0], 24.0, 34.0, 5.0));
        state.spawn_phaselock_cast_fx([110.0, 0.0, 65.0], 34.0);
        state.spawn_converge_pull([110.0, 0.0, 65.0], 90.0, &[[140.0, 35.0, 60.0]]);
        state.spawn_helios_flare([110.0, 0.0, 65.0], 60.0);
        state.spawn_cloud_kill([110.0, -10.0, 55.0], 45.0, 4.0);
        state.spawn_ruin_burst([110.0, 0.0, 65.0], 65.0);
        state.spawn_sweet_release_orbs([110.0, 0.0, 65.0], [35.0, 12.0, 60.0], 3);
        state.step(0.16);

        let hdr_staged = hdr_renderer
            .update(&queue, &vp, cam_pos, cam_right, cam_up, &state)
            .unwrap();
        let srgb_staged = srgb_renderer
            .update(&queue, &vp, cam_pos, cam_right, cam_up, &state)
            .unwrap();
        assert_eq!(hdr_staged, srgb_staged);
        assert!(srgb_renderer.has_active_phaselock());
        assert!(srgb_renderer.active_quad_count() > 30);

        let depth_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("phaselock capstone smoke depth"),
                size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());

        let rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("phaselock capstone smoke pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            srgb_renderer.draw(&mut pass);
            Ok(())
        })
        .unwrap();

        let lit_pixels = rgba
            .chunks_exact(4)
            .filter(|p| p[0] > 20 || p[1] > 20 || p[2] > 20)
            .count();
        assert!(
            lit_pixels > 80,
            "expected visible Phaselock + capstone VFX pixels, found {lit_pixels}"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn loot_beams_emit_thin_tapered_spire_only_without_floating_gem_billboard() {
        let mut state = VfxState::new();
        let beam = LootBeamVisual {
            position: [120.0, 0.0, 10.0],
            color_rgb: [0.32, 0.94, 0.40],
            height: 38.0,
            radius: 1.8,
            rarity_label: "Cash".to_string(),
        };
        state.set_loot_beams(&[beam]);
        let (bytes, quads) = build_vfx_vertices(
            [0.0, 0.0, 40.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            &state,
        )
        .expect("build loot beam vertices");

        // Exactly 1 spire quad (4 indexed vertices) per beam (zero giant floating SHAPE_LOOT_GEM billboard!).
        assert_eq!(quads, 1, "expected 1 spire quad with zero floating gem billboard");
        assert_eq!(bytes.len(), VFX_VERTEX_BYTES * 4);

        // Verify vertex attributes: shape == SHAPE_LOOT_BEAM, controlled alpha == 0.78, and narrow width <= 4.2 uu.
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for chunk in bytes.chunks_exact(VFX_VERTEX_BYTES) {
            let py = f32::from_le_bytes(chunk[4..8].try_into().unwrap());
            let alpha = f32::from_le_bytes(chunk[32..36].try_into().unwrap());
            let shape = f32::from_le_bytes(chunk[36..40].try_into().unwrap());
            min_y = min_y.min(py);
            max_y = max_y.max(py);
            assert!((alpha - 0.78).abs() < 1e-5, "expected alpha 0.78, got {alpha:?}");
            assert!(
                (shape - SHAPE_LOOT_BEAM).abs() < 1e-5,
                "expected SHAPE_LOOT_BEAM (3.0), got {shape:?}"
            );
        }
        let half_width = 0.5 * (max_y - min_y);
        let expected_hw = (1.8f32 * 0.72).clamp(1.2, 4.2);
        assert!(
            (half_width - expected_hw).abs() < 1e-3 && half_width <= 4.2 + 1e-3,
            "expected narrow spire half_width={expected_hw:?}, got {half_width:?}"
        );

        // Verify WGSL uses sharp taper, tight needle core/halo, smooth top fade, and 1.25x HDR boost.
        assert!(QUAD_SHADER.contains("mix(1.0, 0.08, t_h)"));
        assert!(QUAD_SHADER.contains("exp(-x_n * x_n * 42.0)"));
        assert!(QUAD_SHADER.contains("exp(-x_n * x_n * 9.5) * 0.26"));
        assert!(QUAD_SHADER.contains("pow(max(clamp(1.0 - t_h, 0.0, 1.0), 1e-6), 1.85)"));
        assert!(QUAD_SHADER.contains("in.color.rgb * 1.25"));
    }

    #[test]
    fn phaselock_multistage_timeline_matches_ground_truth_anchors_and_modifiers() {
        // 1. Live-confirmed timing constants & Suspension / diminishing returns duration scaling.
        assert!((PHASELOCK_HAND_FX_NOTIFY_SEC - 0.25).abs() < 1e-6);
        assert!((PHASELOCK_LIFT_DURATION_SEC - 0.70).abs() < 1e-6);
        assert!((PHASELOCK_LIFT_PEAK_SEC - 1.00).abs() < 1e-6);
        assert!((PHASELOCK_BASE_VISIBLE_LOCK_SEC - 5.50).abs() < 1e-6);
        assert!((PHASELOCK_BASE_SKILL_DURATION_SEC - 5.70).abs() < 1e-6);
        assert!((PHASELOCK_COOLDOWN_SEC - 13.0).abs() < 1e-6);

        let base_mods = PhaselockModifiers::default();
        assert!((phaselock_skill_duration_sec(base_mods) - 5.70).abs() < 1e-5);

        let susp5 = PhaselockModifiers {
            suspension_grade: 5,
            ..Default::default()
        };
        assert!((phaselock_skill_duration_sec(susp5) - 8.20).abs() < 1e-5);

        let dr_mods = PhaselockModifiers {
            diminishing_returns: true,
            ..Default::default()
        };
        assert!((phaselock_skill_duration_sec(dr_mods) - 3.70).abs() < 1e-5);

        // 2. Pure timeline stage transitions for base Maya: CastFlash -> LiftOrb -> HoldTether -> ReleaseBurst.
        let s_cast_pre = evaluate_phaselock_timeline(0.10, base_mods);
        assert_eq!(s_cast_pre.stage, PhaselockStage::CastFlash);
        assert!(!s_cast_pre.hand_orb_active);
        assert!(!s_cast_pre.bubble_visible);

        let s_cast_flash = evaluate_phaselock_timeline(0.35, base_mods);
        assert_eq!(s_cast_flash.stage, PhaselockStage::CastFlash);
        assert!(s_cast_flash.hand_orb_active);
        assert!(s_cast_flash.vignette_strength > 0.5);
        assert!(s_cast_flash.tattoo_glow > 0.1);
        assert!(s_cast_flash.light_intensity_factor > 0.4 && s_cast_flash.light_intensity_factor < 0.6);

        let s_lift = evaluate_phaselock_timeline(0.85, base_mods);
        assert_eq!(s_lift.stage, PhaselockStage::LiftOrb);
        assert!(s_lift.bubble_visible);
        assert!(s_lift.screen_tint_strength > 0.5);
        assert!((s_lift.light_intensity_factor - 1.0).abs() < 1e-5);

        let s_hold = evaluate_phaselock_timeline(2.50, base_mods);
        assert_eq!(s_hold.stage, PhaselockStage::HoldTether);
        assert!(s_hold.bubble_visible);
        assert!(!s_hold.hand_orb_active);
        assert_eq!(s_hold.sphere_collapse, 0.0);

        let s_release_cyan = evaluate_phaselock_timeline(4.90, base_mods);
        assert_eq!(s_release_cyan.stage, PhaselockStage::ReleaseBurst);
        assert!(s_release_cyan.bubble_visible);
        assert!(s_release_cyan.sphere_collapse > 0.35);
        assert!(s_release_cyan.release_cyan_ring_weight > 0.7);
        assert!(s_release_cyan.light_intensity_factor < 0.8);

        let s_release_violet = evaluate_phaselock_timeline(5.40, base_mods);
        assert_eq!(s_release_violet.stage, PhaselockStage::ReleaseBurst);
        assert!(s_release_violet.release_violet_halo_weight > 0.5);

        let s_done = evaluate_phaselock_timeline(5.75, base_mods);
        assert!(!s_done.active);
        assert!(!s_done.bubble_visible);
        assert_eq!(s_done.light_intensity_factor, 0.0);

        // 3. Stateful VfxState timeline execution with Helios + Converge + Ruin + Sub-Sequence.
        let full_mods = PhaselockModifiers {
            converge: true,
            helios: true,
            ruin: true,
            sub_sequence: true,
            suspension_grade: 0,
            diminishing_returns: false,
        };
        let mut st = VfxState::with_preallocated_budgets();
        assert!(!st.begin_phaselock_timeline([f32::NAN, 0.0, 0.0], [120.0, 0.0, 50.0], 66.7, full_mods));
        assert!(!st.begin_phaselock_timeline([20.0, 0.0, 50.0], [120.0, 0.0, 50.0], 0.0, full_mods));
        assert!(st.begin_phaselock_timeline([20.0, 0.0, 55.0], [150.0, 0.0, 65.0], 80.0, full_mods));

        // At 0.30 s: CastFlash fires palm orb + hand swirls.
        st.step(0.30);
        assert_eq!(st.phaselock_timeline_eval().unwrap().stage, PhaselockStage::CastFlash);
        assert!(st.spark_count() >= 5, "expected CastFlash palm orb + sparks");
        assert!(st.tendril_count() >= 4, "expected CastFlash hand energy ribbons");
        assert!(st.phaselock_orb().is_none());

        // Advance to 0.78 s: LiftOrb activates 3D bubble + target burst + Ruin Slag + Helios flare.
        st.step(0.48);
        assert_eq!(st.phaselock_timeline_eval().unwrap().stage, PhaselockStage::LiftOrb);
        assert!(st.phaselock_orb().is_some(), "3D Phaselock bubble must appear at 0.70 s");
        assert!(st.burst_ring_count() >= 4, "expected target burst + Helios + Ruin rings");

        // Advance to 1.30 s: Converge triggers at 1.25 s inside SkillModifierBursts stage.
        assert!(st.update_phaselock_timeline_target([150.0, 0.0, 180.0], None));
        st.step(0.52);
        assert_eq!(
            st.phaselock_timeline_eval().unwrap().stage,
            PhaselockStage::SkillModifierBursts
        );
        assert!((st.phaselock_orb().unwrap().position[2] - 180.0).abs() < 1e-4);

        // Advance past Ruin Shock (+1.0 s -> 1.70 s) and Ruin Corrosive (+2.0 s -> 2.70 s) into HoldTether (3.80 s).
        for _ in 0..10 {
            st.step(0.25);
        }
        let hold_eval = st.phaselock_timeline_eval().unwrap();
        assert_eq!(hold_eval.stage, PhaselockStage::HoldTether);
        assert!(st.tendril_count() > 0, "HoldTether must sustain orbiting wisps");

        // Advance to 4.70 s: ReleaseBurst fires bright cyan shrinking ring + violet halo.
        st.step(0.90);
        assert_eq!(st.phaselock_timeline_eval().unwrap().stage, PhaselockStage::ReleaseBurst);
        let (rel_bytes, rel_quads) =
            build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &st).unwrap();
        assert!(rel_quads > 0);
        let mut saw_release_ring = false;
        for q in 0..rel_quads {
            let shape = read_f32_le(&rel_bytes, q * 4 * VFX_VERTEX_BYTES + 36);
            if (shape - SHAPE_PHASELOCK_RELEASE_RING).abs() < 1e-4 {
                saw_release_ring = true;
            }
        }
        assert!(saw_release_ring, "ReleaseBurst must emit SHAPE_PHASELOCK_RELEASE_RING");

        // Advance past 5.70 s: bubble & timeline expire cleanly.
        st.step(1.10);
        assert!(st.phaselock_orb().is_none());
        assert!(st.phaselock_timeline_eval().is_none());

        // 4. Early kill interruption with Sub-Sequence launches seeking orb toward next enemy.
        let mut sub = VfxState::with_preallocated_budgets();
        assert!(sub.begin_phaselock_timeline([20.0, 0.0, 55.0], [160.0, 0.0, 70.0], 70.0, full_mods));
        sub.step(0.85);
        assert!(sub.phaselock_orb().is_some());
        assert!(sub.interrupt_phaselock_timeline_for_kill(Some([280.0, 45.0, 65.0])));
        assert!(sub.phaselock_orb().is_none());
        assert!(sub.phaselock_timeline_eval().is_none());
        assert_eq!(sub.healing_orb_count(), 1, "Sub-Sequence must launch 1 seeking orb");
        let orb_color = sub.healing_orbs[0].color;
        assert_eq!(orb_color, SUB_SEQUENCE_ORB_RGB);
    }

    #[test]
    fn elemental_impacts_dot_auras_shields_crit_and_loot_open_emit_distinct_shapes_within_budgets() {
        // 1. Non-finite guards reject invalid inputs cleanly.
        let mut guard = VfxState::new();
        assert!(!guard.spawn_phaselock_hand_cast_flash([f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0]));
        assert!(!guard.spawn_phaselock_target_burst([0.0; 3], -5.0));
        assert!(!guard.spawn_phaselock_release_burst([0.0; 3], 0.0));
        assert!(!guard.spawn_sub_sequence_seek([f32::INFINITY, 0.0, 0.0], [10.0, 0.0, 0.0]));
        assert!(!guard.spawn_elemental_impact([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], VfxElement::Slag));
        assert!(!guard.spawn_elemental_dot_aura([0.0; 3], 0.0, VfxElement::Shock));
        assert!(!guard.spawn_shield_hit_ripple([0.0; 3], [0.0, f32::NAN, 1.0], VfxElement::Shock));
        assert!(!guard.spawn_shield_break_burst([0.0; 3], -10.0, None));
        assert!(!guard.spawn_crit_spark([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], VfxElement::Fire));
        assert!(!guard.spawn_loot_open_fx([0.0; 3], [-0.5, 1.0, 0.5]));
        assert!(guard.is_empty());

        // 2. Spawn all elemental impacts, DoT auras, shield hit/break, crit spark, and loot open deterministically.
        let mut a = VfxState::with_preallocated_budgets();
        let mut b = VfxState::with_preallocated_budgets();
        for s in [&mut a, &mut b] {
            for elem in [
                VfxElement::Slag,
                VfxElement::Shock,
                VfxElement::Fire,
                VfxElement::Corrosive,
                VfxElement::Explosive,
                VfxElement::Kinetic,
            ] {
                assert!(s.spawn_elemental_impact([120.0, 0.0, 50.0], [-1.0, 0.0, 0.2], elem));
                assert!(s.spawn_elemental_dot_aura([150.0, 15.0, 60.0], 35.0, elem));
            }
            assert!(s.spawn_shield_hit_ripple([130.0, -10.0, 55.0], [-1.0, 0.0, 0.0], VfxElement::Shock));
            assert!(s.spawn_shield_break_burst([140.0, -15.0, 55.0], 55.0, Some(VfxElement::Fire)));
            assert!(s.spawn_crit_spark([135.0, 5.0, 72.0], [-1.0, 0.0, 0.1], VfxElement::Fire));
            assert!(s.spawn_loot_open_fx([110.0, 20.0, 25.0], [0.95, 0.65, 0.12]));
        }

        a.step(0.03);
        b.step(0.03);
        let cam = ([0.0, 0.0, 55.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]);
        let (va, qa) = build_vfx_vertices(cam.0, cam.1, cam.2, &a).unwrap();
        let (vb, qb) = build_vfx_vertices(cam.0, cam.1, cam.2, &b).unwrap();
        assert_eq!((qa, va.as_slice()), (qb, vb.as_slice()));
        assert!(qa > 60 && qa <= MAX_VFX_QUADS);

        let (aa, aqa) = build_combat_alpha_vfx_vertices(cam.0, cam.1, cam.2, &a).unwrap();
        assert!(aqa >= 20, "expected slag/fire/corrosive/explosive/loot alpha particles, got {aqa:?}");

        let mut saw_slag_crystal = false;
        let mut saw_shock_arc = false;
        let mut saw_crit_star = false;
        let mut saw_shield_ring = false;
        let mut saw_flame = false;
        let mut saw_drip = false;
        let mut saw_beacon = false;
        for q in 0..qa {
            let shape = read_f32_le(&va, q * 4 * VFX_VERTEX_BYTES + 36);
            if (shape - SHAPE_SLAG_CRYSTAL).abs() < 1e-4 {
                saw_slag_crystal = true;
            } else if (shape - SHAPE_SHOCK_ARC).abs() < 1e-4 {
                saw_shock_arc = true;
            } else if (shape - SHAPE_CRIT_STAR).abs() < 1e-4 {
                saw_crit_star = true;
            } else if (shape - SHAPE_SHIELD_RING).abs() < 1e-4 {
                saw_shield_ring = true;
            } else if (shape - SHAPE_FLAME_WISP).abs() < 1e-4 {
                saw_flame = true;
            } else if (shape - SHAPE_DRIP).abs() < 1e-4 {
                saw_drip = true;
            } else if (shape - SHAPE_BEACON_FLARE).abs() < 1e-4 {
                saw_beacon = true;
            }
        }
        for q in 0..aqa {
            let shape = read_f32_le(&aa, q * 4 * VFX_VERTEX_BYTES + 36);
            if (shape - SHAPE_DRIP).abs() < 1e-4 {
                saw_drip = true;
            }
        }
        assert!(saw_slag_crystal, "expected SHAPE_SLAG_CRYSTAL");
        assert!(saw_shock_arc, "expected SHAPE_SHOCK_ARC");
        assert!(saw_crit_star, "expected SHAPE_CRIT_STAR");
        assert!(saw_shield_ring, "expected SHAPE_SHIELD_RING");
        assert!(saw_flame, "expected SHAPE_FLAME_WISP");
        assert!(saw_drip, "expected SHAPE_DRIP");
        assert!(saw_beacon, "expected SHAPE_BEACON_FLARE");

        // 3. Hard per-category budgets hold under heavy sustained stress, and `_into` scratch reuse never reallocates.
        let mut stress = VfxState::with_preallocated_budgets();
        for i in 0..200usize {
            let x = 100.0 + (i as f32) * 2.0;
            let _ = stress.spawn_muzzle_flash([x, 0.0, 40.0], 6.0);
            let _ = stress.spawn_tracer_default([x, 0.0, 40.0], [x + 90.0, 5.0, 40.0]);
            let _ = stress.spawn_elemental_impact([x, 0.0, 40.0], [-1.0, 0.0, 0.0], VfxElement::Shock);
            let _ = stress.spawn_elemental_dot_aura([x, 10.0, 40.0], 30.0, VfxElement::Slag);
            let _ = stress.spawn_elemental_shot_fx([x, 0.0, 40.0], [x + 80.0, 0.0, 40.0], VfxElement::Fire, true);
        }
        let snap = stress.budget_snapshot();
        assert!(snap.muzzle_flashes <= MAX_MUZZLE_FLASHES);
        assert!(snap.tracers <= MAX_TRACERS);
        assert!(snap.sparks <= MAX_SPARKS);
        assert!(snap.casings <= MAX_CASINGS);
        assert!(snap.burst_rings <= MAX_BURST_RINGS);
        assert!(snap.tendrils <= MAX_TENDRILS);
        assert!(snap.status_particles <= MAX_STATUS_PARTICLES);
        assert!(snap.combat_alpha_particles <= MAX_COMBAT_ALPHA_PARTICLES);
        assert_eq!(snap.max_vfx_quads, MAX_VFX_QUADS);

        let mut quad_buf = Vec::with_capacity(MAX_VFX_VERTICES * VFX_VERTEX_BYTES);
        let mut alpha_buf = Vec::with_capacity(MAX_VFX_VERTICES * VFX_VERTEX_BYTES);
        let q_cap_before = quad_buf.capacity();
        let a_cap_before = alpha_buf.capacity();
        let q_n = build_vfx_vertices_into(cam.0, cam.1, cam.2, &stress, &mut quad_buf).unwrap();
        let a_n = build_combat_alpha_vfx_vertices_into(cam.0, cam.1, cam.2, &stress, &mut alpha_buf).unwrap();
        assert!(q_n <= MAX_VFX_QUADS && a_n <= MAX_VFX_QUADS);
        assert_eq!(quad_buf.capacity(), q_cap_before, "quad scratch must not reallocate");
        assert_eq!(alpha_buf.capacity(), a_cap_before, "combat alpha scratch must not reallocate");

        // All transient effects expire cleanly after 2.0 s.
        a.step(2.0);
        assert!(a.is_empty());
    }

    #[test]
    fn p5_14_new_wgsl_shapes_and_dark_core_phaselock_smoke_render_cleanly() {
        let Some((device, queue, errors)) = headless() else {
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut renderer = VfxRenderer::new(&device, format).unwrap();
        let camera = FlyCamera::at([0.0, 0.0, 55.0], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();
        let cam_pos = [0.0, 0.0, 55.0];
        let cam_right = [0.0, 1.0, 0.0];
        let cam_up = [0.0, 0.0, 1.0];

        let mut state = VfxState::with_preallocated_budgets();
        state.set_phaselock_orb(PhaselockOrb::from_bounds_sphere([105.0, 0.0, 58.0], 55.0, 5.0));
        state.spawn_elemental_impact([95.0, -14.0, 56.0], [-1.0, 0.0, 0.0], VfxElement::Slag);
        state.spawn_elemental_impact([95.0, 14.0, 56.0], [-1.0, 0.0, 0.0], VfxElement::Shock);
        state.spawn_crit_spark([95.0, 0.0, 68.0], [-1.0, 0.0, 0.0], VfxElement::Fire);
        state.spawn_phaselock_release_burst([105.0, 0.0, 58.0], 42.0);
        state.step(0.10);

        let staged = renderer
            .update(&queue, &vp, cam_pos, cam_right, cam_up, &state)
            .unwrap();
        assert!(staged > 20);
        assert!(renderer.has_active_phaselock());

        let depth_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("p5_14 vfx smoke depth"),
                size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());

        let rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("p5_14 vfx smoke pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            renderer.draw(&mut pass);
            Ok(())
        })
        .unwrap();

        let lit = rgba.chunks_exact(4).filter(|p| p[0] > 20 || p[1] > 20 || p[2] > 20).count();
        assert!(lit > 80, "expected visible P5-14 VFX pixels, got {lit:?}");
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn w6_12_torgue_gyrojet_and_all_physical_projectiles_emit_visible_cores_trails_and_explosions() {
        // 1. Non-finite guards reject invalid projectile trail and explosion inputs cleanly.
        let mut guard = VfxState::new();
        assert!(!guard.spawn_projectile_trail_fx(
            [f32::NAN, 0.0, 0.0],
            [0.0; 3],
            [1.0, 0.0, 0.0],
            ProjectileVfxKind::TorgueGyrojet,
            VfxElement::Explosive,
        ));
        assert!(!guard.spawn_projectile_explosion_fx(
            [100.0, 0.0, 50.0],
            [-1.0, 0.0, 0.0],
            0.0,
            VfxElement::Explosive,
        ));
        assert!(guard.is_empty());

        // 2. End-on tracer fired straight down the camera view ray (+X from eye [0,0,60]) MUST expand
        // into a camera-facing quad with non-zero vertical AND horizontal extent (not a 0-height sliver!).
        let mut end_on = VfxState::new();
        assert!(end_on.spawn_tracer(
            [-12.0, 0.0, 60.0], // starts behind camera on frame 1 of a slow gyrojet!
            [40.0, 0.0, 60.0],
            VfxElement::Explosive.element_color_rgb(),
        ));
        let (end_bytes, end_quads) =
            build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &end_on).unwrap();
        assert_eq!(end_quads, 1, "end-on tracer must emit exactly 1 SHAPE_TRACER quad");
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut min_z = f32::INFINITY;
        let mut max_z = f32::NEG_INFINITY;
        for v in 0..4usize {
            let off = v * VFX_VERTEX_BYTES;
            let px = read_f32_le(&end_bytes, off);
            let py = read_f32_le(&end_bytes, off + 4);
            let pz = read_f32_le(&end_bytes, off + 8);
            assert!(px > 10.0, "end-on tracer vertices must stay in front of near clip: x={px:?}");
            min_y = min_y.min(py);
            max_y = max_y.max(py);
            min_z = min_z.min(pz);
            max_z = max_z.max(pz);
        }
        assert!(
            (max_y - min_y) >= 6.0 && (max_z - min_z) >= 6.0,
            "end-on tracer must span >= 6 uu in both screen axes (dy={:?}, dz={:?})",
            max_y - min_y,
            max_z - min_z
        );

        // 3. Torgue gyrojet emits glowing yellow-orange core + starburst + tracer + expanding smoke puffs,
        // and explosion emits concussive shockwave ring + blast smoke + scorch decal.
        let mut gyro = VfxState::with_preallocated_budgets();
        assert!(gyro.spawn_projectile_trail_fx(
            [110.0, 0.0, 60.0],
            [90.0, 0.0, 60.0],
            [1.0, 0.0, 0.0],
            ProjectileVfxKind::TorgueGyrojet,
            VfxElement::Explosive,
        ));
        let (g_add, g_add_q) =
            build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &gyro).unwrap();
        let (g_alpha, g_alpha_q) =
            build_combat_alpha_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &gyro)
                .unwrap();
        assert!(g_add_q >= 5, "Torgue gyrojet must emit tracer + flash + fiery core + exhaust + ember, got {g_add_q:?}");
        assert!(g_alpha_q >= 2, "Torgue gyrojet must emit expanding smoke trail puffs, got {g_alpha_q:?}");
        assert_eq!(g_add.len(), g_add_q * 4 * VFX_VERTEX_BYTES);
        assert_eq!(g_alpha.len(), g_alpha_q * 4 * VFX_VERTEX_BYTES);

        assert!(gyro.spawn_projectile_explosion_fx(
            [240.0, 0.0, 60.0],
            [-1.0, 0.0, 0.0],
            120.0,
            VfxElement::Explosive,
        ));
        assert!(gyro.burst_ring_count() >= 2, "explosive impact must emit shockwave rings");
        assert!(gyro.impact_decal_count() >= 1, "explosive impact must emit ScorchRing decal");

        // 4. Every remaining physical projectile archetype produces visible quads.
        for (kind, elem) in [
            (ProjectileVfxKind::Rocket, VfxElement::Fire),
            (ProjectileVfxKind::Grenade, VfxElement::Corrosive),
            (ProjectileVfxKind::TedioreThrow, VfxElement::Explosive),
            (ProjectileVfxKind::EtechPlasma, VfxElement::Shock),
            (ProjectileVfxKind::BulletTracer, VfxElement::Slag),
        ] {
            let mut s = VfxState::new();
            assert!(s.spawn_projectile_trail_fx(
                [140.0, 0.0, 60.0],
                [115.0, 0.0, 60.0],
                [1.0, 0.0, 0.0],
                kind,
                elem,
            ));
            let (_, q) =
                build_vfx_vertices([0.0, 0.0, 60.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &s).unwrap();
            assert!(q >= 2, "projectile {kind:?} must emit >= 2 visible quads, got {q:?}");
        }

        // 5. Verify hoisted `rim_safe` & guarded fractional `pow()` bases in `fs_phaselock`.
        assert!(PHASELOCK_SHADER.contains("let rim_safe = max(rim, 1e-6);"));
        assert!(!PHASELOCK_SHADER.contains("pow(rim,"));
        assert!(!PHASELOCK_SHADER.contains("pow(pulse_a,"));
        assert!(!PHASELOCK_SHADER.contains("pow(band_a,"));
        assert!(!PHASELOCK_SHADER.contains("pow(band_b,"));
    }

    #[test]
    fn w6_12_end_on_torgue_gyrojet_renders_visible_pixels_straight_down_crosshair_on_wgpu() {
        let Some((device, queue, errors)) = headless() else {
            return;
        };
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut renderer = VfxRenderer::new(&device, format).unwrap();
        let camera = FlyCamera::at([0.0, 0.0, 60.0], Rotator::default());
        let vp = camera.view_projection(64, 64).unwrap();
        let cam_pos = [0.0, 0.0, 60.0];
        let cam_right = [0.0, 1.0, 0.0];
        let cam_up = [0.0, 0.0, 1.0];

        // 1. Even a bare end-on tracer directly along the +X camera ray renders visible pixels!
        let mut bare = VfxState::new();
        bare.spawn_tracer([20.0, 0.0, 60.0], [90.0, 0.0, 60.0], VfxElement::Explosive.element_color_rgb());
        renderer.update(&queue, &vp, cam_pos, cam_right, cam_up, &bare).unwrap();

        let depth_view = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("w6_12 end-on tracer depth"),
                size: wgpu::Extent3d { width: 64, height: 64, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default());

        let bare_rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w6_12 end-on tracer pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            renderer.draw(&mut pass);
            Ok(())
        })
        .unwrap();
        let bare_lit = bare_rgba
            .chunks_exact(4)
            .filter(|p| p[0] > 40 && p[1] > 20)
            .count();
        assert!(
            bare_lit >= 4,
            "end-on crosshair tracer must rasterize visible pixels instead of 0-area sliver, got {bare_lit:?}"
        );

        // 2. Full Torgue gyrojet trail fired straight down +X renders prominent fiery yellow-orange core + smoke.
        let mut gyro = VfxState::new();
        gyro.spawn_projectile_trail_fx(
            [105.0, 0.0, 60.0],
            [85.0, 0.0, 60.0],
            [1.0, 0.0, 0.0],
            ProjectileVfxKind::TorgueGyrojet,
            VfxElement::Explosive,
        );
        renderer.update(&queue, &vp, cam_pos, cam_right, cam_up, &gyro).unwrap();
        let gyro_rgba = capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("w6_12 gyrojet pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            renderer.draw(&mut pass);
            Ok(())
        })
        .unwrap();
        let gyro_lit = gyro_rgba
            .chunks_exact(4)
            .filter(|p| p[0] > 60 && p[1] > 35)
            .count();
        assert!(
            gyro_lit >= 15 && gyro_lit > bare_lit,
            "Torgue gyrojet straight down crosshair must render unmistakable fiery core + smoke (gyro_lit={gyro_lit:?}, bare_lit={bare_lit:?})"
        );
        assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
    }

    #[test]
    fn all_wgsl_pow_bases_are_guarded_and_weapon_families_emit_crisp_muzzle_tracer_and_smoke() {
        // 1. Every `pow(` in both `QUAD_SHADER` and `PHASELOCK_SHADER` must guard its base
        //    with `max(..., 1e-6)` or pre-hoisted `rim_safe`.
        for (name, src) in [("QUAD_SHADER", QUAD_SHADER), ("PHASELOCK_SHADER", PHASELOCK_SHADER)] {
            for (line_idx, line) in src.lines().enumerate() {
                let mut rest = line;
                while let Some(pos) = rest.find("pow(") {
                    let after = &rest[pos + 4..];
                    assert!(
                        after.starts_with("max(") || after.starts_with("rim_safe"),
                        "{name}:{} has unguarded WGSL pow() base: {}",
                        line_idx + 1,
                        line.trim()
                    );
                    rest = after;
                }
            }
        }

        // 2. Starter pistol / SMG / shotgun shots emit crisp visible muzzle flashes + smoke wisp + bright tracers,
        //    and Torgue gyrojets emit wide fiery exhaust ribbons + smoke trails.
        let mut vfx = VfxState::new();
        assert!(vfx.spawn_elemental_shot_fx(
            [48.0, 8.0, 56.0],
            [1800.0, 8.0, 56.0],
            VfxElement::Kinetic,
            true,
        ));
        assert_eq!(vfx.muzzle_flash_count(), 1);
        assert_eq!(vfx.tracer_count(), 1);
        assert!(
            vfx.combat_alpha_particle_count() >= 1,
            "primary shot must emit barrel gunsmoke wisp alongside muzzle flash"
        );
        assert!(
            DEFAULT_MUZZLE_FLASH_DURATION >= 0.045
                && DEFAULT_TRACER_HALF_WIDTH >= 2.0
                && vfx.muzzle_flashes[0].duration >= 0.06
                && vfx.tracers[0].duration >= 0.14,
            "muzzle flash duration and tracer width must stay clearly visible at 30-60 fps"
        );

        let mut gyro = VfxState::new();
        assert!(gyro.spawn_projectile_trail_fx(
            [140.0, 0.0, 60.0],
            [80.0, 0.0, 60.0],
            [1.0, 0.0, 0.0],
            ProjectileVfxKind::TorgueGyrojet,
            VfxElement::Explosive,
        ));
        assert!(gyro.muzzle_flash_count() >= 1);
        assert!(gyro.tracer_count() >= 1);
        assert!(gyro.combat_alpha_particle_count() >= 2);
    }

    #[test]
    fn wave38_all_three_vfx_wgsl_shaders_pass_naga_validation_with_exact_uniform_spans() {
        let cases: [(&str, &str, &str, u64); 3] = [
            ("QUAD_SHADER", QUAD_SHADER, "Globals", VFX_QUAD_GLOBALS_BYTES),
            (
                "WEATHER_SUBUV_SHADER",
                WEATHER_SUBUV_SHADER,
                "Globals",
                VFX_QUAD_GLOBALS_BYTES,
            ),
            (
                "PHASELOCK_SHADER",
                PHASELOCK_SHADER,
                "PhaselockUniform",
                VFX_PHASELOCK_UNIFORM_BYTES,
            ),
        ];

        for (label, source, struct_name, expected_bytes) in cases {
            let parsed = wgpu::naga::front::wgsl::parse_str(source);
            assert!(
                parsed.is_ok(),
                "{label} failed Naga WGSL parse: {:?}",
                parsed.err().map(|e| e.emit_to_string(source))
            );
            if let Ok(module) = parsed {
                let mut validator = wgpu::naga::valid::Validator::new(
                    wgpu::naga::valid::ValidationFlags::all(),
                    wgpu::naga::valid::Capabilities::default(),
                );
                let valid = validator.validate(&module);
                assert!(
                    valid.is_ok(),
                    "{label} failed Naga WGSL validation: {:?}",
                    valid.err().map(|e| e.emit_to_string(source))
                );

                let found = module
                    .types
                    .iter()
                    .find(|(_, ty)| ty.name.as_deref() == Some(struct_name));
                assert!(found.is_some(), "{label} missing uniform struct {struct_name}");
                if let Some((_, ty)) = found {
                    if let wgpu::naga::TypeInner::Struct { span, .. } = &ty.inner {
                        assert_eq!(
                            u64::from(*span),
                            expected_bytes,
                            "{label} {struct_name} Naga span must match {expected_bytes} bytes"
                        );
                        assert_eq!(*span % 16, 0, "{label} {struct_name} must be 16-byte aligned");
                    } else {
                        assert!(false, "{label} {struct_name} must be a struct");
                    }
                }
            }
        }
    }

    #[test]
    fn wave44_weather_subuv_and_quad_shaders_soften_screen_splats_and_remove_asterisk_star_lobes() {
        // Screen lens splat shader softens edge feather & luma ramp and caps alpha at 0.18 / 0.16.
        assert!(WEATHER_SUBUV_SHADER.contains("let edge_feather = 1.0 - smoothstep(0.35, 0.92, r);"));
        assert!(WEATHER_SUBUV_SHADER.contains("smoothstep(0.14, 0.78, splat_luma) * erode * edge_feather"));
        assert!(WEATHER_SUBUV_SHADER.contains("clamp(mask * in.color.a, 0.0, 0.18)"));
        assert!(WEATHER_SUBUV_SHADER.contains("clamp(core * edge_feather * in.color.a, 0.0, 0.16)"));
        assert!(!WEATHER_SUBUV_SHADER.contains("smoothstep(0.68, 0.98, r)"));
        assert!(!WEATHER_SUBUV_SHADER.contains("smoothstep(0.08, 0.58, splat_luma)"));
        assert!(!WEATHER_SUBUV_SHADER.contains("cos(ang * 6.0"));

        // World falling snowflake SubUV & procedural fallback remove bloated 6-pointed star lobes
        // (while leaving the unrelated hexagonal shield impact ring in `shape < 21.5` intact).
        assert!(WEATHER_SUBUV_SHADER.contains("let flake_feather = 1.0 - smoothstep(0.32, 0.86, r);"));
        assert!(WEATHER_SUBUV_SHADER.contains("smoothstep(0.18, 0.72, luma) * flake_feather"));
        let flake_start = QUAD_SHADER
            .find("else if (shape < 11.5)")
            .expect("snowflake branch start");
        let flake_end = QUAD_SHADER[flake_start..]
            .find("else if (shape < 12.5)")
            .expect("snowflake branch end");
        let snowflake_branch = &QUAD_SHADER[flake_start..flake_start + flake_end];
        assert!(!snowflake_branch.contains("cos(ang * 6.0"));
        assert!(snowflake_branch.contains("let core = 1.0 - smoothstep(0.10, 0.50, r);"));
    }
}
