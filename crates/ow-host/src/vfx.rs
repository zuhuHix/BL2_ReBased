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

use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use wgpu::util::DeviceExt;

use crate::ambient_vfx::{AmbientQuad, AmbientQuadShape, AmbientVfxState, MAX_AMBIENT_QUADS};
use crate::frame::Mat4;
use crate::loot::LootBeamVisual;
use crate::render::{DEPTH_FORMAT, FRONT_FACE, supports_scene_target};

/// Hard cap on simultaneously rendered VFX quads so dynamic GPU vertex uploads stay strictly bounded.
pub const MAX_VFX_QUADS: usize = 1024;
/// Maximum vertices corresponding to [`MAX_VFX_QUADS`].
pub const MAX_VFX_VERTICES: usize = MAX_VFX_QUADS * 4;
/// Maximum `u32` indices corresponding to [`MAX_VFX_QUADS`].
pub const MAX_VFX_INDICES: usize = MAX_VFX_QUADS * 6;
/// Bytes per quad VFX vertex: `position: vec3<f32>` (12) + `uv: vec2<f32>` (8) + `color: vec4<f32>` (16) +
/// `style: vec2<f32>` (8).
pub const VFX_VERTEX_BYTES: usize = 44;
/// Bytes of the quad VFX globals uniform (`view_proj: mat4x4<f32>`).
const GLOBALS_BYTES: u64 = 64;

/// Bytes per 3D Phaselock vortex vertex: `position: vec3<f32>` (12) + `normal: vec3<f32>` (12) +
/// `uv: vec2<f32>` (8) + `part: f32` (4).
pub const PHASELOCK_VERTEX_BYTES: usize = 36;
/// Bytes of the 3D Phaselock uniform (`view_proj` 64 + `center_radius` 16 + `camera_time` 16 + `color_alpha` 16 +
/// `anim_params` 16).
const PHASELOCK_UNIFORM_BYTES: u64 = 128;

/// Default bullet tracer lifetime in seconds (**UNVERIFIED** host approximation, ~0.08-0.15 s).
pub const DEFAULT_TRACER_DURATION: f32 = 0.11;
/// Default bullet tracer half-width in uu (**UNVERIFIED** host approximation).
pub const DEFAULT_TRACER_HALF_WIDTH: f32 = 1.25;
/// Default linear RGB colour for bullet tracers (**UNVERIFIED** host approximation).
pub const DEFAULT_TRACER_COLOR: [f32; 3] = [2.4, 1.75, 0.65];

/// Default muzzle flash lifetime in seconds (**UNVERIFIED** host approximation, ~0.04 s).
pub const DEFAULT_MUZZLE_FLASH_DURATION: f32 = 0.042;
/// Default linear RGB warm-amber muzzle flash colour (**UNVERIFIED** host approximation).
pub const DEFAULT_MUZZLE_FLASH_COLOR: [f32; 3] = [3.2, 1.75, 0.45];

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

const _: () = assert!(MAX_AMBIENT_QUADS <= MAX_VFX_QUADS);
const _: () = assert!(MAX_IMPACT_DECALS <= MAX_VFX_QUADS);

const PART_CORE_SPHERE: f32 = 0.0;
const PART_RING_A: f32 = 1.0;
const PART_RING_B: f32 = 2.0;
const PART_OUTER_BUBBLE: f32 = 3.0;

const QUAD_SHADER: &str = r#"
struct Globals {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // x = shape id (0 tracer, 1 muzzle starburst, 2 impact spark, 3 loot beam, 4 loot gem,
    // 5 smoke wisp, 6 dust mote, 7 holo wisp, 8 brass casing, 9 nova ring, 10 status particle,
    // 11 snowflake crystal, 12 snow gust wisp, 13 flame plume, 14 drip droplet, 15 beacon flare,
    // 16 ground shadow, 17 Siren tendril arc, 18 Cloud Kill acid mist, 19 Sweet Release healing orb,
    // 20 blood splatter, 21 hexagonal shield ring, 22 bullet-hole decal, 23 scorch-ring decal,
    // 24 blood-splat decal, 25 ice-crack decal),
    // y = animation phase / rotation angle
    @location(3) style: vec2<f32>,
};

struct VertexOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    @location(2) style: vec2<f32>,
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
    } else if (v.style.x > 21.5 && out.clip.w > 2.0) {
        // Persistent surface impact decals (shapes 22..=25) already sit +1.5 uu along surface normal;
        // add a small distance-scaled reverse-Z pull to stay Z-fighting-free at long range (UNVERIFIED).
        out.clip.z *= 1.0 + min(0.008, 3.0 / out.clip.w);
    }
    out.uv = v.uv;
    out.color = v.color;
    out.style = v.style;
    return out;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let shape = in.style.x;
    let phase = in.style.y;
    let uv = in.uv;
    let r = length(uv);
    var rgb = in.color.rgb;
    var mask = 0.0;

    if (shape < 0.5) {
        // Bullet tracer beam: hot core + soft outer glow, tapered smoothly at tail, head, and sides (UNVERIFIED).
        let core = exp(-uv.x * uv.x * 14.0);
        let glow = exp(-uv.x * uv.x * 2.8) * 0.45;
        let tail_taper = smoothstep(-1.0, -0.35, uv.y);
        let head_taper = 1.0 - smoothstep(0.72, 1.0, uv.y);
        let side_taper = 1.0 - smoothstep(0.75, 1.0, abs(uv.x));
        mask = (core + glow) * tail_taper * head_taper * side_taper;
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.98, 0.90) * 2.5, clamp(core * 0.65, 0.0, 1.0));
    } else if (shape < 1.5) {
        // Muzzle flash warm-amber starburst billboard (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let spikes_a = pow(abs(cos(ang * 3.0)), 6.0);
        let spikes_b = pow(abs(sin(ang * 2.0 + 0.5)), 8.0);
        let rays = spikes_a * 0.65 + spikes_b * 0.35;
        let core = exp(-r * r * 11.0);
        let flare = exp(-r * 2.9) * (0.35 + 0.65 * rays) * (1.0 - smoothstep(0.15, 1.0, r));
        let outer_cut = 1.0 - smoothstep(0.75, 1.0, r);
        mask = clamp(core + flare, 0.0, 1.0) * outer_cut;
        rgb = mix(in.color.rgb, vec3<f32>(1.0, 0.96, 0.85) * 3.0, clamp(core * 0.75, 0.0, 1.0));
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
        let top_fade = pow(clamp(1.0 - t_h, 0.0, 1.0), 1.85);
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
        let edge_soft = pow(radial, 1.55);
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
        let glint = pow(glint_band, 3.0) * (0.65 + 0.35 * abs(sin(phase * 2.0)));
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
        // Crisp soft circular snowflake crystal with subtle 6-fold crystalline facets & zero square edge (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase * 0.35;
        let crystal = 0.86 + 0.14 * cos(ang * 6.0);
        let core = 1.0 - smoothstep(0.16, 0.58, r / crystal);
        let soft_halo = exp(-r * r * 5.2) * 0.45;
        let outer_cut = 1.0 - smoothstep(0.62, 0.98, r);
        mask = clamp((core * 0.92 + soft_halo) * outer_cut, 0.0, 1.0);
        let core_tint = min(in.color.rgb * 1.18, vec3<f32>(0.90, 0.94, 0.98));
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
        mask = clamp(pow(radial, 1.85) * wisp, 0.0, 1.0);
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
        let top_fade = pow(clamp(1.0 - t_h, 0.0, 1.0), 1.35);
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
        let half_w = mix(0.42, 0.12, pow(t_h, 1.35));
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
        let edge_fade = pow(clamp(1.0 - rn * rn, 0.0, 1.0), 2.0);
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
        let bubble = pow(clamp(swirl_a * swirl_b, 0.0, 1.0), 2.4) * 0.65;
        let mist = pow(radial, 1.45) * (0.48 + 0.34 * swirl_a + 0.18 * swirl_b);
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
        let edge = pow(clamp(1.0 - rn * rn, 0.0, 1.0), 1.8);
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
        let crack_wave = pow(abs(cos(ang * 3.5 + sin(r * 6.0 + phase) * 0.4)), 18.0);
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
    } else {
        // Persistent IceCrack decal: frosted crystalline radial fracture lines + pale icy impact core (UNVERIFIED).
        if (r >= 0.98) {
            discard;
        }
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5) + phase;
        let crack_a = pow(abs(cos(ang * 3.0 + sin(r * 5.0 + phase) * 0.25)), 24.0);
        let crack_b = pow(abs(sin(ang * 5.0 - r * 3.2 + phase * 1.7)), 32.0) * 0.75;
        let ring_fracture = exp(-((r - 0.48) * (r - 0.48)) * 75.0) * (0.65 + 0.35 * sin(ang * 6.0 + phase));
        let frost_core = (1.0 - smoothstep(0.08, 0.56, r)) * 0.68;
        let frost_halo = (1.0 - smoothstep(0.32, 0.92, r)) * 0.28;
        let radial_lines = (crack_a + crack_b) * (1.0 - smoothstep(0.55, 0.96, r));
        let outer_cut = 1.0 - smoothstep(0.82, 0.98, r);
        mask = clamp((frost_core + frost_halo + radial_lines * 0.92 + ring_fracture * 0.62) * outer_cut, 0.0, 1.0);
        let frost_white = vec3<f32>(0.88, 0.96, 1.00);
        let crack_highlight = clamp(radial_lines * 0.75 + ring_fracture * 0.55 + frost_core * 0.35, 0.0, 1.0);
        rgb = mix(in.color.rgb, frost_white, crack_highlight);
    }

    rgb = max(rgb, vec3<f32>(0.0));
    // Guard against any non-shadow quad emitting a pitch-black opaque rectangle (UNVERIFIED safety floor).
    let peak_rgb = max(rgb.r, max(rgb.g, rgb.b));
    if ((shape < 15.5 && peak_rgb <= 0.005) || (shape > 16.5 && peak_rgb <= 0.005)) {
        discard;
    }
    let alpha = clamp(mask * in.color.a, 0.0, 1.0);
    if (alpha <= 0.001) {
        discard;
    }
    return vec4<f32>(rgb, alpha);
}
"#;

const PHASELOCK_SHADER: &str = r#"
const TAU: f32 = 6.28318530718;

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
};

@group(0) @binding(0) var<uniform> u: PhaselockUniform;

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

    if (in.part < 0.5) {
        // Inner 3D energy core: deep-violet interior contrast + iridescent Fresnel + scrolling helical Siren
        // plasma filaments (UNVERIFIED host approximation informed by PHASELOCK_STOCK_DATA.md Round 5/14).
        let fresnel_soft = pow(rim, 1.65);
        let fresnel_edge = pow(rim, 3.1);
        let helix_a = max(0.5 + 0.5 * sin(in.uv.x * TAU * 4.0 + in.uv.y * TAU * 3.0 - t * 4.8), 0.0);
        let helix_b = max(0.5 + 0.5 * sin(in.uv.x * TAU * 3.0 - in.uv.y * TAU * 5.0 + t * 3.6), 0.0);
        let plasma = pow(max(helix_a * 0.62 + helix_b * 0.38, 0.0), 1.75);
        let cyan_vein = pow(clamp(helix_a * helix_b, 0.0, 1.0), 2.8);

        rgb = mix(deep_violet, siren_magenta, clamp(0.32 + plasma * 0.68, 0.0, 1.0));
        rgb = mix(rgb, arcane_cyan, clamp(cyan_vein * 0.68 + fresnel_edge * (0.20 + 0.16 * iridescence), 0.0, 0.74));
        // Keep per-layer intensity controlled so overlapping shells never clip to flat white.
        rgb = rgb * (0.54 + 0.46 * fresnel_soft + 0.10 * collapse);
        layer_alpha = (0.20 + 0.28 * plasma + 0.30 * fresnel_soft) * (0.85 + 0.15 * u.anim_params.w);
    } else if (in.part < 2.5) {
        // Counter-rotating 3D toroidal energy tendril rings with crackling plasma knots (UNVERIFIED).
        let is_ring_b = step(1.5, in.part);
        let dir = mix(1.0, -1.0, is_ring_b);
        let speed_boost = 1.0 + collapse * 0.85;
        let pulse_a = max(0.5 + 0.5 * sin(in.uv.x * TAU * 3.0 - dir * t * 6.4 * speed_boost), 0.0);
        let pulse_b = max(0.5 + 0.5 * sin(in.uv.x * TAU * 9.0 + dir * t * 9.2 * speed_boost + in.uv.y * TAU * 2.0), 0.0);
        let filament = pow(clamp(pulse_a * pulse_b, 0.0, 1.0), 2.2);
        let energy = 0.34 + 0.44 * pow(pulse_a, 1.6) + 0.22 * pulse_b;
        let tube_rim = pow(rim, 1.35);

        let base_ring = mix(siren_magenta, deep_violet * 1.18, is_ring_b * 0.45);
        let cyan_mix = clamp((0.20 + 0.40 * is_ring_b) * (pulse_a * pulse_a) + 0.22 * filament + 0.18 * tube_rim, 0.0, 0.78);
        rgb = mix(base_ring, arcane_cyan, cyan_mix) * (0.64 + 0.36 * energy);
        layer_alpha = (0.28 + 0.34 * energy + 0.12 * filament) * (0.72 + 0.28 * (1.0 - rim * 0.4));
    } else {
        // Outer translucent containment bubble sphere: iridescent violet-magenta-cyan Fresnel rim +
        // swirling arcane tendril wisps + late-hold SphereCollapse edge frill shimmer (UNVERIFIED).
        let crisp_rim = pow(rim, 2.75);
        let soft_shell = pow(rim, 1.35) * 0.22;
        let frill = 1.0 + collapse * 0.32 * sin(in.uv.x * TAU * 11.0 + in.uv.y * TAU * 7.0 - t * 6.0);
        let band_a = max(0.5 + 0.5 * sin(in.uv.y * TAU * 5.0 + in.uv.x * TAU * 2.0 - t * 2.9), 0.0);
        let band_b = max(0.5 + 0.5 * cos(in.uv.y * TAU * 8.0 - in.uv.x * TAU * 3.0 + t * 2.1), 0.0);
        let arcane_band = pow(band_a, 3.8) * 0.65 + pow(band_b, 4.8) * 0.35;

        rgb = mix(deep_violet, siren_magenta, clamp(crisp_rim * 0.72 + arcane_band * 0.42, 0.0, 1.0));
        rgb = mix(
            rgb,
            arcane_cyan,
            clamp(arcane_band * crisp_rim * 0.58 + crisp_rim * iridescence * 0.24 + collapse * 0.28, 0.0, 0.62),
        );
        rgb = rgb * (0.50 + 0.50 * crisp_rim * frill + 0.18 * collapse);
        layer_alpha = soft_shell * 0.45 + crisp_rim * (0.44 + 0.16 * collapse) + arcane_band * (0.11 + 0.18 * crisp_rim);
    }

    rgb = max(rgb, vec3<f32>(0.0));
    let peak = max(rgb.r, max(rgb.g, rgb.b));
    let final_alpha = clamp(layer_alpha * u.color_alpha.a, 0.0, 0.85);
    if (final_alpha <= 0.002 || peak <= 0.005) {
        discard;
    }
    return vec4<f32>(min(rgb, vec3<f32>(1.15)), final_alpha);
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

/// Evaluates the deterministic 3D Phaselock animation envelope (cast scale-in, sustained breathing pulse,
/// final-`2.0 s` `SphereCollapse` ramp, and end-of-duration collapse fade-out).
pub fn evaluate_phaselock_anim(orb: &PhaselockOrb, sim_time: f32) -> PhaselockAnimState {
    let t = if sim_time.is_finite() { sim_time } else { 0.0 };
    let age = (orb.duration - orb.remaining).max(0.0);
    let progress = if orb.duration > 0.0 {
        (age / orb.duration).clamp(0.0, 1.0)
    } else {
        1.0
    };

    // Smooth ease-out cubic scale-in over the first 0.18 s.
    let in_lin = (age / 0.18).clamp(0.0, 1.0);
    let inv_in = 1.0 - in_lin;
    let scale_in = 1.0 - inv_in * inv_in * inv_in;
    let settle_bump = 0.06 * sin_f64(f64::from(in_lin) * std::f64::consts::PI) as f32;

    // Smoothstep collapse fade-out over the final 0.28 s.
    let out_lin = (orb.remaining / 0.28).clamp(0.0, 1.0);
    let fade_out = out_lin * out_lin * (3.0 - 2.0 * out_lin);

    let sphere_collapse = match orb.sphere_collapse {
        Some(c) if c.is_finite() => c.clamp(0.0, PHASELOCK_MAX_COLLAPSE_VALUE),
        _ => evaluate_phaselock_sphere_collapse(orb.remaining, orb.duration),
    };
    let collapse_shrink = 1.0 - 0.32 * sphere_collapse;

    let pulse = 1.0 + 0.045 * sin_f64(f64::from(t) * 5.2) as f32;
    let radius_scale = ((0.25 + 0.75 * scale_in + settle_bump)
        * (0.35 + 0.65 * fade_out)
        * collapse_shrink
        * pulse)
        .max(0.05);
    let effective_radius = orb.radius * radius_scale;
    let alpha = (scale_in * fade_out).clamp(0.0, 1.0);

    PhaselockAnimState {
        effective_radius,
        alpha,
        scale_in,
        fade_out,
        progress,
        pulse,
        sphere_collapse,
        sim_time: t,
    }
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

fn push_phaselock_vertex(
    out: &mut Vec<u8>,
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    part: f32,
) {
    for v in pos
        .into_iter()
        .chain(normal)
        .chain(uv)
        .chain([part])
    {
        out.extend_from_slice(&v.to_le_bytes());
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
                [(nx * radius) as f32, (ny * radius) as f32, (nz * radius) as f32],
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

/// Swirling or arcing Siren energy ribbon emitted by Phaselock, Converge, Helios, Ruin, and miss fizzles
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
    phase_seed: f32,
    age: f32,
    duration: f32,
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
    loot_beams: Vec<LootBeamVisual>,
}

impl VfxState {
    pub fn new() -> Self {
        Self::default()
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
        self.loot_beams.clear();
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
            && self.loot_beams.is_empty()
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
            t.age < t.duration
        });
        self.muzzle_flashes.retain_mut(|m| {
            m.age += dt;
            m.age < m.duration
        });
        self.sparks.retain_mut(|s| {
            s.age += dt;
            if s.age >= s.duration {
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
            if c.age >= c.duration {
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
            r.age < r.duration
        });
        self.tendrils.retain_mut(|tr| {
            tr.age += dt;
            if tr.age >= tr.duration {
                return false;
            }
            if tr.mode == TendrilMode::Orbiting {
                tr.orbit_angle += tr.orbit_speed * dt;
            }
            tr.orbit_angle.is_finite()
        });
        self.acid_clouds.retain_mut(|c| {
            c.age += dt;
            c.age < c.duration
        });
        self.healing_orbs.retain_mut(|o| {
            o.age += dt;
            if o.age >= o.duration {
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
            if p.age >= p.duration {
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
            if p.age >= p.duration {
                return false;
            }
            let damping = (1.0 - p.drag * dt).max(0.0);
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
    }

    /// Spawns a short warm-amber muzzle flash starburst at `position` (uu) with half-size `scale` (uu).
    /// Returns `false` if inputs are non-finite or `scale <= 0`.
    pub fn spawn_muzzle_flash(&mut self, position: [f32; 3], scale: f32) -> bool {
        if !is_finite_3(position) || !scale.is_finite() || scale <= 0.0 {
            return false;
        }
        let roll_rad = self.next_unit() * std::f32::consts::TAU;
        if self.muzzle_flashes.len() >= MAX_VFX_QUADS {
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
        if self.tracers.len() >= MAX_VFX_QUADS {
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
            if self.sparks.len() >= MAX_VFX_QUADS {
                self.sparks.remove(0);
            }
            self.sparks.push(SparkEffect {
                position,
                velocity: vel,
                half_size,
                color,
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

        // 1. Tinted muzzle flash starburst.
        let roll_rad = self.next_unit() * std::f32::consts::TAU;
        if self.muzzle_flashes.len() >= MAX_VFX_QUADS {
            self.muzzle_flashes.remove(0);
        }
        self.muzzle_flashes.push(MuzzleFlashEffect {
            position: muzzle_world,
            half_size: 6.2,
            color: muzzle_color,
            roll_rad,
            age: 0.0,
            duration: DEFAULT_MUZZLE_FLASH_DURATION,
        });

        // 2. Tinted tracer beam.
        if self.tracers.len() >= MAX_VFX_QUADS {
            self.tracers.remove(0);
        }
        self.tracers.push(TracerEffect {
            start: muzzle_world,
            end: impact_world,
            color: elem_color,
            half_width: DEFAULT_TRACER_HALF_WIDTH,
            age: 0.0,
            duration: DEFAULT_TRACER_DURATION,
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
                if self.casings.len() >= MAX_VFX_QUADS {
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

        if self.burst_rings.len() >= MAX_VFX_QUADS / 4 {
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
            if self.sparks.len() >= MAX_VFX_QUADS {
                self.sparks.remove(0);
            }
            self.sparks.push(SparkEffect {
                position: center_world,
                velocity: vel,
                half_size,
                color,
                age: 0.0,
                duration: dur,
            });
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
            if !is_finite_3(pos) || !is_finite_3(vel) {
                continue;
            }
            if self.status_particles.len() >= MAX_VFX_QUADS {
                self.status_particles.remove(0);
            }
            self.status_particles.push(StatusParticleEffect {
                position: pos,
                velocity: vel,
                accel_z,
                half_size,
                color,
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

    fn push_burst_ring(
        &mut self,
        center: [f32; 3],
        max_radius: f32,
        color: [f32; 3],
        duration: f32,
        inward: bool,
    ) {
        if !is_finite_3(center)
            || !max_radius.is_finite()
            || max_radius <= 0.0
            || !is_non_negative_3(color)
            || !duration.is_finite()
            || duration <= 0.0
        {
            return;
        }
        let phase_seed = self.next_unit() * std::f32::consts::TAU;
        if self.burst_rings.len() >= MAX_VFX_QUADS / 4 {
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
            shape: SHAPE_NOVA_RING,
            surface_normal: None,
        });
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
        if self.combat_alpha_particles.len() >= MAX_VFX_QUADS {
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
            || !spark.duration.is_finite()
            || spark.duration <= 0.0
        {
            return;
        }
        if self.sparks.len() >= MAX_VFX_QUADS {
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
                // Directional crimson/dark-red blood droplets arcing under gravity + fine crimson mist.
                self.emit_alpha_cone(
                    pos, n, t1, t2, 7, SHAPE_BLOOD_SPLATTER,
                    [[0.78, 0.045, 0.035], [0.44, 0.022, 0.020]],
                    (0.25, 0.85), (95.0, 235.0), -560.0, 0.55,
                    (2.6, 4.8), (4.2, 6.8), 0.92, 9.0, (0.28, 0.44),
                );
                self.emit_alpha_cone(
                    pos, n, t1, t2, 3, SHAPE_BLOOD_SPLATTER,
                    [[0.50, 0.025, 0.024], [0.42, 0.020, 0.020]],
                    (0.35, 0.85), (35.0, 80.0), -90.0, 3.2,
                    (4.8, 6.8), (13.5, 17.5), 0.54, 2.8, (0.30, 0.46),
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
                if self.burst_rings.len() >= MAX_VFX_QUADS / 4 {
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
            ImpactSurfaceKind::Stone => {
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
                // Warm ochre/timber sawdust plumes + small friction sparks.
                self.emit_alpha_cone(
                    pos, n, t1, t2, 5, SHAPE_SMOKE_WISP,
                    [[0.56, 0.38, 0.20], [0.38, 0.24, 0.12]],
                    (0.30, 0.85), (35.0, 95.0), -140.0, 2.6,
                    (3.5, 5.6), (12.0, 16.5), 0.58, 3.2, (0.32, 0.48),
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
        self.impact_decals.push(ImpactDecal {
            position: pos,
            normal: unit_normal,
            radius_uu: radius_uu.clamp(1.0, 260.0),
            kind,
            roll_rad,
            phase_seed,
            age: 0.0,
            duration: DECAY_LIFETIME_SEC,
        });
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
        let core_size = 5.2 + self.next_unit() * 1.6;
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
            (6.0_f64, 5.5_f32, 19.0_f32, 0.55_f32, 0.54_f32, smoke_tint_warm, 36.0_f32, 2.4_f32),
            (11.0_f64, 7.2_f32, 25.0_f32, 0.72_f32, 0.38_f32, [0.34, 0.35, 0.38], 28.0_f32, 2.8_f32),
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

    fn push_tendril(&mut self, tendril: TendrilArcEffect) {
        if !is_finite_3(tendril.start)
            || !is_finite_3(tendril.end)
            || !is_non_negative_3(tendril.color)
            || !tendril.half_width.is_finite()
            || tendril.half_width <= 0.0
            || !tendril.duration.is_finite()
            || tendril.duration <= 0.0
        {
            return;
        }
        if self.tendrils.len() >= MAX_VFX_QUADS / 2 {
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
                phase_seed,
                age: 0.0,
                duration: 0.65,
            });
        }

        let _ = self.spawn_impact_colored(center_world, [0.0, 0.0, 1.0], PHASELOCK_TENDRIL_CYAN_RGB);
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
                if self.sparks.len() >= MAX_VFX_QUADS {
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
        if self.acid_clouds.len() >= 16 {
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
                    phase_seed,
                    age: 0.0,
                    duration: dur,
                });
            }

            // 4 radial sparks per Ruin element (16 total).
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
                if self.sparks.len() >= MAX_VFX_QUADS {
                    self.sparks.remove(0);
                }
                self.sparks.push(SparkEffect {
                    position: center_world,
                    velocity: vel,
                    half_size,
                    color,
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
            if self.healing_orbs.len() >= MAX_SWEET_RELEASE_ORBS * 4 {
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
    let s = [
        f64::from(start[0]),
        f64::from(start[1]),
        f64::from(start[2]),
    ];
    let e = [f64::from(end[0]), f64::from(end[1]), f64::from(end[2])];
    let dir = [e[0] - s[0], e[1] - s[1], e[2] - s[2]];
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
    let side = normalize_f64(cross(unit_dir, to_cam))
        .or_else(|| normalize_f64(cross(unit_dir, camera_up)))
        .or_else(|| normalize_f64(cross(unit_dir, camera_right)))
        .unwrap_or(camera_right);
    let w = f64::from(half_width);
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
        .saturating_add(state.loot_beams.len());
    if quad_effects_total == 0 {
        return Ok((Vec::new(), 0));
    }

    let est_quads = quad_effects_total.min(MAX_VFX_QUADS);
    let mut bytes = Vec::with_capacity(est_quads * 4 * VFX_VERTEX_BYTES);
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
            &mut bytes,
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
            &mut bytes,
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
                &mut bytes,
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
                &mut bytes,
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
            &mut bytes,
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

    // 3b. Swirling Phaselock energy tendrils, Converge singularity pull arcs, and Ruin/Helios arcs.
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
            &mut bytes,
            &mut quads,
            seg_start,
            seg_end,
            tr.half_width * (0.85 + 0.30 * (1.0 - t)),
            cam_pos,
            right,
            up,
            [tr.color[0], tr.color[1], tr.color[2], alpha],
            [SHAPE_TENDRIL_ARC, phase],
        );
    }

    // 3c. Sweet Release homing magenta-pink healing orbs + trailing energy streaks.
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
            &mut bytes,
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
                &mut bytes,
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
                &mut bytes,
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
            &mut bytes,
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

    // 5. Elemental status-tick particles drifting around afflicted enemies.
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
            &mut bytes,
            &mut quads,
            p.position,
            size,
            right,
            up,
            p.phase_seed + state.elapsed * 2.5,
            [p.color[0], p.color[1], p.color[2], alpha],
            [SHAPE_STATUS, p.phase_seed + state.elapsed],
        );
    }

    // 6. Impact sparks.
    for s in &state.sparks {
        if quads >= MAX_VFX_QUADS {
            break;
        }
        let t = (s.age / s.duration).clamp(0.0, 1.0);
        let alpha = (1.0 - t) * (1.0 - t * 0.4);
        let size = s.half_size * (1.0 - 0.45 * t);
        push_billboard(
            &mut bytes,
            &mut quads,
            s.position,
            size,
            right,
            up,
            0.0,
            [s.color[0], s.color[1], s.color[2], alpha],
            [SHAPE_SPARK, t],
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
            &mut bytes,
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

    Ok((bytes, quads))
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
        return Ok((Vec::new(), 0));
    }

    let est_quads = state.combat_alpha_particles.len().min(MAX_VFX_QUADS);
    let mut bytes = Vec::with_capacity(est_quads * 4 * VFX_VERTEX_BYTES);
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
            &mut bytes,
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

    Ok((bytes, quads))
}

/// Deterministically builds little-endian GPU vertex bytes and quad count for active persistent surface
/// impact decals in `state`'s 64-slot ring buffer, oriented onto each hit surface normal at
/// `pos + normal * 1.5` uu with smooth fade-out over the final `3.0 s` (**UNVERIFIED** host polish).
pub fn build_impact_decal_vertices(state: &VfxState) -> (Vec<u8>, usize) {
    if state.impact_decals.is_empty() {
        return (Vec::new(), 0);
    }
    let mut bytes = Vec::with_capacity(state.impact_decals.len() * 4 * VFX_VERTEX_BYTES);
    let mut quads = 0usize;

    for d in state.impact_decals.iter_oldest_first() {
        if quads >= MAX_IMPACT_DECALS {
            break;
        }
        let remaining = (d.duration - d.age).max(0.0);
        let fade_t = (remaining / IMPACT_DECAL_FADE_OUT_SEC).clamp(0.0, 1.0);
        let fade = fade_t * fade_t * (3.0 - 2.0 * fade_t);
        let (shape, color_rgb, base_alpha) = match d.kind {
            ImpactDecalKind::BulletHole => (SHAPE_DECAL_BULLET_HOLE, [0.38, 0.34, 0.28], 0.94_f32),
            ImpactDecalKind::ScorchRing => (SHAPE_DECAL_SCORCH_RING, [0.85, 0.36, 0.10], 0.92_f32),
            ImpactDecalKind::BloodSplat => (SHAPE_DECAL_BLOOD_SPLAT, [0.56, 0.028, 0.025], 0.90_f32),
            ImpactDecalKind::IceCrack => (SHAPE_DECAL_ICE_CRACK, [0.58, 0.88, 0.98], 0.88_f32),
        };
        let alpha = (base_alpha * fade).clamp(0.0, 1.0);
        push_surface_quad(
            &mut bytes,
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

    (bytes, quads)
}

/// Deterministically builds little-endian GPU vertex bytes and quad counts for active ambient particles in
/// `ambient` split into `(alpha_bytes, alpha_quads, additive_bytes, additive_quads)`, strictly bounded by
/// [`MAX_AMBIENT_QUADS`].
pub fn build_ambient_vfx_vertices(
    camera_pos: [f32; 3],
    camera_right: [f32; 3],
    camera_up: [f32; 3],
    ambient: &AmbientVfxState,
) -> Result<(Vec<u8>, usize, Vec<u8>, usize), String> {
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
        return Ok((Vec::new(), 0, Vec::new(), 0));
    }

    let (alpha_list, add_list) = ambient.collect_quads(camera_pos);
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

    let pack_list = |list: &[AmbientQuad], cap: usize| -> (Vec<u8>, usize) {
        let take_n = list.len().min(cap);
        let mut bytes = Vec::with_capacity(take_n * 4 * VFX_VERTEX_BYTES);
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
            push_billboard(
                &mut bytes,
                &mut count,
                q.position,
                q.half_size,
                right,
                up,
                q.roll_rad,
                q.color,
                [shape_id(q.shape), q.phase],
            );
        }
        (bytes, count)
    };

    let (alpha_bytes, alpha_quads) = pack_list(&alpha_list, MAX_AMBIENT_QUADS);
    let add_cap = MAX_AMBIENT_QUADS.saturating_sub(alpha_quads);
    let (add_bytes, add_quads) = pack_list(&add_list, add_cap);

    Ok((alpha_bytes, alpha_quads, add_bytes, add_quads))
}

fn encode_phaselock_uniform(
    view_proj: &Mat4,
    camera_pos: [f32; 3],
    orb: &PhaselockOrb,
    anim: &PhaselockAnimState,
) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(PHASELOCK_UNIFORM_BYTES as usize);
    for v in view_proj.cols.iter().flatten() {
        bytes.extend_from_slice(&v.to_le_bytes());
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
    ] {
        bytes.extend_from_slice(&v.to_le_bytes());
    }
    bytes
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

    phaselock_pipeline: wgpu::RenderPipeline,
    phaselock_uniform: wgpu::Buffer,
    phaselock_group: wgpu::BindGroup,
    phaselock_vertex_buffer: wgpu::Buffer,
    phaselock_index_buffer: wgpu::Buffer,
    phaselock_index_count: u32,
    phaselock_vertex_count: usize,
    phaselock_active: bool,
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
                    visibility: wgpu::ShaderStages::VERTEX,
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
                entry_point: Some("fs_main"),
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
            phaselock_pipeline,
            phaselock_uniform,
            phaselock_group,
            phaselock_vertex_buffer,
            phaselock_index_buffer,
            phaselock_index_count: u32::try_from(mesh.index_count).unwrap_or(0),
            phaselock_vertex_count: mesh.vertex_count,
            phaselock_active: false,
        })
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

    /// Number of active additive ambient quads (sparks, dust motes, hologram wisps) currently staged for [`Self::draw`].
    pub fn active_ambient_additive_quad_count(&self) -> usize {
        (self.active_ambient_add_index_count / 6) as usize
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
        if !view_proj.is_finite() {
            return Err("VFX view_proj matrix is not finite".into());
        }
        let (vertex_bytes, quad_count) =
            build_vfx_vertices(camera_pos, camera_right, camera_up, state)?;
        let (combat_alpha_bytes, combat_alpha_quads) =
            build_combat_alpha_vfx_vertices(camera_pos, camera_right, camera_up, state)?;
        let (decal_bytes, decal_quads) = build_impact_decal_vertices(state);

        let mut mat_bytes = Vec::with_capacity(GLOBALS_BYTES as usize);
        for v in view_proj.cols.iter().flatten() {
            mat_bytes.extend_from_slice(&v.to_le_bytes());
        }
        queue.write_buffer(&self.quad_globals, 0, &mat_bytes);
        if !vertex_bytes.is_empty() {
            queue.write_buffer(&self.quad_vertex_buffer, 0, &vertex_bytes);
        }
        self.active_quad_index_count = u32::try_from(quad_count * 6).unwrap_or(0);
        if !combat_alpha_bytes.is_empty() {
            queue.write_buffer(&self.combat_alpha_vertex_buffer, 0, &combat_alpha_bytes);
        }
        self.active_combat_alpha_index_count = u32::try_from(combat_alpha_quads * 6).unwrap_or(0);
        if !decal_bytes.is_empty() {
            queue.write_buffer(&self.decal_vertex_buffer, 0, &decal_bytes);
        }
        self.active_decal_index_count = u32::try_from(decal_quads * 6).unwrap_or(0);

        let (mut alpha_bytes, mut alpha_n, mut add_bytes, mut add_n) = if let Some(amb) = ambient
            && !amb.is_empty()
        {
            build_ambient_vfx_vertices(camera_pos, camera_right, camera_up, amb)?
        } else {
            (Vec::new(), 0usize, Vec::new(), 0usize)
        };
        if !ground_shadows.is_empty() {
            append_ground_shadow_vertices(&mut alpha_bytes, &mut alpha_n, ground_shadows);
        }
        if !glow_flares.is_empty() {
            append_glow_flare_vertices(&mut add_bytes, &mut add_n, camera_right, camera_up, glow_flares)?;
        }
        if !alpha_bytes.is_empty() {
            queue.write_buffer(&self.ambient_alpha_vertex_buffer, 0, &alpha_bytes);
        }
        if !add_bytes.is_empty() {
            queue.write_buffer(&self.ambient_add_vertex_buffer, 0, &add_bytes);
        }
        self.active_ambient_alpha_index_count = u32::try_from(alpha_n * 6).unwrap_or(0);
        self.active_ambient_add_index_count = u32::try_from(add_n * 6).unwrap_or(0);
        let (ambient_alpha_quads, ambient_add_quads) = (alpha_n, add_n);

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
                let uniform_bytes = encode_phaselock_uniform(view_proj, camera_pos, orb, &anim);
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

    /// Draws all staged persistent impact decals, ambient atmospheric wisps, alpha-blended surface impact
    /// plumes, 3D Phaselock vortex geometry, and additive quad VFX into an active scene render pass
    /// (`Depth32Float`, reverse-Z). Safe no-op when nothing is staged.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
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
}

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
            QUAD_SHADER.contains("pow(radial, 1.85)"),
            "SHAPE_SNOW_GUST must use pow(radial, 1.85) falloff"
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
        assert!(QUAD_SHADER.contains("pow(clamp(1.0 - t_h, 0.0, 1.0), 1.85)"));
        assert!(QUAD_SHADER.contains("in.color.rgb * 1.25"));
    }
}
