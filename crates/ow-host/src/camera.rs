//! Owner: lane H2-DRAW. A free-flying viewer camera for looking at a scene: WASD to move along the view, Q and E down
//! and up, Shift to go faster, the mouse to turn while the right button is held. It is a viewer, not the player:
//! walking, gravity and collision are lane H4's (`NATIVE_PLAYER_MOVEMENT.md`), and nothing here claims the game's
//! camera, field of view or speeds.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-51-*`.
//!
//! The camera keeps the game's units: a position in uu and a pitch and yaw in rotator units (65,536 per turn), roll
//! always 0. Its matrices come from the boundary module ([`crate::frame`]): [`frame::view_matrix`] and
//! [`frame::perspective_reverse_z_infinite`]. It starts at a player start's pose ([`FlyCamera::at`]).

use ow_core::num::{cos_f64, exp_f64, sin_f64, sqrt_f64};
use ow_core::units::{ROTATOR_UNITS_PER_DEGREE, Rotator};

use crate::frame::{self, Mat4, Vec3};

/// Movement speed, uu per second (a viewer's choice, not the game's).
pub const SPEED: f32 = 800.0;
/// The factor Shift applies to [`SPEED`].
pub const FAST: f32 = 4.0;
/// Rotator units turned per pixel of mouse motion (about 0.11 degrees).
pub const TURN_PER_PIXEL: f32 = 20.0;
/// The pitch limit, a little short of straight up or down, so the view never flips.
pub const PITCH_LIMIT: f32 = 16000.0;
/// The vertical field of view in degrees (a viewer's choice; the game's FOV rules are not read here).
pub const FOV_DEG: f32 = 70.0;
/// The near plane, uu. With the infinite reverse-Z projection there is no far plane.
pub const NEAR: f32 = 10.0;

/// Maya Phaselock cast subtle FOV kick peak in degrees (**UNVERIFIED** host combat-camera feel
/// stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
pub const PHASELOCK_FOV_KICK_DEG: f32 = 2.5;
/// Maya Phaselock cast FOV kick ease-out duration in seconds (**UNVERIFIED** host stand-in).
pub const PHASELOCK_FOV_DURATION_SEC: f32 = 0.22;
/// Melee punch camera impulse duration in seconds (**UNVERIFIED** host stand-in).
pub const MELEE_PUNCH_DURATION_SEC: f32 = 0.18;
/// Melee punch upward pitch kick peak in degrees (**UNVERIFIED** host stand-in).
pub const MELEE_PUNCH_PITCH_DEG: f32 = 3.2;
/// Melee punch camera roll kick peak in degrees (**UNVERIFIED** host stand-in).
pub const MELEE_PUNCH_ROLL_DEG: f32 = 4.5;
/// Linear trauma decay per second (**UNVERIFIED** host stand-in).
pub const CAMERA_TRAUMA_DECAY_PER_SEC: f32 = 1.8;
/// Maximum pitch shake amplitude in degrees at trauma `1.0` (**UNVERIFIED** host stand-in).
pub const CAMERA_TRAUMA_MAX_PITCH_DEG: f32 = 2.8;
/// Maximum yaw shake amplitude in degrees at trauma `1.0` (**UNVERIFIED** host stand-in).
pub const CAMERA_TRAUMA_MAX_YAW_DEG: f32 = 2.2;
/// Maximum roll shake amplitude in degrees at trauma `1.0` (**UNVERIFIED** host stand-in).
pub const CAMERA_TRAUMA_MAX_ROLL_DEG: f32 = 3.5;
/// Minimum safe vertical FOV in degrees for camera impulse/blend helpers (**UNVERIFIED**).
pub const CAMERA_FOV_MIN_DEG: f32 = 40.0;
/// Maximum safe vertical FOV in degrees for camera impulse/blend helpers (**UNVERIFIED**).
pub const CAMERA_FOV_MAX_DEG: f32 = 125.0;
/// Exponential smoothing rate (1/s) for eye-height transitions (**UNVERIFIED** host stand-in).
pub const EYE_HEIGHT_SMOOTH_RATE: f32 = 14.0;
/// Maximum roll limit in rotator units (`±45°`) applied when sanitizing boss-card camera poses
/// (**UNVERIFIED** host safety bound).
const ROLL_LIMIT: f32 = 8192.0;
/// Maximum single tick step accepted by combat camera timers (seconds) to avoid leaps on stalls.
const MAX_IMPULSE_DT_SEC: f32 = 0.25;
/// Full UE3 turn in rotator units as `f32`.
const FULL_TURN_F32: f32 = 65536.0;
/// Half UE3 turn in rotator units as `f32`.
const HALF_TURN_F32: f32 = 32768.0;

/// The keys and button the camera listens to, held or not.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Controls {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    pub down: bool,
    pub up: bool,
    pub fast: bool,
    /// The right mouse button: mouse motion turns the camera only while it is held.
    pub look: bool,
}

/// The camera.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlyCamera {
    /// uu.
    pub position: Vec3,
    /// Rotator units.
    pub pitch: f32,
    pub yaw: f32,
}

impl FlyCamera {
    /// A camera at `position`, facing `rotation` (its roll dropped; pitch clamped to [`PITCH_LIMIT`]).
    pub fn at(position: Vec3, rotation: Rotator) -> FlyCamera {
        let normal = frame::normalize(rotation);
        FlyCamera {
            position,
            pitch: (normal.pitch as f32).clamp(-PITCH_LIMIT, PITCH_LIMIT),
            yaw: normal.yaw as f32,
        }
    }

    /// The rotator the matrices are built from: pitch and yaw rounded to whole units, roll 0.
    pub fn rotation(&self) -> Rotator {
        let units = |x: f32| ow_core::num::trunc_i32(ow_core::num::round_half_away_f32(x));
        Rotator::new(units(self.pitch), units(self.yaw), 0)
    }

    /// Turns by a mouse motion of `dx`, `dy` pixels (right and down positive) when [`Controls::look`] is held.
    pub fn turn(&mut self, controls: &Controls, dx: f64, dy: f64) {
        if !controls.look || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        // The yaw wraps by whole turns, so the f32 stays small whatever the motion.
        let yaw = f64::from(self.yaw) + dx * f64::from(TURN_PER_PIXEL);
        self.yaw = (yaw % 65536.0) as f32;
        let pitch = f64::from(self.pitch) - dy * f64::from(TURN_PER_PIXEL);
        self.pitch = (pitch as f32).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    }

    /// Moves for `dt` seconds with the keys held: along the view direction (W, S), its right (D, A) and the world's
    /// up (E, Q).
    pub fn advance(&mut self, controls: &Controls, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let axes = frame::rotator_axes(self.rotation());
        let axis = |plus: bool, minus: bool| f32::from(u8::from(plus)) - f32::from(u8::from(minus));
        let (f, r, u) = (
            axis(controls.forward, controls.back),
            axis(controls.right, controls.left),
            axis(controls.up, controls.down),
        );
        let step = SPEED * if controls.fast { FAST } else { 1.0 } * dt;
        for (k, p) in self.position.iter_mut().enumerate() {
            let along = f * axes[0][k] as f32 + r * axes[1][k] as f32;
            let lift = if k == 2 { u } else { 0.0 };
            *p += (along + lift) * step;
        }
    }

    /// The view matrix ([`frame::view_matrix`]); `None` for a position the boundary refuses.
    pub fn view(&self) -> Option<Mat4> {
        frame::view_matrix(self.position, self.rotation())
    }

    /// Projection times view for a `width` x `height` drawable, reverse-Z with no far plane; `None` for a zero
    /// size or a refused position.
    pub fn view_projection(&self, width: u32, height: u32) -> Option<Mat4> {
        if width == 0 || height == 0 {
            return None;
        }
        let aspect = width as f32 / height as f32;
        let projection = frame::perspective_reverse_z_infinite(FOV_DEG, aspect, NEAR)?;
        Some(projection.mul(&self.view()?))
    }

    /// Projection times view using a caller-supplied vertical FOV in degrees, sanitized and clamped
    /// to [`CAMERA_FOV_MIN_DEG`]..=[`CAMERA_FOV_MAX_DEG`] (**UNVERIFIED** host helper).
    pub fn view_projection_with_fov(&self, width: u32, height: u32, fov_deg: f32) -> Option<Mat4> {
        if width == 0 || height == 0 {
            return None;
        }
        let safe_fov = sanitize_fov_deg(fov_deg, FOV_DEG);
        let aspect = width as f32 / height as f32;
        let projection = frame::perspective_reverse_z_infinite(safe_fov, aspect, NEAR)?;
        Some(projection.mul(&self.view()?))
    }

    /// Applies an additive [`CameraImpulseSample`] on top of this camera pose and returns a
    /// NaN/Inf-guarded [`BossCameraPose`] with clamped pitch and FOV (**UNVERIFIED** host helper).
    pub fn apply_impulse(&self, sample: &CameraImpulseSample, base_fov_deg: f32) -> BossCameraPose {
        let base = BossCameraPose::from_fly_camera(self, base_fov_deg).sanitized();
        let eye_z = sanitize_finite(sample.eye_height_offset_uu, 0.0);
        let rot_units = |deg: f32| sanitize_finite(deg, 0.0) * (ROTATOR_UNITS_PER_DEGREE as f32);
        BossCameraPose {
            position: [base.position[0], base.position[1], base.position[2] + eye_z],
            pitch: (base.pitch + rot_units(sample.pitch_offset_deg)).clamp(-PITCH_LIMIT, PITCH_LIMIT),
            yaw: wrap_signed_rotator_f32(base.yaw + rot_units(sample.yaw_offset_deg)),
            roll: (base.roll + rot_units(sample.roll_offset_deg)).clamp(-ROLL_LIMIT, ROLL_LIMIT),
            fov_deg: sample.apply_to_fov(base.fov_deg),
        }
        .sanitized()
    }
}

fn sanitize_finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn sanitize_fov_deg(fov_deg: f32, fallback: f32) -> f32 {
    let base = if fov_deg.is_finite() {
        fov_deg
    } else if fallback.is_finite() {
        fallback
    } else {
        FOV_DEG
    };
    base.clamp(CAMERA_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG)
}

fn wrap_signed_rotator_f32(units: f32) -> f32 {
    if !units.is_finite() {
        return 0.0;
    }
    let mut wrapped = units.rem_euclid(FULL_TURN_F32);
    if wrapped >= HALF_TURN_F32 {
        wrapped -= FULL_TURN_F32;
    }
    wrapped
}

fn deg_to_rotator_units_i32(deg: f32) -> i32 {
    let units = sanitize_finite(deg, 0.0) * (ROTATOR_UNITS_PER_DEGREE as f32);
    ow_core::num::trunc_i32(ow_core::num::round_half_away_f32(units))
}

fn clamp_rotator_f32_to_i32(units: f32) -> i32 {
    ow_core::num::trunc_i32(ow_core::num::round_half_away_f32(sanitize_finite(units, 0.0)))
}

/// Instantaneous additive combat-camera impulse offsets emitted by [`CombatCameraFeel`]
/// (**UNVERIFIED** host combat-camera stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CameraImpulseSample {
    /// Additive vertical FOV offset in degrees (e.g. Maya Phaselock `+2.5°` cast pulse).
    pub fov_offset_deg: f32,
    /// Additive camera pitch kick in degrees (positive pitches upward).
    pub pitch_offset_deg: f32,
    /// Additive camera yaw kick in degrees (positive turns right).
    pub yaw_offset_deg: f32,
    /// Additive camera roll kick in degrees (positive tilts clockwise).
    pub roll_offset_deg: f32,
    /// Smoothed eye-height Z offset in UU relative to the caller's reference eye height.
    pub eye_height_offset_uu: f32,
}

impl CameraImpulseSample {
    /// True when every offset component is finite.
    pub fn is_finite(&self) -> bool {
        self.fov_offset_deg.is_finite()
            && self.pitch_offset_deg.is_finite()
            && self.yaw_offset_deg.is_finite()
            && self.roll_offset_deg.is_finite()
            && self.eye_height_offset_uu.is_finite()
    }

    /// Applies [`Self::fov_offset_deg`] onto `base_fov_deg` with NaN/Inf sanitization and
    /// `[CAMERA_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG]` clamping (**UNVERIFIED**).
    pub fn apply_to_fov(&self, base_fov_deg: f32) -> f32 {
        let base = sanitize_fov_deg(base_fov_deg, FOV_DEG);
        let delta = sanitize_finite(self.fov_offset_deg, 0.0).clamp(-30.0, 30.0);
        (base + delta).clamp(CAMERA_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG)
    }

    /// Applies pitch, yaw, and roll offsets onto `base`, clamping final pitch to `[-PITCH_LIMIT, PITCH_LIMIT]`
    /// so combat impulses never invert or lock the view (**UNVERIFIED**).
    pub fn apply_to_rotator(&self, base: Rotator) -> Rotator {
        let norm = frame::normalize(base);
        let pitch_limit = PITCH_LIMIT as i32;
        let pitch = norm
            .pitch
            .saturating_add(deg_to_rotator_units_i32(self.pitch_offset_deg))
            .clamp(-pitch_limit, pitch_limit);
        let yaw = frame::normalize_axis(
            norm.yaw
                .wrapping_add(deg_to_rotator_units_i32(self.yaw_offset_deg)),
        );
        let roll_limit = ROLL_LIMIT as i32;
        let roll = norm
            .roll
            .saturating_add(deg_to_rotator_units_i32(self.roll_offset_deg))
            .clamp(-roll_limit, roll_limit);
        Rotator::new(pitch, yaw, roll)
    }
}

/// Stateful additive combat-camera feel controller providing Maya's Phaselock cast FOV kick
/// (`+2.5°` snappy ease-out over `0.22 s`), melee punch roll/pitch kick, explosion/grenade radial
/// trauma shake with distance falloff, and exponential eye-height smoothing (**UNVERIFIED** host
/// stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CombatCameraFeel {
    phaselock_elapsed: f32,
    phaselock_duration: f32,
    phaselock_peak_deg: f32,
    phaselock_active: bool,
    melee_elapsed: f32,
    melee_duration: f32,
    melee_pitch_deg: f32,
    melee_roll_deg: f32,
    melee_active: bool,
    trauma: f32,
    trauma_time: f32,
    trauma_yaw_sign: f32,
    current_eye_height_uu: f32,
    target_eye_height_uu: f32,
    eye_height_initialized: bool,
}

impl Default for CombatCameraFeel {
    fn default() -> Self {
        Self::new()
    }
}

impl CombatCameraFeel {
    /// Creates an idle combat-camera feel controller with zero impulses and zero trauma.
    pub fn new() -> Self {
        Self {
            phaselock_elapsed: 0.0,
            phaselock_duration: PHASELOCK_FOV_DURATION_SEC,
            phaselock_peak_deg: PHASELOCK_FOV_KICK_DEG,
            phaselock_active: false,
            melee_elapsed: 0.0,
            melee_duration: MELEE_PUNCH_DURATION_SEC,
            melee_pitch_deg: MELEE_PUNCH_PITCH_DEG,
            melee_roll_deg: MELEE_PUNCH_ROLL_DEG,
            melee_active: false,
            trauma: 0.0,
            trauma_time: 0.0,
            trauma_yaw_sign: 1.0,
            current_eye_height_uu: 0.0,
            target_eye_height_uu: 0.0,
            eye_height_initialized: false,
        }
    }

    /// Triggers Maya's Phaselock cast FOV kick: `+2.5°` snappy ease-out over `0.22 s`
    /// (**UNVERIFIED** host combat feel).
    pub fn trigger_phaselock_pulse(&mut self) {
        self.trigger_phaselock_pulse_custom(PHASELOCK_FOV_KICK_DEG, PHASELOCK_FOV_DURATION_SEC);
    }

    /// Triggers a custom Phaselock/ability FOV kick with NaN/Inf guards (**UNVERIFIED**).
    pub fn trigger_phaselock_pulse_custom(&mut self, peak_deg: f32, duration_sec: f32) {
        let peak = sanitize_finite(peak_deg, PHASELOCK_FOV_KICK_DEG).clamp(0.0, 12.0);
        let dur = sanitize_finite(duration_sec, PHASELOCK_FOV_DURATION_SEC).clamp(0.01, 2.0);
        self.phaselock_peak_deg = peak;
        self.phaselock_duration = dur;
        self.phaselock_elapsed = 0.0;
        self.phaselock_active = peak > 0.0;
    }

    /// Triggers a melee punch camera roll and pitch kick (**UNVERIFIED** host combat feel).
    ///
    /// `right_handed` selects roll sign so right-hand and left-hand swings tilt naturally.
    pub fn trigger_melee_punch(&mut self, right_handed: bool) {
        self.melee_elapsed = 0.0;
        self.melee_duration = MELEE_PUNCH_DURATION_SEC;
        self.melee_pitch_deg = MELEE_PUNCH_PITCH_DEG;
        self.melee_roll_deg = if right_handed {
            MELEE_PUNCH_ROLL_DEG
        } else {
            -MELEE_PUNCH_ROLL_DEG
        };
        self.melee_active = true;
    }

    /// Adds radial explosion or grenade camera trauma with quadratic distance falloff
    /// `(1 - dist / max_radius)^2` (**UNVERIFIED** host combat feel).
    ///
    /// Non-finite positions, non-positive radius, or non-finite/non-positive peak trauma are
    /// ignored safely and return `0.0`. Returns the finite trauma increment actually added.
    pub fn add_explosion_trauma(
        &mut self,
        camera_pos: Vec3,
        explosion_pos: Vec3,
        max_radius_uu: f32,
        peak_trauma: f32,
    ) -> f32 {
        if !camera_pos.iter().all(|v| v.is_finite())
            || !explosion_pos.iter().all(|v| v.is_finite())
            || !max_radius_uu.is_finite()
            || max_radius_uu <= 0.0
            || !peak_trauma.is_finite()
            || peak_trauma <= 0.0
        {
            return 0.0;
        }
        let dx = f64::from(explosion_pos[0]) - f64::from(camera_pos[0]);
        let dy = f64::from(explosion_pos[1]) - f64::from(camera_pos[1]);
        let dz = f64::from(explosion_pos[2]) - f64::from(camera_pos[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() {
            return 0.0;
        }
        let dist = sqrt_f64(dist_sq) as f32;
        if !dist.is_finite() || dist >= max_radius_uu {
            return 0.0;
        }
        let linear_falloff = (1.0 - dist / max_radius_uu).clamp(0.0, 1.0);
        let added = (peak_trauma.clamp(0.0, 1.0) * linear_falloff * linear_falloff).clamp(0.0, 1.0);
        self.trauma = (self.trauma + added).clamp(0.0, 1.0);
        if dy.abs() > 1e-3 {
            self.trauma_yaw_sign = if dy >= 0.0 { 1.0 } else { -1.0 };
        }
        added
    }

    /// Updates the target eye-height offset in UU (snaps cleanly on the first valid call, then
    /// smoothly converges during [`Self::tick`]; ignores NaN/Inf) (**UNVERIFIED**).
    pub fn set_target_eye_height(&mut self, eye_height_uu: f32) {
        if !eye_height_uu.is_finite() {
            return;
        }
        let clamped = eye_height_uu.clamp(-500.0, 500.0);
        self.target_eye_height_uu = clamped;
        if !self.eye_height_initialized {
            self.current_eye_height_uu = clamped;
            self.eye_height_initialized = true;
        }
    }

    /// Current smoothed eye-height offset in UU.
    pub fn eye_height_uu(&self) -> f32 {
        self.current_eye_height_uu
    }

    /// Current trauma level in `0.0..=1.0`.
    pub fn trauma(&self) -> f32 {
        self.trauma
    }

    /// True when any impulse, trauma shake, or eye-height transition is still in progress.
    pub fn is_active(&self) -> bool {
        self.phaselock_active
            || self.melee_active
            || self.trauma > 0.0
            || (self.current_eye_height_uu - self.target_eye_height_uu).abs() > 1e-3
    }

    /// Clears all active impulses and trauma cleanly (preserving current eye height target).
    pub fn reset(&mut self) {
        self.phaselock_active = false;
        self.phaselock_elapsed = 0.0;
        self.melee_active = false;
        self.melee_elapsed = 0.0;
        self.trauma = 0.0;
        self.trauma_time = 0.0;
        self.current_eye_height_uu = self.target_eye_height_uu;
    }

    /// Evaluates the current impulse offsets without advancing timers (**UNVERIFIED**).
    pub fn sample(&self) -> CameraImpulseSample {
        let fov_offset_deg = if self.phaselock_active && self.phaselock_duration > 0.0 {
            let u = (self.phaselock_elapsed / self.phaselock_duration).clamp(0.0, 1.0);
            let rem = 1.0 - u;
            // Snappy cubic ease-out: full peak at t = 0, smooth settle to 0 at duration.
            self.phaselock_peak_deg * rem * rem * rem
        } else {
            0.0
        };

        let (melee_pitch, melee_roll) = if self.melee_active && self.melee_duration > 0.0 {
            let u = (self.melee_elapsed / self.melee_duration).clamp(0.0, 1.0);
            // Fast front-loaded swing arc: peaks early (~25% of duration), settles cleanly to 0.
            let shaped = sin_f64(std::f64::consts::PI * sqrt_f64(f64::from(u))) as f32;
            (self.melee_pitch_deg * shaped, self.melee_roll_deg * shaped)
        } else {
            (0.0, 0.0)
        };

        let (shake_pitch, shake_yaw, shake_roll) = if self.trauma > 0.0 {
            let t = f64::from(self.trauma_time);
            let intensity = self.trauma * self.trauma;
            let p = (sin_f64(t * 37.0) * 0.65 + cos_f64(t * 23.0) * 0.35) as f32;
            let y = (cos_f64(t * 31.0) * 0.65 + sin_f64(t * 19.0) * 0.35) as f32;
            let r = (sin_f64(t * 29.0 + 0.7) * 0.70 + cos_f64(t * 17.0) * 0.30) as f32;
            (
                p * CAMERA_TRAUMA_MAX_PITCH_DEG * intensity,
                y * CAMERA_TRAUMA_MAX_YAW_DEG * intensity * self.trauma_yaw_sign,
                r * CAMERA_TRAUMA_MAX_ROLL_DEG * intensity,
            )
        } else {
            (0.0, 0.0, 0.0)
        };

        CameraImpulseSample {
            fov_offset_deg: sanitize_finite(fov_offset_deg, 0.0),
            pitch_offset_deg: sanitize_finite(melee_pitch + shake_pitch, 0.0),
            yaw_offset_deg: sanitize_finite(shake_yaw, 0.0),
            roll_offset_deg: sanitize_finite(melee_roll + shake_roll, 0.0),
            eye_height_offset_uu: sanitize_finite(self.current_eye_height_uu, 0.0),
        }
    }

    /// Advances active impulses, trauma decay, and eye-height smoothing by `dt_sec` and returns the
    /// resulting finite [`CameraImpulseSample`]. Non-finite or non-positive `dt_sec` leaves timers
    /// unchanged (**UNVERIFIED**).
    pub fn tick(&mut self, dt_sec: f32) -> CameraImpulseSample {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            let dt = dt_sec.min(MAX_IMPULSE_DT_SEC);

            if self.phaselock_active {
                self.phaselock_elapsed += dt;
                if self.phaselock_elapsed >= self.phaselock_duration {
                    self.phaselock_elapsed = self.phaselock_duration;
                    self.phaselock_active = false;
                }
            }

            if self.melee_active {
                self.melee_elapsed += dt;
                if self.melee_elapsed >= self.melee_duration {
                    self.melee_elapsed = self.melee_duration;
                    self.melee_active = false;
                }
            }

            if self.trauma > 0.0 {
                self.trauma_time = (self.trauma_time + dt) % 1024.0;
                self.trauma = (self.trauma - CAMERA_TRAUMA_DECAY_PER_SEC * dt).max(0.0);
                if self.trauma == 0.0 {
                    self.trauma_time = 0.0;
                }
            }

            if self.eye_height_initialized {
                let alpha = (1.0 - exp_f64(-f64::from(EYE_HEIGHT_SMOOTH_RATE * dt))) as f32;
                let alpha = sanitize_finite(alpha, 1.0).clamp(0.0, 1.0);
                self.current_eye_height_uu +=
                    (self.target_eye_height_uu - self.current_eye_height_uu) * alpha;
                if (self.target_eye_height_uu - self.current_eye_height_uu).abs() < 1e-4 {
                    self.current_eye_height_uu = self.target_eye_height_uu;
                }
            }
        }
        self.sample()
    }
}

/// Complete NaN/Inf-guarded camera pose used for boss-card transitions and impulse composition
/// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossCameraPose {
    /// Camera world position in UU.
    pub position: Vec3,
    /// Pitch in UE3 rotator units (clamped to `[-PITCH_LIMIT, PITCH_LIMIT]`).
    pub pitch: f32,
    /// Yaw in UE3 rotator units (wrapped into `[-32768.0, 32768.0)`).
    pub yaw: f32,
    /// Roll in UE3 rotator units (clamped to `[-ROLL_LIMIT, ROLL_LIMIT]`).
    pub roll: f32,
    /// Vertical FOV in degrees (clamped to `[CAMERA_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG]`).
    pub fov_deg: f32,
}

impl Default for BossCameraPose {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            pitch: 0.0,
            yaw: 0.0,
            roll: 0.0,
            fov_deg: FOV_DEG,
        }
    }
}

impl BossCameraPose {
    /// Constructs a [`BossCameraPose`] from an existing [`FlyCamera`] and vertical FOV.
    pub fn from_fly_camera(camera: &FlyCamera, fov_deg: f32) -> Self {
        Self {
            position: camera.position,
            pitch: camera.pitch,
            yaw: camera.yaw,
            roll: 0.0,
            fov_deg,
        }
        .sanitized()
    }

    /// Returns a guaranteed-finite, pitch-clamped copy of this pose so downstream view and
    /// projection matrices never receive `NaN`, `±Inf`, or an inverted pitch.
    pub fn sanitized(self) -> Self {
        Self {
            position: [
                sanitize_finite(self.position[0], 0.0),
                sanitize_finite(self.position[1], 0.0),
                sanitize_finite(self.position[2], 0.0),
            ],
            pitch: sanitize_finite(self.pitch, 0.0).clamp(-PITCH_LIMIT, PITCH_LIMIT),
            yaw: wrap_signed_rotator_f32(self.yaw),
            roll: sanitize_finite(self.roll, 0.0).clamp(-ROLL_LIMIT, ROLL_LIMIT),
            fov_deg: sanitize_fov_deg(self.fov_deg, FOV_DEG),
        }
    }

    /// True when every scalar field of this pose is finite.
    pub fn is_finite(&self) -> bool {
        self.position.iter().all(|v| v.is_finite())
            && self.pitch.is_finite()
            && self.yaw.is_finite()
            && self.roll.is_finite()
            && self.fov_deg.is_finite()
    }

    /// Rounded UE3 [`Rotator`] with clamped pitch and normalized yaw.
    pub fn rotation(&self) -> Rotator {
        let s = self.sanitized();
        Rotator::new(
            clamp_rotator_f32_to_i32(s.pitch),
            frame::normalize_axis(clamp_rotator_f32_to_i32(s.yaw)),
            clamp_rotator_f32_to_i32(s.roll),
        )
    }

    /// Builds a guaranteed-finite view matrix via [`frame::view_matrix`].
    pub fn view(&self) -> Option<Mat4> {
        let s = self.sanitized();
        frame::view_matrix(s.position, s.rotation())
    }

    /// Builds a guaranteed-finite reverse-Z view-projection matrix for a `width` x `height` target.
    pub fn view_projection(&self, width: u32, height: u32) -> Option<Mat4> {
        if width == 0 || height == 0 {
            return None;
        }
        let s = self.sanitized();
        let aspect = width as f32 / height as f32;
        let proj = frame::perspective_reverse_z_infinite(s.fov_deg, aspect, NEAR)?;
        let view = frame::view_matrix(s.position, s.rotation())?;
        let vp = proj.mul(&view);
        vp.is_finite().then_some(vp)
    }
}

/// Smoothly interpolates between two [`BossCameraPose`] endpoints with NaN/Inf guards, smoothstep
/// easing, shortest-arc yaw wrapping, and strict pitch clamping so boss-card transitions never
/// lock pitch or produce NaN matrices (**UNVERIFIED** host stand-in).
pub fn blend_boss_card_pose(
    from: BossCameraPose,
    to: BossCameraPose,
    raw_alpha: f32,
) -> BossCameraPose {
    let a = from.sanitized();
    // If `to` contains non-finite components, fall back per-component to `a` instead of snapping
    // to the world origin.
    let b = BossCameraPose {
        position: [
            sanitize_finite(to.position[0], a.position[0]),
            sanitize_finite(to.position[1], a.position[1]),
            sanitize_finite(to.position[2], a.position[2]),
        ],
        pitch: sanitize_finite(to.pitch, a.pitch).clamp(-PITCH_LIMIT, PITCH_LIMIT),
        yaw: if to.yaw.is_finite() {
            wrap_signed_rotator_f32(to.yaw)
        } else {
            a.yaw
        },
        roll: sanitize_finite(to.roll, a.roll).clamp(-ROLL_LIMIT, ROLL_LIMIT),
        fov_deg: sanitize_fov_deg(to.fov_deg, a.fov_deg),
    };

    let t = if raw_alpha.is_nan() {
        0.0
    } else if raw_alpha.is_infinite() {
        if raw_alpha.is_sign_positive() { 1.0 } else { 0.0 }
    } else {
        raw_alpha.clamp(0.0, 1.0)
    };
    let s = t * t * (3.0 - 2.0 * t);

    let yaw_delta = wrap_signed_rotator_f32(b.yaw - a.yaw);
    let pitch = (a.pitch + (b.pitch - a.pitch) * s).clamp(-PITCH_LIMIT, PITCH_LIMIT);
    let yaw = wrap_signed_rotator_f32(a.yaw + yaw_delta * s);
    let roll = (a.roll + (b.roll - a.roll) * s).clamp(-ROLL_LIMIT, ROLL_LIMIT);
    let fov_deg = sanitize_fov_deg(a.fov_deg + (b.fov_deg - a.fov_deg) * s, a.fov_deg);

    BossCameraPose {
        position: [
            a.position[0] + (b.position[0] - a.position[0]) * s,
            a.position[1] + (b.position[1] - a.position[1]) * s,
            a.position[2] + (b.position[2] - a.position[2]) * s,
        ],
        pitch,
        yaw,
        roll,
        fov_deg,
    }
    .sanitized()
}

/// Stateful boss-card camera transition controller (blend-in -> hold -> blend-out back to live
/// player pose) that is NaN/Inf-guarded and guaranteed to release pitch cleanly on completion or
/// cancellation (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BossCardCameraBlend {
    start_pose: BossCameraPose,
    boss_pose: BossCameraPose,
    blend_in_sec: f32,
    hold_sec: f32,
    blend_out_sec: f32,
    elapsed_sec: f32,
    active: bool,
}

impl BossCardCameraBlend {
    /// Starts a new boss-card camera transition from `player_pose` to `boss_pose`.
    /// Non-finite or negative durations are sanitized cleanly (`0.0` skips that phase).
    pub fn start(
        player_pose: BossCameraPose,
        boss_pose: BossCameraPose,
        blend_in_sec: f32,
        hold_sec: f32,
        blend_out_sec: f32,
    ) -> Self {
        let start_pose = player_pose.sanitized();
        let boss_pose = blend_boss_card_pose(start_pose, boss_pose, 1.0);
        let in_s = sanitize_finite(blend_in_sec, 0.35).clamp(0.0, 10.0);
        let hold_s = sanitize_finite(hold_sec, 1.6).clamp(0.0, 20.0);
        let out_s = sanitize_finite(blend_out_sec, 0.4).clamp(0.0, 10.0);
        let total = in_s + hold_s + out_s;
        Self {
            start_pose,
            boss_pose,
            blend_in_sec: in_s,
            hold_sec: hold_s,
            blend_out_sec: out_s,
            elapsed_sec: 0.0,
            active: total > 0.0,
        }
    }

    /// True while the boss-card camera blend is still active.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Current blend weight toward the boss pose (`0.0` = live player camera, `1.0` = boss pose).
    pub fn blend_weight(&self) -> f32 {
        if !self.active {
            return 0.0;
        }
        let t = self.elapsed_sec;
        if self.blend_in_sec > 0.0 && t < self.blend_in_sec {
            (t / self.blend_in_sec).clamp(0.0, 1.0)
        } else if t < self.blend_in_sec + self.hold_sec {
            1.0
        } else if self.blend_out_sec > 0.0 {
            let out_t = (t - self.blend_in_sec - self.hold_sec) / self.blend_out_sec;
            (1.0 - out_t).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Immediately cancels the transition so player pitch/yaw control resumes on the next frame.
    pub fn cancel(&mut self) {
        self.active = false;
        self.elapsed_sec = self.blend_in_sec + self.hold_sec + self.blend_out_sec;
    }

    /// Advances the transition by `dt_sec` and returns the blended camera pose.
    ///
    /// During blend-out (and once finished), interpolates smoothly back to `current_player_pose`
    /// so the player's latest pitch/yaw is honored immediately with no pitch lock. Non-finite or
    /// negative `dt_sec` values are ignored safely.
    pub fn advance(&mut self, dt_sec: f32, current_player_pose: BossCameraPose) -> BossCameraPose {
        let live_player = current_player_pose.sanitized();
        if !self.active {
            return live_player;
        }
        let total = self.blend_in_sec + self.hold_sec + self.blend_out_sec;
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.elapsed_sec = (self.elapsed_sec + dt_sec.min(1.0)).min(total);
        }
        if self.elapsed_sec >= total {
            self.active = false;
            return live_player;
        }

        let t = self.elapsed_sec;
        if self.blend_in_sec > 0.0 && t < self.blend_in_sec {
            blend_boss_card_pose(self.start_pose, self.boss_pose, t / self.blend_in_sec)
        } else if t < self.blend_in_sec + self.hold_sec {
            self.boss_pose
        } else if self.blend_out_sec > 0.0 {
            let out_alpha = (t - self.blend_in_sec - self.hold_sec) / self.blend_out_sec;
            blend_boss_card_pose(self.boss_pose, live_player, out_alpha)
        } else {
            self.active = false;
            live_player
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_starts_at_the_pose_it_is_given() {
        let c = FlyCamera::at([1.0, 2.0, 3.0], Rotator::new(0, 8192, 500));
        assert_eq!(c.rotation(), Rotator::new(0, 8192, 0));
        assert_eq!(
            FlyCamera::at([0.0; 3], Rotator::new(20000, 0, 0)).pitch,
            PITCH_LIMIT
        );
    }

    #[test]
    fn w_moves_along_the_view_and_e_lifts() {
        let mut c = FlyCamera::at([0.0; 3], Rotator::new(0, 16384, 0));
        let held = Controls {
            forward: true,
            up: true,
            ..Controls::default()
        };
        c.advance(&held, 0.5);
        // Yaw 16384 faces +Y.
        assert!(c.position[0].abs() < 1e-3);
        assert!((c.position[1] - SPEED * 0.5).abs() < 1e-2);
        assert!((c.position[2] - SPEED * 0.5).abs() < 1e-2);
        let before = c.position;
        c.advance(&held, f32::NAN);
        assert_eq!(c.position, before);
    }

    #[test]
    fn the_mouse_turns_only_with_the_button_held() {
        let mut c = FlyCamera::at([0.0; 3], Rotator::default());
        c.turn(&Controls::default(), 100.0, 0.0);
        assert_eq!(c.yaw, 0.0);
        let look = Controls {
            look: true,
            ..Controls::default()
        };
        c.turn(&look, 100.0, 10.0);
        assert_eq!((c.yaw, c.pitch), (2000.0, -200.0));
        c.turn(&look, 0.0, -1e9);
        assert_eq!(c.pitch, PITCH_LIMIT);
    }

    #[test]
    fn a_point_in_front_lands_inside_the_view_with_reverse_depth() {
        let c = FlyCamera::at([0.0; 3], Rotator::default());
        let m = c.view_projection(1280, 720).unwrap();
        let near = m.apply([100.0, 0.0, 0.0, 1.0]);
        let far = m.apply([10000.0, 0.0, 0.0, 1.0]);
        let (dn, df) = (near[2] / near[3], far[2] / far[3]);
        assert!(dn > df && df > 0.0 && dn <= 1.0, "{dn} {df}");
        assert!(c.view_projection(0, 720).is_none());
    }

    #[test]
    fn phaselock_pulse_kicks_fov_by_2_5_deg_and_eases_out_over_0_22s() {
        let mut feel = CombatCameraFeel::new();
        assert!(!feel.is_active());
        feel.trigger_phaselock_pulse();
        assert!(feel.is_active());

        let s0 = feel.sample();
        assert!((s0.fov_offset_deg - PHASELOCK_FOV_KICK_DEG).abs() < 1e-5);
        assert!((s0.apply_to_fov(90.0) - 92.5).abs() < 1e-5);

        let s_mid = feel.tick(0.11);
        assert!(s_mid.fov_offset_deg > 0.0 && s_mid.fov_offset_deg < PHASELOCK_FOV_KICK_DEG);
        // Snappy cubic ease-out drops past halfway by t = 0.5 * duration.
        assert!(s_mid.fov_offset_deg < PHASELOCK_FOV_KICK_DEG * 0.5);

        let s_end = feel.tick(0.11);
        assert_eq!(s_end.fov_offset_deg, 0.0);
        assert!(!feel.is_active());
    }

    #[test]
    fn melee_punch_kicks_pitch_and_roll_and_respects_handedness() {
        let mut right = CombatCameraFeel::new();
        right.trigger_melee_punch(true);
        let sr = right.tick(0.045);
        assert!(sr.pitch_offset_deg > 0.0);
        assert!(sr.roll_offset_deg > 0.0);

        let mut left = CombatCameraFeel::new();
        left.trigger_melee_punch(false);
        let sl = left.tick(0.045);
        assert!(sl.pitch_offset_deg > 0.0);
        assert!(sl.roll_offset_deg < 0.0);
        assert!((sr.roll_offset_deg + sl.roll_offset_deg).abs() < 1e-4);

        let settled = right.tick(0.20);
        assert_eq!(settled.pitch_offset_deg, 0.0);
        assert_eq!(settled.roll_offset_deg, 0.0);
    }

    #[test]
    fn explosion_trauma_applies_radial_falloff_decays_and_guards_non_finite() {
        let mut feel = CombatCameraFeel::new();
        // Non-finite and out-of-range explosions add zero trauma.
        assert_eq!(
            feel.add_explosion_trauma([0.0; 3], [f32::NAN, 0.0, 0.0], 500.0, 0.8),
            0.0
        );
        assert_eq!(
            feel.add_explosion_trauma([0.0; 3], [600.0, 0.0, 0.0], 500.0, 0.8),
            0.0
        );
        assert_eq!(
            feel.add_explosion_trauma([0.0; 3], [100.0, 0.0, 0.0], 0.0, 0.8),
            0.0
        );
        assert_eq!(feel.trauma(), 0.0);

        // At half radius, quadratic falloff = (1 - 0.5)^2 = 0.25 -> 0.8 * 0.25 = 0.2.
        let added = feel.add_explosion_trauma([0.0; 3], [250.0, 0.0, 0.0], 500.0, 0.8);
        assert!((added - 0.2).abs() < 1e-5, "added={added}");
        assert!((feel.trauma() - 0.2).abs() < 1e-5);

        // Point-blank blast clamps total trauma to 1.0.
        let _ = feel.add_explosion_trauma([0.0; 3], [0.0, 10.0, 0.0], 500.0, 1.0);
        assert_eq!(feel.trauma(), 1.0);

        let shaken = feel.tick(0.05);
        assert!(shaken.is_finite());
        assert!(
            shaken.pitch_offset_deg.abs() > 0.0
                || shaken.yaw_offset_deg.abs() > 0.0
                || shaken.roll_offset_deg.abs() > 0.0
        );

        // Non-finite dt does not poison state.
        let bad_dt = feel.tick(f32::NAN);
        assert!(bad_dt.is_finite());

        // Decays back to 0 cleanly over ~1 s.
        for _ in 0..10 {
            feel.tick(0.15);
        }
        assert_eq!(feel.trauma(), 0.0);
    }

    #[test]
    fn eye_height_smoothing_converges_and_ignores_nan() {
        let mut feel = CombatCameraFeel::new();
        feel.set_target_eye_height(64.0);
        assert_eq!(feel.eye_height_uu(), 64.0);

        // Transition to crouch offset smoothly.
        feel.set_target_eye_height(32.0);
        feel.set_target_eye_height(f32::NAN);
        let mid = feel.tick(0.05);
        assert!(mid.eye_height_offset_uu < 64.0 && mid.eye_height_offset_uu > 32.0);
        for _ in 0..20 {
            feel.tick(0.05);
        }
        assert!((feel.eye_height_uu() - 32.0).abs() < 1e-2);
    }

    #[test]
    fn boss_card_blend_is_nan_safe_shortest_arc_and_never_locks_pitch() {
        let player = BossCameraPose {
            position: [100.0, 200.0, 64.0],
            pitch: 1200.0,
            yaw: 31000.0,
            roll: 0.0,
            fov_deg: 90.0,
        };
        let boss = BossCameraPose {
            position: [400.0, 200.0, 120.0],
            pitch: 40000.0, // Extreme pitch must clamp to PITCH_LIMIT.
            yaw: -31000.0,  // 3536 units across wrap boundary from +31000.
            roll: 20000.0,
            fov_deg: 65.0,
        };

        let half = blend_boss_card_pose(player, boss, 0.5);
        assert!(half.is_finite());
        assert!(half.pitch <= PITCH_LIMIT && half.pitch >= -PITCH_LIMIT);
        // Shortest arc between +31000 and -31000 passes through ±32768, not 0.
        assert!(half.yaw.abs() > 30000.0, "expected wrap near ±32768, got {}", half.yaw);
        assert!(half.view_projection(1280, 720).unwrap().is_finite());

        // Poisoned target pose and NaN/Inf alphas still yield finite matrices.
        let poisoned = BossCameraPose {
            position: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
            pitch: f32::NAN,
            yaw: f32::INFINITY,
            roll: f32::NEG_INFINITY,
            fov_deg: f32::NAN,
        };
        for alpha in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -2.0, 0.5, 3.0] {
            let blended = blend_boss_card_pose(player, poisoned, alpha);
            assert!(blended.is_finite());
            assert!(blended.view_projection(1280, 720).unwrap().is_finite());
        }

        // Full blend-in -> hold -> blend-out releases control back to live player pitch.
        let mut blend = BossCardCameraBlend::start(player, boss, 0.2, 0.3, 0.2);
        assert!(blend.is_active());
        let _ = blend.advance(0.1, player);
        assert!(blend.blend_weight() > 0.0 && blend.blend_weight() < 1.0);
        let at_hold = blend.advance(0.2, player);
        assert_eq!(blend.blend_weight(), 1.0);
        assert!(at_hold.view_projection(1280, 720).unwrap().is_finite());

        let updated_player = BossCameraPose {
            pitch: -3500.0,
            ..player
        };
        let done = blend.advance(0.6, updated_player);
        assert!(!blend.is_active());
        assert_eq!(done.pitch, -3500.0);
        assert!(done.view_projection(1280, 720).unwrap().is_finite());

        // Cancellation also releases immediately.
        let mut cancel_blend = BossCardCameraBlend::start(player, boss, 0.5, 1.0, 0.5);
        cancel_blend.cancel();
        assert!(!cancel_blend.is_active());
        assert_eq!(cancel_blend.advance(0.016, updated_player).pitch, -3500.0);
    }

    #[test]
    fn fly_camera_apply_impulse_produces_finite_projection_and_clamps_pitch() {
        let cam = FlyCamera::at([10.0, 20.0, 30.0], Rotator::new(15500, 0, 0));
        let sample = CameraImpulseSample {
            fov_offset_deg: PHASELOCK_FOV_KICK_DEG,
            pitch_offset_deg: 25.0,
            yaw_offset_deg: 5.0,
            roll_offset_deg: 4.5,
            eye_height_offset_uu: 12.0,
        };
        let pose = cam.apply_impulse(&sample, 90.0);
        assert!(pose.is_finite());
        assert_eq!(pose.pitch, PITCH_LIMIT);
        assert!((pose.fov_deg - 92.5).abs() < 1e-4);
        assert!(pose.view_projection(1280, 720).unwrap().is_finite());
        assert!(cam.view_projection_with_fov(1280, 720, f32::NAN).unwrap().is_finite());
    }
}
