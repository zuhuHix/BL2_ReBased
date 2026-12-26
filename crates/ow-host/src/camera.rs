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
/// First-hour boss screen-shake tuning for Boom's Big Bertha cannonballs (**UNVERIFIED** host feel;
/// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
pub const BIG_BERTHA_SHAKE_RADIUS_UU: f32 = 1800.0;
/// Peak trauma intensity for Boom's Big Bertha cannonball blasts (**UNVERIFIED** host feel).
pub const BIG_BERTHA_SHAKE_INTENSITY: f32 = 0.95;
/// First-hour boss screen-shake radius for Bewm's Bonus Package MIRV clusters (**UNVERIFIED** host feel).
pub const BONUS_PACKAGE_MIRV_SHAKE_RADIUS_UU: f32 = 950.0;
/// Peak trauma intensity for Bewm's Bonus Package MIRV explosions (**UNVERIFIED** host feel).
pub const BONUS_PACKAGE_MIRV_SHAKE_INTENSITY: f32 = 0.65;
/// First-hour boss screen-shake radius for Captain Flynt's fiery leap/charge (**UNVERIFIED** host feel).
pub const FLYNT_LEAP_SHAKE_RADIUS_UU: f32 = 1200.0;
/// Peak trauma intensity for Captain Flynt's fiery leap/charge slam (**UNVERIFIED** host feel).
pub const FLYNT_LEAP_SHAKE_INTENSITY: f32 = 0.80;
/// Minimum safe vertical FOV in degrees for camera impulse/blend helpers (**UNVERIFIED**).
pub const CAMERA_FOV_MIN_DEG: f32 = 40.0;
/// Maximum safe vertical FOV in degrees for camera impulse/blend helpers (**UNVERIFIED**).
pub const CAMERA_FOV_MAX_DEG: f32 = 125.0;
/// Exponential smoothing rate (1/s) for eye-height transitions (**UNVERIFIED** host stand-in).
pub const EYE_HEIGHT_SMOOTH_RATE: f32 = 14.0;
/// Minimum user-configurable base horizontal FOV in degrees (`70..=110` PC video option range; **UNVERIFIED**).
pub const USER_BASE_FOV_MIN_DEG: f32 = 70.0;
/// Maximum user-configurable base horizontal FOV in degrees (`70..=110` PC video option range; **UNVERIFIED**).
pub const USER_BASE_FOV_MAX_DEG: f32 = 110.0;
/// Default user base horizontal FOV in degrees (**UNVERIFIED** host stand-in).
pub const DEFAULT_USER_BASE_FOV_DEG: f32 = 90.0;
/// Minimum safe horizontal FOV during scoped ADS zoom in degrees (**UNVERIFIED** host safety bound).
pub const ADS_FOV_MIN_DEG: f32 = 10.0;
/// Additive sprint FOV widening kick in degrees when `is_sprinting && !is_ads` (**UNVERIFIED** host feel).
pub const SPRINT_FOV_KICK_DEG: f32 = 5.0;
/// Exponential smoothing rate (1/s) for sprint FOV widening and return (**UNVERIFIED** host feel).
pub const SPRINT_FOV_SMOOTH_RATE: f32 = 10.0;
/// Exponential smoothing rate (1/s) for ADS FOV transitions (**UNVERIFIED** host feel).
pub const ADS_FOV_SMOOTH_RATE: f32 = 16.0;
/// Minimum downward landing impact speed (uu/s) that triggers a landing camera dip (aligned with WA-9; **UNVERIFIED**).
pub const LANDING_DIP_MIN_IMPACT_SPEED_UU_S: f32 = 120.0;
/// Downward landing impact speed (uu/s) at which landing dip reaches full amplitude (**UNVERIFIED** host feel).
pub const LANDING_DIP_MAX_IMPACT_SPEED_UU_S: f32 = 1200.0;
/// Minimum downward landing camera Z dip in uu at threshold impact speed (**UNVERIFIED** host feel).
pub const LANDING_DIP_MIN_UU: f32 = 4.0;
/// Maximum downward landing camera Z dip in uu at heavy impact speed (**UNVERIFIED** host feel).
pub const LANDING_DIP_MAX_UU: f32 = 14.0;
/// Minimum downward landing pitch nod in degrees at threshold impact speed (**UNVERIFIED** host feel).
pub const LANDING_PITCH_NOD_MIN_DEG: f32 = 1.0;
/// Maximum downward landing pitch nod in degrees at heavy impact speed (**UNVERIFIED** host feel).
pub const LANDING_PITCH_NOD_MAX_DEG: f32 = 3.0;
/// Target ~95% critically-damped recovery duration (seconds) for landing dip and nod (**UNVERIFIED** host feel).
pub const LANDING_DIP_RECOVERY_SEC: f32 = 0.28;
/// Maximum directional damage hit-flinch angular kick in degrees (**UNVERIFIED** host feel).
pub const DAMAGE_FLINCH_MAX_DEG: f32 = 2.5;
/// Target ~95% critically-damped recovery duration (seconds) for damage hit-flinch (**UNVERIFIED** host feel).
pub const DAMAGE_FLINCH_RECOVERY_SEC: f32 = 0.18;
/// Exponential decay rate (1/s) for rapid-gunfire flinch suppression (**UNVERIFIED** host anti-nausea tuning).
const DAMAGE_FLINCH_SUPPRESSION_DECAY_RATE: f32 = 5.0;
/// Suppression increment added per damage hit to damp rapid consecutive gunfire (**UNVERIFIED** host anti-nausea tuning).
const DAMAGE_FLINCH_SUPPRESSION_PER_HIT: f32 = 0.45;
/// Maximum impulse attenuation fraction under sustained rapid gunfire (`1 - 0.65 = 35%` floor; **UNVERIFIED**).
const DAMAGE_FLINCH_MAX_ATTENUATION: f32 = 0.65;
/// Critically-damped impulse-response `omega * T_95` constant (`5.6 * exp(1 - 5.6) ~= 0.056`).
const CRITICALLY_DAMPED_T95_PRODUCT: f64 = 5.6;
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
        let units = |x: f32| ow_core::num::trunc_i32(ow_core::num::round_half_away_f32(sanitize_finite(x, 0.0)));
        Rotator::new(units(self.pitch), units(self.yaw), 0)
    }

    /// Turns by a mouse motion of `dx`, `dy` pixels (right and down positive) when [`Controls::look`] is held.
    pub fn turn(&mut self, controls: &Controls, dx: f64, dy: f64) {
        if !controls.look || !dx.is_finite() || !dy.is_finite() {
            return;
        }
        // The yaw wraps by whole turns, so the f32 stays small whatever the motion.
        let base_yaw = f64::from(sanitize_finite(self.yaw, 0.0));
        let yaw = base_yaw + dx * f64::from(TURN_PER_PIXEL);
        if yaw.is_finite() {
            let wrapped = (yaw % 65536.0) as f32;
            self.yaw = if wrapped.is_finite() { wrapped } else { 0.0 };
        }
        let base_pitch = f64::from(sanitize_finite(self.pitch, 0.0));
        let pitch = base_pitch - dy * f64::from(TURN_PER_PIXEL);
        if pitch.is_finite() {
            self.pitch = (pitch as f32).clamp(-PITCH_LIMIT, PITCH_LIMIT);
        }
    }

    /// Moves for `dt` seconds with the keys held: along the view direction (W, S), its right (D, A) and the world's
    /// up (E, Q).
    pub fn advance(&mut self, controls: &Controls, dt: f32) {
        if !dt.is_finite() || dt <= 0.0 {
            return;
        }
        let step = SPEED * if controls.fast { FAST } else { 1.0 } * dt;
        if !step.is_finite() {
            return;
        }
        let axes = frame::rotator_axes(self.rotation());
        let axis = |plus: bool, minus: bool| f32::from(u8::from(plus)) - f32::from(u8::from(minus));
        let (f, r, u) = (
            axis(controls.forward, controls.back),
            axis(controls.right, controls.left),
            axis(controls.up, controls.down),
        );
        for (k, p) in self.position.iter_mut().enumerate() {
            if !p.is_finite() {
                continue;
            }
            let along = f * axes[0][k] as f32 + r * axes[1][k] as f32;
            let lift = if k == 2 { u } else { 0.0 };
            let next = *p + (along + lift) * step;
            if next.is_finite() {
                *p = next;
            }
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

    /// Applies finite, bounded eye-height Z and angular offsets onto `(eye, rotation)` without
    /// mutating or blocking manual player aim (**UNVERIFIED** host helper).
    pub fn apply_to_eye_and_rotator(&self, eye: Vec3, rotation: Rotator) -> (Vec3, Rotator) {
        let dz = sanitize_finite(self.eye_height_offset_uu, 0.0)
            .clamp(-LANDING_DIP_MAX_UU, LANDING_DIP_MAX_UU);
        let safe_eye = [
            sanitize_finite(eye[0], 0.0),
            sanitize_finite(eye[1], 0.0),
            sanitize_finite(eye[2], 0.0) + dz,
        ];
        (safe_eye, self.apply_to_rotator(rotation))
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

    /// Adds distance-based explosion/boss screen-shake trauma with quadratic falloff
    /// `(1 - distance_uu / radius_uu)^2` (tailored for Boom's Big Bertha cannonballs,
    /// Bewm's Bonus Package MIRVs, and Captain Flynt's fiery leap/charge; **UNVERIFIED** host feel;
    /// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
    ///
    /// Rejects non-finite, negative `distance_uu`, non-positive `radius_uu`, non-positive `intensity`,
    /// or `distance_uu >= radius_uu` cleanly with `0.0`.
    pub fn add_explosion_shake(&mut self, distance_uu: f32, radius_uu: f32, intensity: f32) -> f32 {
        let added = compute_explosion_shake_trauma(distance_uu, radius_uu, intensity);
        if added > 0.0 {
            self.trauma = (self.trauma + added).clamp(0.0, 1.0);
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

    /// Constructs a sanitized [`BossCameraPose`] from a world eye position, UE3 [`Rotator`], and
    /// FOV in degrees (**UNVERIFIED** host helper).
    pub fn from_eye_rotator_fov(eye: Vec3, rotation: Rotator, fov_deg: f32) -> Self {
        let norm = frame::normalize(rotation);
        Self {
            position: eye,
            pitch: norm.pitch as f32,
            yaw: norm.yaw as f32,
            roll: norm.roll as f32,
            fov_deg,
        }
        .sanitized()
    }

    /// Extracts sanitized `(eye, rotation, fov_deg)` suitable for live [`crate::play::PlayDrawer`]
    /// camera evaluation (**UNVERIFIED** host helper).
    pub fn to_eye_rotator_fov(&self) -> (Vec3, Rotator, f32) {
        let s = self.sanitized();
        (s.position, s.rotation(), s.fov_deg)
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

// =================================================================================================
// Wave E (WE-8): First-Person Camera Feel Polish (Landing Dip, Sprint FOV Kick, Damage Flinch & ADS)
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All spring frequencies, dip amplitudes, sprint FOV kick (+5.0 deg), damage flinch bounds
// (<= 2.5 deg over ~0.18 s), and exponential ADS smoothing rates are host feel stand-ins.
// =================================================================================================

fn sanitize_user_base_fov_deg(fov_deg: f32) -> f32 {
    sanitize_finite(fov_deg, DEFAULT_USER_BASE_FOV_DEG)
        .clamp(USER_BASE_FOV_MIN_DEG, USER_BASE_FOV_MAX_DEG)
}

fn sanitize_ads_render_fov_deg(fov_deg: f32, fallback: f32) -> f32 {
    let base = if fov_deg.is_finite() {
        fov_deg
    } else if fallback.is_finite() {
        fallback
    } else {
        DEFAULT_USER_BASE_FOV_DEG
    };
    base.clamp(ADS_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG)
}

/// Evaluates quadratic distance-falloff trauma for an explosion or boss shockwave
/// (`(1 - distance_uu / radius_uu)^2 * clamp(intensity, 0, 1)`), rejecting non-finite,
/// negative distances, non-positive radius/intensity, and out-of-range blasts cleanly with `0.0`
/// (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini 4 Neon Medium)).
pub fn compute_explosion_shake_trauma(distance_uu: f32, radius_uu: f32, intensity: f32) -> f32 {
    if !distance_uu.is_finite()
        || distance_uu < 0.0
        || !radius_uu.is_finite()
        || radius_uu <= 0.0
        || !intensity.is_finite()
        || intensity <= 0.0
        || distance_uu >= radius_uu
    {
        return 0.0;
    }
    let linear = (1.0 - distance_uu / radius_uu).clamp(0.0, 1.0);
    let added = intensity.clamp(0.0, 1.0) * linear * linear;
    if added.is_finite() {
        added.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn sample_trauma_shake_deg(trauma: f32, trauma_time: f32, yaw_sign: f32) -> (f32, f32, f32) {
    if !trauma.is_finite() || trauma <= 0.0 || !trauma_time.is_finite() {
        return (0.0, 0.0, 0.0);
    }
    let t = f64::from(trauma_time);
    let intensity = trauma.clamp(0.0, 1.0) * trauma.clamp(0.0, 1.0);
    let p = (sin_f64(t * 37.0) * 0.65 + cos_f64(t * 23.0) * 0.35) as f32;
    let y = (cos_f64(t * 31.0) * 0.65 + sin_f64(t * 19.0) * 0.35) as f32;
    let r = (sin_f64(t * 29.0 + 0.7) * 0.70 + cos_f64(t * 17.0) * 0.30) as f32;
    (
        sanitize_finite(p * CAMERA_TRAUMA_MAX_PITCH_DEG * intensity, 0.0),
        sanitize_finite(y * CAMERA_TRAUMA_MAX_YAW_DEG * intensity * yaw_sign, 0.0),
        sanitize_finite(r * CAMERA_TRAUMA_MAX_ROLL_DEG * intensity, 0.0),
    )
}

/// Exact analytical 1D critically-damped spring around zero equilibrium (`zeta = 1.0`).
///
/// Unconditionally stable for any finite `dt > 0` using `ow_core::num::exp_f64`, with zero
/// overshoot on single impulses.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct CriticallyDampedSpring {
    value: f64,
    velocity: f64,
}

impl CriticallyDampedSpring {
    fn is_active(&self) -> bool {
        self.value.abs() > 1e-4 || self.velocity.abs() > 1e-3
    }

    fn reset(&mut self) {
        self.value = 0.0;
        self.velocity = 0.0;
    }

    fn step(&mut self, omega: f64, dt_sec: f64) {
        if !self.value.is_finite() || !self.velocity.is_finite() {
            self.reset();
            return;
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 || !omega.is_finite() || omega <= 0.0 {
            return;
        }
        let dt = dt_sec.min(10.0);
        let prod = omega * dt;
        if prod > 40.0 {
            self.reset();
            return;
        }
        let e = exp_f64(-prod);
        let c1 = self.value;
        let c2 = self.velocity + omega * self.value;
        self.value = (c1 + c2 * dt) * e;
        self.velocity = (self.velocity - omega * c2 * dt) * e;
        if !self.value.is_finite()
            || !self.velocity.is_finite()
            || (self.value.abs() < 1e-4 && self.velocity.abs() < 1e-3)
        {
            self.reset();
        }
    }
}

/// Exponentially damped FOV interpolation between `current_fov_deg` and `target_fov_deg` with
/// zero `NaN`/`Inf` on any `dt_sec`, `rate_per_sec`, or FOV input (**UNVERIFIED** host stand-in).
pub fn damp_ads_fov_deg(
    current_fov_deg: f32,
    target_fov_deg: f32,
    rate_per_sec: f32,
    dt_sec: f32,
) -> f32 {
    let cur = sanitize_ads_render_fov_deg(current_fov_deg, DEFAULT_USER_BASE_FOV_DEG);
    let target = sanitize_ads_render_fov_deg(target_fov_deg, cur);
    if !dt_sec.is_finite() || dt_sec <= 0.0 || !rate_per_sec.is_finite() || rate_per_sec <= 0.0 {
        return cur;
    }
    let rate = f64::from(rate_per_sec).min(1000.0);
    let dt = f64::from(dt_sec).min(10.0);
    let prod = (rate * dt).min(40.0);
    let alpha = (1.0 - exp_f64(-prod)).clamp(0.0, 1.0);
    let next = f64::from(cur) + (f64::from(target) - f64::from(cur)) * alpha;
    if !next.is_finite() || (next - f64::from(target)).abs() < 1e-4 {
        target
    } else {
        (next as f32).clamp(ADS_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG)
    }
}

/// Per-frame gameplay inputs feeding [`CameraFeelState::tick`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFeelInput {
    /// Player's configured base horizontal FOV in degrees (clamped to `70.0..=110.0`).
    pub base_fov_deg: f32,
    /// True while the player is actively sprinting (`+5.0 deg` FOV kick when `!is_ads`).
    pub is_sprinting: bool,
    /// True while aiming down sights (overrides sprint FOV kick and zooms to `ads_zoom_fov_deg`).
    pub is_ads: bool,
    /// Target weapon zoom horizontal FOV in degrees while `is_ads` is true (e.g. `32.0..=65.0`).
    pub ads_zoom_fov_deg: f32,
}

impl Default for CameraFeelInput {
    fn default() -> Self {
        Self {
            base_fov_deg: DEFAULT_USER_BASE_FOV_DEG,
            is_sprinting: false,
            is_ads: false,
            ads_zoom_fov_deg: 50.0,
        }
    }
}

/// Instantaneous first-person camera feel offsets emitted by [`CameraFeelState`]
/// (**UNVERIFIED** host stand-in; AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFeelSample {
    /// Smoothed effective horizontal FOV in degrees after user base FOV (`70..=110`), sprint kick
    /// (`+5.0 deg`), and exponentially damped ADS transition.
    pub effective_fov_deg: f32,
    /// Current additive sprint FOV widening in degrees (`0.0..=SPRINT_FOV_KICK_DEG`).
    pub sprint_fov_kick_deg: f32,
    /// Current exponentially damped ADS transition weight (`0.0` hipfire, `1.0` full ADS).
    pub ads_fov_blend: f32,
    /// Downward camera landing Z dip in UU (`<= 0.0`, clamped above pawn knees).
    pub landing_z_offset_uu: f32,
    /// Subtle downward camera landing pitch nod in degrees (`<= 0.0`, bounded to `-3.0..=0.0`).
    pub landing_pitch_offset_deg: f32,
    /// Directional damage hit-flinch pitch kick in degrees (`|pitch| <= 2.5`).
    pub flinch_pitch_offset_deg: f32,
    /// Directional damage hit-flinch roll kick in degrees (`|roll| <= 2.5`).
    pub flinch_roll_offset_deg: f32,
    /// Explosion/boss screen-shake pitch offset in degrees (**UNVERIFIED** host feel).
    pub shake_pitch_offset_deg: f32,
    /// Explosion/boss screen-shake yaw offset in degrees (**UNVERIFIED** host feel).
    pub shake_yaw_offset_deg: f32,
    /// Explosion/boss screen-shake roll offset in degrees (**UNVERIFIED** host feel).
    pub shake_roll_offset_deg: f32,
}

impl Default for CameraFeelSample {
    fn default() -> Self {
        Self {
            effective_fov_deg: DEFAULT_USER_BASE_FOV_DEG,
            sprint_fov_kick_deg: 0.0,
            ads_fov_blend: 0.0,
            landing_z_offset_uu: 0.0,
            landing_pitch_offset_deg: 0.0,
            flinch_pitch_offset_deg: 0.0,
            flinch_roll_offset_deg: 0.0,
            shake_pitch_offset_deg: 0.0,
            shake_yaw_offset_deg: 0.0,
            shake_roll_offset_deg: 0.0,
        }
    }
}

impl CameraFeelSample {
    /// True when every field is finite.
    pub fn is_finite(&self) -> bool {
        self.effective_fov_deg.is_finite()
            && self.sprint_fov_kick_deg.is_finite()
            && self.ads_fov_blend.is_finite()
            && self.landing_z_offset_uu.is_finite()
            && self.landing_pitch_offset_deg.is_finite()
            && self.flinch_pitch_offset_deg.is_finite()
            && self.flinch_roll_offset_deg.is_finite()
            && self.shake_pitch_offset_deg.is_finite()
            && self.shake_yaw_offset_deg.is_finite()
            && self.shake_roll_offset_deg.is_finite()
    }

    /// Combined additive pitch offset in degrees (`landing + flinch + explosion shake`).
    pub fn total_pitch_offset_deg(&self) -> f32 {
        sanitize_finite(
            self.landing_pitch_offset_deg
                + self.flinch_pitch_offset_deg
                + self.shake_pitch_offset_deg,
            0.0,
        )
    }

    /// Combined additive yaw offset in degrees (`shake_yaw_offset_deg`).
    pub fn total_yaw_offset_deg(&self) -> f32 {
        sanitize_finite(self.shake_yaw_offset_deg, 0.0)
    }

    /// Combined additive roll offset in degrees (`flinch_roll_offset_deg + shake_roll_offset_deg`).
    pub fn total_roll_offset_deg(&self) -> f32 {
        sanitize_finite(
            self.flinch_roll_offset_deg + self.shake_roll_offset_deg,
            0.0,
        )
    }

    /// Converts positional/angular feel offsets into a [`CameraImpulseSample`] (additive FOV set to
    /// [`Self::sprint_fov_kick_deg`]; callers rendering ADS zoom should use [`Self::effective_fov_deg`]
    /// directly).
    pub fn to_impulse_sample(&self) -> CameraImpulseSample {
        CameraImpulseSample {
            fov_offset_deg: sanitize_finite(self.sprint_fov_kick_deg, 0.0),
            pitch_offset_deg: self.total_pitch_offset_deg(),
            yaw_offset_deg: self.total_yaw_offset_deg(),
            roll_offset_deg: self.total_roll_offset_deg(),
            eye_height_offset_uu: sanitize_finite(self.landing_z_offset_uu, 0.0),
        }
    }

    /// Composes this feel sample with an existing [`CombatCameraFeel`] [`CameraImpulseSample`]
    /// (Phaselock FOV kick, melee punch, explosion trauma, and eye-height offset).
    pub fn combine_with_combat_impulse(
        &self,
        combat: &CameraImpulseSample,
    ) -> CameraImpulseSample {
        CameraImpulseSample {
            fov_offset_deg: sanitize_finite(
                self.sprint_fov_kick_deg + sanitize_finite(combat.fov_offset_deg, 0.0),
                0.0,
            ),
            pitch_offset_deg: sanitize_finite(
                self.total_pitch_offset_deg() + sanitize_finite(combat.pitch_offset_deg, 0.0),
                0.0,
            ),
            yaw_offset_deg: sanitize_finite(
                self.total_yaw_offset_deg() + sanitize_finite(combat.yaw_offset_deg, 0.0),
                0.0,
            ),
            roll_offset_deg: sanitize_finite(
                self.total_roll_offset_deg() + sanitize_finite(combat.roll_offset_deg, 0.0),
                0.0,
            ),
            eye_height_offset_uu: sanitize_finite(
                self.landing_z_offset_uu + sanitize_finite(combat.eye_height_offset_uu, 0.0),
                0.0,
            ),
        }
    }

    /// Applies landing pitch nod and damage hit-flinch pitch/roll kicks onto `base`, clamping final
    /// pitch to `[-PITCH_LIMIT, PITCH_LIMIT]` and roll to `[-ROLL_LIMIT, ROLL_LIMIT]`.
    pub fn apply_to_rotator(&self, base: Rotator) -> Rotator {
        self.to_impulse_sample().apply_to_rotator(base)
    }
}

/// Critically-damped first-person camera feel controller providing:
/// - **Landing camera dip**: spring-damped downward Z dip (`4..=14 uu`) + subtle pitch nod
///   (`1..=3 deg`), clamped above knees and recovering smoothly in `~0.28 s`.
/// - **Sprint FOV kick**: smooth `+5.0 deg` widening while `is_sprinting && !is_ads`, respecting
///   user base FOV `70..=110 deg` with zero snap.
/// - **Damage hit-flinch**: directional micro-roll/pitch kick (`<= 2.5 deg`), decaying over
///   `~0.18 s` with rapid-gunfire suppression so repeated hits never spin or nauseate.
/// - **Smooth ADS FOV transition**: exponentially damped interpolation between hipfire FOV and
///   weapon zoom FOV with zero `NaN`/`Inf` on any `dt`.
///
/// Status: **UNVERIFIED** host camera feel stand-in (AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraFeelState {
    base_fov_deg: f32,
    sprint_fov_kick_deg: f32,
    ads_fov_blend: f32,
    smoothed_ads_zoom_fov_deg: f32,
    max_safe_landing_dip_uu: f32,
    landing_z_spring: CriticallyDampedSpring,
    landing_pitch_spring: CriticallyDampedSpring,
    flinch_pitch_spring: CriticallyDampedSpring,
    flinch_roll_spring: CriticallyDampedSpring,
    flinch_suppression: f32,
    explosion_trauma: f32,
    explosion_trauma_time: f32,
}

impl Default for CameraFeelState {
    fn default() -> Self {
        Self::new(DEFAULT_USER_BASE_FOV_DEG)
    }
}

impl CameraFeelState {
    /// Creates an idle camera feel controller configured for `base_fov_deg` (clamped to `70..=110`).
    pub fn new(base_fov_deg: f32) -> Self {
        let safe_base = sanitize_user_base_fov_deg(base_fov_deg);
        Self {
            base_fov_deg: safe_base,
            sprint_fov_kick_deg: 0.0,
            ads_fov_blend: 0.0,
            smoothed_ads_zoom_fov_deg: 50.0_f32.min(safe_base),
            max_safe_landing_dip_uu: LANDING_DIP_MAX_UU,
            landing_z_spring: CriticallyDampedSpring::default(),
            landing_pitch_spring: CriticallyDampedSpring::default(),
            flinch_pitch_spring: CriticallyDampedSpring::default(),
            flinch_roll_spring: CriticallyDampedSpring::default(),
            flinch_suppression: 0.0,
            explosion_trauma: 0.0,
            explosion_trauma_time: 0.0,
        }
    }

    /// Configured user base horizontal FOV in degrees (`70.0..=110.0`).
    pub fn base_fov_deg(&self) -> f32 {
        self.base_fov_deg
    }

    /// Updates the configured user base horizontal FOV in degrees (`70.0..=110.0`; ignores non-finite).
    pub fn set_base_fov_deg(&mut self, base_fov_deg: f32) {
        if base_fov_deg.is_finite() {
            self.base_fov_deg = base_fov_deg.clamp(USER_BASE_FOV_MIN_DEG, USER_BASE_FOV_MAX_DEG);
        }
    }

    /// Updates the maximum safe downward landing dip magnitude (uu, clamped to `0.0..=14.0`) so the
    /// eye never clips below the pawn's knees (e.g. from [`crate::movement::safe_landing_dip_limit_for_mover`]).
    pub fn set_max_safe_landing_dip_uu(&mut self, max_safe_dip_uu: f32) {
        if max_safe_dip_uu.is_finite() {
            let cap = max_safe_dip_uu.clamp(0.0, LANDING_DIP_MAX_UU);
            self.max_safe_landing_dip_uu = cap;
            let floor = -f64::from(cap);
            if self.landing_z_spring.value < floor {
                self.landing_z_spring.value = floor;
                if self.landing_z_spring.velocity < 0.0 {
                    self.landing_z_spring.velocity = 0.0;
                }
            }
        }
    }

    /// Consumes `landing_impact_speed_uu_s` (from WA-9 `Mover` or
    /// [`crate::movement::landing_impact_speed_from_events`]) and triggers a critically-damped
    /// downward Z dip (`4..=14 uu`) plus subtle downward pitch nod (`1..=3 deg`), clamped to the
    /// configured knee-clearance limit and recovering smoothly in `~0.28 s` (**UNVERIFIED**).
    ///
    /// Returns the target downward dip magnitude in uu (`0.0` if below threshold or invalid).
    pub fn trigger_landing_dip(&mut self, landing_impact_speed_uu_s: f32) -> f32 {
        self.trigger_landing_dip_with_clearance(
            landing_impact_speed_uu_s,
            self.max_safe_landing_dip_uu,
        )
    }

    /// Like [`Self::trigger_landing_dip`], updating the knee-clearance dip cap simultaneously
    /// (**UNVERIFIED**).
    pub fn trigger_landing_dip_with_clearance(
        &mut self,
        landing_impact_speed_uu_s: f32,
        max_safe_dip_uu: f32,
    ) -> f32 {
        self.set_max_safe_landing_dip_uu(max_safe_dip_uu);
        if !landing_impact_speed_uu_s.is_finite()
            || landing_impact_speed_uu_s < LANDING_DIP_MIN_IMPACT_SPEED_UU_S
        {
            return 0.0;
        }
        let span = LANDING_DIP_MAX_IMPACT_SPEED_UU_S - LANDING_DIP_MIN_IMPACT_SPEED_UU_S;
        let t = ((landing_impact_speed_uu_s - LANDING_DIP_MIN_IMPACT_SPEED_UU_S) / span)
            .clamp(0.0, 1.0);
        let raw_dip = LANDING_DIP_MIN_UU + (LANDING_DIP_MAX_UU - LANDING_DIP_MIN_UU) * t;
        let target_dip = raw_dip.min(self.max_safe_landing_dip_uu);
        if target_dip <= 0.0 {
            return 0.0;
        }
        let pitch_scale = if raw_dip > 1e-5 {
            (target_dip / raw_dip).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let target_nod =
            (LANDING_PITCH_NOD_MIN_DEG + (LANDING_PITCH_NOD_MAX_DEG - LANDING_PITCH_NOD_MIN_DEG) * t)
                * pitch_scale;

        let omega = CRITICALLY_DAMPED_T95_PRODUCT / f64::from(LANDING_DIP_RECOVERY_SEC);
        let max_dip_f64 = f64::from(self.max_safe_landing_dip_uu);
        let z_headroom = (max_dip_f64 + self.landing_z_spring.value).clamp(0.0, max_dip_f64);
        let z_impulse = -f64::from(target_dip) * omega * std::f64::consts::E;
        let z_min_vel = -z_headroom * omega * std::f64::consts::E;
        self.landing_z_spring.velocity =
            (self.landing_z_spring.velocity + z_impulse).max(z_min_vel);

        let max_nod_f64 = f64::from(LANDING_PITCH_NOD_MAX_DEG);
        let pitch_headroom =
            (max_nod_f64 + self.landing_pitch_spring.value).clamp(0.0, max_nod_f64);
        let pitch_impulse = -f64::from(target_nod) * omega * std::f64::consts::E;
        let pitch_min_vel = -pitch_headroom * omega * std::f64::consts::E;
        self.landing_pitch_spring.velocity =
            (self.landing_pitch_spring.velocity + pitch_impulse).max(pitch_min_vel);

        target_dip
    }

    /// Consumes a [`crate::movement::MovementCameraTelemetry`] snapshot, updating knee-clearance
    /// dip bounds and triggering a landing dip when `telemetry.landing_impact_speed_uu_s > 0.0`.
    pub fn consume_movement_telemetry(
        &mut self,
        telemetry: &crate::movement::MovementCameraTelemetry,
    ) -> f32 {
        self.trigger_landing_dip_with_clearance(
            telemetry.landing_impact_speed_uu_s,
            telemetry.safe_max_landing_dip_uu,
        )
    }

    /// Triggers a short directional micro-roll/pitch damage hit-flinch (`<= 2.5 deg`, decaying
    /// over `~0.18 s`), damped by rapid-gunfire suppression so automatic fire never spins or
    /// nauseates the player (**UNVERIFIED**).
    ///
    /// - `right_component`: `> 0` hit originated from the player's right (tilts camera roll
    ///   counter-clockwise / negative); `< 0` hit originated from the left (positive roll).
    /// - `forward_component`: `> 0` hit originated from ahead (pitches slightly upward); `< 0` hit
    ///   originated from behind (pitches slightly downward).
    /// - `intensity`: normalized severity in `0.0..=1.0`.
    pub fn trigger_damage_flinch(
        &mut self,
        right_component: f32,
        forward_component: f32,
        intensity: f32,
    ) {
        if !intensity.is_finite() || intensity <= 0.0 {
            return;
        }
        let r = f64::from(sanitize_finite(right_component, 0.0));
        let f = f64::from(sanitize_finite(forward_component, 0.0));
        let norm_sq = r * r + f * f;
        let (pitch_dir, roll_dir) = if norm_sq.is_finite() && norm_sq > 1e-10 {
            let inv = 1.0 / sqrt_f64(norm_sq);
            (f * inv, -r * inv)
        } else {
            // Non-directional damage (DOT/splash): subtle upward nudge, zero roll to prevent spin.
            (0.5, 0.0)
        };

        let attenuation = 1.0
            - f64::from(DAMAGE_FLINCH_MAX_ATTENUATION)
                * f64::from(self.flinch_suppression.clamp(0.0, 1.0));
        let peak_deg = f64::from(intensity.clamp(0.0, 1.0))
            * f64::from(DAMAGE_FLINCH_MAX_DEG)
            * attenuation;
        self.flinch_suppression =
            (self.flinch_suppression + DAMAGE_FLINCH_SUPPRESSION_PER_HIT).clamp(0.0, 1.0);

        let omega = CRITICALLY_DAMPED_T95_PRODUCT / f64::from(DAMAGE_FLINCH_RECOVERY_SEC);
        let max_vel = f64::from(DAMAGE_FLINCH_MAX_DEG) * omega * std::f64::consts::E;
        let vp = self.flinch_pitch_spring.velocity + pitch_dir * peak_deg * omega * std::f64::consts::E;
        let vr = self.flinch_roll_spring.velocity + roll_dir * peak_deg * omega * std::f64::consts::E;
        let v_sq = vp * vp + vr * vr;
        if v_sq.is_finite() && v_sq > max_vel * max_vel {
            let scale = max_vel / sqrt_f64(v_sq);
            self.flinch_pitch_spring.velocity = vp * scale;
            self.flinch_roll_spring.velocity = vr * scale;
        } else if v_sq.is_finite() {
            self.flinch_pitch_spring.velocity = vp;
            self.flinch_roll_spring.velocity = vr;
        }
    }

    /// World-space convenience wrapper for [`Self::trigger_damage_flinch`] projecting
    /// `damage_origin - camera_pos` into the player's local `(right, forward)` plane given
    /// `camera_yaw_rad` (UE3 Z-up: yaw `0` faces `+X`, `+pi/2` faces `+Y`; **UNVERIFIED**).
    pub fn trigger_damage_flinch_world(
        &mut self,
        camera_pos: Vec3,
        camera_yaw_rad: f32,
        damage_origin: Vec3,
        intensity: f32,
    ) {
        if !camera_pos.iter().all(|v| v.is_finite())
            || !damage_origin.iter().all(|v| v.is_finite())
            || !camera_yaw_rad.is_finite()
        {
            return;
        }
        let dx = f64::from(damage_origin[0]) - f64::from(camera_pos[0]);
        let dy = f64::from(damage_origin[1]) - f64::from(camera_pos[1]);
        let cy = cos_f64(f64::from(camera_yaw_rad));
        let sy = sin_f64(f64::from(camera_yaw_rad));
        // Forward = (cos yaw, sin yaw); Right (UE3 left-handed XY) = (-sin yaw, cos yaw).
        let forward = (dx * cy + dy * sy) as f32;
        let right = (-dx * sy + dy * cy) as f32;
        self.trigger_damage_flinch(right, forward, intensity);
    }

    /// Adds distance-based explosion/boss screen-shake trauma with quadratic falloff
    /// `(1 - distance_uu / radius_uu)^2` (tailored for Boom's Big Bertha cannonballs,
    /// Bewm's Bonus Package MIRVs, and Captain Flynt's fiery leap/charge; **UNVERIFIED** host feel;
    /// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
    ///
    /// Rejects non-finite, negative `distance_uu`, non-positive `radius_uu`, non-positive `intensity`,
    /// or `distance_uu >= radius_uu` cleanly with `0.0`. Returns the finite trauma increment added.
    pub fn add_explosion_shake(&mut self, distance_uu: f32, radius_uu: f32, intensity: f32) -> f32 {
        let added = compute_explosion_shake_trauma(distance_uu, radius_uu, intensity);
        if added > 0.0 {
            self.explosion_trauma = (self.explosion_trauma + added).clamp(0.0, 1.0);
        }
        added
    }

    /// Current explosion/boss screen-shake trauma level in `0.0..=1.0`.
    pub fn explosion_trauma(&self) -> f32 {
        self.explosion_trauma
    }

    /// True while any landing dip, damage flinch, explosion shake, sprint FOV kick, or ADS blend is non-zero.
    pub fn is_active(&self) -> bool {
        self.landing_z_spring.is_active()
            || self.landing_pitch_spring.is_active()
            || self.flinch_pitch_spring.is_active()
            || self.flinch_roll_spring.is_active()
            || self.explosion_trauma > 0.0
            || self.sprint_fov_kick_deg.abs() > 1e-4
            || self.ads_fov_blend > 1e-4
    }

    /// Resets all transient camera feel springs, flinch, explosion shake, sprint FOV kick, and ADS
    /// blend while preserving the user's configured [`Self::base_fov_deg`].
    pub fn reset(&mut self) {
        self.sprint_fov_kick_deg = 0.0;
        self.ads_fov_blend = 0.0;
        self.landing_z_spring.reset();
        self.landing_pitch_spring.reset();
        self.flinch_pitch_spring.reset();
        self.flinch_roll_spring.reset();
        self.flinch_suppression = 0.0;
        self.explosion_trauma = 0.0;
        self.explosion_trauma_time = 0.0;
    }

    /// Evaluates the current finite [`CameraFeelSample`] without advancing timers (**UNVERIFIED**).
    pub fn sample(&self) -> CameraFeelSample {
        let base = sanitize_user_base_fov_deg(self.base_fov_deg);
        let sprint_kick = sanitize_finite(self.sprint_fov_kick_deg, 0.0)
            .clamp(0.0, SPRINT_FOV_KICK_DEG);
        let ads_blend = sanitize_finite(self.ads_fov_blend, 0.0).clamp(0.0, 1.0);
        let zoom_fov = sanitize_ads_render_fov_deg(self.smoothed_ads_zoom_fov_deg, base)
            .min(base);
        let hipfire_fov = (base + sprint_kick).clamp(USER_BASE_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG);
        let effective_fov_deg =
            (hipfire_fov + (zoom_fov - hipfire_fov) * ads_blend)
                .clamp(ADS_FOV_MIN_DEG, CAMERA_FOV_MAX_DEG);

        let landing_z_offset_uu = sanitize_finite(self.landing_z_spring.value as f32, 0.0)
            .clamp(-self.max_safe_landing_dip_uu, 0.0);
        let landing_pitch_offset_deg =
            sanitize_finite(self.landing_pitch_spring.value as f32, 0.0)
                .clamp(-LANDING_PITCH_NOD_MAX_DEG, 0.0);
        let flinch_pitch_offset_deg = sanitize_finite(self.flinch_pitch_spring.value as f32, 0.0)
            .clamp(-DAMAGE_FLINCH_MAX_DEG, DAMAGE_FLINCH_MAX_DEG);
        let flinch_roll_offset_deg = sanitize_finite(self.flinch_roll_spring.value as f32, 0.0)
            .clamp(-DAMAGE_FLINCH_MAX_DEG, DAMAGE_FLINCH_MAX_DEG);
        let (shake_pitch_offset_deg, shake_yaw_offset_deg, shake_roll_offset_deg) =
            sample_trauma_shake_deg(self.explosion_trauma, self.explosion_trauma_time, 1.0);

        CameraFeelSample {
            effective_fov_deg,
            sprint_fov_kick_deg: sprint_kick,
            ads_fov_blend: ads_blend,
            landing_z_offset_uu,
            landing_pitch_offset_deg,
            flinch_pitch_offset_deg,
            flinch_roll_offset_deg,
            shake_pitch_offset_deg,
            shake_yaw_offset_deg,
            shake_roll_offset_deg,
        }
    }

    /// Advances critically-damped landing dip, damage hit-flinch, sprint FOV kick, and ADS FOV
    /// interpolation by `dt_sec`, returning a guaranteed-finite [`CameraFeelSample`].
    /// Non-finite or non-positive `dt_sec` leaves spring/filter timers unchanged (**UNVERIFIED**).
    pub fn tick(&mut self, input: &CameraFeelInput, dt_sec: f32) -> CameraFeelSample {
        if input.base_fov_deg.is_finite() {
            self.base_fov_deg =
                input.base_fov_deg.clamp(USER_BASE_FOV_MIN_DEG, USER_BASE_FOV_MAX_DEG);
        }
        let safe_zoom_target =
            sanitize_ads_render_fov_deg(input.ads_zoom_fov_deg, self.base_fov_deg)
                .min(self.base_fov_deg);

        if dt_sec.is_finite() && dt_sec > 0.0 {
            let dt = f64::from(dt_sec).min(10.0);

            // 1. Sprint FOV kick (+5.0 deg while sprinting and NOT aiming down sights).
            let target_sprint_kick = if input.is_sprinting && !input.is_ads {
                f64::from(SPRINT_FOV_KICK_DEG)
            } else {
                0.0
            };
            let sprint_prod = (f64::from(SPRINT_FOV_SMOOTH_RATE) * dt).min(40.0);
            let sprint_alpha = (1.0 - exp_f64(-sprint_prod)).clamp(0.0, 1.0);
            let next_kick = f64::from(self.sprint_fov_kick_deg)
                + (target_sprint_kick - f64::from(self.sprint_fov_kick_deg)) * sprint_alpha;
            self.sprint_fov_kick_deg = if !next_kick.is_finite()
                || (next_kick - target_sprint_kick).abs() < 1e-4
            {
                target_sprint_kick as f32
            } else {
                (next_kick as f32).clamp(0.0, SPRINT_FOV_KICK_DEG)
            };

            // 2. Smooth exponentially damped ADS FOV transition.
            if self.ads_fov_blend <= 1e-4 && !input.is_ads {
                self.smoothed_ads_zoom_fov_deg = safe_zoom_target;
            } else {
                self.smoothed_ads_zoom_fov_deg = damp_ads_fov_deg(
                    self.smoothed_ads_zoom_fov_deg,
                    safe_zoom_target,
                    ADS_FOV_SMOOTH_RATE,
                    dt as f32,
                )
                .min(self.base_fov_deg);
            }
            let target_ads = if input.is_ads { 1.0 } else { 0.0 };
            let ads_prod = (f64::from(ADS_FOV_SMOOTH_RATE) * dt).min(40.0);
            let ads_alpha = (1.0 - exp_f64(-ads_prod)).clamp(0.0, 1.0);
            let next_ads = f64::from(self.ads_fov_blend)
                + (target_ads - f64::from(self.ads_fov_blend)) * ads_alpha;
            self.ads_fov_blend =
                if !next_ads.is_finite() || (next_ads - target_ads).abs() < 1e-4 {
                    target_ads as f32
                } else {
                    (next_ads as f32).clamp(0.0, 1.0)
                };

            // 3. Critically-damped landing Z dip & pitch nod (~0.28 s recovery, clamped above knees).
            let omega_land = CRITICALLY_DAMPED_T95_PRODUCT / f64::from(LANDING_DIP_RECOVERY_SEC);
            self.landing_z_spring.step(omega_land, dt);
            let z_floor = -f64::from(self.max_safe_landing_dip_uu);
            if self.landing_z_spring.value < z_floor {
                self.landing_z_spring.value = z_floor;
                if self.landing_z_spring.velocity < 0.0 {
                    self.landing_z_spring.velocity = 0.0;
                }
            } else if self.landing_z_spring.value > 0.0 {
                self.landing_z_spring.value = 0.0;
                if self.landing_z_spring.velocity > 0.0 {
                    self.landing_z_spring.velocity = 0.0;
                }
            }
            self.landing_pitch_spring.step(omega_land, dt);
            let pitch_floor = -f64::from(LANDING_PITCH_NOD_MAX_DEG);
            if self.landing_pitch_spring.value < pitch_floor {
                self.landing_pitch_spring.value = pitch_floor;
                if self.landing_pitch_spring.velocity < 0.0 {
                    self.landing_pitch_spring.velocity = 0.0;
                }
            } else if self.landing_pitch_spring.value > 0.0 {
                self.landing_pitch_spring.value = 0.0;
                if self.landing_pitch_spring.velocity > 0.0 {
                    self.landing_pitch_spring.velocity = 0.0;
                }
            }

            // 4. Critically-damped damage hit-flinch (~0.18 s recovery, strict <= 2.5 deg vector bound).
            let omega_flinch =
                CRITICALLY_DAMPED_T95_PRODUCT / f64::from(DAMAGE_FLINCH_RECOVERY_SEC);
            self.flinch_pitch_spring.step(omega_flinch, dt);
            self.flinch_roll_spring.step(omega_flinch, dt);
            let fp = self.flinch_pitch_spring.value;
            let fr = self.flinch_roll_spring.value;
            let mag_sq = fp * fp + fr * fr;
            let max_flinch = f64::from(DAMAGE_FLINCH_MAX_DEG);
            if mag_sq.is_finite() && mag_sq > max_flinch * max_flinch {
                let scale = max_flinch / sqrt_f64(mag_sq);
                self.flinch_pitch_spring.value = fp * scale;
                self.flinch_roll_spring.value = fr * scale;
            }
            let supp_prod = (f64::from(DAMAGE_FLINCH_SUPPRESSION_DECAY_RATE) * dt).min(40.0);
            let supp_keep = exp_f64(-supp_prod);
            self.flinch_suppression = (f64::from(self.flinch_suppression) * supp_keep) as f32;
            if !self.flinch_suppression.is_finite() || self.flinch_suppression < 1e-4 {
                self.flinch_suppression = 0.0;
            }

            // 5. Explosion/boss screen-shake trauma decay.
            if self.explosion_trauma.is_finite() && self.explosion_trauma > 0.0 {
                if !self.explosion_trauma_time.is_finite() {
                    self.explosion_trauma_time = 0.0;
                }
                let dt_shake = (dt as f32).min(MAX_IMPULSE_DT_SEC);
                self.explosion_trauma_time = (self.explosion_trauma_time + dt_shake) % 1024.0;
                self.explosion_trauma =
                    (self.explosion_trauma - CAMERA_TRAUMA_DECAY_PER_SEC * dt_shake).max(0.0);
                if self.explosion_trauma == 0.0 {
                    self.explosion_trauma_time = 0.0;
                }
            } else if !self.explosion_trauma.is_finite() {
                self.explosion_trauma = 0.0;
                self.explosion_trauma_time = 0.0;
            }
        }
        self.sample()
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

    #[test]
    fn landing_dip_scales_with_impact_clamps_safely_and_recovers_in_0_28s() {
        let dt = 1.0_f32 / 60.0;
        let idle = CameraFeelInput::default();

        // Below threshold (< 120 uu/s) and non-finite inputs trigger zero dip.
        let mut quiet = CameraFeelState::new(90.0);
        assert_eq!(quiet.trigger_landing_dip(0.0), 0.0);
        assert_eq!(quiet.trigger_landing_dip(119.0), 0.0);
        assert_eq!(quiet.trigger_landing_dip(f32::NAN), 0.0);
        assert_eq!(quiet.trigger_landing_dip(-500.0), 0.0);
        assert!(!quiet.is_active());

        // Gentle vs heavy landing scale proportionally in ~4..14 uu and ~1..3 deg pitch nod.
        let run_landing = |impact_speed: f32, max_safe_dip: f32| -> (f32, f32, f32, f32) {
            let mut feel = CameraFeelState::new(90.0);
            let target = feel.trigger_landing_dip_with_clearance(impact_speed, max_safe_dip);
            assert!(target > 0.0);
            let mut max_z_dip = 0.0_f32;
            let mut max_pitch_nod = 0.0_f32;
            let mut at_0_28s = 0.0_f32;
            for step in 1..=36 {
                let s = feel.tick(&idle, dt);
                assert!(s.is_finite());
                assert!(
                    s.landing_z_offset_uu <= 0.0 && s.landing_z_offset_uu >= -max_safe_dip - 1e-4,
                    "dip out of knee-safe bounds: {:?}",
                    s.landing_z_offset_uu
                );
                assert!(
                    s.landing_pitch_offset_deg <= 0.0
                        && s.landing_pitch_offset_deg >= -LANDING_PITCH_NOD_MAX_DEG - 1e-4,
                    "pitch nod out of bounds: {:?}",
                    s.landing_pitch_offset_deg
                );
                max_z_dip = max_z_dip.max(-s.landing_z_offset_uu);
                max_pitch_nod = max_pitch_nod.max(-s.landing_pitch_offset_deg);
                if step == 17 {
                    // 17 / 60 ~= 0.283 s.
                    at_0_28s = -s.landing_z_offset_uu;
                }
            }
            let settled = feel.tick(&idle, 0.5);
            assert_eq!(settled.landing_z_offset_uu, 0.0);
            assert_eq!(settled.landing_pitch_offset_deg, 0.0);
            (target, max_z_dip, max_pitch_nod, at_0_28s)
        };

        let (_, light_dip, light_nod, light_028) = run_landing(150.0, LANDING_DIP_MAX_UU);
        let (_, jump_dip, jump_nod, _) = run_landing(630.0, LANDING_DIP_MAX_UU);
        let (_, heavy_dip, heavy_nod, heavy_028) = run_landing(1500.0, LANDING_DIP_MAX_UU);

        assert!(light_dip >= 3.8 && light_dip <= 5.0, "light_dip={light_dip:?}");
        assert!(jump_dip > light_dip + 2.0 && jump_dip < heavy_dip - 2.0, "jump_dip={jump_dip:?}");
        assert!(heavy_dip >= 13.5 && heavy_dip <= 14.01, "heavy_dip={heavy_dip:?}");
        assert!(light_nod >= 0.9 && light_nod <= 1.3, "light_nod={light_nod:?}");
        assert!(jump_nod > light_nod && jump_nod < heavy_nod, "jump_nod={jump_nod:?}");
        assert!(heavy_nod >= 2.8 && heavy_nod <= 3.01, "heavy_nod={heavy_nod:?}");
        // Critically damped: >90% recovered by 0.28 s.
        assert!(heavy_028 < heavy_dip * 0.10, "heavy_028={heavy_028:?} heavy_dip={heavy_dip:?}");
        assert!(light_028 < light_dip * 0.10, "light_028={light_028:?} light_dip={light_dip:?}");

        // Tight knee-clearance cap (e.g. eye only 5 uu above knees) clamps dip safely to <= 5 uu.
        let (clamped_target, clamped_dip, _, _) = run_landing(2000.0, 5.0);
        assert!((clamped_target - 5.0).abs() < 1e-4);
        assert!(clamped_dip <= 5.01, "clamped_dip={clamped_dip:?}");

        // Repeated rapid landings stay clamped within knee clearance.
        let mut hop = CameraFeelState::new(90.0);
        for _ in 0..8 {
            hop.trigger_landing_dip_with_clearance(1800.0, 6.0);
            let s = hop.tick(&idle, dt);
            assert!(s.landing_z_offset_uu >= -6.01 && s.landing_z_offset_uu <= 0.0);
        }
    }

    #[test]
    fn sprint_fov_widens_smoothly_by_5_deg_respects_user_base_and_yields_to_ads() {
        let dt = 1.0_f32 / 60.0;

        // Works across the full user-configured base FOV range 70..=110 deg.
        for base in [70.0_f32, 90.0, 110.0] {
            let mut feel = CameraFeelState::new(base);
            let sprint_in = CameraFeelInput {
                base_fov_deg: base,
                is_sprinting: true,
                is_ads: false,
                ads_zoom_fov_deg: 45.0,
            };

            // First frame advances smoothly with zero snap to +5.0.
            let s1 = feel.tick(&sprint_in, dt);
            assert!(
                s1.sprint_fov_kick_deg > 0.2 && s1.sprint_fov_kick_deg < SPRINT_FOV_KICK_DEG * 0.5,
                "must ease smoothly without snapping: {:?}",
                s1.sprint_fov_kick_deg
            );
            assert!((s1.effective_fov_deg - (base + s1.sprint_fov_kick_deg)).abs() < 1e-4);

            // Converges cleanly to base + 5.0 deg.
            let mut prev = s1.effective_fov_deg;
            for _ in 0..90 {
                let s = feel.tick(&sprint_in, dt);
                assert!(s.effective_fov_deg >= prev - 1e-5);
                prev = s.effective_fov_deg;
            }
            assert!(
                (prev - (base + SPRINT_FOV_KICK_DEG)).abs() < 1e-3,
                "expected base+5 for base={base:?}, got {prev:?}"
            );

            // Entering ADS while sprinting overrides sprint FOV kick and zooms smoothly to 45 deg.
            let ads_sprint_in = CameraFeelInput {
                base_fov_deg: base,
                is_sprinting: true,
                is_ads: true,
                ads_zoom_fov_deg: 45.0,
            };
            let first_ads = feel.tick(&ads_sprint_in, dt);
            assert!(
                first_ads.effective_fov_deg < prev && first_ads.effective_fov_deg > 45.0,
                "ADS transition must be smooth with zero snap: {:?}",
                first_ads.effective_fov_deg
            );
            assert!(first_ads.sprint_fov_kick_deg < SPRINT_FOV_KICK_DEG);

            for _ in 0..90 {
                feel.tick(&ads_sprint_in, dt);
            }
            let full_ads = feel.sample();
            assert!((full_ads.effective_fov_deg - 45.0).abs() < 1e-3, "full_ads={full_ads:?}");
            assert!(full_ads.sprint_fov_kick_deg < 1e-3);

            // Releasing ADS and sprint returns cleanly to configured base FOV.
            let hip_in = CameraFeelInput {
                base_fov_deg: base,
                is_sprinting: false,
                is_ads: false,
                ads_zoom_fov_deg: 45.0,
            };
            for _ in 0..90 {
                feel.tick(&hip_in, dt);
            }
            let back_hip = feel.sample();
            assert!(
                (back_hip.effective_fov_deg - base).abs() < 1e-3,
                "expected return to base={base:?}, got {:?}",
                back_hip.effective_fov_deg
            );
        }
    }

    #[test]
    fn damage_flinch_is_directional_bounded_and_anti_nausea_under_rapid_gunfire() {
        let dt = 1.0_f32 / 60.0;
        let idle = CameraFeelInput::default();

        // Hit from right produces negative roll; mirror hit from left produces positive roll.
        let mut right_hit = CameraFeelState::new(90.0);
        right_hit.trigger_damage_flinch(1.0, 0.0, 1.0);
        let mut left_hit = CameraFeelState::new(90.0);
        left_hit.trigger_damage_flinch(-1.0, 0.0, 1.0);

        let sr = right_hit.tick(&idle, 0.032);
        let sl = left_hit.tick(&idle, 0.032);
        assert!(sr.flinch_roll_offset_deg < -1.5 && sr.flinch_roll_offset_deg >= -DAMAGE_FLINCH_MAX_DEG - 1e-4);
        assert!(sl.flinch_roll_offset_deg > 1.5 && sl.flinch_roll_offset_deg <= DAMAGE_FLINCH_MAX_DEG + 1e-4);
        assert!((sr.flinch_roll_offset_deg + sl.flinch_roll_offset_deg).abs() < 1e-4);

        // Decays over ~0.18 s (>90% recovered).
        let after_018 = right_hit.tick(&idle, 0.148);
        assert!(
            after_018.flinch_roll_offset_deg.abs() < DAMAGE_FLINCH_MAX_DEG * 0.12,
            "flinch should mostly decay in 0.18 s: {:?}",
            after_018.flinch_roll_offset_deg
        );
        let settled = right_hit.tick(&idle, 0.35);
        assert_eq!(settled.flinch_roll_offset_deg, 0.0);
        assert_eq!(settled.flinch_pitch_offset_deg, 0.0);

        // Sustained rapid automatic gunfire (30 hits in 0.5 s) stays strictly <= 2.5 deg and damped.
        let mut rapid = CameraFeelState::new(90.0);
        for i in 0..30 {
            let side = if i % 2 == 0 { 1.0 } else { -1.0 };
            rapid.trigger_damage_flinch(side, 0.4, 1.0);
            let s = rapid.tick(&idle, dt);
            assert!(s.is_finite());
            let mag = sqrt_f64(
                f64::from(s.flinch_pitch_offset_deg) * f64::from(s.flinch_pitch_offset_deg)
                    + f64::from(s.flinch_roll_offset_deg) * f64::from(s.flinch_roll_offset_deg),
            ) as f32;
            assert!(
                mag <= DAMAGE_FLINCH_MAX_DEG + 1e-3,
                "rapid gunfire exceeded max flinch bound: mag={mag:?}"
            );
        }

        // World-space direction helper: attacker directly to player's right (+Y when yaw = 0).
        let mut world_hit = CameraFeelState::new(90.0);
        world_hit.trigger_damage_flinch_world([0.0, 0.0, 0.0], 0.0, [0.0, 200.0, 0.0], 0.8);
        let sw = world_hit.tick(&idle, 0.032);
        assert!(sw.flinch_roll_offset_deg < -1.0);
        assert!(sw.flinch_pitch_offset_deg.abs() < 1e-3);
    }

    #[test]
    fn smooth_ads_fov_and_feel_state_never_produce_nan_on_extreme_dt() {
        for bad_dt in [
            0.0_f32,
            -0.016,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            1e-9,
            100.0,
            f32::MAX,
        ] {
            let out = damp_ads_fov_deg(90.0, 32.0, ADS_FOV_SMOOTH_RATE, bad_dt);
            assert!(
                out.is_finite() && out >= ADS_FOV_MIN_DEG && out <= CAMERA_FOV_MAX_DEG,
                "bad_dt={bad_dt:?} out={out:?}"
            );
        }
        assert!(damp_ads_fov_deg(f32::NAN, f32::INFINITY, f32::NAN, 0.016).is_finite());

        // Extreme dt values never poison CameraFeelState even with active springs.
        let mut feel = CameraFeelState::new(95.0);
        feel.trigger_landing_dip(900.0);
        feel.trigger_damage_flinch(0.7, 0.7, 1.0);
        let toxic_input = CameraFeelInput {
            base_fov_deg: f32::NAN,
            is_sprinting: true,
            is_ads: true,
            ads_zoom_fov_deg: f32::INFINITY,
        };
        for dt in [f32::NAN, f32::NEG_INFINITY, f32::INFINITY, -1.0, 0.0, f32::MAX] {
            let s = feel.tick(&toxic_input, dt);
            assert!(s.is_finite(), "non-finite sample for dt={dt:?}: {s:?}");
        }

        // Compose with CombatCameraFeel cleanly.
        let mut combat = CombatCameraFeel::new();
        combat.trigger_phaselock_pulse();
        let combined = feel.sample().combine_with_combat_impulse(&combat.sample());
        assert!(combined.is_finite());
        let rot = feel.sample().apply_to_rotator(Rotator::new(15900, 0, 0));
        assert!(rot.pitch <= PITCH_LIMIT as i32 && rot.pitch >= -(PITCH_LIMIT as i32));
    }
}

// =================================================================================================
// Wave 15B #3: Camera Trauma/Shake State & Frame-Rate-Independent FOV Blend Controller
// AI-assisted (Antigravity / Gemini Helium).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All trauma decay rates, max angular amplitudes, boss slam weights, damage flinch angles,
// sprint/boost FOV offsets, and ADS zoom smoothing rates are host feel stand-ins.
// =================================================================================================

/// Exponential trauma decay rate (1/s) for [`CameraTraumaState`] (**UNVERIFIED** host feel).
pub const TRAUMA_EXP_DECAY_RATE: f32 = 3.2;
/// Maximum pitch shake amplitude in degrees for [`CameraTraumaState`] at trauma `1.0` (**UNVERIFIED**).
pub const TRAUMA_MAX_PITCH_DEG: f32 = 3.0;
/// Maximum yaw shake amplitude in degrees for [`CameraTraumaState`] at trauma `1.0` (**UNVERIFIED**).
pub const TRAUMA_MAX_YAW_DEG: f32 = 2.4;
/// Maximum roll shake amplitude in degrees for [`CameraTraumaState`] at trauma `1.0` (**UNVERIFIED**).
pub const TRAUMA_MAX_ROLL_DEG: f32 = 3.6;
/// Maximum directional damage-flinch angular kick in degrees for [`CameraTraumaState`] (**UNVERIFIED**).
pub const TRAUMA_FLINCH_MAX_DEG: f32 = 2.8;
/// Exponential decay rate (1/s) for directional damage-flinch kick in [`CameraTraumaState`] (**UNVERIFIED**).
pub const TRAUMA_FLINCH_DECAY_RATE: f32 = 14.0;
/// Minimum clamped effective FOV in degrees for [`FovBlendController`] (**UNVERIFIED** host safety bound).
pub const FOV_BLEND_MIN_DEG: f32 = 12.0;
/// Maximum clamped effective FOV in degrees for [`FovBlendController`] (**UNVERIFIED** host safety bound).
pub const FOV_BLEND_MAX_DEG: f32 = 130.0;
/// Minimum supported ADS scope zoom factor (`1.0x` = hipfire; **UNVERIFIED** host range).
pub const FOV_ADS_ZOOM_MIN: f32 = 1.0;
/// Maximum supported ADS scope zoom factor (`8.0x` = sniper scope; **UNVERIFIED** host range).
pub const FOV_ADS_ZOOM_MAX: f32 = 8.0;
/// Maximum vehicle boost additive FOV kick in degrees (`0..=12 deg`; **UNVERIFIED** host feel).
pub const FOV_VEHICLE_BOOST_MAX_DEG: f32 = 12.0;
/// Default exponential smoothing rate (1/s) for [`FovBlendController`] widen transitions (**UNVERIFIED**).
pub const FOV_BLEND_WIDEN_RATE: f32 = 10.0;
/// Default exponential smoothing rate (1/s) for [`FovBlendController`] zoom-in transitions (**UNVERIFIED**).
pub const FOV_BLEND_ZOOM_RATE: f32 = 16.0;

/// Instantaneous angular offsets sampled from [`CameraTraumaState`] (**UNVERIFIED** host feel).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CameraTraumaSample {
    /// Additive pitch offset in degrees (shake + damage flinch, scaled by `shake_scale`).
    pub pitch_offset_deg: f32,
    /// Additive yaw offset in degrees (shake, scaled by `shake_scale`).
    pub yaw_offset_deg: f32,
    /// Additive roll offset in degrees (shake + damage flinch, scaled by `shake_scale`).
    pub roll_offset_deg: f32,
    /// Remaining normalized trauma level in `0.0..=1.0`.
    pub trauma: f32,
    /// Quadratic shake intensity (`trauma * trauma`) in `0.0..=1.0`.
    pub intensity: f32,
}

impl CameraTraumaSample {
    /// True when every field is finite.
    pub fn is_finite(&self) -> bool {
        self.pitch_offset_deg.is_finite()
            && self.yaw_offset_deg.is_finite()
            && self.roll_offset_deg.is_finite()
            && self.trauma.is_finite()
            && self.intensity.is_finite()
    }

    /// Applies pitch, yaw, and roll offsets onto `base`, clamping pitch to `[-PITCH_LIMIT, PITCH_LIMIT]`
    /// and roll to `[-ROLL_LIMIT, ROLL_LIMIT]` (**UNVERIFIED**).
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

/// Bounded, deterministic camera trauma, explosion/boss-slam shake, and directional damage-flinch
/// controller with accessibility `shake_scale` (`0.0..=1.0`), quadratic intensity (`trauma^2`),
/// continuous deterministic noise/sinusoid offsets, and exponential decay with NaN/Inf/zero-dt
/// guards (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CameraTraumaState {
    trauma: f32,
    trauma_time: f32,
    shake_scale: f32,
    max_pitch_deg: f32,
    max_yaw_deg: f32,
    max_roll_deg: f32,
    decay_rate: f32,
    flinch_pitch_deg: f32,
    flinch_roll_deg: f32,
    yaw_bias_sign: f32,
}

impl Default for CameraTraumaState {
    fn default() -> Self {
        Self::new()
    }
}

impl CameraTraumaState {
    /// Creates an idle trauma controller with full shake scale (`1.0`).
    pub fn new() -> Self {
        Self {
            trauma: 0.0,
            trauma_time: 0.0,
            shake_scale: 1.0,
            max_pitch_deg: TRAUMA_MAX_PITCH_DEG,
            max_yaw_deg: TRAUMA_MAX_YAW_DEG,
            max_roll_deg: TRAUMA_MAX_ROLL_DEG,
            decay_rate: TRAUMA_EXP_DECAY_RATE,
            flinch_pitch_deg: 0.0,
            flinch_roll_deg: 0.0,
            yaw_bias_sign: 1.0,
        }
    }

    /// Creates a trauma controller with an initial accessibility `shake_scale` clamped to `0.0..=1.0`.
    pub fn with_shake_scale(shake_scale: f32) -> Self {
        let mut s = Self::new();
        s.set_shake_scale(shake_scale);
        s
    }

    /// Accessibility shake multiplier in `0.0..=1.0` (`0.0` disables all camera shake and flinch).
    pub fn shake_scale(&self) -> f32 {
        self.shake_scale
    }

    /// Sets the accessibility shake multiplier, clamped to `0.0..=1.0`. Non-finite values are ignored.
    pub fn set_shake_scale(&mut self, scale: f32) {
        if scale.is_finite() {
            self.shake_scale = scale.clamp(0.0, 1.0);
        }
    }

    /// Overrides maximum angular shake amplitudes in degrees (clamped to `0.0..=15.0`).
    /// Non-finite inputs are ignored.
    pub fn set_max_angles_deg(&mut self, max_pitch: f32, max_yaw: f32, max_roll: f32) {
        if max_pitch.is_finite() {
            self.max_pitch_deg = max_pitch.clamp(0.0, 15.0);
        }
        if max_yaw.is_finite() {
            self.max_yaw_deg = max_yaw.clamp(0.0, 15.0);
        }
        if max_roll.is_finite() {
            self.max_roll_deg = max_roll.clamp(0.0, 15.0);
        }
    }

    /// Current normalized trauma in `0.0..=1.0`.
    pub fn trauma(&self) -> f32 {
        self.trauma
    }

    /// Current quadratic shake intensity (`trauma * trauma`) in `0.0..=1.0`.
    pub fn intensity(&self) -> f32 {
        let t = sanitize_finite(self.trauma, 0.0).clamp(0.0, 1.0);
        t * t
    }

    /// True when trauma or directional damage flinch is still active.
    pub fn is_active(&self) -> bool {
        self.trauma > 0.0
            || self.flinch_pitch_deg.abs() > 1e-4
            || self.flinch_roll_deg.abs() > 1e-4
    }

    /// Clears all active trauma and damage flinch while preserving `shake_scale` and limits.
    pub fn reset(&mut self) {
        self.trauma = 0.0;
        self.trauma_time = 0.0;
        self.flinch_pitch_deg = 0.0;
        self.flinch_roll_deg = 0.0;
    }

    /// Adds bounded trauma in `0.0..=1.0` and returns the finite delta added.
    pub fn add_trauma(&mut self, amount: f32) -> f32 {
        if !amount.is_finite() || amount <= 0.0 {
            return 0.0;
        }
        let prev = sanitize_finite(self.trauma, 0.0).clamp(0.0, 1.0);
        let next = (prev + amount.clamp(0.0, 1.0)).clamp(0.0, 1.0);
        self.trauma = next;
        next - prev
    }

    /// Adds quadratic-falloff explosion shake trauma (**UNVERIFIED** host feel).
    ///
    /// Rejects non-finite, negative `distance_uu`, non-positive `radius_uu`/`intensity`, or
    /// `distance_uu >= radius_uu` cleanly with `0.0`.
    pub fn add_explosion_shake(&mut self, distance_uu: f32, radius_uu: f32, intensity: f32) -> f32 {
        let added = compute_explosion_shake_trauma(distance_uu, radius_uu, intensity);
        if added > 0.0 {
            self.add_trauma(added)
        } else {
            0.0
        }
    }

    /// Adds heavier boss-slam shake trauma with a subtle downward pitch impulse (**UNVERIFIED**).
    ///
    /// Uses quadratic distance falloff weighted by `1.2` (still strictly clamped to `0.0..=1.0`).
    pub fn add_boss_slam_shake(&mut self, distance_uu: f32, radius_uu: f32, intensity: f32) -> f32 {
        let base = compute_explosion_shake_trauma(distance_uu, radius_uu, intensity);
        if base <= 0.0 {
            return 0.0;
        }
        let boosted = (base * 1.2).clamp(0.0, 1.0);
        let added = self.add_trauma(boosted);
        // Subtle downward jolt proportional to slam falloff.
        let pitch_jolt = -boosted * (TRAUMA_FLINCH_MAX_DEG * 0.65);
        self.flinch_pitch_deg =
            (sanitize_finite(self.flinch_pitch_deg, 0.0) + pitch_jolt)
                .clamp(-TRAUMA_FLINCH_MAX_DEG, TRAUMA_FLINCH_MAX_DEG);
        added
    }

    /// Applies a directional damage-flinch kick from `local_hit_dir` (`[forward, right, up]` in
    /// UE3 local space) scaled by `severity` in `0.0..=1.0` (**UNVERIFIED** host feel).
    ///
    /// - Hit from the right (`local_hit_dir[1] > 0`) rolls negative (counter-clockwise).
    /// - Hit from the left (`local_hit_dir[1] < 0`) rolls positive (clockwise).
    /// - Hit from ahead (`local_hit_dir[0] > 0`) pitches upward; from behind pitches downward.
    /// - Zero or non-finite directions apply a mild upward nudge with zero roll.
    pub fn add_damage_flinch(&mut self, local_hit_dir: Vec3, severity: f32) {
        if !severity.is_finite() || severity <= 0.0 {
            return;
        }
        let sev = severity.clamp(0.0, 1.0);
        let fx = f64::from(sanitize_finite(local_hit_dir[0], 0.0));
        let fy = f64::from(sanitize_finite(local_hit_dir[1], 0.0));
        let norm_sq = fx * fx + fy * fy;
        let (pitch_dir, roll_dir) = if norm_sq.is_finite() && norm_sq > 1e-10 {
            let inv = 1.0 / sqrt_f64(norm_sq);
            if fy.abs() > 1e-4 {
                self.yaw_bias_sign = if fy >= 0.0 { 1.0 } else { -1.0 };
            }
            (fx * inv, -fy * inv)
        } else {
            (0.5, 0.0)
        };
        let mag = f64::from(sev) * f64::from(TRAUMA_FLINCH_MAX_DEG);
        let next_p = f64::from(sanitize_finite(self.flinch_pitch_deg, 0.0)) + pitch_dir * mag;
        let next_r = f64::from(sanitize_finite(self.flinch_roll_deg, 0.0)) + roll_dir * mag;
        let vec_sq = next_p * next_p + next_r * next_r;
        let limit = f64::from(TRAUMA_FLINCH_MAX_DEG);
        if vec_sq.is_finite() && vec_sq > limit * limit {
            let scale = limit / sqrt_f64(vec_sq);
            self.flinch_pitch_deg = (next_p * scale) as f32;
            self.flinch_roll_deg = (next_r * scale) as f32;
        } else if vec_sq.is_finite() {
            self.flinch_pitch_deg = next_p as f32;
            self.flinch_roll_deg = next_r as f32;
        }
        let _ = self.add_trauma(sev * 0.35);
    }

    /// Evaluates current camera trauma and flinch offsets without advancing decay (**UNVERIFIED**).
    pub fn sample(&self) -> CameraTraumaSample {
        let trauma = sanitize_finite(self.trauma, 0.0).clamp(0.0, 1.0);
        let intensity = trauma * trauma;
        let scale = sanitize_finite(self.shake_scale, 1.0).clamp(0.0, 1.0);
        if scale == 0.0 {
            return CameraTraumaSample {
                pitch_offset_deg: 0.0,
                yaw_offset_deg: 0.0,
                roll_offset_deg: 0.0,
                trauma,
                intensity,
            };
        }

        let (shake_p, shake_y, shake_r) = if intensity > 0.0 {
            let t = f64::from(sanitize_finite(self.trauma_time, 0.0));
            let np = (sin_f64(t * 37.0) * 0.65 + cos_f64(t * 23.0) * 0.35) as f32;
            let ny = (cos_f64(t * 31.0) * 0.65 + sin_f64(t * 19.0) * 0.35) as f32;
            let nr = (sin_f64(t * 29.0 + 0.7) * 0.70 + cos_f64(t * 17.0) * 0.30) as f32;
            (
                np * self.max_pitch_deg * intensity,
                ny * self.max_yaw_deg * intensity * self.yaw_bias_sign,
                nr * self.max_roll_deg * intensity * self.yaw_bias_sign,
            )
        } else {
            (0.0, 0.0, 0.0)
        };

        let fp = sanitize_finite(self.flinch_pitch_deg, 0.0)
            .clamp(-TRAUMA_FLINCH_MAX_DEG, TRAUMA_FLINCH_MAX_DEG);
        let fr = sanitize_finite(self.flinch_roll_deg, 0.0)
            .clamp(-TRAUMA_FLINCH_MAX_DEG, TRAUMA_FLINCH_MAX_DEG);

        let pitch_cap = self.max_pitch_deg + TRAUMA_FLINCH_MAX_DEG;
        let roll_cap = self.max_roll_deg + TRAUMA_FLINCH_MAX_DEG;
        CameraTraumaSample {
            pitch_offset_deg: sanitize_finite((shake_p + fp) * scale, 0.0)
                .clamp(-pitch_cap, pitch_cap),
            yaw_offset_deg: sanitize_finite(shake_y * scale, 0.0)
                .clamp(-self.max_yaw_deg, self.max_yaw_deg),
            roll_offset_deg: sanitize_finite((shake_r + fr) * scale, 0.0)
                .clamp(-roll_cap, roll_cap),
            trauma,
            intensity,
        }
    }

    /// Advances exponential trauma and flinch decay by `dt_sec` and returns the sampled offsets.
    /// Non-finite or non-positive `dt_sec` leaves state unchanged (**UNVERIFIED**).
    pub fn tick(&mut self, dt_sec: f32) -> CameraTraumaSample {
        if dt_sec.is_finite() && dt_sec > 0.0 {
            let dt = f64::from(dt_sec).min(10.0);
            if self.trauma > 0.0 {
                self.trauma_time = (sanitize_finite(self.trauma_time, 0.0) + (dt as f32).min(MAX_IMPULSE_DT_SEC)) % 1024.0;
                let decay_prod = (f64::from(self.decay_rate) * dt).min(40.0);
                let keep = exp_f64(-decay_prod);
                let next_trauma = f64::from(self.trauma) * keep;
                if !next_trauma.is_finite() || next_trauma < 1e-4 {
                    self.trauma = 0.0;
                    self.trauma_time = 0.0;
                } else {
                    self.trauma = (next_trauma as f32).clamp(0.0, 1.0);
                }
            }
            if self.flinch_pitch_deg.abs() > 0.0 || self.flinch_roll_deg.abs() > 0.0 {
                let flinch_prod = (f64::from(TRAUMA_FLINCH_DECAY_RATE) * dt).min(40.0);
                let keep = exp_f64(-flinch_prod);
                let np = f64::from(sanitize_finite(self.flinch_pitch_deg, 0.0)) * keep;
                let nr = f64::from(sanitize_finite(self.flinch_roll_deg, 0.0)) * keep;
                self.flinch_pitch_deg = if !np.is_finite() || np.abs() < 1e-4 {
                    0.0
                } else {
                    (np as f32).clamp(-TRAUMA_FLINCH_MAX_DEG, TRAUMA_FLINCH_MAX_DEG)
                };
                self.flinch_roll_deg = if !nr.is_finite() || nr.abs() < 1e-4 {
                    0.0
                } else {
                    (nr as f32).clamp(-TRAUMA_FLINCH_MAX_DEG, TRAUMA_FLINCH_MAX_DEG)
                };
            }
        }
        self.sample()
    }
}

/// Inputs feeding [`FovBlendController::tick`] (**UNVERIFIED** host feel stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FovBlendInput {
    /// Configured base world FOV in degrees (clamped to `70.0..=110.0`).
    pub base_fov_deg: f32,
    /// True while sprinting (`+5.0 deg` widen when not scoped in ADS).
    pub is_sprinting: bool,
    /// ADS scope zoom divisor in `1.0..=8.0` (`1.0` = hipfire, `> 1.0` divides FOV).
    pub ads_zoom_factor: f32,
    /// Additive vehicle boost FOV kick in degrees (clamped to `0.0..=12.0`).
    pub vehicle_boost_deg: f32,
}

impl Default for FovBlendInput {
    fn default() -> Self {
        Self {
            base_fov_deg: DEFAULT_USER_BASE_FOV_DEG,
            is_sprinting: false,
            ads_zoom_factor: FOV_ADS_ZOOM_MIN,
            vehicle_boost_deg: 0.0,
        }
    }
}

/// Frame-rate-independent exponential FOV smoothing controller combining base world FOV
/// (`70..=110 deg`), sprint widen (`+5 deg`), ADS scope zoom division (`1.0..=8.0x`), and
/// vehicle boost kick (`0..=12 deg`) with strict clamping (`12.0..=130.0 deg`) and zero overshoot
/// (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FovBlendController {
    current_fov_deg: f32,
    target_fov_deg: f32,
    widen_rate: f32,
    zoom_rate: f32,
}

impl Default for FovBlendController {
    fn default() -> Self {
        Self::new(DEFAULT_USER_BASE_FOV_DEG)
    }
}

impl FovBlendController {
    /// Creates a FOV controller initialized at `base_fov_deg` (clamped to `70.0..=110.0`).
    pub fn new(base_fov_deg: f32) -> Self {
        let base = sanitize_user_base_fov_deg(base_fov_deg);
        Self {
            current_fov_deg: base,
            target_fov_deg: base,
            widen_rate: FOV_BLEND_WIDEN_RATE,
            zoom_rate: FOV_BLEND_ZOOM_RATE,
        }
    }

    /// Current smoothed effective FOV in degrees (`12.0..=130.0`).
    pub fn current_fov_deg(&self) -> f32 {
        self.current_fov_deg
    }

    /// Most recently computed target FOV in degrees (`12.0..=130.0`).
    pub fn target_fov_deg(&self) -> f32 {
        self.target_fov_deg
    }

    /// Immediately resets both current and target FOV to `base_fov_deg` (clamped to `70.0..=110.0`).
    pub fn reset(&mut self, base_fov_deg: f32) {
        let base = sanitize_user_base_fov_deg(base_fov_deg);
        self.current_fov_deg = base;
        self.target_fov_deg = base;
    }

    /// Updates exponential smoothing rates (1/s, clamped to `0.5..=100.0`). Non-finite values ignored.
    pub fn set_rates(&mut self, widen_rate: f32, zoom_rate: f32) {
        if widen_rate.is_finite() {
            self.widen_rate = widen_rate.clamp(0.5, 100.0);
        }
        if zoom_rate.is_finite() {
            self.zoom_rate = zoom_rate.clamp(0.5, 100.0);
        }
    }

    /// Computes the clamped target FOV in degrees for `input` (**UNVERIFIED**).
    pub fn target_for_input(input: &FovBlendInput) -> f32 {
        let base = sanitize_user_base_fov_deg(input.base_fov_deg);
        let zoom = sanitize_finite(input.ads_zoom_factor, FOV_ADS_ZOOM_MIN)
            .clamp(FOV_ADS_ZOOM_MIN, FOV_ADS_ZOOM_MAX);
        let boost = sanitize_finite(input.vehicle_boost_deg, 0.0)
            .clamp(0.0, FOV_VEHICLE_BOOST_MAX_DEG);
        let is_ads = zoom > FOV_ADS_ZOOM_MIN + 1e-4;
        let sprint_kick = if input.is_sprinting && !is_ads {
            SPRINT_FOV_KICK_DEG
        } else {
            0.0
        };
        let raw = if is_ads {
            (base / zoom) + boost
        } else {
            base + sprint_kick + boost
        };
        sanitize_finite(raw, base).clamp(FOV_BLEND_MIN_DEG, FOV_BLEND_MAX_DEG)
    }

    /// Advances FOV smoothing by `dt_sec` using exact exponential interpolation
    /// (`1 - exp(-rate * dt)`), guaranteeing zero overshoot and strict `12.0..=130.0` clamping.
    /// Non-finite or non-positive `dt_sec` returns the current FOV unchanged (**UNVERIFIED**).
    pub fn tick(&mut self, input: &FovBlendInput, dt_sec: f32) -> f32 {
        let target = Self::target_for_input(input);
        self.target_fov_deg = target;
        let cur = sanitize_finite(self.current_fov_deg, target)
            .clamp(FOV_BLEND_MIN_DEG, FOV_BLEND_MAX_DEG);
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            self.current_fov_deg = cur;
            return cur;
        }
        let dt = f64::from(dt_sec).min(10.0);
        let rate = f64::from(if target < cur {
            self.zoom_rate
        } else {
            self.widen_rate
        });
        let prod = (rate * dt).min(40.0);
        let alpha = (1.0 - exp_f64(-prod)).clamp(0.0, 1.0);
        let next = f64::from(cur) + (f64::from(target) - f64::from(cur)) * alpha;
        let clamped = if !next.is_finite() || (next - f64::from(target)).abs() < 1e-4 {
            target
        } else if target < cur {
            (next as f32).clamp(target, cur)
        } else {
            (next as f32).clamp(cur, target)
        }
        .clamp(FOV_BLEND_MIN_DEG, FOV_BLEND_MAX_DEG);
        self.current_fov_deg = clamped;
        clamped
    }
}

// ---------------------------------------------------------------------------------------------------------------
// Wave 23 #1: Crouch/stand eye-height spring, crit-confirm micro-punch, and FFYL downed camera pose
// AI-assisted (Antigravity / Gemini Helium). All curves and magnitudes below are **UNVERIFIED** host feel stand-ins.
// ---------------------------------------------------------------------------------------------------------------

/// Default critically-damped angular frequency (1/s) for [`EyeHeightSpring`] (**UNVERIFIED** host feel).
pub const EYE_HEIGHT_SPRING_OMEGA_DEFAULT: f32 = 16.0;
/// Minimum supported angular frequency (1/s) for [`EyeHeightSpring`] (**UNVERIFIED** safety bound).
pub const EYE_HEIGHT_SPRING_OMEGA_MIN: f32 = 2.0;
/// Maximum supported angular frequency (1/s) for [`EyeHeightSpring`] (**UNVERIFIED** safety bound).
pub const EYE_HEIGHT_SPRING_OMEGA_MAX: f32 = 60.0;
/// Default standing eye height above pawn center in uu for [`EyeHeightSpring`] (**UNVERIFIED** host feel).
pub const EYE_HEIGHT_SPRING_STANDING_UU: f32 = 70.0;
/// Default crouched eye height above pawn center in uu for [`EyeHeightSpring`] (**UNVERIFIED** host feel).
pub const EYE_HEIGHT_SPRING_CROUCH_UU: f32 = 38.0;
/// Minimum safe eye-height clamp in uu for [`EyeHeightSpring`] (**UNVERIFIED** safety bound).
pub const EYE_HEIGHT_SPRING_MIN_UU: f32 = -500.0;
/// Maximum safe eye-height clamp in uu for [`EyeHeightSpring`] (**UNVERIFIED** safety bound).
pub const EYE_HEIGHT_SPRING_MAX_UU: f32 = 500.0;

/// Duration in seconds of the crit/headshot micro-punch confirmation pulse (**UNVERIFIED** host feel).
pub const CRIT_CONFIRM_PULSE_DURATION_SEC: f32 = 0.14;
/// Peak upward pitch kick in degrees for a standard crit-confirm pulse (**UNVERIFIED** host feel).
pub const CRIT_CONFIRM_PULSE_PITCH_DEG: f32 = 0.85;
/// Peak roll kick in degrees for a standard crit-confirm pulse (**UNVERIFIED** host feel).
pub const CRIT_CONFIRM_PULSE_ROLL_DEG: f32 = 0.55;
/// Peak additive FOV micro-punch in degrees for a standard crit-confirm pulse (**UNVERIFIED** host feel).
pub const CRIT_CONFIRM_PULSE_FOV_DEG: f32 = 0.90;
/// Maximum stacked intensity multiplier for rapid consecutive crit hits (**UNVERIFIED** anti-nausea cap).
pub const CRIT_CONFIRM_MAX_INTENSITY: f32 = 1.6;

/// Target camera roll tilt in degrees while fully downed in FFYL (**UNVERIFIED** host feel).
pub const FFYL_CAMERA_TILT_ROLL_DEG: f32 = 11.5;
/// Downward eye-height offset in uu while fully downed in FFYL (**UNVERIFIED** host feel).
pub const FFYL_CAMERA_LOW_EYE_OFFSET_UU: f32 = -42.0;
/// Slow breathing/dizzy sway frequency in Hz while downed in FFYL (**UNVERIFIED** host feel).
pub const FFYL_CAMERA_SWAY_HZ: f32 = 0.55;
/// Slow sway roll amplitude in degrees while downed in FFYL (**UNVERIFIED** host feel).
pub const FFYL_CAMERA_SWAY_ROLL_DEG: f32 = 2.2;
/// Slow sway pitch amplitude in degrees while downed in FFYL (**UNVERIFIED** host feel).
pub const FFYL_CAMERA_SWAY_PITCH_DEG: f32 = 1.1;
/// Exponential blend rate (1/s) entering/exiting the FFYL downed camera pose (**UNVERIFIED** host feel).
pub const FFYL_CAMERA_BLEND_RATE: f32 = 7.5;
/// Base bleedout vignette intensity at full FFYL timer when fully downed (**UNVERIFIED** host feel).
pub const FFYL_VIGNETTE_BASE: f32 = 0.35;
/// Maximum bleedout vignette intensity near bleedout expiration (**UNVERIFIED** host feel).
pub const FFYL_VIGNETTE_MAX: f32 = 1.0;

/// Critically-damped eye-height spring for smooth crouch dip and stand recovery with zero instant
/// pop and zero overshoot (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EyeHeightSpring {
    current_uu: f32,
    target_uu: f32,
    velocity_uu_s: f32,
    omega: f32,
}

impl Default for EyeHeightSpring {
    fn default() -> Self {
        Self::new(EYE_HEIGHT_SPRING_STANDING_UU)
    }
}

impl EyeHeightSpring {
    /// Creates a settled eye-height spring at `initial_eye_height_uu` using the default angular
    /// frequency ([`EYE_HEIGHT_SPRING_OMEGA_DEFAULT`]). Non-finite inputs fall back to
    /// [`EYE_HEIGHT_SPRING_STANDING_UU`] (**UNVERIFIED**).
    pub fn new(initial_eye_height_uu: f32) -> Self {
        Self::with_omega(initial_eye_height_uu, EYE_HEIGHT_SPRING_OMEGA_DEFAULT)
    }

    /// Creates a settled eye-height spring with a custom angular frequency `omega` (1/s), clamped
    /// to [`EYE_HEIGHT_SPRING_OMEGA_MIN`]..=[`EYE_HEIGHT_SPRING_OMEGA_MAX`] (**UNVERIFIED**).
    pub fn with_omega(initial_eye_height_uu: f32, omega: f32) -> Self {
        let pos = sanitize_finite(initial_eye_height_uu, EYE_HEIGHT_SPRING_STANDING_UU)
            .clamp(EYE_HEIGHT_SPRING_MIN_UU, EYE_HEIGHT_SPRING_MAX_UU);
        let safe_omega = sanitize_finite(omega, EYE_HEIGHT_SPRING_OMEGA_DEFAULT)
            .clamp(EYE_HEIGHT_SPRING_OMEGA_MIN, EYE_HEIGHT_SPRING_OMEGA_MAX);
        Self {
            current_uu: pos,
            target_uu: pos,
            velocity_uu_s: 0.0,
            omega: safe_omega,
        }
    }

    /// Creates a spring settled at [`EYE_HEIGHT_SPRING_STANDING_UU`] (**UNVERIFIED**).
    pub fn standing_and_crouch() -> Self {
        Self::new(EYE_HEIGHT_SPRING_STANDING_UU)
    }

    /// Current smoothed eye height in uu.
    pub fn current_uu(&self) -> f32 {
        self.current_uu
    }

    /// Target eye height in uu.
    pub fn target_uu(&self) -> f32 {
        self.target_uu
    }

    /// Current vertical spring velocity in uu/s.
    pub fn velocity_uu_s(&self) -> f32 {
        self.velocity_uu_s
    }

    /// True when the eye height is effectively settled on its target with negligible velocity.
    pub fn is_settled(&self) -> bool {
        (self.current_uu - self.target_uu).abs() <= 1e-3 && self.velocity_uu_s.abs() <= 1e-2
    }

    /// Sets a new target eye height in uu without popping the current position. Non-finite inputs
    /// are ignored (**UNVERIFIED**).
    pub fn set_target_uu(&mut self, target_uu: f32) {
        if !target_uu.is_finite() {
            return;
        }
        self.target_uu = target_uu.clamp(EYE_HEIGHT_SPRING_MIN_UU, EYE_HEIGHT_SPRING_MAX_UU);
    }

    /// Sets target eye height to [`EYE_HEIGHT_SPRING_CROUCH_UU`] when `crouched` is `true`, or
    /// [`EYE_HEIGHT_SPRING_STANDING_UU`] when `false`, preserving current velocity for smooth
    /// mid-transition reversals (**UNVERIFIED**).
    pub fn set_crouched(&mut self, crouched: bool) {
        self.target_uu = if crouched {
            EYE_HEIGHT_SPRING_CROUCH_UU
        } else {
            EYE_HEIGHT_SPRING_STANDING_UU
        };
    }

    /// Immediately resets position and target to `eye_height_uu` with zero velocity (e.g. spawn or
    /// teleport). Non-finite inputs are ignored (**UNVERIFIED**).
    pub fn snap_to_uu(&mut self, eye_height_uu: f32) {
        if !eye_height_uu.is_finite() {
            return;
        }
        let clamped = eye_height_uu.clamp(EYE_HEIGHT_SPRING_MIN_UU, EYE_HEIGHT_SPRING_MAX_UU);
        self.current_uu = clamped;
        self.target_uu = clamped;
        self.velocity_uu_s = 0.0;
    }

    /// Advances the exact closed-form critically-damped harmonic oscillator by `dt_sec` (clamped
    /// to [`MAX_IMPULSE_DT_SEC`]). Non-finite or non-positive `dt_sec` leaves state unchanged.
    /// Returns the finite current eye height in uu (**UNVERIFIED**).
    pub fn tick(&mut self, dt_sec: f32) -> f32 {
        let target = sanitize_finite(self.target_uu, EYE_HEIGHT_SPRING_STANDING_UU)
            .clamp(EYE_HEIGHT_SPRING_MIN_UU, EYE_HEIGHT_SPRING_MAX_UU);
        let current = sanitize_finite(self.current_uu, target)
            .clamp(EYE_HEIGHT_SPRING_MIN_UU, EYE_HEIGHT_SPRING_MAX_UU);
        let vel = sanitize_finite(self.velocity_uu_s, 0.0);
        let omega = sanitize_finite(self.omega, EYE_HEIGHT_SPRING_OMEGA_DEFAULT)
            .clamp(EYE_HEIGHT_SPRING_OMEGA_MIN, EYE_HEIGHT_SPRING_OMEGA_MAX);

        self.target_uu = target;
        self.omega = omega;

        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            self.current_uu = current;
            self.velocity_uu_s = vel;
            return current;
        }

        let dt = f64::from(dt_sec.min(MAX_IMPULSE_DT_SEC));
        let w = f64::from(omega);
        let x0 = f64::from(current - target);
        let v0 = f64::from(vel);
        let exp_term = exp_f64(-(w * dt).min(40.0));
        let c = (v0 + w * x0) * dt;
        let next_x = (x0 + c) * exp_term;
        let next_v = (v0 - w * c) * exp_term;

        if !next_x.is_finite() || !next_v.is_finite() || (next_x.abs() <= 1e-3 && next_v.abs() <= 1e-2) {
            self.current_uu = target;
            self.velocity_uu_s = 0.0;
        } else {
            self.current_uu = (f64::from(target) + next_x)
                .clamp(f64::from(EYE_HEIGHT_SPRING_MIN_UU), f64::from(EYE_HEIGHT_SPRING_MAX_UU))
                as f32;
            self.velocity_uu_s = (next_v as f32).clamp(-10_000.0, 10_000.0);
        }
        self.current_uu
    }
}

/// Instantaneous headshot/crit camera micro-punch offsets sampled from [`CritConfirmCameraPulse`]
/// (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CritConfirmSample {
    /// Additive camera pitch kick in degrees (positive pitches upward).
    pub pitch_offset_deg: f32,
    /// Additive camera roll kick in degrees (alternates sign on consecutive crits).
    pub roll_offset_deg: f32,
    /// Additive camera FOV micro-punch in degrees.
    pub fov_offset_deg: f32,
    /// Normalized remaining pulse intensity in `0.0..=CRIT_CONFIRM_MAX_INTENSITY`.
    pub intensity: f32,
}

impl CritConfirmSample {
    /// True when every field in this sample is finite.
    pub fn is_finite(&self) -> bool {
        self.pitch_offset_deg.is_finite()
            && self.roll_offset_deg.is_finite()
            && self.fov_offset_deg.is_finite()
            && self.intensity.is_finite()
    }

    /// True when the pulse still carries non-zero intensity.
    pub fn is_active(&self) -> bool {
        self.intensity > 0.0
    }
}

/// Headshot/crit micro-punch confirmation kick controller (**UNVERIFIED** host feel;
/// AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CritConfirmCameraPulse {
    elapsed_sec: f32,
    duration_sec: f32,
    peak_intensity: f32,
    roll_sign: f32,
    active: bool,
}

impl Default for CritConfirmCameraPulse {
    fn default() -> Self {
        Self::new()
    }
}

impl CritConfirmCameraPulse {
    /// Creates an idle crit-confirm pulse controller.
    pub fn new() -> Self {
        Self {
            elapsed_sec: 0.0,
            duration_sec: CRIT_CONFIRM_PULSE_DURATION_SEC,
            peak_intensity: 0.0,
            roll_sign: 1.0,
            active: false,
        }
    }

    /// Triggers a standard crit/headshot micro-punch (`scale = 1.0`) (**UNVERIFIED**).
    pub fn trigger_default(&mut self) {
        self.trigger(1.0);
    }

    /// Triggers a scaled crit/headshot micro-punch. Stacks smoothly with any active pulse up to
    /// [`CRIT_CONFIRM_MAX_INTENSITY`] and alternates roll direction on consecutive crits.
    /// Non-finite or non-positive `scale` is ignored safely (**UNVERIFIED**).
    pub fn trigger(&mut self, scale: f32) {
        if !scale.is_finite() || scale <= 0.0 {
            return;
        }
        let residual = if self.active {
            self.current_intensity() * 0.45
        } else {
            0.0
        };
        let combined = (residual + scale).clamp(0.0, CRIT_CONFIRM_MAX_INTENSITY);
        self.peak_intensity = combined;
        self.elapsed_sec = 0.0;
        self.duration_sec = CRIT_CONFIRM_PULSE_DURATION_SEC;
        self.roll_sign = -self.roll_sign;
        self.active = combined > 0.0;
    }

    /// True while the crit micro-punch is still decaying.
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// Immediately clears any active crit micro-punch.
    pub fn reset(&mut self) {
        self.elapsed_sec = 0.0;
        self.peak_intensity = 0.0;
        self.active = false;
    }

    fn current_intensity(&self) -> f32 {
        if !self.active || !self.duration_sec.is_finite() || self.duration_sec <= 0.0 {
            return 0.0;
        }
        let u = (sanitize_finite(self.elapsed_sec, self.duration_sec) / self.duration_sec)
            .clamp(0.0, 1.0);
        let rem = 1.0 - u;
        let peak = sanitize_finite(self.peak_intensity, 0.0).clamp(0.0, CRIT_CONFIRM_MAX_INTENSITY);
        // Snappy quadratic ease-out so the impact reads immediately and settles cleanly.
        (peak * rem * rem).clamp(0.0, CRIT_CONFIRM_MAX_INTENSITY)
    }

    /// Samples the current crit-confirm offsets without advancing timers (**UNVERIFIED**).
    pub fn sample(&self) -> CritConfirmSample {
        let intensity = self.current_intensity();
        if intensity <= 0.0 {
            return CritConfirmSample::default();
        }
        let sign = if self.roll_sign >= 0.0 { 1.0 } else { -1.0 };
        CritConfirmSample {
            pitch_offset_deg: sanitize_finite(intensity * CRIT_CONFIRM_PULSE_PITCH_DEG, 0.0),
            roll_offset_deg: sanitize_finite(intensity * CRIT_CONFIRM_PULSE_ROLL_DEG * sign, 0.0),
            fov_offset_deg: sanitize_finite(intensity * CRIT_CONFIRM_PULSE_FOV_DEG, 0.0),
            intensity,
        }
    }

    /// Advances the crit-confirm pulse by `dt_sec` and returns the sampled finite offsets.
    /// Non-finite or non-positive `dt_sec` leaves timers unchanged (**UNVERIFIED**).
    pub fn tick(&mut self, dt_sec: f32) -> CritConfirmSample {
        if dt_sec.is_finite() && dt_sec > 0.0 && self.active {
            let dt = dt_sec.min(MAX_IMPULSE_DT_SEC);
            self.elapsed_sec = sanitize_finite(self.elapsed_sec, 0.0) + dt;
            if self.elapsed_sec >= self.duration_sec {
                self.elapsed_sec = self.duration_sec;
                self.peak_intensity = 0.0;
                self.active = false;
            }
        }
        self.sample()
    }
}

/// FFYL downed camera tilt, slow dizzy sway, low eye-height offset, and bleedout vignette
/// intensity (`0.0..=1.0`) (**UNVERIFIED** host feel; AI-assisted (Antigravity / Gemini Helium)).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct FfylCameraPose {
    /// Camera roll tilt in degrees (tilt + slow sway, scaled by [`Self::blend`]).
    pub roll_deg: f32,
    /// Camera pitch sway offset in degrees (scaled by [`Self::blend`]).
    pub pitch_offset_deg: f32,
    /// Downward eye-height offset in uu relative to standing eye height (negative when downed).
    pub eye_offset_uu: f32,
    /// Bleedout vignette intensity strictly clamped to `0.0..=1.0`.
    pub bleedout_vignette: f32,
    /// Smooth blend weight in `0.0..=1.0` (`0.0` = upright, `1.0` = fully downed).
    pub blend: f32,
    sway_time_sec: f32,
}

impl FfylCameraPose {
    /// Creates an upright, zero-offset FFYL camera pose.
    pub fn new() -> Self {
        Self::default()
    }

    /// True when every scalar field of this pose is finite.
    pub fn is_finite(&self) -> bool {
        self.roll_deg.is_finite()
            && self.pitch_offset_deg.is_finite()
            && self.eye_offset_uu.is_finite()
            && self.bleedout_vignette.is_finite()
            && self.blend.is_finite()
            && self.sway_time_sec.is_finite()
    }

    /// True while the downed camera blend or vignette is visibly active.
    pub fn is_active(&self) -> bool {
        self.blend > 1e-4 || self.bleedout_vignette > 1e-4
    }

    /// Current wrapped internal sway clock in seconds.
    pub fn sway_time_sec(&self) -> f32 {
        self.sway_time_sec
    }

    /// Resets the pose immediately to upright with zero sway and zero vignette.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    fn compute_offsets(blend: f32, bleedout_remaining_frac: f32, sway_time_sec: f32) -> (f32, f32, f32, f32) {
        let b = sanitize_finite(blend, 0.0).clamp(0.0, 1.0);
        if b <= 0.0 {
            return (0.0, 0.0, 0.0, 0.0);
        }
        let rem = sanitize_finite(bleedout_remaining_frac, 1.0).clamp(0.0, 1.0);
        let t = f64::from(sanitize_finite(sway_time_sec, 0.0));
        let omega = 2.0 * std::f64::consts::PI * f64::from(FFYL_CAMERA_SWAY_HZ);
        let sway_roll = sin_f64(t * omega) as f32 * FFYL_CAMERA_SWAY_ROLL_DEG;
        let sway_pitch = cos_f64(t * omega * 0.75) as f32 * FFYL_CAMERA_SWAY_PITCH_DEG;

        let roll_deg = (FFYL_CAMERA_TILT_ROLL_DEG + sway_roll) * b;
        let pitch_offset_deg = sway_pitch * b;
        let eye_offset_uu = FFYL_CAMERA_LOW_EYE_OFFSET_UU * b;

        let urgency = 1.0 - rem;
        let base_vig = FFYL_VIGNETTE_BASE + (FFYL_VIGNETTE_MAX - FFYL_VIGNETTE_BASE) * urgency;
        let pulse_amp = if rem < 0.35 {
            ((0.35 - rem) / 0.35).clamp(0.0, 1.0) * 0.12
        } else {
            0.0
        };
        let pulse = (sin_f64(t * omega * 2.2) * 0.5 + 0.5) as f32 * pulse_amp;
        let vignette = ((base_vig + pulse) * b).clamp(0.0, FFYL_VIGNETTE_MAX);

        (
            sanitize_finite(roll_deg, 0.0),
            sanitize_finite(pitch_offset_deg, 0.0),
            sanitize_finite(eye_offset_uu, 0.0),
            sanitize_finite(vignette, 0.0).clamp(0.0, 1.0),
        )
    }

    /// Pure stateless evaluation of [`FfylCameraPose`] at full downed blend (or zero when upright)
    /// for a given `bleedout_remaining_frac` in `0.0..=1.0` and `time_sec` (**UNVERIFIED**).
    pub fn evaluate(is_downed: bool, bleedout_remaining_frac: f32, time_sec: f32) -> Self {
        let blend = if is_downed { 1.0 } else { 0.0 };
        let sway_time_sec = sanitize_finite(time_sec, 0.0).rem_euclid(1024.0);
        let (roll_deg, pitch_offset_deg, eye_offset_uu, bleedout_vignette) =
            Self::compute_offsets(blend, bleedout_remaining_frac, sway_time_sec);
        Self {
            roll_deg,
            pitch_offset_deg,
            eye_offset_uu,
            bleedout_vignette,
            blend,
            sway_time_sec,
        }
    }

    /// Smoothly blends toward downed or upright pose by `dt_sec` and returns the updated pose.
    /// Non-finite or non-positive `dt_sec` leaves timing unchanged (**UNVERIFIED**).
    pub fn update(&mut self, is_downed: bool, bleedout_remaining_frac: f32, dt_sec: f32) -> Self {
        let cur_blend = sanitize_finite(self.blend, 0.0).clamp(0.0, 1.0);
        let target_blend = if is_downed { 1.0 } else { 0.0 };
        let mut next_time = sanitize_finite(self.sway_time_sec, 0.0).rem_euclid(1024.0);
        let mut next_blend = cur_blend;

        if dt_sec.is_finite() && dt_sec > 0.0 {
            let dt = dt_sec.min(MAX_IMPULSE_DT_SEC);
            let alpha = (1.0 - exp_f64(-f64::from(FFYL_CAMERA_BLEND_RATE * dt))) as f32;
            let safe_alpha = sanitize_finite(alpha, 1.0).clamp(0.0, 1.0);
            next_blend = (cur_blend + (target_blend - cur_blend) * safe_alpha).clamp(0.0, 1.0);
            if (target_blend - next_blend).abs() < 1e-4 {
                next_blend = target_blend;
            }
            if next_blend > 0.0 {
                next_time = (next_time + dt).rem_euclid(1024.0);
            } else {
                next_time = 0.0;
            }
        }

        let (roll_deg, pitch_offset_deg, eye_offset_uu, bleedout_vignette) =
            Self::compute_offsets(next_blend, bleedout_remaining_frac, next_time);
        self.blend = next_blend;
        self.sway_time_sec = next_time;
        self.roll_deg = roll_deg;
        self.pitch_offset_deg = pitch_offset_deg;
        self.eye_offset_uu = eye_offset_uu;
        self.bleedout_vignette = bleedout_vignette;
        *self
    }

    /// Applies this FFYL tilt and sway onto `base`, clamping pitch to `[-PITCH_LIMIT, PITCH_LIMIT]`
    /// and roll to `[-ROLL_LIMIT, ROLL_LIMIT]` (**UNVERIFIED**).
    pub fn apply_to_rotator(&self, base: Rotator) -> Rotator {
        let norm = frame::normalize(base);
        let pitch_limit = PITCH_LIMIT as i32;
        let roll_limit = ROLL_LIMIT as i32;
        let pitch = norm
            .pitch
            .saturating_add(deg_to_rotator_units_i32(self.pitch_offset_deg))
            .clamp(-pitch_limit, pitch_limit);
        let roll = norm
            .roll
            .saturating_add(deg_to_rotator_units_i32(self.roll_deg))
            .clamp(-roll_limit, roll_limit);
        Rotator::new(pitch, norm.yaw, roll)
    }
}
