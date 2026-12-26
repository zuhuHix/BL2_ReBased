//! Owner: lane W21B-ANIM-VIEWMODEL. First-person viewmodel tactile motion polish:
//! critically-damped mouse-look lag sway (damped by 75% in ADS), per-weapon-class weight inertia
//! (`Pistol`/`SMG`/`Shotgun`/`AR`/`Sniper`/`Launcher`), landing dip spring, sprint tuck
//! transition, and smooth equip/inspect tilt offsets.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! **UNVERIFIED status (`AGENTS.md` rule 7):** All spring frequencies, inertia mass factors,
//! landing dip amplitudes, sprint tuck rates, and equip/inspect tilt curves in this module are
//! clean-room host approximations and remain **UNVERIFIED** in the running game.

use ow_core::num::{exp_f64, sin_f64};

use super::{
    CriticallyDampedSpring, VIEWMODEL_MAX_DT_S, WeaponViewmodelClass,
    clamp_viewmodel_offset_near_plane_safe,
};
use crate::loadout::WeaponFamily;

/// ADS damping reduction applied to mouse-look lag sway (75% reduction -> 0.25x at full ADS;
/// `UNVERIFIED` host feel tuning).
pub const TACTILE_ADS_SWAY_DAMP_FACTOR: f32 = 0.75;

/// Minimum ADS sway multiplier floor at `ads_blend == 1.0` (`1.0 - 0.75 = 0.25`; `UNVERIFIED`).
pub const TACTILE_ADS_SWAY_MIN_SCALE: f32 = 1.0 - TACTILE_ADS_SWAY_DAMP_FACTOR;

/// Maximum landing impact speed (uu/s) used to normalize the landing dip spring (`UNVERIFIED`).
pub const TACTILE_MAX_LAND_IMPACT_UU_S: f32 = 900.0;

/// Per-weapon-class weight inertia tuning driving viewmodel sway lag, landing dip depth, sprint
/// tuck speed, and equip/inspect durations (`UNVERIFIED` clean-room host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewmodelWeaponInertia {
    /// Relative handling weight factor (`Pistol` lightest, `RocketLauncher` heaviest).
    pub mass_factor: f32,
    /// Critically-damped natural frequency (rad/s) for look-lag sway (heavier = lower frequency).
    pub sway_freq_rad_s: f32,
    /// Mouse-look lag sensitivity gain.
    pub sway_gain: f32,
    /// Maximum lateral/vertical look-lag translation in uu.
    pub max_sway_pos_uu: f32,
    /// Maximum look-lag pitch/yaw/roll angle in radians.
    pub max_sway_rot_rad: f32,
    /// Vertical landing dip scale factor (uu at max landing impact).
    pub land_dip_z_uu: f32,
    /// Pitch dip scale factor on landing (rad at max landing impact).
    pub land_dip_pitch_rad: f32,
    /// Exponential blend-in rate (`1/s`) for sprint tuck transition.
    pub sprint_tuck_enter_rate: f32,
    /// Exponential blend-out rate (`1/s`) when leaving sprint tuck.
    pub sprint_tuck_exit_rate: f32,
    /// Duration in seconds of the smooth equip raise/tilt offset curve.
    pub equip_duration_s: f32,
    /// Duration in seconds of the smooth weapon inspect tilt offset curve.
    pub inspect_duration_s: f32,
}

/// Returns per-weapon-class inertia tuning for all 6 classes (`UNVERIFIED` host stand-in).
pub const fn viewmodel_weapon_inertia(class: WeaponViewmodelClass) -> ViewmodelWeaponInertia {
    match class {
        WeaponViewmodelClass::Pistol => ViewmodelWeaponInertia {
            mass_factor: 0.70,
            sway_freq_rad_s: 20.0,
            sway_gain: 0.75,
            max_sway_pos_uu: 1.8,
            max_sway_rot_rad: 0.055,
            land_dip_z_uu: 2.2,
            land_dip_pitch_rad: 0.06,
            sprint_tuck_enter_rate: 10.0,
            sprint_tuck_exit_rate: 18.0,
            equip_duration_s: 0.28,
            inspect_duration_s: 1.25,
        },
        WeaponViewmodelClass::Smg => ViewmodelWeaponInertia {
            mass_factor: 0.90,
            sway_freq_rad_s: 17.5,
            sway_gain: 0.90,
            max_sway_pos_uu: 2.1,
            max_sway_rot_rad: 0.062,
            land_dip_z_uu: 2.6,
            land_dip_pitch_rad: 0.072,
            sprint_tuck_enter_rate: 9.0,
            sprint_tuck_exit_rate: 16.5,
            equip_duration_s: 0.34,
            inspect_duration_s: 1.40,
        },
        WeaponViewmodelClass::AssaultRifle => ViewmodelWeaponInertia {
            mass_factor: 1.10,
            sway_freq_rad_s: 15.0,
            sway_gain: 1.05,
            max_sway_pos_uu: 2.4,
            max_sway_rot_rad: 0.070,
            land_dip_z_uu: 3.1,
            land_dip_pitch_rad: 0.085,
            sprint_tuck_enter_rate: 8.0,
            sprint_tuck_exit_rate: 15.0,
            equip_duration_s: 0.40,
            inspect_duration_s: 1.55,
        },
        WeaponViewmodelClass::Shotgun => ViewmodelWeaponInertia {
            mass_factor: 1.25,
            sway_freq_rad_s: 13.5,
            sway_gain: 1.18,
            max_sway_pos_uu: 2.7,
            max_sway_rot_rad: 0.076,
            land_dip_z_uu: 3.5,
            land_dip_pitch_rad: 0.095,
            sprint_tuck_enter_rate: 7.2,
            sprint_tuck_exit_rate: 14.0,
            equip_duration_s: 0.45,
            inspect_duration_s: 1.65,
        },
        WeaponViewmodelClass::SniperRifle => ViewmodelWeaponInertia {
            mass_factor: 1.40,
            sway_freq_rad_s: 12.0,
            sway_gain: 1.30,
            max_sway_pos_uu: 3.0,
            max_sway_rot_rad: 0.082,
            land_dip_z_uu: 3.9,
            land_dip_pitch_rad: 0.105,
            sprint_tuck_enter_rate: 6.5,
            sprint_tuck_exit_rate: 13.0,
            equip_duration_s: 0.52,
            inspect_duration_s: 1.80,
        },
        WeaponViewmodelClass::RocketLauncher => ViewmodelWeaponInertia {
            mass_factor: 1.75,
            sway_freq_rad_s: 9.5,
            sway_gain: 1.55,
            max_sway_pos_uu: 3.5,
            max_sway_rot_rad: 0.095,
            land_dip_z_uu: 4.8,
            land_dip_pitch_rad: 0.125,
            sprint_tuck_enter_rate: 5.5,
            sprint_tuck_exit_rate: 11.5,
            equip_duration_s: 0.62,
            inspect_duration_s: 2.00,
        },
    }
}

/// Convenience wrapper returning [`ViewmodelWeaponInertia`] for a [`WeaponFamily`] (`UNVERIFIED`).
pub const fn viewmodel_family_inertia(family: WeaponFamily) -> ViewmodelWeaponInertia {
    viewmodel_weapon_inertia(WeaponViewmodelClass::from_family(family))
}

/// Per-frame input snapshot consumed by [`ViewmodelTactileState::step`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ViewmodelTactileInput {
    /// Frame delta time in seconds (non-finite or non-positive values are treated as a no-op).
    pub dt: f32,
    /// Camera yaw look delta for this frame in radians.
    pub look_delta_yaw_rad: f32,
    /// Camera pitch look delta for this frame in radians.
    pub look_delta_pitch_rad: f32,
    /// Current ADS blend in `0.0..=1.0` (`1.0` damps look-lag sway by 75%).
    pub ads_blend: f32,
    /// Whether the player is currently sprinting.
    pub sprinting: bool,
    /// Whether the weapon is currently firing (suppresses sprint tuck).
    pub is_firing: bool,
    /// Positive landing impact speed in uu/s for this frame (`0.0` when not landing).
    pub landing_impact_uu_s: f32,
}

/// Combined near-plane-safe first-person tactile motion offsets produced by
/// [`ViewmodelTactileState`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ViewmodelTactileOffset {
    /// Combined camera-space offset `[dx_fwd, dy_right, dz_up]` uu.
    pub pos_uu: [f32; 3],
    /// Combined local rotation offset `[pitch, yaw, roll]` rad.
    pub rot_rad: [f32; 3],
    /// Isolated mouse-look lag sway translation `[dx_fwd, dy_right, dz_up]` uu.
    pub sway_pos_uu: [f32; 3],
    /// Isolated mouse-look lag sway rotation `[pitch, yaw, roll]` rad.
    pub sway_rot_rad: [f32; 3],
    /// Vertical landing dip offset (uu, negative or zero).
    pub land_dip_z_uu: f32,
    /// Pitch dip offset from landing (rad, negative or zero).
    pub land_dip_pitch_rad: f32,
    /// Current sprint tuck blend factor in `0.0..=1.0`.
    pub sprint_tuck_01: f32,
    /// Current equip raise/tilt curve value in `0.0..=1.0`.
    pub equip_tilt_01: f32,
    /// Current inspect tilt curve value in `0.0..=1.0`.
    pub inspect_tilt_01: f32,
    /// Applied ADS sway multiplier (`1.0` at hip, `0.25` at full ADS = 75% damping).
    pub ads_sway_multiplier: f32,
}

impl ViewmodelTactileOffset {
    /// Returns true when every translation, rotation, and scalar output is finite.
    pub fn is_finite(&self) -> bool {
        self.pos_uu.iter().all(|v| v.is_finite())
            && self.rot_rad.iter().all(|v| v.is_finite())
            && self.sway_pos_uu.iter().all(|v| v.is_finite())
            && self.sway_rot_rad.iter().all(|v| v.is_finite())
            && self.land_dip_z_uu.is_finite()
            && self.land_dip_pitch_rad.is_finite()
            && self.sprint_tuck_01.is_finite()
            && self.equip_tilt_01.is_finite()
            && self.inspect_tilt_01.is_finite()
            && self.ads_sway_multiplier.is_finite()
    }
}

/// First-person viewmodel tactile motion state combining critically-damped mouse-look lag sway
/// (75% damped in ADS), weapon-class weight inertia, landing dip spring, sprint tuck transition,
/// and smooth equip/inspect tilt offsets (`Send + Sync`, zero NaN/Inf; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewmodelTactileState {
    class: WeaponViewmodelClass,
    sway_yaw: CriticallyDampedSpring,
    sway_pitch: CriticallyDampedSpring,
    land_dip: CriticallyDampedSpring,
    sprint_tuck_01: f32,
    equip_elapsed_s: f32,
    equip_active: bool,
    inspect_elapsed_s: f32,
    inspect_active: bool,
}

impl Default for ViewmodelTactileState {
    fn default() -> Self {
        Self::new(WeaponViewmodelClass::Pistol)
    }
}

impl ViewmodelTactileState {
    /// Constructs a settled tactile state tuned for `class`.
    pub fn new(class: WeaponViewmodelClass) -> Self {
        let inertia = viewmodel_weapon_inertia(class);
        Self {
            class,
            sway_yaw: CriticallyDampedSpring::new(0.0, inertia.sway_freq_rad_s),
            sway_pitch: CriticallyDampedSpring::new(0.0, inertia.sway_freq_rad_s),
            land_dip: CriticallyDampedSpring::new(0.0, 15.0),
            sprint_tuck_01: 0.0,
            equip_elapsed_s: 0.0,
            equip_active: false,
            inspect_elapsed_s: 0.0,
            inspect_active: false,
        }
    }

    /// Returns the active [`WeaponViewmodelClass`].
    pub const fn class(&self) -> WeaponViewmodelClass {
        self.class
    }

    /// Switches inertia tuning to `class` while preserving continuous spring positions.
    pub fn set_class(&mut self, class: WeaponViewmodelClass) {
        self.class = class;
        let inertia = viewmodel_weapon_inertia(class);
        self.sway_yaw.natural_freq = inertia.sway_freq_rad_s;
        self.sway_pitch.natural_freq = inertia.sway_freq_rad_s;
    }

    /// Resets all springs and transient equip/inspect curves back to neutral.
    pub fn reset(&mut self) {
        self.sway_yaw.reset(0.0);
        self.sway_pitch.reset(0.0);
        self.land_dip.reset(0.0);
        self.sprint_tuck_01 = 0.0;
        self.equip_elapsed_s = 0.0;
        self.equip_active = false;
        self.inspect_elapsed_s = 0.0;
        self.inspect_active = false;
    }

    /// Triggers a bounded landing dip spring impulse from a positive impact speed (uu/s).
    pub fn trigger_landing(&mut self, impact_speed_uu_s: f32) {
        if !(impact_speed_uu_s.is_finite() && impact_speed_uu_s > 25.0) {
            return;
        }
        let norm = (impact_speed_uu_s / TACTILE_MAX_LAND_IMPACT_UU_S).clamp(0.0, 1.0);
        // Immediate downward dip kick plus velocity impulse for crisp tactile landing feel.
        let cur = if self.land_dip.value.is_finite() {
            self.land_dip.value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.land_dip.value = cur.max(norm * 0.42).clamp(0.0, 1.0);
        self.land_dip.add_impulse(norm * 12.0);
    }

    /// Starts a smooth equip raise/tilt offset curve for the active weapon class.
    pub fn trigger_equip(&mut self) {
        self.equip_elapsed_s = 0.0;
        self.equip_active = true;
        // Equip cancels any ongoing inspect animation.
        self.inspect_elapsed_s = 0.0;
        self.inspect_active = false;
    }

    /// Starts a smooth weapon inspect tilt/roll offset curve (ignored during equip).
    pub fn trigger_inspect(&mut self) {
        if self.equip_active {
            return;
        }
        self.inspect_elapsed_s = 0.0;
        self.inspect_active = true;
    }

    /// True while the equip tilt curve is actively playing.
    pub const fn is_equipping(&self) -> bool {
        self.equip_active
    }

    /// True while the inspect tilt curve is actively playing.
    pub const fn is_inspecting(&self) -> bool {
        self.inspect_active
    }

    /// Advances all tactile springs and curves by `input.dt` seconds and returns the combined
    /// near-plane-safe offset. Non-finite or non-positive `dt` is a safe no-op returning the
    /// sanitized current sample.
    pub fn step(&mut self, input: ViewmodelTactileInput) -> ViewmodelTactileOffset {
        self.sanitize();
        let ads = clamp_unit(input.ads_blend);
        if !(input.dt.is_finite() && input.dt > 0.0) {
            return self.sample(ads);
        }
        let dt_f = f64::from(input.dt).min(VIEWMODEL_MAX_DT_S);
        let dt = dt_f as f32;
        let inertia = viewmodel_weapon_inertia(self.class);

        // Optional landing impact impulse this frame.
        if input.landing_impact_uu_s.is_finite() && input.landing_impact_uu_s > 25.0 {
            self.trigger_landing(input.landing_impact_uu_s);
        }

        // Critically-damped mouse-look lag sway. Target lag opposes camera look delta scaled by
        // weapon inertia mass; ADS dampens sway by 75% (1.0 -> 0.25).
        let yaw_d = if input.look_delta_yaw_rad.is_finite() {
            input.look_delta_yaw_rad.clamp(-0.6, 0.6)
        } else {
            0.0
        };
        let pitch_d = if input.look_delta_pitch_rad.is_finite() {
            input.look_delta_pitch_rad.clamp(-0.6, 0.6)
        } else {
            0.0
        };
        let target_yaw = (-yaw_d * inertia.sway_gain * 1.6).clamp(-0.25, 0.25);
        let target_pitch = (-pitch_d * inertia.sway_gain * 1.6).clamp(-0.25, 0.25);
        self.sway_yaw.step(target_yaw, dt);
        self.sway_pitch.step(target_pitch, dt);
        // Also kick velocity proportional to turn rate for responsive inertia lag.
        self.sway_yaw.value = self.sway_yaw.value.clamp(-0.25, 0.25);
        self.sway_pitch.value = self.sway_pitch.value.clamp(-0.25, 0.25);

        // Landing dip spring relaxes smoothly back to 0.0.
        let dipped = self.land_dip.step(0.0, dt);
        self.land_dip.value = if dipped.is_finite() {
            dipped.clamp(0.0, 1.0)
        } else {
            0.0
        };

        // Sprint tuck transition (exits rapidly when firing, ADSing, or inspecting).
        let tuck_target = if input.sprinting && !input.is_firing && ads < 0.05 && !self.equip_active {
            1.0
        } else {
            0.0
        };
        let rate = if tuck_target > self.sprint_tuck_01 {
            f64::from(inertia.sprint_tuck_enter_rate)
        } else {
            f64::from(inertia.sprint_tuck_exit_rate)
        };
        let alpha = 1.0 - exp_f64(-rate * dt_f);
        let next_tuck = f64::from(self.sprint_tuck_01)
            + (f64::from(tuck_target) - f64::from(self.sprint_tuck_01)) * alpha;
        self.sprint_tuck_01 = if next_tuck.is_finite() {
            if (next_tuck - f64::from(tuck_target)).abs() < 1e-4 {
                tuck_target
            } else {
                (next_tuck as f32).clamp(0.0, 1.0)
            }
        } else {
            tuck_target
        };

        // Equip & inspect tilt curve timers.
        if self.equip_active {
            self.equip_elapsed_s += dt;
            if !self.equip_elapsed_s.is_finite() || self.equip_elapsed_s >= inertia.equip_duration_s {
                self.equip_elapsed_s = 0.0;
                self.equip_active = false;
            }
        }
        if self.inspect_active {
            if input.is_firing || ads > 0.1 || input.sprinting {
                self.inspect_elapsed_s = 0.0;
                self.inspect_active = false;
            } else {
                self.inspect_elapsed_s += dt;
                if !self.inspect_elapsed_s.is_finite()
                    || self.inspect_elapsed_s >= inertia.inspect_duration_s
                {
                    self.inspect_elapsed_s = 0.0;
                    self.inspect_active = false;
                }
            }
        }

        self.sample(ads)
    }

    /// Evaluates the current near-plane-safe [`ViewmodelTactileOffset`] for `ads_blend` in
    /// `0.0..=1.0` without advancing time.
    pub fn sample(&self, ads_blend: f32) -> ViewmodelTactileOffset {
        let inertia = viewmodel_weapon_inertia(self.class);
        let ads = clamp_unit(ads_blend);
        let ads_sway_multiplier =
            (1.0 - TACTILE_ADS_SWAY_DAMP_FACTOR * ads).clamp(TACTILE_ADS_SWAY_MIN_SCALE, 1.0);

        let sy = if self.sway_yaw.value.is_finite() {
            self.sway_yaw.value
        } else {
            0.0
        };
        let sp = if self.sway_pitch.value.is_finite() {
            self.sway_pitch.value
        } else {
            0.0
        };
        let sway_pos_uu = [
            0.0,
            (sy * 12.0 * ads_sway_multiplier).clamp(
                -inertia.max_sway_pos_uu,
                inertia.max_sway_pos_uu,
            ),
            (sp * 9.0 * ads_sway_multiplier).clamp(
                -inertia.max_sway_pos_uu,
                inertia.max_sway_pos_uu,
            ),
        ];
        let sway_rot_rad = [
            (sp * 0.65 * ads_sway_multiplier).clamp(
                -inertia.max_sway_rot_rad,
                inertia.max_sway_rot_rad,
            ),
            (sy * 0.75 * ads_sway_multiplier).clamp(
                -inertia.max_sway_rot_rad,
                inertia.max_sway_rot_rad,
            ),
            (sy * 0.45 * ads_sway_multiplier).clamp(
                -inertia.max_sway_rot_rad,
                inertia.max_sway_rot_rad,
            ),
        ];

        // Landing dip suppresses slightly in full ADS so aiming stays crisp.
        let land_val = if self.land_dip.value.is_finite() {
            self.land_dip.value.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let land_ads_scale = 1.0 - 0.5 * ads;
        let land_dip_z_uu = -land_val * inertia.land_dip_z_uu * land_ads_scale;
        let land_dip_pitch_rad = -land_val * inertia.land_dip_pitch_rad * land_ads_scale;

        // Smooth sprint tuck pose.
        let tuck = clamp_unit(self.sprint_tuck_01);
        let tuck_s = tuck * tuck * (3.0 - 2.0 * tuck);
        let tuck_pos = [1.4 * tuck_s, -0.9 * tuck_s, -3.6 * tuck_s];
        let tuck_rot = [-0.22 * tuck_s, -0.09 * tuck_s, 0.21 * tuck_s];

        // Smooth equip curve: starts dipped at t=0, settles smoothly to 0 at t=duration.
        let equip_tilt_01 = if self.equip_active && inertia.equip_duration_s > 1e-4 {
            let u = clamp_unit(self.equip_elapsed_s / inertia.equip_duration_s);
            let rem = 1.0 - u;
            rem * rem * (3.0 - 2.0 * rem)
        } else {
            0.0
        };
        let equip_pos = [-0.6 * equip_tilt_01, -0.8 * equip_tilt_01, -5.2 * equip_tilt_01];
        let equip_rot = [-0.34 * equip_tilt_01, -0.10 * equip_tilt_01, 0.18 * equip_tilt_01];

        // Smooth inspect curve: rises and settles gracefully (`sin(pi * u)` envelope).
        let inspect_tilt_01 = if self.inspect_active && inertia.inspect_duration_s > 1e-4 {
            let u = clamp_unit(self.inspect_elapsed_s / inertia.inspect_duration_s);
            (sin_f64(f64::from(u) * std::f64::consts::PI) as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let inspect_pos = [
            -1.2 * inspect_tilt_01,
            -2.4 * inspect_tilt_01,
            1.6 * inspect_tilt_01,
        ];
        let inspect_rot = [
            0.12 * inspect_tilt_01,
            -0.38 * inspect_tilt_01,
            0.42 * inspect_tilt_01,
        ];

        let raw_pos = [
            sway_pos_uu[0] + tuck_pos[0] + equip_pos[0] + inspect_pos[0],
            sway_pos_uu[1] + tuck_pos[1] + equip_pos[1] + inspect_pos[1],
            sway_pos_uu[2] + land_dip_z_uu + tuck_pos[2] + equip_pos[2] + inspect_pos[2],
        ];
        let raw_rot = [
            sway_rot_rad[0] + land_dip_pitch_rad + tuck_rot[0] + equip_rot[0] + inspect_rot[0],
            sway_rot_rad[1] + tuck_rot[1] + equip_rot[1] + inspect_rot[1],
            sway_rot_rad[2] + tuck_rot[2] + equip_rot[2] + inspect_rot[2],
        ];
        let (pos_uu, rot_rad) = clamp_viewmodel_offset_near_plane_safe(raw_pos, raw_rot);

        ViewmodelTactileOffset {
            pos_uu,
            rot_rad,
            sway_pos_uu,
            sway_rot_rad,
            land_dip_z_uu,
            land_dip_pitch_rad,
            sprint_tuck_01: tuck,
            equip_tilt_01,
            inspect_tilt_01,
            ads_sway_multiplier,
        }
    }

    fn sanitize(&mut self) {
        let inertia = viewmodel_weapon_inertia(self.class);
        self.sway_yaw.natural_freq = inertia.sway_freq_rad_s;
        self.sway_pitch.natural_freq = inertia.sway_freq_rad_s;
        if !self.sway_yaw.value.is_finite() {
            self.sway_yaw.reset(0.0);
        }
        if !self.sway_pitch.value.is_finite() {
            self.sway_pitch.reset(0.0);
        }
        if !self.land_dip.value.is_finite() {
            self.land_dip.reset(0.0);
        }
        self.sprint_tuck_01 = clamp_unit(self.sprint_tuck_01);
        if !self.equip_elapsed_s.is_finite() || self.equip_elapsed_s < 0.0 {
            self.equip_elapsed_s = 0.0;
            self.equip_active = false;
        }
        if !self.inspect_elapsed_s.is_finite() || self.inspect_elapsed_s < 0.0 {
            self.inspect_elapsed_s = 0.0;
            self.inspect_active = false;
        }
    }
}

#[inline]
fn clamp_unit(v: f32) -> f32 {
    if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
}
