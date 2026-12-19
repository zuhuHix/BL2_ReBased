//! Player movement and collision (lane H4-MOVEMENT, decision 2026-11-16-52). The renderer-free code moved to
//! `ow_assets::movement` (lane LINK-2-HEADLESS-MOVER, decision 2026-11-19-66), so that `ow-package --slice-gate`
//! walks Sanctuary headless through the same mover the host uses. It is re-exported whole here, so every
//! `crate::movement::...` path in the host is unchanged.
//!
//! Host-side movement-to-camera-feel telemetry helpers (Wave E lane WE-8; AI-assisted (Antigravity / Gemini 4 Neon);
//! **UNVERIFIED** host tuning) live below the re-export so `camera.rs` and `play.rs` can consume landing impact speed
//! and knee-clearance dip limits cleanly without modifying `ow-assets`.

pub use ow_assets::movement::*;

use ow_core::num::sqrt_f64;

/// Minimum pre-landing downward speed (uu/s) that triggers camera landing dip telemetry
/// (aligned with WA-9's `120.0 uu/s` landing impact threshold; **UNVERIFIED** host tuning).
pub const CAMERA_LANDING_MIN_IMPACT_SPEED_UU_S: f32 = 120.0;

/// Maximum downward camera landing Z dip in uu (**UNVERIFIED** host feel bound).
pub const CAMERA_LANDING_MAX_DIP_UU: f32 = 14.0;

/// Fraction of total pawn cylinder height (`2 * half_height`) above the feet reserved as the
/// knee clearance floor (`0.35 * 160 = 56 uu` standing, `0.35 * 100 = 35 uu` crouched) so
/// landing dips never push the first-person eye below knees (**UNVERIFIED** host safety bound).
pub const CAMERA_KNEE_HEIGHT_FRACTION: f32 = 0.35;

/// Per-tick movement telemetry consumed by first-person camera feel ([`crate::camera::CameraFeelState`])
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MovementCameraTelemetry {
    /// Positive downward pre-landing speed in uu/s on a landing tick (`>= 120.0`), else `0.0`.
    pub landing_impact_speed_uu_s: f32,
    /// Maximum safe downward camera Z dip in uu keeping the eye strictly above the pawn's knees.
    pub safe_max_landing_dip_uu: f32,
    /// Current smoothed eye height above the active collision cylinder centre in uu.
    pub eye_height_uu: f32,
    /// Active collision cylinder half-height in uu (`80.0` standing, `50.0` crouched for Maya).
    pub half_height_uu: f32,
    /// Planar horizontal ground/air speed in uu/s.
    pub horizontal_speed_uu_s: f32,
    /// True while [`Physics::Walking`].
    pub is_grounded: bool,
    /// True while crouched.
    pub is_crouched: bool,
    /// True while actively sprinting.
    pub is_sprinting: bool,
}

impl Default for MovementCameraTelemetry {
    fn default() -> Self {
        Self {
            landing_impact_speed_uu_s: 0.0,
            safe_max_landing_dip_uu: CAMERA_LANDING_MAX_DIP_UU,
            eye_height_uu: 70.0,
            half_height_uu: 80.0,
            horizontal_speed_uu_s: 0.0,
            is_grounded: true,
            is_crouched: false,
            is_sprinting: false,
        }
    }
}

/// Extracts positive pre-landing downward impact speed in uu/s from [`mover::TickEvents::landed`],
/// returning `0.0` for non-landing ticks, non-finite values, or gentle impacts below
/// [`CAMERA_LANDING_MIN_IMPACT_SPEED_UU_S`] (**UNVERIFIED** host stand-in).
pub fn landing_impact_speed_from_events(events: &mover::TickEvents) -> f32 {
    let Some(vz) = events.landed else {
        return 0.0;
    };
    if !vz.is_finite() || vz >= 0.0 {
        return 0.0;
    }
    let speed = (-vz) as f32;
    if speed.is_finite() && speed >= CAMERA_LANDING_MIN_IMPACT_SPEED_UU_S {
        speed
    } else {
        0.0
    }
}

/// Computes the maximum safe downward camera Z dip magnitude (uu, in `0.0..=CAMERA_LANDING_MAX_DIP_UU`)
/// so the player's eye (`half_height + eye_height - dip`) never clips below the pawn's knee height
/// (`2 * half_height * CAMERA_KNEE_HEIGHT_FRACTION` above feet; **UNVERIFIED** host safety clamp).
pub fn safe_landing_dip_limit_uu(eye_height_uu: f32, half_height_uu: f32) -> f32 {
    if !eye_height_uu.is_finite() || !half_height_uu.is_finite() || half_height_uu <= 0.0 {
        return 0.0;
    }
    let eye_above_feet = half_height_uu + eye_height_uu;
    let knee_above_feet = 2.0 * half_height_uu * CAMERA_KNEE_HEIGHT_FRACTION;
    let clearance = (eye_above_feet - knee_above_feet).max(0.0);
    clearance.min(CAMERA_LANDING_MAX_DIP_UU)
}

/// Computes [`safe_landing_dip_limit_uu`] for a live [`Mover`] using its active collision cylinder
/// and smoothed eye height (**UNVERIFIED** host safety clamp).
pub fn safe_landing_dip_limit_for_mover(mover: &Mover) -> f32 {
    safe_landing_dip_limit_uu(mover.eye_height(), mover.active_shape().half_height() as f32)
}

/// Builds a finite [`MovementCameraTelemetry`] snapshot from a [`Mover`], its latest
/// [`mover::TickEvents`], and the caller's sprint state (**UNVERIFIED** host stand-in).
pub fn movement_camera_telemetry(
    mover: &Mover,
    events: &mover::TickEvents,
    is_sprinting: bool,
) -> MovementCameraTelemetry {
    let eye_height_uu = if mover.eye_height().is_finite() {
        mover.eye_height()
    } else {
        0.0
    };
    let half_height_raw = mover.active_shape().half_height() as f32;
    let half_height_uu = if half_height_raw.is_finite() && half_height_raw > 0.0 {
        half_height_raw
    } else {
        0.0
    };
    let vx = mover.velocity[0];
    let vy = mover.velocity[1];
    let speed_sq = vx * vx + vy * vy;
    let horizontal_speed_uu_s = if speed_sq.is_finite() && speed_sq > 0.0 {
        sqrt_f64(speed_sq) as f32
    } else {
        0.0
    };
    MovementCameraTelemetry {
        landing_impact_speed_uu_s: landing_impact_speed_from_events(events),
        safe_max_landing_dip_uu: safe_landing_dip_limit_uu(eye_height_uu, half_height_uu),
        eye_height_uu,
        half_height_uu,
        horizontal_speed_uu_s,
        is_grounded: mover.physics == Physics::Walking,
        is_crouched: mover.is_crouched(),
        is_sprinting,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_core::units::Rotator;

    fn box_brush(lo: geom::V3, hi: geom::V3) -> Brush {
        let mut pts = Vec::with_capacity(8);
        for i in 0..8 {
            pts.push([
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], 0).expect("synthetic brush")
    }

    #[test]
    fn landing_impact_speed_filters_threshold_and_non_finite_values() {
        assert_eq!(landing_impact_speed_from_events(&mover::TickEvents::default()), 0.0);

        let mut ev = mover::TickEvents::default();
        ev.landed = Some(-119.5);
        assert_eq!(landing_impact_speed_from_events(&ev), 0.0);

        ev.landed = Some(-120.0);
        assert_eq!(landing_impact_speed_from_events(&ev), 120.0);

        ev.landed = Some(-630.0);
        assert!((landing_impact_speed_from_events(&ev) - 630.0).abs() < 1e-4);

        for bad in [0.0, 250.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            ev.landed = Some(bad);
            assert_eq!(landing_impact_speed_from_events(&ev), 0.0, "bad={bad:?}");
        }
    }

    #[test]
    fn safe_landing_dip_limit_clamps_above_knees_and_handles_invalid_inputs() {
        // Standing Maya (eye 70 above centre, half-height 80 -> 150 above feet, knees at 56): full 14 uu allowed.
        assert_eq!(safe_landing_dip_limit_uu(70.0, 80.0), CAMERA_LANDING_MAX_DIP_UU);
        // Crouched Maya (eye 40 above centre, half-height 50 -> 90 above feet, knees at 35): full 14 uu allowed.
        assert_eq!(safe_landing_dip_limit_uu(40.0, 50.0), CAMERA_LANDING_MAX_DIP_UU);

        // Eye temporarily dipped near knees (eye -18, half-height 80 -> 62 above feet, knees at 56 -> 6 uu room).
        let tight = safe_landing_dip_limit_uu(-18.0, 80.0);
        assert!((tight - 6.0).abs() < 1e-4, "tight={tight:?}");
        assert!(80.0 + (-18.0) - tight >= 2.0 * 80.0 * CAMERA_KNEE_HEIGHT_FRACTION - 1e-4);

        // Already at or below knee floor -> zero dip allowed.
        assert_eq!(safe_landing_dip_limit_uu(-24.0, 80.0), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(-40.0, 80.0), 0.0);

        // Non-finite or non-positive half-height safely yields 0.0.
        assert_eq!(safe_landing_dip_limit_uu(f32::NAN, 80.0), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(70.0, f32::NAN), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(70.0, 0.0), 0.0);
        assert_eq!(safe_landing_dip_limit_uu(70.0, -10.0), 0.0);
    }

    #[test]
    fn movement_camera_telemetry_reports_mover_jump_landing_impact() {
        let floor = box_brush([-2000.0, -2000.0, -100.0], [2000.0, 2000.0, 0.0]);
        let world = CollisionWorld::new(vec![floor]);
        let dt = 1.0 / 60.0;
        let mut m = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 90.0], Rotator::default());
        for _ in 0..60 {
            m.tick(&world, &MoveInput::default(), dt);
        }
        assert_eq!(m.physics, Physics::Walking);

        // Jump straight up, then step until landing.
        let jump_ev = m.tick(&world, &MoveInput::new(0.0, 0.0, true, 0, 0), dt);
        assert!(jump_ev.left_ground);
        assert_eq!(landing_impact_speed_from_events(&jump_ev), 0.0);

        let mut peak_landing = 0.0_f32;
        let mut landing_ticks = 0usize;
        for _ in 0..240 {
            let ev = m.tick(&world, &MoveInput::default(), dt);
            let tel = movement_camera_telemetry(&m, &ev, false);
            assert!(tel.safe_max_landing_dip_uu > 0.0 && tel.safe_max_landing_dip_uu <= CAMERA_LANDING_MAX_DIP_UU);
            if tel.landing_impact_speed_uu_s > 0.0 {
                peak_landing = peak_landing.max(tel.landing_impact_speed_uu_s);
                landing_ticks += 1;
            }
        }
        assert_eq!(landing_ticks, 1, "jump should emit landing impact exactly once");
        assert!(
            peak_landing > 400.0 && peak_landing < 800.0,
            "Maya JumpZ=630 landing speed expected ~500..650 uu/s, got {peak_landing:?}"
        );
    }
}
