//! Owner: lane W21B-ANIM-VIEWMODEL. Deterministic bounded directional death-launch impulse
//! descriptors and ground-settle damping solver (`Send + Sync`, zero NaN/Inf).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! **UNVERIFIED status (`AGENTS.md` rule 7):** All death-launch linear/angular speeds, lift
//! factors, drag coefficients, restitution values, and shatter hints are clean-room host
//! approximations and remain **UNVERIFIED** in the running game.

use ow_core::num::{exp_f64, sqrt_f64};

/// Maximum frame delta-time step (seconds, `UNVERIFIED` dt-spike clamp) accepted by
/// [`DeathImpulseSolver::step`].
pub const DEATH_IMPULSE_MAX_DT_S: f64 = 0.1;

/// Default pawn reference mass in kg used when input mass is non-finite or non-positive (`UNVERIFIED`).
pub const DEFAULT_DEATH_MASS_KG: f32 = 80.0;

/// Archetypal directional death-launch impulse categories (`UNVERIFIED` host taxonomy).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DeathLaunchKind {
    #[default]
    StandardCollapse,
    ShotgunBlastback,
    ExplosiveLaunch,
    SniperHeadSnap,
    CryoShatter,
    MeleeKnockback,
}

impl DeathLaunchKind {
    /// All 6 death-launch kinds in canonical order.
    pub const ALL: [DeathLaunchKind; 6] = [
        DeathLaunchKind::StandardCollapse,
        DeathLaunchKind::ShotgunBlastback,
        DeathLaunchKind::ExplosiveLaunch,
        DeathLaunchKind::SniperHeadSnap,
        DeathLaunchKind::CryoShatter,
        DeathLaunchKind::MeleeKnockback,
    ];
}

/// Bounded physical descriptor for one [`DeathLaunchKind`] (`UNVERIFIED` clean-room tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeathLaunchDescriptor {
    /// Base horizontal impulse speed in uu/s for an 80 kg target.
    pub linear_speed_uu_s: f32,
    /// Base upward `+Z` lift velocity in uu/s for an 80 kg target.
    pub vertical_lift_uu_s: f32,
    /// Base angular velocity magnitude in rad/s.
    pub angular_speed_rad_s: f32,
    /// Exponential drag rate while grounded (`1/s`).
    pub ground_drag_per_s: f32,
    /// Exponential drag rate while airborne (`1/s`).
    pub air_drag_per_s: f32,
    /// Downward gravity acceleration magnitude in uu/s^2.
    pub gravity_uu_s2: f32,
    /// Vertical bounce restitution coefficient on ground impact (`0.0..=0.5`).
    pub restitution: f32,
    /// Hard upper bound on linear speed magnitude in uu/s.
    pub max_linear_speed_uu_s: f32,
    /// Hard upper bound on angular speed magnitude in rad/s.
    pub max_angular_speed_rad_s: f32,
    /// Grounded linear speed threshold (uu/s) below which the impulse is settled.
    pub settle_linear_eps_uu_s: f32,
    /// Grounded angular speed threshold (rad/s) below which the impulse is settled.
    pub settle_angular_eps_rad_s: f32,
    /// Whether this kind signals a cryo shatter presentation burst.
    pub shatter_requested: bool,
    /// Optional suggested fragment count hint for shatter effects.
    pub shatter_fragments_hint: u8,
}

/// Live deterministic state produced and integrated by [`DeathImpulseSolver`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DeathImpulseState {
    pub kind: DeathLaunchKind,
    /// Relative world offset `[dx, dy, dz]` in uu (`z >= 0.0`).
    pub position_offset_uu: [f32; 3],
    /// Linear velocity `[vx, vy, vz]` in uu/s.
    pub linear_velocity_uu_s: [f32; 3],
    /// Angular velocity `[pitch_rate, yaw_rate, roll_rate]` in rad/s.
    pub angular_velocity_rad_s: [f32; 3],
    /// Accumulated relative rotation `[pitch, yaw, roll]` in radians.
    pub rotation_offset_rad: [f32; 3],
    /// Total simulated elapsed time in seconds.
    pub elapsed_s: f32,
    /// Whether the ragdoll proxy is resting on / contacting the ground plane (`z == 0`).
    pub grounded: bool,
    /// True once grounded and residual linear + angular speeds fall below settle epsilons.
    pub settled: bool,
    /// True for [`DeathLaunchKind::CryoShatter`].
    pub shatter_requested: bool,
}

impl DeathImpulseState {
    /// Returns true when every vector and scalar field is finite.
    pub fn is_finite(&self) -> bool {
        self.position_offset_uu.iter().all(|v| v.is_finite())
            && self.linear_velocity_uu_s.iter().all(|v| v.is_finite())
            && self.angular_velocity_rad_s.iter().all(|v| v.is_finite())
            && self.rotation_offset_rad.iter().all(|v| v.is_finite())
            && self.elapsed_s.is_finite()
    }

    /// Magnitude of `linear_velocity_uu_s` in uu/s.
    pub fn linear_speed(&self) -> f32 {
        vec3_len(self.linear_velocity_uu_s) as f32
    }

    /// Magnitude of `angular_velocity_rad_s` in rad/s.
    pub fn angular_speed(&self) -> f32 {
        vec3_len(self.angular_velocity_rad_s) as f32
    }
}

/// Deterministic bounded death-launch impulse and ground-settle damping solver (`Send + Sync`,
/// zero NaN/Inf; `UNVERIFIED` host physics stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeathImpulseSolver {
    /// Global multiplier on linear impulse strength (`0.25..=2.5`, default `1.0`).
    pub global_linear_scale: f32,
    /// Global multiplier on angular impulse strength (`0.25..=2.5`, default `1.0`).
    pub global_angular_scale: f32,
}

impl DeathImpulseSolver {
    /// Constructs a solver with unit global linear and angular scales.
    pub const fn new() -> Self {
        Self {
            global_linear_scale: 1.0,
            global_angular_scale: 1.0,
        }
    }

    /// Returns the bounded descriptor for `kind` (`UNVERIFIED` clean-room tuning).
    pub const fn descriptor(kind: DeathLaunchKind) -> DeathLaunchDescriptor {
        match kind {
            DeathLaunchKind::StandardCollapse => DeathLaunchDescriptor {
                linear_speed_uu_s: 65.0,
                vertical_lift_uu_s: 20.0,
                angular_speed_rad_s: 2.2,
                ground_drag_per_s: 7.5,
                air_drag_per_s: 1.2,
                gravity_uu_s2: 980.0,
                restitution: 0.08,
                max_linear_speed_uu_s: 320.0,
                max_angular_speed_rad_s: 6.0,
                settle_linear_eps_uu_s: 4.0,
                settle_angular_eps_rad_s: 0.15,
                shatter_requested: false,
                shatter_fragments_hint: 0,
            },
            DeathLaunchKind::ShotgunBlastback => DeathLaunchDescriptor {
                linear_speed_uu_s: 460.0,
                vertical_lift_uu_s: 190.0,
                angular_speed_rad_s: 6.8,
                ground_drag_per_s: 5.5,
                air_drag_per_s: 0.85,
                gravity_uu_s2: 980.0,
                restitution: 0.18,
                max_linear_speed_uu_s: 950.0,
                max_angular_speed_rad_s: 14.0,
                settle_linear_eps_uu_s: 4.0,
                settle_angular_eps_rad_s: 0.15,
                shatter_requested: false,
                shatter_fragments_hint: 0,
            },
            DeathLaunchKind::ExplosiveLaunch => DeathLaunchDescriptor {
                linear_speed_uu_s: 540.0,
                vertical_lift_uu_s: 520.0,
                angular_speed_rad_s: 10.5,
                ground_drag_per_s: 4.5,
                air_drag_per_s: 0.55,
                gravity_uu_s2: 980.0,
                restitution: 0.28,
                max_linear_speed_uu_s: 1200.0,
                max_angular_speed_rad_s: 18.0,
                settle_linear_eps_uu_s: 4.0,
                settle_angular_eps_rad_s: 0.15,
                shatter_requested: false,
                shatter_fragments_hint: 0,
            },
            DeathLaunchKind::SniperHeadSnap => DeathLaunchDescriptor {
                linear_speed_uu_s: 165.0,
                vertical_lift_uu_s: 85.0,
                angular_speed_rad_s: 12.0,
                ground_drag_per_s: 8.0,
                air_drag_per_s: 1.0,
                gravity_uu_s2: 980.0,
                restitution: 0.10,
                max_linear_speed_uu_s: 520.0,
                max_angular_speed_rad_s: 20.0,
                settle_linear_eps_uu_s: 4.0,
                settle_angular_eps_rad_s: 0.15,
                shatter_requested: false,
                shatter_fragments_hint: 0,
            },
            DeathLaunchKind::CryoShatter => DeathLaunchDescriptor {
                linear_speed_uu_s: 210.0,
                vertical_lift_uu_s: 140.0,
                angular_speed_rad_s: 5.5,
                ground_drag_per_s: 6.5,
                air_drag_per_s: 1.1,
                gravity_uu_s2: 980.0,
                restitution: 0.22,
                max_linear_speed_uu_s: 680.0,
                max_angular_speed_rad_s: 12.0,
                settle_linear_eps_uu_s: 4.0,
                settle_angular_eps_rad_s: 0.15,
                shatter_requested: true,
                shatter_fragments_hint: 8,
            },
            DeathLaunchKind::MeleeKnockback => DeathLaunchDescriptor {
                linear_speed_uu_s: 360.0,
                vertical_lift_uu_s: 210.0,
                angular_speed_rad_s: 7.5,
                ground_drag_per_s: 6.0,
                air_drag_per_s: 0.9,
                gravity_uu_s2: 980.0,
                restitution: 0.20,
                max_linear_speed_uu_s: 820.0,
                max_angular_speed_rad_s: 15.0,
                settle_linear_eps_uu_s: 4.0,
                settle_angular_eps_rad_s: 0.15,
                shatter_requested: false,
                shatter_fragments_hint: 0,
            },
        }
    }

    /// Computes a deterministic initial [`DeathImpulseState`] from a hit direction, target mass
    /// (`kg`), and damage scale factor. Non-finite or degenerate inputs fall back safely.
    pub fn solve(
        &self,
        kind: DeathLaunchKind,
        hit_dir_world: [f32; 3],
        mass_kg: f32,
        damage_scale: f32,
    ) -> DeathImpulseState {
        let desc = Self::descriptor(kind);
        let dir = normalize_or_default(hit_dir_world, [1.0, 0.0, 0.0]);
        let mass = if mass_kg.is_finite() && mass_kg > 0.0 {
            mass_kg.clamp(10.0, 500.0)
        } else {
            DEFAULT_DEATH_MASS_KG
        };
        let mass_factor = (DEFAULT_DEATH_MASS_KG / mass).clamp(0.25, 2.5);
        let dmg_factor = if damage_scale.is_finite() && damage_scale > 0.0 {
            damage_scale.clamp(0.25, 3.0)
        } else {
            1.0
        };
        let g_lin = if self.global_linear_scale.is_finite() && self.global_linear_scale > 0.0 {
            self.global_linear_scale.clamp(0.25, 2.5)
        } else {
            1.0
        };
        let g_ang = if self.global_angular_scale.is_finite() && self.global_angular_scale > 0.0 {
            self.global_angular_scale.clamp(0.25, 2.5)
        } else {
            1.0
        };

        let lin_scale = f64::from(mass_factor) * f64::from(dmg_factor) * f64::from(g_lin);
        let ang_scale = f64::from(mass_factor) * f64::from(dmg_factor) * f64::from(g_ang);

        let horiz_mag = f64::from(desc.linear_speed_uu_s) * lin_scale;
        let lift_mag = f64::from(desc.vertical_lift_uu_s) * lin_scale;
        let mut lin_vel = [
            (f64::from(dir[0]) * horiz_mag) as f32,
            (f64::from(dir[1]) * horiz_mag) as f32,
            (f64::from(dir[2]) * horiz_mag * 0.25 + lift_mag).max(0.0) as f32,
        ];
        lin_vel = clamp_vec3_len(lin_vel, f64::from(desc.max_linear_speed_uu_s));

        // Orthogonal spin axis biased per kind for distinct silhouette reactions.
        let (pitch_w, yaw_w, roll_w) = match kind {
            DeathLaunchKind::StandardCollapse => (-0.85, 0.20, 0.35),
            DeathLaunchKind::ShotgunBlastback => (-0.90, 0.30, 0.45),
            DeathLaunchKind::ExplosiveLaunch => (-0.75, 0.65, 0.85),
            DeathLaunchKind::SniperHeadSnap => (-1.00, 0.40, 0.25),
            DeathLaunchKind::CryoShatter => (-0.60, 0.55, 0.50),
            DeathLaunchKind::MeleeKnockback => (-0.80, 0.50, 0.55),
        };
        let raw_ang = [pitch_w, yaw_w, roll_w];
        let ang_dir = normalize_or_default(raw_ang, [-1.0, 0.0, 0.0]);
        let ang_mag = f64::from(desc.angular_speed_rad_s) * ang_scale;
        // Flip roll/yaw spin subtly based on lateral hit sign so left/right shots react symmetrically.
        let side_sign = if dir[1] < 0.0 { -1.0_f64 } else { 1.0_f64 };
        let mut ang_vel = [
            (f64::from(ang_dir[0]) * ang_mag) as f32,
            (f64::from(ang_dir[1]) * ang_mag * side_sign) as f32,
            (f64::from(ang_dir[2]) * ang_mag * side_sign) as f32,
        ];
        ang_vel = clamp_vec3_len(ang_vel, f64::from(desc.max_angular_speed_rad_s));

        let grounded = lin_vel[2] <= 1e-3;
        let settled = grounded
            && vec3_len(lin_vel) < f64::from(desc.settle_linear_eps_uu_s)
            && vec3_len(ang_vel) < f64::from(desc.settle_angular_eps_rad_s);

        DeathImpulseState {
            kind,
            position_offset_uu: [0.0; 3],
            linear_velocity_uu_s: lin_vel,
            angular_velocity_rad_s: ang_vel,
            rotation_offset_rad: [0.0; 3],
            elapsed_s: 0.0,
            grounded,
            settled,
            shatter_requested: desc.shatter_requested,
        }
    }

    /// Integrates `state` forward by `dt` seconds with gravity, ground bounce, and exponential
    /// air/ground settle damping. Non-finite inputs or state fields are sanitized safely.
    pub fn step(&self, state: &mut DeathImpulseState, dt: f32) {
        let desc = Self::descriptor(state.kind);
        sanitize_state(state, &desc);
        if state.settled || !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let dt_f = f64::from(dt).min(DEATH_IMPULSE_MAX_DT_S);
        state.elapsed_s = (f64::from(state.elapsed_s) + dt_f).min(1.0e5) as f32;

        // Apply gravity when airborne or rising.
        let mut vx = f64::from(state.linear_velocity_uu_s[0]);
        let mut vy = f64::from(state.linear_velocity_uu_s[1]);
        let mut vz = f64::from(state.linear_velocity_uu_s[2]);
        let mut px = f64::from(state.position_offset_uu[0]);
        let mut py = f64::from(state.position_offset_uu[1]);
        let mut pz = f64::from(state.position_offset_uu[2]);

        let airborne_before = pz > 1e-4 || vz > 1e-4;
        if airborne_before {
            vz -= f64::from(desc.gravity_uu_s2) * dt_f;
        }

        // Apply exponential drag appropriate for air vs ground contact.
        let drag_rate = if airborne_before {
            f64::from(desc.air_drag_per_s)
        } else {
            f64::from(desc.ground_drag_per_s)
        };
        let drag_decay = exp_f64(-drag_rate * dt_f);
        vx *= drag_decay;
        vy *= drag_decay;
        if airborne_before {
            vz *= exp_f64(-f64::from(desc.air_drag_per_s) * 0.35 * dt_f);
        }

        // Integrate position and enforce ground plane (z >= 0).
        px += vx * dt_f;
        py += vy * dt_f;
        pz += vz * dt_f;
        if pz <= 0.0 {
            pz = 0.0;
            if vz < -25.0 {
                vz = -vz * f64::from(desc.restitution);
                // Ground contact scrubs tangential momentum.
                let impact_scrub = exp_f64(-f64::from(desc.ground_drag_per_s) * 0.12);
                vx *= impact_scrub;
                vy *= impact_scrub;
            } else {
                vz = 0.0;
            }
        }

        // Exponential angular damping (stronger once resting on the ground).
        let ang_rate = if pz <= 1e-4 && vz <= 1e-3 {
            f64::from(desc.ground_drag_per_s) * 1.15
        } else {
            f64::from(desc.air_drag_per_s) * 0.9
        };
        let ang_decay = exp_f64(-ang_rate * dt_f);
        let mut wx = f64::from(state.angular_velocity_rad_s[0]) * ang_decay;
        let mut wy = f64::from(state.angular_velocity_rad_s[1]) * ang_decay;
        let mut wz = f64::from(state.angular_velocity_rad_s[2]) * ang_decay;

        let mut rx = f64::from(state.rotation_offset_rad[0]) + wx * dt_f;
        let mut ry = f64::from(state.rotation_offset_rad[1]) + wy * dt_f;
        let mut rz = f64::from(state.rotation_offset_rad[2]) + wz * dt_f;

        // Clamp accumulated rotation within [-4*PI, 4*PI] to avoid unbounded float growth.
        let rot_bound = std::f64::consts::TAU * 2.0;
        rx = rx.clamp(-rot_bound, rot_bound);
        ry = ry.clamp(-rot_bound, rot_bound);
        rz = rz.clamp(-rot_bound, rot_bound);

        let grounded = pz <= 1e-4 && vz.abs() <= 1e-3;
        if grounded {
            vz = 0.0;
        }
        let lin_clamped = clamp_vec3_len([vx as f32, vy as f32, vz as f32], f64::from(desc.max_linear_speed_uu_s));
        let ang_clamped = clamp_vec3_len([wx as f32, wy as f32, wz as f32], f64::from(desc.max_angular_speed_rad_s));
        wx = f64::from(ang_clamped[0]);
        wy = f64::from(ang_clamped[1]);
        wz = f64::from(ang_clamped[2]);

        let lin_speed = vec3_len(lin_clamped);
        let ang_speed = vec3_len(ang_clamped);
        let settled = grounded
            && lin_speed < f64::from(desc.settle_linear_eps_uu_s)
            && ang_speed < f64::from(desc.settle_angular_eps_rad_s);

        if settled {
            state.linear_velocity_uu_s = [0.0; 3];
            state.angular_velocity_rad_s = [0.0; 3];
        } else {
            state.linear_velocity_uu_s = lin_clamped;
            state.angular_velocity_rad_s = [wx as f32, wy as f32, wz as f32];
        }
        state.position_offset_uu = [
            clamp_pos(px),
            clamp_pos(py),
            clamp_pos(pz).max(0.0),
        ];
        state.rotation_offset_rad = [rx as f32, ry as f32, rz as f32];
        state.grounded = grounded;
        state.settled = settled;
    }
}

fn sanitize_state(state: &mut DeathImpulseState, desc: &DeathLaunchDescriptor) {
    for c in &mut state.position_offset_uu {
        *c = if c.is_finite() { c.clamp(-50_000.0, 50_000.0) } else { 0.0 };
    }
    if state.position_offset_uu[2] < 0.0 {
        state.position_offset_uu[2] = 0.0;
    }
    for c in &mut state.linear_velocity_uu_s {
        if !c.is_finite() {
            *c = 0.0;
        }
    }
    state.linear_velocity_uu_s =
        clamp_vec3_len(state.linear_velocity_uu_s, f64::from(desc.max_linear_speed_uu_s));
    for c in &mut state.angular_velocity_rad_s {
        if !c.is_finite() {
            *c = 0.0;
        }
    }
    state.angular_velocity_rad_s =
        clamp_vec3_len(state.angular_velocity_rad_s, f64::from(desc.max_angular_speed_rad_s));
    let rot_bound = (std::f64::consts::TAU * 2.0) as f32;
    for c in &mut state.rotation_offset_rad {
        *c = if c.is_finite() { c.clamp(-rot_bound, rot_bound) } else { 0.0 };
    }
    if !state.elapsed_s.is_finite() || state.elapsed_s < 0.0 {
        state.elapsed_s = 0.0;
    }
}

#[inline]
fn clamp_pos(v: f64) -> f32 {
    if v.is_finite() {
        (v.clamp(-50_000.0, 50_000.0)) as f32
    } else {
        0.0
    }
}

#[inline]
fn vec3_len(v: [f32; 3]) -> f64 {
    let x = if v[0].is_finite() { f64::from(v[0]) } else { 0.0 };
    let y = if v[1].is_finite() { f64::from(v[1]) } else { 0.0 };
    let z = if v[2].is_finite() { f64::from(v[2]) } else { 0.0 };
    let l = sqrt_f64(x * x + y * y + z * z);
    if l.is_finite() { l } else { 0.0 }
}

fn normalize_or_default(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !v.iter().all(|c| c.is_finite()) {
        return fallback;
    }
    let len = vec3_len(v);
    if len <= 1e-6 {
        return fallback;
    }
    [
        (f64::from(v[0]) / len) as f32,
        (f64::from(v[1]) / len) as f32,
        (f64::from(v[2]) / len) as f32,
    ]
}

fn clamp_vec3_len(v: [f32; 3], max_len: f64) -> [f32; 3] {
    if !max_len.is_finite() || max_len <= 0.0 {
        return [0.0; 3];
    }
    let clean = [
        if v[0].is_finite() { v[0] } else { 0.0 },
        if v[1].is_finite() { v[1] } else { 0.0 },
        if v[2].is_finite() { v[2] } else { 0.0 },
    ];
    let len = vec3_len(clean);
    if len <= max_len || len <= 1e-12 {
        clean
    } else {
        let s = max_len / len;
        [
            (f64::from(clean[0]) * s) as f32,
            (f64::from(clean[1]) * s) as f32,
            (f64::from(clean[2]) * s) as f32,
        ]
    }
}
