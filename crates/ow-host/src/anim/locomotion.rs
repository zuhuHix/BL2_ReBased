//! Owner: lane W21B-ANIM-VIEWMODEL. 8-way locomotion blend weights, sprint/strafe lean angles,
//! crouch-to-stand smooth pelvis offset, jump/fall/land knee-compression spring, and bounded
//! upper-body recoil additive bone-layer overlay.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! **UNVERIFIED status (`AGENTS.md` rule 7):** All blend curves, lean angles, crouch pelvis
//! offsets, landing knee-compression spring rates, and upper-body recoil additive bounds in this
//! module are clean-room host approximations and remain **UNVERIFIED** in the running game.

use ow_core::num::{atan2_f64, cos_f64, exp_f64, sin_f64, sqrt_f64};

use super::math::Quat;
use super::pose::{Local, Skeleton};
use super::tree::eval::{AdditiveBoneDelta, apply_additive_flinch_overlay};

/// Maximum frame delta-time step (seconds, `UNVERIFIED` dt-spike clamp) accepted by locomotion
/// and recoil additive springs so stall frames never cause pops.
pub const LOCOMOTION_MAX_DT_S: f64 = 0.1;

/// Maximum forward sprint pitch lean angle in radians (~10.3 deg; `UNVERIFIED`).
pub const MAX_SPRINT_LEAN_RAD: f32 = 0.18;

/// Maximum lateral strafe roll lean angle in radians (~5.2 deg; `UNVERIFIED`).
pub const MAX_STRAFE_LEAN_RAD: f32 = 0.09;

/// Pelvis vertical offset in uu at full crouch (`UNVERIFIED`).
pub const CROUCH_PELVIS_OFFSET_Z_UU: f32 = -32.0;

/// Maximum vertical drop speed (uu/s) used to normalize landing knee compression (`UNVERIFIED`).
pub const MAX_LANDING_IMPACT_UU_S: f32 = 900.0;

/// Minimum falling speed (uu/s) that triggers a non-zero landing compression (`UNVERIFIED`).
pub const MIN_LANDING_IMPACT_UU_S: f32 = 60.0;

/// Upper bound for additive recoil kickback translation in uu (`UNVERIFIED`).
pub const MAX_RECOIL_KICKBACK_UU: f32 = 12.0;

/// Upper bound for additive recoil pitch rotation in radians (`UNVERIFIED`).
pub const MAX_RECOIL_PITCH_RAD: f32 = 0.35;

/// Upper bound for additive recoil yaw rotation in radians (`UNVERIFIED`).
pub const MAX_RECOIL_YAW_RAD: f32 = 0.16;

/// Upper bound for additive recoil roll rotation in radians (`UNVERIFIED`).
pub const MAX_RECOIL_ROLL_RAD: f32 = 0.14;

/// Canonical 8-way planar locomotion directions ordered clockwise from forward (`+X`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum LocomotionDirection {
    #[default]
    Forward = 0,
    ForwardRight = 1,
    Right = 2,
    BackRight = 3,
    Back = 4,
    BackLeft = 5,
    Left = 6,
    ForwardLeft = 7,
}

impl LocomotionDirection {
    /// All 8 locomotion directions in index order matching [`LocomotionBlendWeights::weights`].
    pub const ALL: [LocomotionDirection; 8] = [
        LocomotionDirection::Forward,
        LocomotionDirection::ForwardRight,
        LocomotionDirection::Right,
        LocomotionDirection::BackRight,
        LocomotionDirection::Back,
        LocomotionDirection::BackLeft,
        LocomotionDirection::Left,
        LocomotionDirection::ForwardLeft,
    ];

    /// Index into an 8-element weights array.
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Expected unit planar direction `[forward, strafe]` in actor-local space.
    pub const fn unit_vector(self) -> [f32; 2] {
        const D: f32 = std::f32::consts::FRAC_1_SQRT_2;
        match self {
            LocomotionDirection::Forward => [1.0, 0.0],
            LocomotionDirection::ForwardRight => [D, D],
            LocomotionDirection::Right => [0.0, 1.0],
            LocomotionDirection::BackRight => [-D, D],
            LocomotionDirection::Back => [-1.0, 0.0],
            LocomotionDirection::BackLeft => [-D, -D],
            LocomotionDirection::Left => [0.0, -1.0],
            LocomotionDirection::ForwardLeft => [D, -D],
        }
    }
}

/// Normalized 8-way planar locomotion blend weights (`weights` sum to `1.0` when moving, `0.0` at
/// rest; `UNVERIFIED` clean-room directional partitioning).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LocomotionBlendWeights {
    pub weights: [f32; 8],
}

impl LocomotionBlendWeights {
    /// Zero weights (idle).
    pub const ZERO: Self = Self { weights: [0.0; 8] };

    /// Computes exact 8-way directional weights from local `(forward_vel, strafe_vel)`.
    /// Non-finite or near-zero inputs return [`Self::ZERO`].
    pub fn from_velocity(forward_vel: f32, strafe_vel: f32) -> Self {
        let f = if forward_vel.is_finite() { f64::from(forward_vel) } else { 0.0 };
        let s = if strafe_vel.is_finite() { f64::from(strafe_vel) } else { 0.0 };
        let mag = sqrt_f64(f * f + s * s);
        if !mag.is_finite() || mag <= 1e-4 {
            return Self::ZERO;
        }
        // Clockwise sector coordinate in [0, 8): 0=Fwd, 1=FwdRight, 2=Right, ..., 7=FwdLeft.
        let angle = atan2_f64(s, f);
        if !angle.is_finite() {
            return Self::ZERO;
        }
        let sector_step = std::f64::consts::FRAC_PI_4;
        let raw_sector = angle.rem_euclid(std::f64::consts::TAU) / sector_step;
        let wrapped = raw_sector.rem_euclid(8.0);
        let floor_val = wrapped.floor();
        if !(0.0..=8.0).contains(&floor_val) {
            return Self::ZERO;
        }
        let idx0 = (floor_val as usize) % 8;
        let idx1 = (idx0 + 1) % 8;
        let frac = (wrapped - floor_val).clamp(0.0, 1.0);
        let mut weights = [0.0_f32; 8];
        weights[idx0] = (1.0 - frac) as f32;
        weights[idx1] = frac as f32;
        Self { weights }
    }

    /// Weight for a specific [`LocomotionDirection`].
    pub const fn get(&self, dir: LocomotionDirection) -> f32 {
        self.weights[dir.index()]
    }

    /// Sum of all 8 weights.
    pub fn sum(&self) -> f32 {
        let mut total = 0.0_f64;
        for w in self.weights {
            if w.is_finite() {
                total += f64::from(w);
            }
        }
        total as f32
    }

    /// Returns true if all 8 weights are finite and non-negative.
    pub fn is_finite(&self) -> bool {
        self.weights.iter().all(|w| w.is_finite() && *w >= 0.0)
    }
}

/// Snapshot of smoothed locomotion blend outputs for pose evaluation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LocomotionSample {
    pub weights: LocomotionBlendWeights,
    pub speed_01: f32,
    pub sprint_lean_rad: f32,
    pub strafe_lean_rad: f32,
    pub crouch_blend_01: f32,
    pub pelvis_offset_z_uu: f32,
    pub land_compression_01: f32,
    pub airborne: bool,
}

impl LocomotionSample {
    /// Returns true when every scalar output in this sample is finite.
    pub fn is_finite(&self) -> bool {
        self.weights.is_finite()
            && self.speed_01.is_finite()
            && self.sprint_lean_rad.is_finite()
            && self.strafe_lean_rad.is_finite()
            && self.crouch_blend_01.is_finite()
            && self.pelvis_offset_z_uu.is_finite()
            && self.land_compression_01.is_finite()
    }
}

/// Frame-rate-independent finite-guarded 8-way locomotion blend, sprint/strafe lean,
/// crouch-to-stand smooth pelvis offset, and jump/fall/land knee-compression spring (`UNVERIFIED`
/// clean-room host state).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LocomotionBlendState {
    weights: LocomotionBlendWeights,
    speed_01: f32,
    sprint_lean_rad: f32,
    strafe_lean_rad: f32,
    crouch_blend_01: f32,
    land_compression_01: f32,
    land_compression_vel: f32,
    airborne: bool,
    last_vertical_vel_uu_s: f32,
}

impl Default for LocomotionBlendState {
    fn default() -> Self {
        Self::new()
    }
}

impl LocomotionBlendState {
    /// Exponential blend rate (`1/s`) for 8-way directional weights and speed (`UNVERIFIED`).
    const WEIGHT_BLEND_RATE: f64 = 12.0;
    /// Exponential blend rate (`1/s`) for sprint forward-lean and strafe roll (`UNVERIFIED`).
    const LEAN_BLEND_RATE: f64 = 9.0;
    /// Exponential blend rate (`1/s`) for crouch-to-stand pelvis smoothing (`UNVERIFIED`).
    const CROUCH_BLEND_RATE: f64 = 11.0;
    /// Critically-damped natural angular frequency (`rad/s`) for landing knee-compression recovery (`UNVERIFIED`).
    const LAND_SPRING_OMEGA: f64 = 16.0;

    /// Constructs a neutral grounded idle state.
    pub const fn new() -> Self {
        Self {
            weights: LocomotionBlendWeights::ZERO,
            speed_01: 0.0,
            sprint_lean_rad: 0.0,
            strafe_lean_rad: 0.0,
            crouch_blend_01: 0.0,
            land_compression_01: 0.0,
            land_compression_vel: 0.0,
            airborne: false,
            last_vertical_vel_uu_s: 0.0,
        }
    }

    /// Resets all locomotion state back to grounded idle.
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Triggers a bounded knee-compression spring impulse from a landing impact speed in uu/s
    /// (positive downward impact magnitude; non-finite or small speeds are safely ignored).
    pub fn trigger_landing(&mut self, impact_speed_uu_s: f32) {
        if !(impact_speed_uu_s.is_finite() && impact_speed_uu_s > MIN_LANDING_IMPACT_UU_S) {
            return;
        }
        let norm = ((impact_speed_uu_s - MIN_LANDING_IMPACT_UU_S)
            / (MAX_LANDING_IMPACT_UU_S - MIN_LANDING_IMPACT_UU_S))
            .clamp(0.0, 1.0);
        // Immediate impulse velocity + slight position floor so impact reads on the landing frame.
        let boosted_pos = self.land_compression_01.max(norm * 0.45).clamp(0.0, 1.0);
        let boosted_vel = (f64::from(self.land_compression_vel) + f64::from(norm) * 14.0)
            .clamp(0.0, 24.0) as f32;
        self.land_compression_01 = if boosted_pos.is_finite() { boosted_pos } else { 0.0 };
        self.land_compression_vel = if boosted_vel.is_finite() { boosted_vel } else { 0.0 };
    }

    /// Advances the locomotion blend state by `dt` seconds. Non-finite or non-positive `dt` is a
    /// safe no-op that returns the sanitized current sample.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        dt: f32,
        forward_vel: f32,
        strafe_vel: f32,
        max_speed: f32,
        sprinting: bool,
        crouching: bool,
        grounded: bool,
        vertical_vel_uu_s: f32,
    ) -> LocomotionSample {
        self.sanitize();
        if !(dt.is_finite() && dt > 0.0) {
            return self.sample();
        }
        let dt_f = f64::from(dt).min(LOCOMOTION_MAX_DT_S);

        let f_vel = if forward_vel.is_finite() { f64::from(forward_vel) } else { 0.0 };
        let s_vel = if strafe_vel.is_finite() { f64::from(strafe_vel) } else { 0.0 };
        let v_vel = if vertical_vel_uu_s.is_finite() { vertical_vel_uu_s } else { 0.0 };
        let max_spd = if max_speed.is_finite() && max_speed > 1e-3 {
            f64::from(max_speed)
        } else {
            400.0
        };

        // Detect airborne -> grounded transition and trigger landing knee compression.
        if self.airborne && grounded {
            let impact = (-self.last_vertical_vel_uu_s).max(-v_vel).max(0.0);
            self.trigger_landing(impact);
        }
        self.airborne = !grounded;
        self.last_vertical_vel_uu_s = v_vel;

        // Planar speed and target 8-way blend weights.
        let horiz_speed = sqrt_f64(f_vel * f_vel + s_vel * s_vel);
        let target_speed_01 = if horiz_speed.is_finite() {
            (horiz_speed / max_spd).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target_weights = LocomotionBlendWeights::from_velocity(f_vel as f32, s_vel as f32);

        let w_alpha = 1.0 - exp_f64(-Self::WEIGHT_BLEND_RATE * dt_f);
        let mut next_weights = [0.0_f32; 8];
        for (idx, dst) in next_weights.iter_mut().enumerate() {
            let cur = f64::from(self.weights.weights[idx]);
            let tgt = f64::from(target_weights.weights[idx]);
            let blended = cur + (tgt - cur) * w_alpha;
            *dst = if blended.is_finite() {
                (blended.clamp(0.0, 1.0)) as f32
            } else {
                0.0
            };
        }
        self.weights = LocomotionBlendWeights { weights: next_weights };

        let cur_spd = f64::from(self.speed_01);
        let next_spd = cur_spd + (target_speed_01 - cur_spd) * w_alpha;
        self.speed_01 = if next_spd.is_finite() {
            (next_spd.clamp(0.0, 1.0)) as f32
        } else {
            0.0
        };

        // Sprint forward lean & strafe roll lean.
        let fwd_ratio = (f_vel / max_spd).clamp(0.0, 1.0);
        let target_sprint_lean = if sprinting && grounded && !crouching {
            f64::from(MAX_SPRINT_LEAN_RAD) * fwd_ratio
        } else {
            0.0
        };
        let strafe_ratio = (s_vel / max_spd).clamp(-1.0, 1.0);
        let target_strafe_lean = if grounded {
            f64::from(MAX_STRAFE_LEAN_RAD) * strafe_ratio
        } else {
            0.0
        };
        let lean_alpha = 1.0 - exp_f64(-Self::LEAN_BLEND_RATE * dt_f);
        self.sprint_lean_rad = exp_smooth_clamped(
            self.sprint_lean_rad,
            target_sprint_lean,
            lean_alpha,
            0.0,
            f64::from(MAX_SPRINT_LEAN_RAD),
        );
        self.strafe_lean_rad = exp_smooth_clamped(
            self.strafe_lean_rad,
            target_strafe_lean,
            lean_alpha,
            -f64::from(MAX_STRAFE_LEAN_RAD),
            f64::from(MAX_STRAFE_LEAN_RAD),
        );

        // Smooth crouch-to-stand blend.
        let target_crouch = if crouching && grounded { 1.0 } else { 0.0 };
        let crouch_alpha = 1.0 - exp_f64(-Self::CROUCH_BLEND_RATE * dt_f);
        self.crouch_blend_01 = exp_smooth_clamped(self.crouch_blend_01, target_crouch, crouch_alpha, 0.0, 1.0);

        // Closed-form critically-damped landing knee-compression spring relaxing back to 0.0.
        let (next_pos, next_vel) = step_critically_damped_zero(
            f64::from(self.land_compression_01),
            f64::from(self.land_compression_vel),
            Self::LAND_SPRING_OMEGA,
            dt_f,
        );
        self.land_compression_01 = (next_pos.clamp(0.0, 1.0)) as f32;
        self.land_compression_vel = (next_vel.clamp(-24.0, 24.0)) as f32;

        self.sample()
    }

    /// Returns the current sanitized [`LocomotionSample`].
    pub fn sample(&self) -> LocomotionSample {
        let crouch = clamp_finite(self.crouch_blend_01, 0.0, 1.0);
        let land = clamp_finite(self.land_compression_01, 0.0, 1.0);
        let pelvis_offset_z_uu = crouch * CROUCH_PELVIS_OFFSET_Z_UU;
        LocomotionSample {
            weights: self.weights,
            speed_01: clamp_finite(self.speed_01, 0.0, 1.0),
            sprint_lean_rad: clamp_finite(self.sprint_lean_rad, 0.0, MAX_SPRINT_LEAN_RAD),
            strafe_lean_rad: clamp_finite(
                self.strafe_lean_rad,
                -MAX_STRAFE_LEAN_RAD,
                MAX_STRAFE_LEAN_RAD,
            ),
            crouch_blend_01: crouch,
            pelvis_offset_z_uu: if pelvis_offset_z_uu.is_finite() {
                pelvis_offset_z_uu
            } else {
                0.0
            },
            land_compression_01: land,
            airborne: self.airborne,
        }
    }

    /// Weight for a specific [`LocomotionDirection`].
    pub const fn direction_weight(&self, dir: LocomotionDirection) -> f32 {
        self.weights.get(dir)
    }

    /// Current sprint forward-lean angle in radians.
    pub const fn sprint_lean_rad(&self) -> f32 {
        self.sprint_lean_rad
    }

    /// Current crouch blend factor in `0.0..=1.0`.
    pub const fn crouch_blend_01(&self) -> f32 {
        self.crouch_blend_01
    }

    /// Current landing knee-compression factor in `0.0..=1.0`.
    pub const fn land_compression_01(&self) -> f32 {
        self.land_compression_01
    }

    fn sanitize(&mut self) {
        for w in &mut self.weights.weights {
            *w = clamp_finite(*w, 0.0, 1.0);
        }
        self.speed_01 = clamp_finite(self.speed_01, 0.0, 1.0);
        self.sprint_lean_rad = clamp_finite(self.sprint_lean_rad, 0.0, MAX_SPRINT_LEAN_RAD);
        self.strafe_lean_rad = clamp_finite(
            self.strafe_lean_rad,
            -MAX_STRAFE_LEAN_RAD,
            MAX_STRAFE_LEAN_RAD,
        );
        self.crouch_blend_01 = clamp_finite(self.crouch_blend_01, 0.0, 1.0);
        self.land_compression_01 = clamp_finite(self.land_compression_01, 0.0, 1.0);
        self.land_compression_vel = clamp_finite(self.land_compression_vel, -24.0, 24.0);
        if !self.last_vertical_vel_uu_s.is_finite() {
            self.last_vertical_vel_uu_s = 0.0;
        }
    }
}

/// Sample of the bounded upper-body recoil additive bone-layer overlay (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct RecoilAdditiveSample {
    /// Backward kick translation along local `-X` (positive magnitude in uu).
    pub kickback_uu: f32,
    /// Upward pitch offset in radians.
    pub pitch_rad: f32,
    /// Lateral yaw offset in radians.
    pub yaw_rad: f32,
    /// Subtle roll cant in radians.
    pub roll_rad: f32,
}

impl RecoilAdditiveSample {
    /// Returns true when every scalar field is finite.
    pub fn is_finite(&self) -> bool {
        self.kickback_uu.is_finite()
            && self.pitch_rad.is_finite()
            && self.yaw_rad.is_finite()
            && self.roll_rad.is_finite()
    }
}

/// Bounded per-shot upper-body recoil additive bone-layer spring that layers cleanly on top of
/// locomotion poses while explicitly protecting bone index 0 (root motion) from modification
/// (`UNVERIFIED` clean-room host overlay).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UpperBodyRecoilAdditive {
    kickback_uu: f32,
    kickback_vel: f32,
    pitch_rad: f32,
    pitch_vel: f32,
    yaw_rad: f32,
    yaw_vel: f32,
    roll_rad: f32,
    roll_vel: f32,
    natural_freq_rad_s: f32,
}

impl Default for UpperBodyRecoilAdditive {
    fn default() -> Self {
        Self::new()
    }
}

impl UpperBodyRecoilAdditive {
    /// Default critically-damped recovery frequency (`rad/s`; `UNVERIFIED`).
    pub const DEFAULT_NATURAL_FREQ_RAD_S: f32 = 18.0;

    /// Constructs a settled zero-offset recoil additive layer.
    pub const fn new() -> Self {
        Self {
            kickback_uu: 0.0,
            kickback_vel: 0.0,
            pitch_rad: 0.0,
            pitch_vel: 0.0,
            yaw_rad: 0.0,
            yaw_vel: 0.0,
            roll_rad: 0.0,
            roll_vel: 0.0,
            natural_freq_rad_s: Self::DEFAULT_NATURAL_FREQ_RAD_S,
        }
    }

    /// Constructs a recoil additive layer with a custom bounded recovery frequency (`4.0..=60.0` rad/s).
    pub fn with_frequency(natural_freq_rad_s: f32) -> Self {
        let freq = if natural_freq_rad_s.is_finite() {
            natural_freq_rad_s.clamp(4.0, 60.0)
        } else {
            Self::DEFAULT_NATURAL_FREQ_RAD_S
        };
        Self {
            natural_freq_rad_s: freq,
            ..Self::new()
        }
    }

    /// Zeroes all recoil offsets and velocities.
    pub fn reset(&mut self) {
        self.kickback_uu = 0.0;
        self.kickback_vel = 0.0;
        self.pitch_rad = 0.0;
        self.pitch_vel = 0.0;
        self.yaw_rad = 0.0;
        self.yaw_vel = 0.0;
        self.roll_rad = 0.0;
        self.roll_vel = 0.0;
    }

    /// Applies a bounded per-shot recoil kick impulse (non-finite inputs are ignored safely).
    pub fn add_shot(
        &mut self,
        kickback_uu: f32,
        pitch_rad: f32,
        yaw_rad: f32,
        roll_rad: f32,
    ) {
        self.sanitize();
        let omega = f64::from(self.natural_freq_rad_s);
        if kickback_uu.is_finite() && kickback_uu > 0.0 {
            let k = f64::from(kickback_uu).min(f64::from(MAX_RECOIL_KICKBACK_UU));
            self.kickback_uu = (f64::from(self.kickback_uu) + k * 0.45)
                .clamp(0.0, f64::from(MAX_RECOIL_KICKBACK_UU)) as f32;
            self.kickback_vel = (f64::from(self.kickback_vel) + k * omega * 0.85)
                .clamp(-120.0, 120.0) as f32;
        }
        if pitch_rad.is_finite() {
            let p = f64::from(pitch_rad).clamp(-f64::from(MAX_RECOIL_PITCH_RAD), f64::from(MAX_RECOIL_PITCH_RAD));
            self.pitch_rad = (f64::from(self.pitch_rad) + p * 0.45)
                .clamp(-f64::from(MAX_RECOIL_PITCH_RAD), f64::from(MAX_RECOIL_PITCH_RAD)) as f32;
            self.pitch_vel = (f64::from(self.pitch_vel) + p * omega * 0.85)
                .clamp(-12.0, 12.0) as f32;
        }
        if yaw_rad.is_finite() {
            let y = f64::from(yaw_rad).clamp(-f64::from(MAX_RECOIL_YAW_RAD), f64::from(MAX_RECOIL_YAW_RAD));
            self.yaw_rad = (f64::from(self.yaw_rad) + y * 0.45)
                .clamp(-f64::from(MAX_RECOIL_YAW_RAD), f64::from(MAX_RECOIL_YAW_RAD)) as f32;
            self.yaw_vel = (f64::from(self.yaw_vel) + y * omega * 0.85)
                .clamp(-8.0, 8.0) as f32;
        }
        if roll_rad.is_finite() {
            let r = f64::from(roll_rad).clamp(-f64::from(MAX_RECOIL_ROLL_RAD), f64::from(MAX_RECOIL_ROLL_RAD));
            self.roll_rad = (f64::from(self.roll_rad) + r * 0.45)
                .clamp(-f64::from(MAX_RECOIL_ROLL_RAD), f64::from(MAX_RECOIL_ROLL_RAD)) as f32;
            self.roll_vel = (f64::from(self.roll_vel) + r * omega * 0.85)
                .clamp(-8.0, 8.0) as f32;
        }
    }

    /// Advances all recoil additive springs by `dt` seconds. Non-finite or non-positive `dt` is a
    /// safe no-op returning the current sanitized sample.
    pub fn step(&mut self, dt: f32) -> RecoilAdditiveSample {
        self.sanitize();
        if !(dt.is_finite() && dt > 0.0) {
            return self.sample();
        }
        let dt_f = f64::from(dt).min(LOCOMOTION_MAX_DT_S);
        let omega = f64::from(self.natural_freq_rad_s);

        let (kb, kb_v) = step_critically_damped_zero(
            f64::from(self.kickback_uu),
            f64::from(self.kickback_vel),
            omega,
            dt_f,
        );
        self.kickback_uu = kb.clamp(0.0, f64::from(MAX_RECOIL_KICKBACK_UU)) as f32;
        self.kickback_vel = kb_v.clamp(-120.0, 120.0) as f32;

        let (pt, pt_v) = step_critically_damped_zero(
            f64::from(self.pitch_rad),
            f64::from(self.pitch_vel),
            omega,
            dt_f,
        );
        self.pitch_rad =
            pt.clamp(-f64::from(MAX_RECOIL_PITCH_RAD), f64::from(MAX_RECOIL_PITCH_RAD)) as f32;
        self.pitch_vel = pt_v.clamp(-12.0, 12.0) as f32;

        let (yw, yw_v) = step_critically_damped_zero(
            f64::from(self.yaw_rad),
            f64::from(self.yaw_vel),
            omega,
            dt_f,
        );
        self.yaw_rad =
            yw.clamp(-f64::from(MAX_RECOIL_YAW_RAD), f64::from(MAX_RECOIL_YAW_RAD)) as f32;
        self.yaw_vel = yw_v.clamp(-8.0, 8.0) as f32;

        let (rl, rl_v) = step_critically_damped_zero(
            f64::from(self.roll_rad),
            f64::from(self.roll_vel),
            omega,
            dt_f,
        );
        self.roll_rad =
            rl.clamp(-f64::from(MAX_RECOIL_ROLL_RAD), f64::from(MAX_RECOIL_ROLL_RAD)) as f32;
        self.roll_vel = rl_v.clamp(-8.0, 8.0) as f32;

        self.sample()
    }

    /// Returns the current sanitized additive recoil sample.
    pub fn sample(&self) -> RecoilAdditiveSample {
        RecoilAdditiveSample {
            kickback_uu: clamp_finite(self.kickback_uu, 0.0, MAX_RECOIL_KICKBACK_UU),
            pitch_rad: clamp_finite(self.pitch_rad, -MAX_RECOIL_PITCH_RAD, MAX_RECOIL_PITCH_RAD),
            yaw_rad: clamp_finite(self.yaw_rad, -MAX_RECOIL_YAW_RAD, MAX_RECOIL_YAW_RAD),
            roll_rad: clamp_finite(self.roll_rad, -MAX_RECOIL_ROLL_RAD, MAX_RECOIL_ROLL_RAD),
        }
    }

    /// Returns true when all recoil offsets and velocities are effectively zero.
    pub fn is_settled(&self) -> bool {
        self.kickback_uu.abs() < 1e-4
            && self.kickback_vel.abs() < 1e-4
            && self.pitch_rad.abs() < 1e-5
            && self.pitch_vel.abs() < 1e-5
            && self.yaw_rad.abs() < 1e-5
            && self.yaw_vel.abs() < 1e-5
            && self.roll_rad.abs() < 1e-5
            && self.roll_vel.abs() < 1e-5
    }

    /// Applies the upper-body recoil additive layer onto `locals` using `upper_body_mask`
    /// (per-bone weights in `0.0..=1.0`), explicitly leaving bone index `0` (root motion) and all
    /// zero-weighted bones untouched bit-for-bit (`UNVERIFIED`).
    ///
    /// Returns the number of bones modified.
    pub fn apply_to_locals(
        &self,
        skeleton: &Skeleton,
        locals: &mut [Local],
        upper_body_mask: &[f64],
    ) -> usize {
        let n = skeleton.bone_count();
        if n <= 1 || locals.len() != n || upper_body_mask.len() != n {
            return 0;
        }
        let s = self.sample();
        if s.kickback_uu.abs() < 1e-6
            && s.pitch_rad.abs() < 1e-6
            && s.yaw_rad.abs() < 1e-6
            && s.roll_rad.abs() < 1e-6
        {
            return 0;
        }
        let q = euler_to_quat(f64::from(s.pitch_rad), f64::from(s.yaw_rad), f64::from(s.roll_rad));
        let trans = [-f64::from(s.kickback_uu), 0.0, 0.0];
        let mut deltas = vec![AdditiveBoneDelta::identity(); n];
        for (idx, mask_w) in upper_body_mask.iter().copied().enumerate() {
            // Never touch root bone (index 0) so root motion cannot be corrupted.
            if idx == 0 || !mask_w.is_finite() || mask_w <= 1e-6 {
                continue;
            }
            deltas[idx] = AdditiveBoneDelta::new(q, trans, mask_w.clamp(0.0, 1.0));
        }
        apply_additive_flinch_overlay(skeleton, locals, &deltas)
    }

    fn sanitize(&mut self) {
        self.natural_freq_rad_s = if self.natural_freq_rad_s.is_finite() {
            self.natural_freq_rad_s.clamp(4.0, 60.0)
        } else {
            Self::DEFAULT_NATURAL_FREQ_RAD_S
        };
        self.kickback_uu = clamp_finite(self.kickback_uu, 0.0, MAX_RECOIL_KICKBACK_UU);
        self.kickback_vel = clamp_finite(self.kickback_vel, -120.0, 120.0);
        self.pitch_rad = clamp_finite(self.pitch_rad, -MAX_RECOIL_PITCH_RAD, MAX_RECOIL_PITCH_RAD);
        self.pitch_vel = clamp_finite(self.pitch_vel, -12.0, 12.0);
        self.yaw_rad = clamp_finite(self.yaw_rad, -MAX_RECOIL_YAW_RAD, MAX_RECOIL_YAW_RAD);
        self.yaw_vel = clamp_finite(self.yaw_vel, -8.0, 8.0);
        self.roll_rad = clamp_finite(self.roll_rad, -MAX_RECOIL_ROLL_RAD, MAX_RECOIL_ROLL_RAD);
        self.roll_vel = clamp_finite(self.roll_vel, -8.0, 8.0);
    }
}

#[inline]
fn clamp_finite(v: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() { v.clamp(lo, hi) } else { 0.0 }
}

#[inline]
fn exp_smooth_clamped(cur: f32, target: f64, alpha: f64, lo: f64, hi: f64) -> f32 {
    let c = if cur.is_finite() { f64::from(cur) } else { 0.0 };
    let next = c + (target - c) * alpha;
    if next.is_finite() {
        (next.clamp(lo, hi)) as f32
    } else {
        target.clamp(lo, hi) as f32
    }
}

/// Closed-form critically-damped decay toward zero (`y'' + 2*omega*y' + omega^2*y = 0`).
fn step_critically_damped_zero(y0: f64, v0: f64, omega: f64, dt: f64) -> (f64, f64) {
    if !(y0.is_finite() && v0.is_finite() && omega.is_finite() && dt.is_finite() && dt > 0.0) {
        return (0.0, 0.0);
    }
    let decay = exp_f64(-omega * dt);
    let temp = v0 + omega * y0;
    let y_next = (y0 + temp * dt) * decay;
    let v_next = (v0 - omega * temp * dt) * decay;
    if !y_next.is_finite() || !v_next.is_finite() {
        return (0.0, 0.0);
    }
    if y_next.abs() < 1e-6 && v_next.abs() < 1e-6 {
        (0.0, 0.0)
    } else {
        (y_next, v_next)
    }
}

/// Converts local `[pitch (Y), yaw (Z), roll (X)]` radians to a unit Hamilton quaternion `[x, y, z, w]`.
fn euler_to_quat(pitch: f64, yaw: f64, roll: f64) -> Quat {
    let hp = pitch * 0.5;
    let hy = yaw * 0.5;
    let hr = roll * 0.5;
    let (sp, cp) = (sin_f64(hp), cos_f64(hp));
    let (sy, cy) = (sin_f64(hy), cos_f64(hy));
    let (sr, cr) = (sin_f64(hr), cos_f64(hr));
    let x = sr * cp * cy - cr * sp * sy;
    let y = cr * sp * cy + sr * cp * sy;
    let z = cr * cp * sy - sr * sp * cy;
    let w = cr * cp * cy + sr * sp * sy;
    let norm = sqrt_f64(x * x + y * y + z * z + w * w);
    if norm.is_finite() && norm > 1e-12 {
        [x / norm, y / norm, z / norm, w / norm]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}
