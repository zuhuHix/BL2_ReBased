//! Owner: lane G2-TEXTURED-SKINNED-GPU (Track G Wave 1). Self-contained `wgpu 30.0.1` clean-room VFX renderer for
//! glowing 3D gameplay effects (bullet tracers, muzzle flashes, impact sparks, and Maya's Phaselock orb).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room WGSL and wgpu 30.0.1 implementation matching
//! [`crate::render`]'s reverse-Z depth (`Depth32Float`, `CompareFunction::Greater`, depth-write OFF, additive
//! blending).
//!
//! **Status: UNVERIFIED.** Procedural quad shapes, beam widths, spark trajectories, colours, fade timings, and
//! Phaselock orb/halo appearance are clean-room host visual approximations; Borderlands 2's Cascade particle systems
//! and shaders are not read here (AGENTS.md rule 7).

use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use wgpu::util::DeviceExt;

use crate::frame::Mat4;
use crate::render::{DEPTH_FORMAT, FRONT_FACE, capture_order};

/// Hard cap on simultaneously rendered VFX quads so dynamic GPU vertex uploads stay strictly bounded.
pub const MAX_VFX_QUADS: usize = 1024;
/// Maximum vertices corresponding to [`MAX_VFX_QUADS`].
pub const MAX_VFX_VERTICES: usize = MAX_VFX_QUADS * 4;
/// Maximum `u32` indices corresponding to [`MAX_VFX_QUADS`].
pub const MAX_VFX_INDICES: usize = MAX_VFX_QUADS * 6;
/// Bytes per VFX vertex: `position: vec3<f32>` (12) + `uv: vec2<f32>` (8) + `color: vec4<f32>` (16) +
/// `style: vec2<f32>` (8).
pub const VFX_VERTEX_BYTES: usize = 44;
/// Bytes of the VFX globals uniform (`view_proj: mat4x4<f32>`).
const GLOBALS_BYTES: u64 = 64;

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

/// Default Siren purple/magenta linear RGB tint for Maya's Phaselock orb (**UNVERIFIED** host approximation).
pub const DEFAULT_PHASELOCK_COLOR: [f32; 3] = [0.82, 0.20, 1.0];

const SHAPE_TRACER: f32 = 0.0;
const SHAPE_MUZZLE: f32 = 1.0;
const SHAPE_SPARK: f32 = 2.0;
const SHAPE_PHASELOCK_ORB: f32 = 3.0;
const SHAPE_PHASELOCK_HALO: f32 = 4.0;

const SHADER: &str = r#"
struct Globals {
    view_proj: mat4x4<f32>,
};

@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
    // x = shape id (0 tracer, 1 muzzle starburst, 2 impact spark, 3 phaselock orb, 4 phaselock halo),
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
        // Bullet tracer beam: hot core + soft outer glow, tapered smoothly at tail and head (UNVERIFIED).
        let core = exp(-uv.x * uv.x * 14.0);
        let glow = exp(-uv.x * uv.x * 2.8) * 0.45;
        let tail_taper = smoothstep(-1.0, -0.35, uv.y);
        let head_taper = 1.0 - smoothstep(0.72, 1.0, uv.y);
        mask = (core + glow) * tail_taper * head_taper;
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
        mask = clamp(core + flare, 0.0, 1.0);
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
        // Maya's Phaselock pulsing purple/magenta energy orb (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let sphere_edge = 1.0 - smoothstep(0.84, 1.0, r);
        let core = exp(-r * r * 4.5) * 0.80;
        let rim = pow(clamp(r, 0.0, 1.0), 2.4) * sphere_edge * 1.10;
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5);
        let swirl = 0.82 + 0.18 * sin(ang * 4.0 + phase * 5.0 - r * 6.0);
        mask = clamp((core + rim) * swirl * sphere_edge, 0.0, 1.0);
        let hot_core = vec3<f32>(1.0, 0.78, 1.0) * 1.8;
        let shell_rim = in.color.rgb * 1.6;
        rgb = mix(shell_rim, hot_core, clamp(core * 0.75, 0.0, 1.0));
    } else {
        // Maya's Phaselock outer halo ring (UNVERIFIED).
        if (r >= 1.0) {
            discard;
        }
        let pulse_r = 0.70 + 0.035 * sin(phase * 6.0);
        let ring_d = r - pulse_r;
        let ring = exp(-ring_d * ring_d * 85.0);
        let ang = select(0.0, atan2(uv.y, uv.x), r > 1e-5);
        let arcs = 0.74 + 0.26 * cos(ang * 3.0 - phase * 4.5);
        let outer_fade = 1.0 - smoothstep(0.84, 1.0, r);
        mask = clamp(ring * arcs * outer_fade, 0.0, 1.0);
        rgb = in.color.rgb * 1.5;
    }

    let alpha = clamp(mask * in.color.a, 0.0, 1.0);
    if (alpha <= 0.001) {
        discard;
    }
    return vec4<f32>(rgb, alpha);
}
"#;

/// Active Phaselock energy orb specification rendered around a Phaselocked target.
///
/// **Status: UNVERIFIED** clean-room host visual approximation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockOrb {
    /// World-space centre of the Phaselock orb (uu).
    pub position: [f32; 3],
    /// Visual core radius in uu (outer halo expands around this).
    pub radius: f32,
    /// Remaining duration in seconds (used for smooth fade-out).
    pub remaining: f32,
    /// Total duration in seconds (used for smooth fade-in and progress).
    pub duration: f32,
    /// Linear RGB glow tint (defaults to [`DEFAULT_PHASELOCK_COLOR`]).
    pub color: [f32; 3],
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
        })
    }

    pub fn with_color(mut self, color: [f32; 3]) -> Self {
        self.color = color;
        self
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
    phaselock: Option<PhaselockOrb>,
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
        self.phaselock = None;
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
            && self.phaselock.is_none()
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

    pub fn phaselock_orb(&self) -> Option<&PhaselockOrb> {
        self.phaselock.as_ref()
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
        if !is_finite_3(position) || !is_finite_3(normal) {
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
                color: DEFAULT_SPARK_COLOR,
                age: 0.0,
                duration: dur,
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
    if *quads >= MAX_VFX_QUADS || !half_size.is_finite() || half_size <= 0.0 {
        return;
    }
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
    if *quads >= MAX_VFX_QUADS || !half_width.is_finite() || half_width <= 0.0 {
        return;
    }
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

/// Deterministically builds little-endian GPU vertex bytes and quad count for all active effects in `state`,
/// strictly capped at [`MAX_VFX_QUADS`].
///
/// Priority order ensures high-visibility gameplay cues (Phaselock orb, muzzle flashes, tracers) are never starved by
/// large impact spark bursts.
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

    if state.is_empty() {
        return Ok((Vec::new(), 0));
    }

    let est_quads = (usize::from(state.phaselock.is_some()) * 2
        + state.muzzle_flashes.len()
        + state.tracers.len()
        + state.sparks.len())
    .min(MAX_VFX_QUADS);
    let mut bytes = Vec::with_capacity(est_quads * 4 * VFX_VERTEX_BYTES);
    let mut quads = 0usize;

    // 1. Maya's Phaselock orb + outer halo ring (highest priority).
    if let Some(orb) = &state.phaselock
        && orb.is_valid()
        && orb.remaining > 0.0
    {
        let age = (orb.duration - orb.remaining).max(0.0);
        let fade_in = (age / 0.15).clamp(0.0, 1.0);
        let fade_out = (orb.remaining / 0.25).clamp(0.0, 1.0);
        let alpha = fade_in.min(fade_out);
        let phase = if state.elapsed.is_finite() {
            state.elapsed
        } else {
            0.0
        };
        let pulse = 1.0 + 0.07 * sin_f64(f64::from(phase) * 7.0) as f32;
        let halo_pulse = 1.0 + 0.05 * cos_f64(f64::from(phase) * 5.0) as f32;

        push_billboard(
            &mut bytes,
            &mut quads,
            orb.position,
            orb.radius * pulse,
            right,
            up,
            0.0,
            [orb.color[0], orb.color[1], orb.color[2], 0.92 * alpha],
            [SHAPE_PHASELOCK_ORB, phase],
        );
        push_billboard(
            &mut bytes,
            &mut quads,
            orb.position,
            orb.radius * 1.65 * halo_pulse,
            right,
            up,
            0.0,
            [orb.color[0], orb.color[1], orb.color[2], 0.72 * alpha],
            [SHAPE_PHASELOCK_HALO, phase],
        );
    }

    // 2. Muzzle flashes.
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

    // 3. Bullet tracers.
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

    // 4. Impact sparks.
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

    Ok((bytes, quads))
}

/// Self-contained `wgpu 30.0.1` renderer for glowing additive 3D VFX drawn inside the scene's reverse-Z render pass.
pub struct VfxRenderer {
    pipeline: wgpu::RenderPipeline,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    vertex_buffer: wgpu::Buffer,
    index_buffer: wgpu::Buffer,
    active_index_count: u32,
}

impl VfxRenderer {
    /// Creates the VFX pipeline and pre-allocates bounded dynamic vertex + static quad index buffers for `format`
    /// targets with reverse-Z `Depth32Float` depth testing (depth-write OFF, additive blending).
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Result<Self, String> {
        if capture_order(format).is_none() {
            return Err(format!(
                "VFX renderer targets 8-bit RGBA or BGRA formats, not {format:?}"
            ));
        }

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("vfx shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx globals"),
            size: GLOBALS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("vfx globals"),
            layout: &globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vfx pipeline"),
            bind_group_layouts: &[Some(&globals_layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("vfx pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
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
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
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
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let vertex_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("vfx vertices"),
            size: (MAX_VFX_VERTICES * VFX_VERTEX_BYTES) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut indices = Vec::with_capacity(MAX_VFX_INDICES * 4);
        for q in 0..MAX_VFX_QUADS as u32 {
            let base = q * 4;
            for idx in [base, base + 1, base + 2, base, base + 2, base + 3] {
                indices.extend_from_slice(&idx.to_le_bytes());
            }
        }
        let index_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("vfx indices"),
            contents: &indices,
            usage: wgpu::BufferUsages::INDEX,
        });

        Ok(Self {
            pipeline,
            globals,
            globals_group,
            vertex_buffer,
            index_buffer,
            active_index_count: 0,
        })
    }

    /// Number of active VFX quads currently staged for [`Self::draw`].
    pub fn active_quad_count(&self) -> usize {
        (self.active_index_count / 6) as usize
    }

    /// Validates camera parameters, builds camera-facing world quads for `state`, and uploads the view-projection
    /// uniform and dynamic vertices to the GPU. Returns the number of staged quads (`0` when `state` is empty).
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
        if !view_proj.is_finite() {
            return Err("VFX view_proj matrix is not finite".into());
        }
        let (vertex_bytes, quad_count) =
            build_vfx_vertices(camera_pos, camera_right, camera_up, state)?;
        let mut mat_bytes = Vec::with_capacity(GLOBALS_BYTES as usize);
        for v in view_proj.cols.iter().flatten() {
            mat_bytes.extend_from_slice(&v.to_le_bytes());
        }
        queue.write_buffer(&self.globals, 0, &mat_bytes);
        if !vertex_bytes.is_empty() {
            queue.write_buffer(&self.vertex_buffer, 0, &vertex_bytes);
        }
        self.active_index_count = u32::try_from(quad_count * 6).unwrap_or(0);
        Ok(quad_count)
    }

    /// Draws all staged VFX quads into an active scene render pass (`Depth32Float`, reverse-Z `Greater`).
    /// Safe no-op when zero quads are staged.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if self.active_index_count == 0 {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.globals_group, &[]);
        pass.set_vertex_buffer(0, self.vertex_buffer.slice(..));
        pass.set_index_buffer(self.index_buffer.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.active_index_count, 0, 0..1);
    }
}

#[cfg(test)]
mod tests;
