//! Owner: lane H-MATINEE (extended by lane H-WORLD-TICK1). Matinee tracks (`InterpTrackMove`, `InterpTrackEvent`,
//! and the `InterpTrack` wrapper gate) read by property name, with curve evaluation, move-frame pose composition,
//! and event-key interval evaluation from `NATIVE_KISMET_MATINEE.md`.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-19-53-*`, `docs/decisions/2026-12/2026-12-07-03-*`.
//!
//! **What is read**, all by property name with class defaults applied and strict scalar/field checks
//! (`array_dim == 1`, finite floats, exact property kind), nothing from a binary layout:
//! - `InterpTrackMove`: `PosTrack` and `EulerTrack` (each an `InterpCurveVector`: `Points`, each with `InVal`,
//!   `OutVal`, `ArriveTangent`, `LeaveTangent`, `InterpMode`; and `InterpMethod`), `LookupTrack.Points[].GroupName`,
//!   `SubTracks`, `MoveFrame`, `RotMode`, `bUseQuatInterpolation`, `bDisableMovement`.
//! - `InterpTrackEvent`: `EventTrack` (`Points` / entries with `Time`, `EventName`), `bFireEventsWhenForwards`,
//!   `bFireEventsWhenBackwards`, `bFireEventsWhenJumpingForwards`.
//! - `InterpTrack` wrapper flags: `bDisableTrack`, `bIsRecording`, `ActiveCondition`, `TrackPlayDirection`.
//! Enum values are read by name from each property's (or struct field's) enum.
//!
//! **What is evaluated:**
//! - [`Curve::eval`]: the record's rules, in f32. No keys: zero. At or before the first key: the first value; at or
//!   after the last: the last. Else the segment from the previous key: `constant` holds the previous value, `linear`
//!   lerps, any curve mode is the cubic Hermite with the previous key's leave tangent and the next key's arrive
//!   tangent, multiplied by the segment's length unless the method is broken-tangent evaluation. A segment of zero or
//!   negative length holds the previous value. [`MoveTrack::key_pose`] gives the keyed location and the Euler angles
//!   (X roll, Y pitch, Z yaw, degrees) as rotator units, `x 65536 / 360` truncated.
//! - [`MoveTrack::init_inst`] and [`MoveTrackInst::eval_pose`]: `NATIVE_KISMET_MATINEE.md`, "GetLocationAtTime and the
//!   move frame" and "InitTrackInst". Captures `InitialTransform = inverse(KeyTransform(t0)) * ActorTransform_rel_base`
//!   at the op's start `Position`, evaluates `KeyTransform(t) * renormalize(InitialTransform * BaseTransform)` in the
//!   row-vector convention (`crate::frame::Affine`), preserves whole-turn winding from the keyed rotator for
//!   `RotMode::Keyframed`, and preserves the actor's current rotation for `RotMode::Ignore`.
//! - [`EventTrackInst::eval_step`]: `NATIVE_KISMET_MATINEE.md`, "InterpTrackEvent.UpdateTrack". Half-open intervals
//!   with the 0.0001 boundary nudges at `InterpLength` (forward) and `0.0` (backward) and direction/jump flag gating.
//!
//! **What stays `NotYet`** ([`read_move`]): quaternion interpolation, lookup keys, sub-tracks, and the look-at
//! rotation mode (none traced by the record).
//!
//! UNVERIFIED in the running game: all of it (including pose application, which `NATIVE_KISMET_MATINEE.md` marks
//! UNCERTAIN at runtime dispatch).

use ow_core::NotYet;
use ow_core::num::{acos_f64, pow_f64, sin_f64, sqrt_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::frame::{Affine, ToEngine, fits_f32, normalize_axis, rotator_axes, rotator_from_engine, to_f32};

/// The record this module implements from.
pub const RECORD: &str = "NATIVE_KISMET_MATINEE.md";
/// The Sanctuary tick-1 Matinee record (`H-WORLD-TICK2`, UNVERIFIED in game).
pub const TICK1_RECORD: &str = "docs/verification/NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md (section 5)";

/// How a segment from a key is evaluated (the key's `InterpMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Linear,
    Constant,
    /// `CIM_CurveAuto`, `CIM_CurveUser`, `CIM_CurveBreak`, `CIM_CurveAutoClamped`: the Hermite with the stored tangents.
    Curve,
}

/// One key of a vector curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key {
    pub time: f32,
    pub value: [f32; 3],
    pub arrive: [f32; 3],
    pub leave: [f32; 3],
    pub mode: Mode,
}

/// A vector curve (`InterpCurveVector`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Curve {
    pub keys: Vec<Key>,
    /// The method is broken-tangent evaluation: the tangents are not multiplied by the segment's length.
    pub broken: bool,
}

impl Curve {
    /// The curve at time `t` (module notes); returns `[0.0; 3]` when empty.
    pub fn eval(&self, t: f32) -> [f32; 3] {
        self.eval_or(t, [0.0; 3])
    }

    /// The curve at time `t`, returning `default` when `keys` is empty (or `first.value` if `t` is non-finite;
    /// `UNVERIFIED` host guard).
    pub fn eval_or(&self, t: f32, default: [f32; 3]) -> [f32; 3] {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return default;
        };
        if !t.is_finite() || self.keys.len() == 1 || t <= first.time {
            return if first.value.iter().all(|v| v.is_finite()) { first.value } else { default };
        }
        if t >= last.time {
            return if last.value.iter().all(|v| v.is_finite()) { last.value } else { default };
        }
        let i = self.keys.iter().position(|k| t < k.time).unwrap_or(self.keys.len() - 1);
        if i == 0 {
            return if first.value.iter().all(|v| v.is_finite()) { first.value } else { default };
        }
        let (a, b) = (&self.keys[i - 1], &self.keys[i]);
        let dt = b.time - a.time;
        if !dt.is_finite() || dt <= 0.0 {
            return if a.value.iter().all(|v| v.is_finite()) { a.value } else { default };
        }
        let s = (t - a.time) / dt;
        if !s.is_finite() {
            return if a.value.iter().all(|v| v.is_finite()) { a.value } else { default };
        }
        let raw = match a.mode {
            Mode::Constant => a.value,
            Mode::Linear => std::array::from_fn(|j| a.value[j] + (b.value[j] - a.value[j]) * s),
            Mode::Curve => {
                let (s2, s3) = (s * s, s * s * s);
                let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
                let h10 = s3 - 2.0 * s2 + s;
                let h01 = -2.0 * s3 + 3.0 * s2;
                let h11 = s3 - s2;
                let scale = if self.broken { 1.0 } else { dt };
                std::array::from_fn(|j| {
                    h00 * a.value[j] + h10 * (scale * a.leave[j]) + h11 * (scale * b.arrive[j]) + h01 * b.value[j]
                })
            }
        };
        if raw.iter().all(|v| v.is_finite()) {
            raw
        } else if a.value.iter().all(|v| v.is_finite()) {
            a.value
        } else {
            default
        }
    }
}

/// The track's reference frame (`MoveFrame`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveFrame {
    World,
    RelativeToInitial,
}

/// The track's rotation mode (`RotMode`) as far as it is supported.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RotMode {
    Keyframed,
    Ignore,
}

/// A rigid transform (orthonormal rotation rows + translation, row-vector convention `p' = p * rows + translation`),
/// matching `NATIVE_KISMET_MATINEE.md`, "GetLocationAtTime and the move frame".
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigidTransform {
    pub affine: Affine,
}

impl RigidTransform {
    pub const IDENTITY: RigidTransform = RigidTransform { affine: Affine::IDENTITY };

    /// Builds a rigid transform from `location` (uu) and `rotation`. Refuses non-finite coordinates.
    pub fn from_pose(location: [f32; 3], rotation: Rotator) -> Result<RigidTransform, &'static str> {
        if !location.iter().all(|v| v.is_finite()) {
            return Err("pose location is not finite");
        }
        let affine = Affine {
            rows: rotator_axes(rotation),
            translation: [f64::from(location[0]), f64::from(location[1]), f64::from(location[2])],
        };
        if !affine.is_finite() {
            return Err("pose transform is not finite");
        }
        Ok(RigidTransform { affine })
    }

    /// Rigid inverse: `R^T` and `-T * R^T` in row-vector convention (`self.then(&self.inverse()) == IDENTITY`).
    pub fn inverse(&self) -> RigidTransform {
        let r = self.affine.rows;
        let t = self.affine.translation;
        let rows = [
            [r[0][0], r[1][0], r[2][0]],
            [r[0][1], r[1][1], r[2][1]],
            [r[0][2], r[1][2], r[2][2]],
        ];
        let translation = [
            -(t[0] * r[0][0] + t[1] * r[0][1] + t[2] * r[0][2]),
            -(t[0] * r[1][0] + t[1] * r[1][1] + t[2] * r[1][2]),
            -(t[0] * r[2][0] + t[1] * r[2][1] + t[2] * r[2][2]),
        ];
        RigidTransform { affine: Affine { rows, translation } }
    }

    /// Composes `self` first, then `outer` (row-vector product `self * outer`).
    pub fn then(&self, outer: &RigidTransform) -> RigidTransform {
        RigidTransform { affine: self.affine.then(&outer.affine) }
    }

    /// Re-normalizes the three rotation axis rows (`NATIVE_KISMET_MATINEE.md`, "GetLocationAtTime and the move frame").
    pub fn renormalize_axes(&self) -> Option<RigidTransform> {
        let mut rows = [[0.0; 3]; 3];
        for (dst, src) in rows.iter_mut().zip(&self.affine.rows) {
            let len = sqrt_f64(src[0] * src[0] + src[1] * src[1] + src[2] * src[2]);
            if !(len.is_finite() && len > 0.0) {
                return None;
            }
            *dst = [src[0] / len, src[1] / len, src[2] / len];
        }
        let out = RigidTransform { affine: Affine { rows, translation: self.affine.translation } };
        out.affine.is_finite().then_some(out)
    }

    /// Translation as finite `[f32; 3]` uu.
    pub fn location(&self) -> Option<[f32; 3]> {
        let t = self.affine.translation;
        if !t.iter().all(|&v| fits_f32(v)) {
            return None;
        }
        Some([to_f32(t[0]), to_f32(t[1]), to_f32(t[2])])
    }

    /// Rotation as a normalized [`Rotator`] (`crate::frame::rotator_from_engine`).
    pub fn rotation(&self) -> Option<Rotator> {
        rotator_from_engine(&self.affine.to_engine())
    }
}

/// Adds whole-turn winding from `key_rot` onto `composed` (`NATIVE_KISMET_MATINEE.md`: "result rotation = the rotation
/// of that product plus whole-turn winding taken from the key's rotator").
fn add_winding(composed: Rotator, key_rot: Rotator) -> Rotator {
    let wind = |base: i32, key: i32| base.wrapping_add(key.wrapping_sub(normalize_axis(key)));
    Rotator::new(
        wind(composed.pitch, key_rot.pitch),
        wind(composed.yaw, key_rot.yaw),
        wind(composed.roll, key_rot.roll),
    )
}

/// One key of a scalar float curve (`InterpCurveFloat`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatKey {
    pub time: f32,
    pub value: f32,
    pub arrive: f32,
    pub leave: f32,
    pub mode: Mode,
}

/// A scalar float curve (`InterpCurveFloat`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FloatCurve {
    pub keys: Vec<FloatKey>,
    pub broken: bool,
}

impl FloatCurve {
    /// Evaluates the float curve at time `t`, returning `default` when `keys` is empty (or `first.value` if `t`
    /// is non-finite; `UNVERIFIED` host guard).
    pub fn eval_or(&self, t: f32, default: f32) -> f32 {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return default;
        };
        if !t.is_finite() || self.keys.len() == 1 || t <= first.time {
            return if first.value.is_finite() { first.value } else { default };
        }
        if t >= last.time {
            return if last.value.is_finite() { last.value } else { default };
        }
        let i = self.keys.iter().position(|k| t < k.time).unwrap_or(self.keys.len() - 1);
        if i == 0 {
            return if first.value.is_finite() { first.value } else { default };
        }
        let (a, b) = (&self.keys[i - 1], &self.keys[i]);
        let dt = b.time - a.time;
        if !dt.is_finite() || dt <= 0.0 {
            return if a.value.is_finite() { a.value } else { default };
        }
        let s = (t - a.time) / dt;
        if !s.is_finite() {
            return if a.value.is_finite() { a.value } else { default };
        }
        let raw = match a.mode {
            Mode::Constant => a.value,
            Mode::Linear => a.value + (b.value - a.value) * s,
            Mode::Curve => {
                let (s2, s3) = (s * s, s * s * s);
                let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
                let h10 = s3 - 2.0 * s2 + s;
                let h01 = -2.0 * s3 + 3.0 * s2;
                let h11 = s3 - s2;
                let scale = if self.broken { 1.0 } else { dt };
                h00 * a.value + h10 * (scale * a.leave) + h11 * (scale * b.arrive) + h01 * b.value
            }
        };
        if raw.is_finite() {
            raw
        } else if a.value.is_finite() {
            a.value
        } else {
            default
        }
    }
}

/// Converts a row-vector rotation matrix `m` (`v' = v * m`) to unit quaternion `(x, y, z, w)`.
fn axes_to_quat(m: &[[f64; 3]; 3]) -> [f64; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let (x, y, z, w) = if trace > 0.0 {
        let s = sqrt_f64(trace + 1.0) * 2.0;
        ((m[1][2] - m[2][1]) / s, (m[2][0] - m[0][2]) / s, (m[0][1] - m[1][0]) / s, 0.25 * s)
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = sqrt_f64(1.0 + m[0][0] - m[1][1] - m[2][2]) * 2.0;
        (0.25 * s, (m[0][1] + m[1][0]) / s, (m[0][2] + m[2][0]) / s, (m[1][2] - m[2][1]) / s)
    } else if m[1][1] > m[2][2] {
        let s = sqrt_f64(1.0 + m[1][1] - m[0][0] - m[2][2]) * 2.0;
        ((m[0][1] + m[1][0]) / s, 0.25 * s, (m[1][2] + m[2][1]) / s, (m[2][0] - m[0][2]) / s)
    } else {
        let s = sqrt_f64(1.0 + m[2][2] - m[0][0] - m[1][1]) * 2.0;
        ((m[0][2] + m[2][0]) / s, (m[1][2] + m[2][1]) / s, 0.25 * s, (m[0][1] - m[1][0]) / s)
    };
    let len = sqrt_f64(x * x + y * y + z * z + w * w);
    if len.is_finite() && len > 0.0 { [x / len, y / len, z / len, w / len] } else { [0.0, 0.0, 0.0, 1.0] }
}

/// Converts unit quaternion `(x, y, z, w)` back to a UE3 row-vector rotation matrix (`v' = v * rows`).
fn quat_to_axes(q: [f64; 4]) -> [[f64; 3]; 3] {
    let (x, y, z, w) = (q[0], q[1], q[2], q[3]);
    let (xx, yy, zz) = (x * x, y * y, z * z);
    let (xy, xz, yz) = (x * y, x * z, y * z);
    let (wx, wy, wz) = (w * x, w * y, w * z);
    [
        [1.0 - 2.0 * (yy + zz), 2.0 * (xy + wz), 2.0 * (xz - wy)],
        [2.0 * (xy - wz), 1.0 - 2.0 * (xx + zz), 2.0 * (yz + wx)],
        [2.0 * (xz + wy), 2.0 * (yz - wx), 1.0 - 2.0 * (xx + yy)],
    ]
}

fn euler_deg_to_rotator(deg: [f32; 3]) -> Rotator {
    let units = |d: f32| trunc_i32_f64(f64::from(d * 65536.0 / 360.0));
    Rotator::new(units(deg[1]), units(deg[2]), units(deg[0]))
}

fn quat_to_rotator(q: [f64; 4]) -> Rotator {
    let rows = quat_to_axes(q);
    let affine = Affine { rows, translation: [0.0; 3] };
    rotator_from_engine(&affine.to_engine()).unwrap_or(Rotator::new(0, 0, 0))
}

/// Shortest-arc quaternion slerp between two Euler degree keys (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5.8,
/// UNVERIFIED in game).
fn quat_slerp_rotator(a_deg: [f32; 3], b_deg: [f32; 3], alpha: f64) -> Rotator {
    let alpha = if alpha.is_finite() { alpha.clamp(0.0, 1.0) } else { 0.0 };
    let q0 = axes_to_quat(&rotator_axes(euler_deg_to_rotator(a_deg)));
    let q1 = axes_to_quat(&rotator_axes(euler_deg_to_rotator(b_deg)));
    let dot = q0[0] * q1[0] + q0[1] * q1[1] + q0[2] * q1[2] + q0[3] * q1[3];
    let raw_cos = dot.abs();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let (s0, s1) = if raw_cos >= 0.9999 {
        (1.0 - alpha, sign * alpha)
    } else {
        let omega = acos_f64(raw_cos.clamp(-1.0, 1.0));
        let sin_omega = sin_f64(omega);
        if sin_omega.abs() < 1e-12 {
            (1.0 - alpha, sign * alpha)
        } else {
            (sin_f64((1.0 - alpha) * omega) / sin_omega, sign * sin_f64(alpha * omega) / sin_omega)
        }
    };
    let mut q = [
        s0 * q0[0] + s1 * q1[0],
        s0 * q0[1] + s1 * q1[1],
        s0 * q0[2] + s1 * q1[2],
        s0 * q0[3] + s1 * q1[3],
    ];
    let len = sqrt_f64(q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]);
    if len.is_finite() && len > 0.0 {
        q = [q[0] / len, q[1] / len, q[2] / len, q[3] / len];
    }
    quat_to_rotator(q)
}

/// A movement track, read (module notes).
#[derive(Debug, Clone, PartialEq)]
pub struct MoveTrack {
    pub position: Curve,
    pub euler: Curve,
    pub frame: MoveFrame,
    pub rot_mode: RotMode,
    pub disable_movement: bool,
    pub use_quat_interpolation: bool,
}

impl MoveTrack {
    /// The keyed location (uu) and rotation at time `t`, before the move frame (module notes). `bDisableMovement`
    /// evaluates at time 0. When `use_quat_interpolation` is true, rotation uses shortest-arc quaternion slerp
    /// ignoring `InterpMode` and tangents (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5.8, UNVERIFIED in game).
    pub fn key_pose(&self, t: f32) -> ([f32; 3], Rotator) {
        let t = if self.disable_movement { 0.0 } else { t };
        let location = self.position.eval(t);
        if !self.use_quat_interpolation {
            let e = self.euler.eval(t);
            return (location, euler_deg_to_rotator(e));
        }
        let keys = &self.euler.keys;
        let rot = match (keys.first(), keys.last()) {
            (None, _) | (_, None) => Rotator::new(0, 0, 0),
            (Some(first), _) if !t.is_finite() || keys.len() == 1 || t <= first.time => {
                quat_to_rotator(axes_to_quat(&rotator_axes(euler_deg_to_rotator(first.value))))
            }
            (_, Some(last)) if t >= last.time => {
                quat_to_rotator(axes_to_quat(&rotator_axes(euler_deg_to_rotator(last.value))))
            }
            (Some(first), _) => {
                let i = keys.iter().position(|k| t < k.time).unwrap_or(keys.len() - 1);
                if i == 0 {
                    quat_to_rotator(axes_to_quat(&rotator_axes(euler_deg_to_rotator(first.value))))
                } else {
                    let (a, b) = (&keys[i - 1], &keys[i]);
                    let dt = b.time - a.time;
                    if !dt.is_finite() || dt <= 0.0 {
                        quat_to_rotator(axes_to_quat(&rotator_axes(euler_deg_to_rotator(a.value))))
                    } else {
                        let raw_alpha = (t - a.time) / dt;
                        let alpha = if raw_alpha.is_finite() {
                            f64::from(raw_alpha.clamp(0.0, 1.0))
                        } else {
                            0.0
                        };
                        quat_slerp_rotator(a.value, b.value, alpha)
                    }
                }
            }
        };
        (location, rot)
    }

    /// The last key time of either curve (0 with no keys).
    pub fn length(&self) -> f32 {
        let last = |c: &Curve| c.keys.last().map_or(0.0, |k| k.time);
        last(&self.position).max(last(&self.euler))
    }

    /// Captures a [`MoveTrackInst`] at start time `t0` from the actor's current world pose and optional base transform
    /// (`NATIVE_KISMET_MATINEE.md`, "InitTrackInst").
    pub fn init_inst(
        &self,
        t0: f32,
        actor_loc: [f32; 3],
        actor_rot: Rotator,
        base: Option<RigidTransform>,
    ) -> Result<MoveTrackInst, NotYet> {
        let initial = capture_initial(self, t0, actor_loc, actor_rot, base)?;
        Ok(MoveTrackInst { track: self.clone(), initial })
    }
}

/// Runtime instance of a [`MoveTrack`], holding the initial transform captured at activation (or rewind re-baseline).
#[derive(Debug, Clone, PartialEq)]
pub struct MoveTrackInst {
    pub track: MoveTrack,
    pub initial: RigidTransform,
}

impl MoveTrackInst {
    /// Re-baselines the relative transform at time 0 from the actor's current pose (`bNoResetOnRewind` on a mid-run
    /// rewind, `NATIVE_KISMET_MATINEE.md`).
    pub fn rebaseline(
        &mut self,
        actor_loc: [f32; 3],
        actor_rot: Rotator,
        base: Option<RigidTransform>,
    ) -> Result<(), NotYet> {
        if self.track.frame == MoveFrame::RelativeToInitial {
            self.initial = capture_initial(&self.track, 0.0, actor_loc, actor_rot, base)?;
        }
        Ok(())
    }

    /// Evaluates the actor's world pose at time `t` (`NATIVE_KISMET_MATINEE.md`, "GetLocationAtTime and the move
    /// frame"). `current_rot` is returned unchanged when `RotMode::Ignore`.
    pub fn eval_pose(
        &self,
        t: f32,
        current_rot: Rotator,
        base: Option<RigidTransform>,
    ) -> Result<([f32; 3], Rotator), NotYet> {
        if !t.is_finite() {
            return Err(NotYet::not_read("InterpTrackMove evaluation at a non-finite time", RECORD));
        }
        let (k_loc, k_rot) = self.track.key_pose(t);
        let key_tf = RigidTransform::from_pose(k_loc, k_rot)
            .map_err(|why| NotYet::not_read(format!("InterpTrackMove key pose: {why}"), RECORD))?;
        let reference = match self.track.frame {
            MoveFrame::World => RigidTransform::IDENTITY,
            MoveFrame::RelativeToInitial => {
                let raw = match base {
                    Some(b) => self.initial.then(&b),
                    None => self.initial,
                };
                raw.renormalize_axes()
                    .ok_or_else(|| NotYet::not_read("InterpTrackMove reference transform is degenerate", RECORD))?
            }
        };
        let world_tf = key_tf.then(&reference);
        let location = world_tf
            .location()
            .ok_or_else(|| NotYet::not_read("InterpTrackMove evaluated location is not finite", RECORD))?;
        let rotation = match self.track.rot_mode {
            RotMode::Ignore => current_rot,
            RotMode::Keyframed => {
                let base_rot = world_tf
                    .rotation()
                    .ok_or_else(|| NotYet::not_read("InterpTrackMove evaluated rotation is degenerate", RECORD))?;
                add_winding(base_rot, k_rot)
            }
        };
        Ok((location, rotation))
    }
}

fn capture_initial(
    track: &MoveTrack,
    t0: f32,
    actor_loc: [f32; 3],
    actor_rot: Rotator,
    base: Option<RigidTransform>,
) -> Result<RigidTransform, NotYet> {
    if !t0.is_finite() {
        return Err(NotYet::not_read("InterpTrackMove InitTrackInst at a non-finite time", RECORD));
    }
    if track.frame == MoveFrame::World {
        return Ok(RigidTransform::IDENTITY);
    }
    let (k_loc, k_rot) = track.key_pose(t0);
    let key0 = RigidTransform::from_pose(k_loc, k_rot)
        .map_err(|why| NotYet::not_read(format!("InterpTrackMove InitTrackInst key pose: {why}"), RECORD))?;
    let actor_tf = RigidTransform::from_pose(actor_loc, actor_rot)
        .map_err(|why| NotYet::not_read(format!("InterpTrackMove InitTrackInst actor pose: {why}"), RECORD))?;
    let actor_rel = match base {
        Some(b) => actor_tf.then(&b.inverse()),
        None => actor_tf,
    };
    let initial = key0.inverse().then(&actor_rel);
    if !initial.affine.is_finite() {
        return Err(NotYet::not_read("InterpTrackMove InitTrackInst initial transform is not finite", RECORD));
    }
    Ok(initial)
}

/// One key of an `InterpTrackEvent` (`NATIVE_KISMET_MATINEE.md`, "InterpTrackEvent.UpdateTrack").
#[derive(Debug, Clone, PartialEq)]
pub struct EventKey {
    pub time: f32,
    pub event_name: String,
}

/// A decoded `InterpTrackEvent`.
#[derive(Debug, Clone, PartialEq)]
pub struct EventTrack {
    pub keys: Vec<EventKey>,
    pub fire_forwards: bool,
    pub fire_backwards: bool,
    pub fire_jumping_forwards: bool,
}

/// Runtime instance of an [`EventTrack`], tracking `LastUpdatePosition`.
#[derive(Debug, Clone, PartialEq)]
pub struct EventTrackInst {
    pub track: EventTrack,
    pub last_update_position: f32,
}

impl EventTrackInst {
    pub fn new(track: EventTrack, start_position: f32) -> EventTrackInst {
        EventTrackInst { track, last_update_position: start_position }
    }

    /// Evaluates fired event names on a step to `new_pos` (`NATIVE_KISMET_MATINEE.md`, "InterpTrackEvent.UpdateTrack")
    /// and updates `last_update_position`.
    pub fn eval_step(
        &mut self,
        new_pos: f32,
        length: f32,
        reverse: bool,
        playing: bool,
        jump: bool,
    ) -> Vec<String> {
        if !new_pos.is_finite() || !length.is_finite() {
            return Vec::new();
        }
        let last = if self.last_update_position.is_finite() { self.last_update_position } else { 0.0 };
        let safe_length = length.max(0.0);
        let backwards = reverse || (jump && !playing && new_pos < last);
        let mut fired = Vec::new();
        if !backwards {
            let allowed = if jump { self.track.fire_jumping_forwards } else { self.track.fire_forwards };
            if allowed {
                let end = if new_pos >= safe_length { new_pos + 0.0001 } else { new_pos };
                for key in &self.track.keys {
                    if key.time.is_finite() && last <= key.time && key.time < end {
                        fired.push(key.event_name.clone());
                    }
                }
            }
        } else {
            let allowed = !jump && self.track.fire_backwards;
            if allowed {
                let start = if new_pos <= 0.0 { -0.0001 } else { new_pos };
                for key in &self.track.keys {
                    if key.time.is_finite() && start < key.time && key.time <= last {
                        fired.push(key.event_name.clone());
                    }
                }
            }
        }
        self.last_update_position = new_pos;
        fired
    }
}

/// `InterpTrack.ActiveCondition` (`NATIVE_KISMET_MATINEE.md`, "InterpGroup.UpdateGroup and the InterpTrack.UpdateTrack
/// wrapper").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActiveCondition {
    #[default]
    Always,
    GoreEnabled,
    GoreDisabled,
}

/// `InterpTrack.TrackPlayDirection` (`NATIVE_KISMET_MATINEE.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackPlayDirection {
    #[default]
    Both,
    OnlyForward,
    OnlyReverse,
}

/// Wrapper-level activation gate of any `InterpTrack` (`NATIVE_KISMET_MATINEE.md`, lines 138-146).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrackGate {
    pub disabled: bool,
    pub recording: bool,
    pub active_condition: ActiveCondition,
    pub play_direction: TrackPlayDirection,
}

impl TrackGate {
    /// True when the track is skipped by `UpdateGroup` before reaching the track wrapper.
    pub fn skipped_by_group(&self) -> bool {
        self.disabled || self.recording
    }

    /// True when the track wrapper calls the track's own update (rather than restoring actor state).
    pub fn is_active(&self, show_gore: bool, reverse: bool) -> bool {
        if self.skipped_by_group() {
            return false;
        }
        let gore_ok = match self.active_condition {
            ActiveCondition::Always => true,
            ActiveCondition::GoreEnabled => show_gore,
            ActiveCondition::GoreDisabled => !show_gore,
        };
        let dir_ok = match self.play_direction {
            TrackPlayDirection::Both => true,
            TrackPlayDirection::OnlyForward => !reverse,
            TrackPlayDirection::OnlyReverse => reverse,
        };
        gore_ok && dir_ok
    }
}

fn struct_field_decl<'a>(
    space: &'a ObjectSpace,
    v: &'a Value,
    name: &str,
) -> Option<(&'a Value, &'a ow_object::layout::PropertyDecl)> {
    let s = v.as_struct()?;
    let layout = space.classes.struct_layout(s.ty)?;
    let (entry, decl) = layout.field(space.names.find(name)?)?;
    let val = s.fields.get(usize::try_from(entry).ok()?)?;
    Some((val, decl))
}

/// Strict scalar property read on `o`: returns `Ok(None)` if not declared on `o`'s class, `Ok(Some((val, decl)))` when
/// declared with `array_dim == 1`, or `Err` when declared with `array_dim != 1` or unreadable.
fn scalar_prop_opt<'a>(
    space: &'a ObjectSpace,
    o: ObjRef,
    name: &str,
) -> Result<Option<(&'a Value, &'a ow_object::layout::PropertyDecl)>, String> {
    let class = space.heap.get(o).map_err(|e| format!("{name}: {e}"))?.class;
    let Some(p) = space.prop(class, name) else {
        return Ok(None);
    };
    let decl = space.classes.decl(p).ok_or_else(|| format!("{name} has no declaration"))?;
    if decl.array_dim != 1 {
        return Err(format!("{name} has array_dim {}, expected scalar", decl.array_dim));
    }
    let val = space.read(o, PropAddr::scalar(p)).map_err(|e| format!("{name}: {e}"))?;
    Ok(Some((val, decl)))
}

/// Strict optional scalar bool property read (`default` if the class does not declare the property).
fn optional_bool(space: &ObjectSpace, o: ObjRef, name: &str, default: bool) -> Result<bool, String> {
    match scalar_prop_opt(space, o, name)? {
        None => Ok(default),
        Some((&Value::Bool(b), decl)) if matches!(decl.kind, PropKind::Bool) => Ok(b),
        Some((other, _)) => Err(format!("{name} holds {}, expected scalar bool", other.kind_name())),
    }
}

/// The name of scalar byte enum property `name` of `o` in its enum.
fn enum_name(space: &ObjectSpace, o: ObjRef, name: &str) -> Result<Option<String>, String> {
    let Some((val, decl)) = scalar_prop_opt(space, o, name)? else {
        return Ok(None);
    };
    let PropKind::Byte { enum_: Some(e) } = decl.kind else {
        return Err(format!("{name} is not an enum byte property"));
    };
    let &Value::Byte(b) = val else {
        return Err(format!("{name} holds {}, expected byte", val.kind_name()));
    };
    let layout = space.classes.enum_layout(e).ok_or_else(|| format!("{name}: missing enum layout"))?;
    Ok(layout.values().get(usize::from(b)).map(|n| space.names.text(*n).into_owned()))
}

fn vec3(space: &ObjectSpace, v: &Value, name: &str) -> Result<[f32; 3], String> {
    let (v, decl) = struct_field_decl(space, v, name).ok_or_else(|| format!("{name} is missing"))?;
    if decl.array_dim != 1 || !matches!(decl.kind, PropKind::Struct(_)) {
        return Err(format!("{name} is not a scalar struct"));
    }
    let mut out = [0.0f32; 3];
    for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
        match struct_field_decl(space, v, axis) {
            Some((Value::Float(f), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() => {
                out[i] = *f;
            }
            Some((Value::Float(_), _)) => return Err(format!("{name}.{axis} is not finite")),
            _ => return Err(format!("{name}.{axis} is not a scalar float")),
        }
    }
    Ok(out)
}

/// Struct field `name` of value `v` as the name its scalar byte enum gives it (`None` for another shape).
fn field_enum(space: &ObjectSpace, v: &Value, name: &str) -> Option<String> {
    let (val, decl) = struct_field_decl(space, v, name)?;
    if decl.array_dim != 1 {
        return None;
    }
    let PropKind::Byte { enum_: Some(e) } = decl.kind else {
        return None;
    };
    let &Value::Byte(b) = val else {
        return None;
    };
    let names = space.classes.enum_layout(e)?;
    names.values().get(usize::from(b)).map(|n| space.names.text(*n).into_owned())
}

/// A key's `InterpMode`, by its enum name.
fn mode_of(name: &str) -> Result<Mode, String> {
    match name {
        "CIM_Linear" => Ok(Mode::Linear),
        "CIM_Constant" => Ok(Mode::Constant),
        "CIM_CurveAuto" | "CIM_CurveUser" | "CIM_CurveBreak" | "CIM_CurveAutoClamped" => Ok(Mode::Curve),
        other => Err(format!("InterpMode {other} is not one of the record's six modes")),
    }
}

/// The curve in scalar struct property `name` of `track`.
fn curve(space: &ObjectSpace, track: ObjRef, name: &str) -> Result<Curve, String> {
    let Some((v, decl)) = scalar_prop_opt(space, track, name)? else {
        return Err(format!("{name} is missing"));
    };
    if !matches!(decl.kind, PropKind::Struct(_)) {
        return Err(format!("{name} is not a struct"));
    }
    let Some((Value::Array(points), pdecl)) = struct_field_decl(space, v, "Points") else {
        return Err(format!("{name}.Points is not an array"));
    };
    if pdecl.array_dim != 1 {
        return Err(format!("{name}.Points has array_dim {}", pdecl.array_dim));
    }
    let mut keys = Vec::new();
    for p in points.iter() {
        let time = match struct_field_decl(space, p, "InVal") {
            Some((Value::Float(f), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() => *f,
            Some((Value::Float(_), _)) => return Err(format!("{name}: a key's InVal is not finite")),
            _ => return Err(format!("{name}: a key's InVal is not a scalar float")),
        };
        let mode = match field_enum(space, p, "InterpMode") {
            Some(m) => mode_of(&m)?,
            None => return Err(format!("{name}: a key's InterpMode is not an enum byte")),
        };
        keys.push(Key {
            time,
            value: vec3(space, p, "OutVal")?,
            arrive: vec3(space, p, "ArriveTangent")?,
            leave: vec3(space, p, "LeaveTangent")?,
            mode,
        });
    }
    // The record's evaluation assumes keys in time order; a curve out of order is refused, not sorted. Every time,
    // value and tangent is finite by now (review r1 of #436: a NaN time defeats an order check of `<` alone).
    if keys.windows(2).any(|w| w[1].time < w[0].time) {
        return Err(format!("{name}: the keys are not in time order"));
    }
    // The record: method byte 2 is broken-tangent evaluation; read by name, `IMT_UseBrokenTangentEval`.
    let broken = match (struct_field_decl(space, v, "InterpMethod"), field_enum(space, v, "InterpMethod")) {
        (None, _) => false,
        (Some(_), Some(m)) => m == "IMT_UseBrokenTangentEval",
        (Some(_), None) => return Err(format!("{name}.InterpMethod is not an enum byte")),
    };
    Ok(Curve { keys, broken })
}

/// Reads the wrapper-level activation gate of any `InterpTrack` (`NATIVE_KISMET_MATINEE.md`, lines 138-146).
pub fn read_track_gate(space: &ObjectSpace, track: ObjRef) -> Result<TrackGate, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrack the reader refuses: {e}"), RECORD);
    let disabled = optional_bool(space, track, "bDisableTrack", false).map_err(data)?;
    let recording = optional_bool(space, track, "bIsRecording", false).map_err(data)?;
    let active_condition = match enum_name(space, track, "ActiveCondition").map_err(data)?.as_deref() {
        None | Some("ETAC_Always") => ActiveCondition::Always,
        Some("ETAC_GoreEnabled") => ActiveCondition::GoreEnabled,
        Some("ETAC_GoreDisabled") => ActiveCondition::GoreDisabled,
        Some(other) => {
            return Err(NotYet::not_read(format!("an InterpTrack with ActiveCondition {other}"), RECORD));
        }
    };
    let play_direction = match enum_name(space, track, "TrackPlayDirection").map_err(data)?.as_deref() {
        None | Some("ETPD_PlayBoth") => TrackPlayDirection::Both,
        Some("ETPD_PlayOnlyForward") => TrackPlayDirection::OnlyForward,
        Some("ETPD_PlayOnlyReverse") => TrackPlayDirection::OnlyReverse,
        Some(other) => {
            return Err(NotYet::not_read(format!("an InterpTrack with TrackPlayDirection {other}"), RECORD));
        }
    };
    Ok(TrackGate { disabled, recording, active_condition, play_direction })
}

/// Reads movement track `track` (module notes): `Err` with a `NotYet` for what is not supported, or with a data error
/// as a `NotYet` naming the property.
pub fn read_move(space: &ObjectSpace, track: ObjRef) -> Result<MoveTrack, NotYet> {
    read_move_inner(space, track, None)
}

/// Live-play `ParityMode::Off` variant of [`read_move`]: degrades unsupported move-track sub-features
/// (`SubTracks`, `LookupTrack` group keys, `IMR_LookAtGroup`) cleanly with structured diagnostic counts in `skipped`
/// instead of halting world tick 1 (UNVERIFIED in game).
pub fn read_move_live_play(
    space: &ObjectSpace,
    track: ObjRef,
    skipped: &mut ow_core::DetMap<String, usize>,
) -> Result<MoveTrack, NotYet> {
    read_move_inner(space, track, Some(skipped))
}

fn read_move_inner(
    space: &ObjectSpace,
    track: ObjRef,
    mut skipped: Option<&mut ow_core::DetMap<String, usize>>,
) -> Result<MoveTrack, NotYet> {
    let not_yet = |what: String| NotYet::not_read(what, RECORD);
    let data = |e: String| NotYet::not_read(format!("an InterpTrackMove the reader refuses: {e}"), RECORD);
    let use_quat_interpolation = optional_bool(space, track, "bUseQuatInterpolation", false).map_err(data)?;
    if let Some((val, decl)) = scalar_prop_opt(space, track, "SubTracks").map_err(data)? {
        if !matches!(decl.kind, PropKind::Array(_)) {
            return Err(data("SubTracks is not an array".into()));
        }
        if let Value::Array(subs) = val
            && !subs.is_empty()
        {
            if let Some(diag) = skipped.as_deref_mut() {
                crate::world::insert_capped_diag(diag, "InterpTrackMove.SubTracks".to_string(), 1);
            } else {
                return Err(not_yet("an InterpTrackMove with sub-tracks".into()));
            }
        }
    }
    // The lookup track runs beside the keys; a key is a lookup key when its point names a group (not `None`).
    if let Some((look, decl)) = scalar_prop_opt(space, track, "LookupTrack").map_err(data)? {
        if !matches!(decl.kind, PropKind::Struct(_)) {
            return Err(data("LookupTrack is not a scalar struct".into()));
        }
        if let Some((Value::Array(points), _)) = struct_field_decl(space, look, "Points")
            && points.iter().any(|p| match struct_field_decl(space, p, "GroupName") {
                Some((Value::Name(n), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Name) => {
                    space.names.text(*n) != "None"
                }
                _ => true,
            })
        {
            if let Some(diag) = skipped.as_deref_mut() {
                crate::world::insert_capped_diag(diag, "InterpTrackMove.LookupTrack".to_string(), 1);
            } else {
                return Err(not_yet("an InterpTrackMove with lookup keys (a key that names a group)".into()));
            }
        }
    }
    let frame = match enum_name(space, track, "MoveFrame").map_err(data)?.as_deref() {
        Some("IMF_World") => MoveFrame::World,
        Some("IMF_RelativeToInitial") => MoveFrame::RelativeToInitial,
        other => {
            if let Some(diag) = skipped.as_deref_mut() {
                crate::world::insert_capped_diag(diag, format!("InterpTrackMove.MoveFrame({other:?})"), 1);
                MoveFrame::World
            } else {
                return Err(not_yet(format!("an InterpTrackMove with MoveFrame {other:?}")));
            }
        }
    };
    let rot_mode = match enum_name(space, track, "RotMode").map_err(data)?.as_deref() {
        Some("IMR_Keyframed") => RotMode::Keyframed,
        Some("IMR_Ignore") => RotMode::Ignore,
        other => {
            if let Some(diag) = skipped.as_deref_mut() {
                let label = other.unwrap_or("None");
                crate::world::insert_capped_diag(diag, format!("InterpTrackMove.RotMode({label})"), 1);
                RotMode::Ignore
            } else {
                return Err(not_yet(format!("an InterpTrackMove with RotMode {other:?}")));
            }
        }
    };
    let disable_movement = optional_bool(space, track, "bDisableMovement", false).map_err(data)?;
    Ok(MoveTrack {
        position: curve(space, track, "PosTrack").map_err(data)?,
        euler: curve(space, track, "EulerTrack").map_err(data)?,
        frame,
        rot_mode,
        disable_movement,
        use_quat_interpolation,
    })
}

/// Reads an `InterpTrackEvent` (`NATIVE_KISMET_MATINEE.md`, "InterpTrackEvent.UpdateTrack").
pub fn read_event(space: &ObjectSpace, track: ObjRef) -> Result<EventTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackEvent the reader refuses: {e}"), RECORD);
    let mut keys = Vec::new();
    match scalar_prop_opt(space, track, "EventTrack").map_err(data)? {
        None => return Err(data("EventTrack is missing".into())),
        Some((Value::Array(items), decl)) if matches!(decl.kind, PropKind::Array(_)) => {
            for item in items.iter() {
                let time = match struct_field_decl(space, item, "Time") {
                    Some((Value::Float(f), d))
                        if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() =>
                    {
                        *f
                    }
                    Some((Value::Float(_), _)) => return Err(data("EventTrack: a key's Time is not finite".into())),
                    _ => return Err(data("EventTrack: a key's Time is not a scalar float".into())),
                };
                let event_name = match struct_field_decl(space, item, "EventName") {
                    Some((Value::Name(n), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Name) => {
                        space.names.text(*n).into_owned()
                    }
                    _ => return Err(data("EventTrack: a key's EventName is not a scalar name".into())),
                };
                keys.push(EventKey { time, event_name });
            }
        }
        Some((other, _)) => return Err(data(format!("EventTrack holds {}, expected an array", other.kind_name()))),
    }
    let fire_forwards = optional_bool(space, track, "bFireEventsWhenForwards", true).map_err(data)?;
    let fire_backwards = optional_bool(space, track, "bFireEventsWhenBackwards", true).map_err(data)?;
    let fire_jumping_forwards = optional_bool(space, track, "bFireEventsWhenJumpingForwards", false).map_err(data)?;
    Ok(EventTrack { keys, fire_forwards, fire_backwards, fire_jumping_forwards })
}

// ------------------------------------------------------------------------------------------------------ §5.1 Visibility

/// `EVisibilityTrackAction` (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5.1, UNVERIFIED in game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityAction {
    Hide,
    Show,
    Toggle,
}

/// `EVisibilityTrackCondition` (§5.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisibilityCondition {
    Always,
    GoreEnabled,
    GoreDisabled,
}

/// One key of `InterpTrackVisibility.VisibilityTrack`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VisibilityKey {
    pub time: f32,
    pub action: VisibilityAction,
    pub active_condition: VisibilityCondition,
}

/// Decoded `InterpTrackVisibility`.
#[derive(Debug, Clone, PartialEq)]
pub struct VisibilityTrack {
    pub keys: Vec<VisibilityKey>,
    pub fire_forwards: bool,
    pub fire_backwards: bool,
    pub fire_jumping_forwards: bool,
}

/// Runtime instance of a [`VisibilityTrack`]; `LastUpdatePosition` starts at `0.0` (§5.1).
#[derive(Debug, Clone, PartialEq)]
pub struct VisibilityTrackInst {
    pub track: VisibilityTrack,
    pub last_update_position: f32,
    /// `(position, backwards)` when the immediately preceding step actually fired a key sitting right on
    /// `new_pos`, preventing consecutive ticks (or 0-dt hitches) from double-firing an inclusive-window
    /// boundary key (such as `EVTA_Toggle` or a door/shovel visibility cue; `UNVERIFIED` host guard).
    last_fired_boundary: Option<(f32, bool)>,
}

impl VisibilityTrackInst {
    pub fn new(track: VisibilityTrack) -> VisibilityTrackInst {
        VisibilityTrackInst {
            track,
            last_update_position: 0.0,
            last_fired_boundary: None,
        }
    }

    /// Evaluates matching visibility keys for a step to `new_pos` (§5.1) and updates `last_update_position`.
    /// Returns `(action, condition, going_backwards)` in execution order.
    pub fn eval_step(
        &mut self,
        new_pos: f32,
        length: f32,
        reverse: bool,
        playing: bool,
        jump: bool,
        show_gore: bool,
    ) -> Vec<(VisibilityAction, VisibilityCondition, bool)> {
        if !new_pos.is_finite() || !length.is_finite() {
            return Vec::new();
        }
        let last = if self.last_update_position.is_finite() { self.last_update_position } else { 0.0 };
        let safe_length = length.max(0.0);
        let backwards = (playing && reverse) || (jump && !playing && new_pos < last);
        let (mut low, high, dir_flag) = if backwards {
            let l = if new_pos == 0.0 { new_pos - 0.0001 } else { new_pos };
            (l, last, self.track.fire_backwards)
        } else {
            let h = if new_pos == safe_length { new_pos + 0.0001 } else { new_pos };
            (last, h, self.track.fire_forwards)
        };
        let wrapped_low = high < low;
        if wrapped_low {
            low = 0.0;
        }
        let suppress_boundary = !jump && !wrapped_low && self.last_fired_boundary == Some((last, backwards));
        let mut out = Vec::new();
        let mut fired_on_new_pos = false;
        if dir_flag && (!jump || self.track.fire_jumping_forwards) {
            let cond_ok = |c: VisibilityCondition| match c {
                VisibilityCondition::Always => true,
                VisibilityCondition::GoreEnabled => show_gore,
                VisibilityCondition::GoreDisabled => !show_gore,
            };
            if backwards {
                for key in self.track.keys.iter().rev() {
                    if !key.time.is_finite() {
                        continue;
                    }
                    if suppress_boundary && key.time == last {
                        continue;
                    }
                    if low < key.time && key.time <= high && cond_ok(key.active_condition) {
                        out.push((key.action, key.active_condition, true));
                        if key.time == new_pos {
                            fired_on_new_pos = true;
                        }
                    }
                }
            } else {
                for key in &self.track.keys {
                    if !key.time.is_finite() {
                        continue;
                    }
                    if suppress_boundary && key.time == last {
                        continue;
                    }
                    if low <= key.time && key.time <= high && cond_ok(key.active_condition) {
                        out.push((key.action, key.active_condition, false));
                        if key.time == new_pos {
                            fired_on_new_pos = true;
                        }
                    }
                }
            }
        }
        self.last_update_position = new_pos;
        if fired_on_new_pos {
            self.last_fired_boundary = Some((new_pos, backwards));
        } else if jump || new_pos != last {
            self.last_fired_boundary = None;
        }
        out
    }
}

fn field_enum_or_byte(space: &ObjectSpace, v: &Value, name: &str) -> Result<(Option<String>, u8), String> {
    let (val, decl) = struct_field_decl(space, v, name).ok_or_else(|| format!("{name} is missing"))?;
    if decl.array_dim != 1 {
        return Err(format!("{name} has array_dim {}", decl.array_dim));
    }
    let &Value::Byte(b) = val else {
        return Err(format!("{name} holds {}, expected byte", val.kind_name()));
    };
    let name_opt = match decl.kind {
        PropKind::Byte { enum_: Some(e) } => space
            .classes
            .enum_layout(e)
            .and_then(|l| l.values().get(usize::from(b)).map(|n| space.names.text(*n).into_owned())),
        PropKind::Byte { enum_: None } => None,
        _ => return Err(format!("{name} is not a byte property")),
    };
    Ok((name_opt, b))
}

/// Reads an `InterpTrackVisibility` (§5.1).
pub fn read_visibility(space: &ObjectSpace, track: ObjRef) -> Result<VisibilityTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackVisibility the reader refuses: {e}"), TICK1_RECORD);
    let mut keys = Vec::new();
    match scalar_prop_opt(space, track, "VisibilityTrack").map_err(data)? {
        None => {}
        Some((Value::Array(items), decl)) if matches!(decl.kind, PropKind::Array(_)) => {
            for item in items.iter() {
                let time = match struct_field_decl(space, item, "Time") {
                    Some((Value::Float(f), d))
                        if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() =>
                    {
                        *f
                    }
                    Some((Value::Float(_), _)) => return Err(data("VisibilityTrack: Time is not finite".into())),
                    _ => return Err(data("VisibilityTrack: Time is not a scalar float".into())),
                };
                let (act_name, act_b) = field_enum_or_byte(space, item, "Action").map_err(data)?;
                let action = match (act_name.as_deref(), act_b) {
                    (Some("EVTA_Hide"), _) | (None, 0) => VisibilityAction::Hide,
                    (Some("EVTA_Show"), _) | (None, 1) => VisibilityAction::Show,
                    (Some("EVTA_Toggle"), _) | (None, 2) => VisibilityAction::Toggle,
                    (other, b) => return Err(data(format!("VisibilityTrack: unknown Action {other:?} ({b})"))),
                };
                let active_condition = match struct_field_decl(space, item, "ActiveCondition") {
                    None => VisibilityCondition::Always,
                    Some(_) => {
                        let (c_name, c_b) = field_enum_or_byte(space, item, "ActiveCondition").map_err(data)?;
                        match (c_name.as_deref(), c_b) {
                            (Some("EVTC_Always"), _) | (None, 0) => VisibilityCondition::Always,
                            (Some("EVTC_GoreEnabled"), _) | (None, 1) => VisibilityCondition::GoreEnabled,
                            (Some("EVTC_GoreDisabled"), _) | (None, 2) => VisibilityCondition::GoreDisabled,
                            (other, b) => {
                                return Err(data(format!("VisibilityTrack: unknown ActiveCondition {other:?} ({b})")));
                            }
                        }
                    }
                };
                keys.push(VisibilityKey { time, action, active_condition });
            }
        }
        Some((other, _)) => return Err(data(format!("VisibilityTrack holds {}, expected array", other.kind_name()))),
    }
    let fire_forwards = optional_bool(space, track, "bFireEventsWhenForwards", true).map_err(data)?;
    let fire_backwards = optional_bool(space, track, "bFireEventsWhenBackwards", true).map_err(data)?;
    let fire_jumping_forwards = optional_bool(space, track, "bFireEventsWhenJumpingForwards", false).map_err(data)?;
    Ok(VisibilityTrack { keys, fire_forwards, fire_backwards, fire_jumping_forwards })
}

// ------------------------------------------------------------------------------------------------------ §5.2 Toggle

/// `ETrackToggleAction` (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5.2, UNVERIFIED in game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleAction {
    Off,
    On,
    Toggle,
    Trigger,
}

/// One key of `InterpTrackToggle.ToggleTrack`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToggleKey {
    pub time: f32,
    pub action: ToggleAction,
}

/// Decoded `InterpTrackToggle`.
#[derive(Debug, Clone, PartialEq)]
pub struct ToggleTrack {
    pub keys: Vec<ToggleKey>,
    pub fire_forwards: bool,
    pub fire_backwards: bool,
    pub fire_jumping_forwards: bool,
    pub activate_system_each_update: bool,
}

/// Runtime instance of a [`ToggleTrack`].
#[derive(Debug, Clone, PartialEq)]
pub struct ToggleTrackInst {
    pub track: ToggleTrack,
    pub last_update_position: f32,
}

impl ToggleTrackInst {
    /// `InitTrackInst` (§5.2): if `!bFireEventsWhenJumpingForwards`, initializes `LastUpdatePosition = start_position`.
    pub fn new(track: ToggleTrack, start_position: f32) -> ToggleTrackInst {
        let last_update_position = if !track.fire_jumping_forwards { start_position } else { 0.0 };
        ToggleTrackInst { track, last_update_position }
    }

    /// Evaluates the selected toggle key for a step to `new_pos` (§5.2) and updates `last_update_position`.
    /// Returns `Some((action, going_backwards))` for the last matching key in scan order.
    pub fn eval_step(
        &mut self,
        new_pos: f32,
        length: f32,
        reverse: bool,
        playing: bool,
        jump: bool,
    ) -> Option<(ToggleAction, bool)> {
        if !new_pos.is_finite() || !length.is_finite() {
            return None;
        }
        let last = if self.last_update_position.is_finite() { self.last_update_position } else { 0.0 };
        let safe_length = length.max(0.0);
        let backwards = (playing && reverse) || (jump && !playing && new_pos < last);
        let jump_ok = !jump || (self.track.fire_jumping_forwards && !backwards);
        let (mut low, high, dir_flag) = if backwards {
            let l = if new_pos == 0.0 { new_pos - 0.0001 } else { new_pos };
            (l, last, self.track.fire_backwards)
        } else {
            let h = if new_pos == safe_length { new_pos + 0.0001 } else { new_pos };
            (last, h, self.track.fire_forwards)
        };
        if high < low {
            low = 0.0;
        }
        let mut selected = None;
        if dir_flag && jump_ok {
            if backwards {
                for key in self.track.keys.iter().rev() {
                    if key.time.is_finite() && low < key.time && key.time <= high {
                        selected = Some((key.action, true));
                    }
                }
            } else {
                for key in &self.track.keys {
                    if key.time.is_finite() && low <= key.time && key.time < high {
                        selected = Some((key.action, false));
                    }
                }
            }
        }
        self.last_update_position = new_pos;
        selected
    }
}

/// Reads an `InterpTrackToggle` (§5.2).
pub fn read_toggle(space: &ObjectSpace, track: ObjRef) -> Result<ToggleTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackToggle the reader refuses: {e}"), TICK1_RECORD);
    let mut keys = Vec::new();
    match scalar_prop_opt(space, track, "ToggleTrack").map_err(data)? {
        None => {}
        Some((Value::Array(items), decl)) if matches!(decl.kind, PropKind::Array(_)) => {
            for item in items.iter() {
                let time = match struct_field_decl(space, item, "Time") {
                    Some((Value::Float(f), d))
                        if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() =>
                    {
                        *f
                    }
                    Some((Value::Float(_), _)) => return Err(data("ToggleTrack: Time is not finite".into())),
                    _ => return Err(data("ToggleTrack: Time is not a scalar float".into())),
                };
                let (act_name, act_b) = field_enum_or_byte(space, item, "ToggleAction").map_err(data)?;
                let action = match (act_name.as_deref(), act_b) {
                    (Some("ETTA_Off"), _) | (None, 0) => ToggleAction::Off,
                    (Some("ETTA_On"), _) | (None, 1) => ToggleAction::On,
                    (Some("ETTA_Toggle"), _) | (None, 2) => ToggleAction::Toggle,
                    (Some("ETTA_Trigger"), _) | (None, 3) => ToggleAction::Trigger,
                    (other, b) => return Err(data(format!("ToggleTrack: unknown ToggleAction {other:?} ({b})"))),
                };
                keys.push(ToggleKey { time, action });
            }
        }
        Some((other, _)) => return Err(data(format!("ToggleTrack holds {}, expected array", other.kind_name()))),
    }
    let fire_forwards = optional_bool(space, track, "bFireEventsWhenForwards", true).map_err(data)?;
    let fire_backwards = optional_bool(space, track, "bFireEventsWhenBackwards", true).map_err(data)?;
    let fire_jumping_forwards = optional_bool(space, track, "bFireEventsWhenJumpingForwards", false).map_err(data)?;
    let activate_system_each_update = optional_bool(space, track, "bActivateSystemEachUpdate", false).map_err(data)?;
    Ok(ToggleTrack { keys, fire_forwards, fire_backwards, fire_jumping_forwards, activate_system_each_update })
}

// ------------------------------------------------------------------------------------------------------ §5.3 Property tracks

fn float_curve(space: &ObjectSpace, track: ObjRef, name: &str) -> Result<FloatCurve, String> {
    let Some((v, decl)) = scalar_prop_opt(space, track, name)? else {
        return Ok(FloatCurve::default());
    };
    if !matches!(decl.kind, PropKind::Struct(_)) {
        return Err(format!("{name} is not a struct"));
    }
    let Some((Value::Array(points), pdecl)) = struct_field_decl(space, v, "Points") else {
        return Err(format!("{name}.Points is not an array"));
    };
    if pdecl.array_dim != 1 {
        return Err(format!("{name}.Points has array_dim {}", pdecl.array_dim));
    }
    let read_f = |p: &Value, field: &str| -> Result<f32, String> {
        match struct_field_decl(space, p, field) {
            Some((Value::Float(f), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() => {
                Ok(*f)
            }
            Some((Value::Float(_), _)) => Err(format!("{name}: a key's {field} is not finite")),
            _ => Err(format!("{name}: a key's {field} is not a scalar float")),
        }
    };
    let mut keys = Vec::new();
    for p in points.iter() {
        let mode = match field_enum(space, p, "InterpMode") {
            Some(m) => mode_of(&m)?,
            None => return Err(format!("{name}: a key's InterpMode is not an enum byte")),
        };
        keys.push(FloatKey {
            time: read_f(p, "InVal")?,
            value: read_f(p, "OutVal")?,
            arrive: read_f(p, "ArriveTangent")?,
            leave: read_f(p, "LeaveTangent")?,
            mode,
        });
    }
    if keys.windows(2).any(|w| w[1].time < w[0].time) {
        return Err(format!("{name}: the keys are not in time order"));
    }
    let broken = match (struct_field_decl(space, v, "InterpMethod"), field_enum(space, v, "InterpMethod")) {
        (None, _) => false,
        (Some(_), Some(m)) => m == "IMT_UseBrokenTangentEval",
        (Some(_), None) => return Err(format!("{name}.InterpMethod is not an enum byte")),
    };
    Ok(FloatCurve { keys, broken })
}

fn read_property_name(space: &ObjectSpace, track: ObjRef) -> Result<String, String> {
    match scalar_prop_opt(space, track, "PropertyName")? {
        None => Ok(String::new()),
        Some((Value::Name(n), decl)) if matches!(decl.kind, PropKind::Name) => {
            let text = space.names.text(*n);
            Ok(if text == "None" { String::new() } else { text.into_owned() })
        }
        Some((other, _)) => Err(format!("PropertyName holds {}, expected scalar name", other.kind_name())),
    }
}

/// Decoded `InterpTrackFloatProp` (§5.3).
#[derive(Debug, Clone, PartialEq)]
pub struct FloatPropTrack {
    pub property_name: String,
    pub curve: FloatCurve,
}

/// Decoded `InterpTrackVectorProp` (§5.3).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorPropTrack {
    pub property_name: String,
    pub curve: Curve,
}

/// Decoded `InterpTrackColorProp` (§5.3).
#[derive(Debug, Clone, PartialEq)]
pub struct ColorPropTrack {
    pub property_name: String,
    pub curve: Curve,
}

pub fn read_float_prop(space: &ObjectSpace, track: ObjRef) -> Result<FloatPropTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackFloatProp the reader refuses: {e}"), TICK1_RECORD);
    let property_name = read_property_name(space, track).map_err(data)?;
    let curve = float_curve(space, track, "FloatTrack").map_err(data)?;
    Ok(FloatPropTrack { property_name, curve })
}

pub fn read_vector_prop(space: &ObjectSpace, track: ObjRef) -> Result<VectorPropTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackVectorProp the reader refuses: {e}"), TICK1_RECORD);
    let property_name = read_property_name(space, track).map_err(data)?;
    let curve = match scalar_prop_opt(space, track, "VectorTrack").map_err(data)? {
        None => Curve::default(),
        Some(_) => curve(space, track, "VectorTrack").map_err(data)?,
    };
    Ok(VectorPropTrack { property_name, curve })
}

pub fn read_color_prop(space: &ObjectSpace, track: ObjRef) -> Result<ColorPropTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackColorProp the reader refuses: {e}"), TICK1_RECORD);
    let property_name = read_property_name(space, track).map_err(data)?;
    let curve = match scalar_prop_opt(space, track, "VectorTrack").map_err(data)? {
        None => Curve::default(),
        Some(_) => curve(space, track, "VectorTrack").map_err(data)?,
    };
    Ok(ColorPropTrack { property_name, curve })
}

/// sRGB byte `[0..=255]` to linear float (gamma 2.2) for `InterpTrackColorProp` default (§5.3, UNVERIFIED in game).
pub fn srgb_byte_to_linear(b: u8) -> f32 {
    pow_f64(f64::from(b) / 255.0, 2.2) as f32
}

/// Linear float to sRGB byte `[0..=255]` per `NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5.3 (UNVERIFIED in game):
/// `clamp(trunc(pow(max(c, 0), (double)(1.0f / 2.2f)) * 255.0f), 0, 255)`.
pub fn linear_to_srgb_byte(c: f32) -> u8 {
    if !c.is_finite() || c <= 0.0 {
        return 0;
    }
    if c >= 1.0 {
        return 255;
    }
    let gamma = f64::from(1.0f32 / 2.2f32);
    let scaled = pow_f64(f64::from(c), gamma) * f64::from(255.0f32);
    trunc_i32_f64(scaled).clamp(0, 255) as u8
}

// ------------------------------------------------------------------------------------------------------ §5.7 Director

/// One entry of `InterpTrackDirector.CutTrack` (§5.7).
#[derive(Debug, Clone, PartialEq)]
pub struct DirectorCut {
    pub time: f32,
    pub transition_time: f32,
    pub target_cam_group: String,
}

/// Decoded `InterpTrackDirector` (§5.7).
#[derive(Debug, Clone, PartialEq)]
pub struct DirectorTrack {
    pub cuts: Vec<DirectorCut>,
    pub simulate_camera_cuts_on_clients: bool,
}

impl DirectorTrack {
    /// `InterpTrackDirector.GetCutTrackNameAtTime(NewPos)` (§5.7): if `CutTrack` is non-empty and
    /// `new_pos > CutTrack[0].Time`, selects the latest entry with `Time <= new_pos`; otherwise returns the director
    /// group's own name with `transition_time = 0.0`.
    pub fn cut_at_time(&self, new_pos: f32, director_group_name: &str) -> (String, f32) {
        if !new_pos.is_finite() {
            return (director_group_name.to_string(), 0.0);
        }
        let Some(first) = self.cuts.first().filter(|c| c.time.is_finite()) else {
            return (director_group_name.to_string(), 0.0);
        };
        if new_pos <= first.time {
            return (director_group_name.to_string(), 0.0);
        }
        let mut chosen = first;
        for cut in &self.cuts {
            if cut.time.is_finite() && cut.time <= new_pos {
                chosen = cut;
            }
        }
        let transition_time = if chosen.transition_time.is_finite() && chosen.transition_time >= 0.0 {
            chosen.transition_time
        } else {
            0.0
        };
        (chosen.target_cam_group.clone(), transition_time)
    }
}

/// Runtime instance of a [`DirectorTrack`].
#[derive(Debug, Clone, PartialEq)]
pub struct DirectorTrackInst {
    pub track: DirectorTrack,
    pub old_view_target: Option<ObjRef>,
}

impl DirectorTrackInst {
    pub fn new(track: DirectorTrack) -> DirectorTrackInst {
        DirectorTrackInst { track, old_view_target: None }
    }
}

/// Reads an `InterpTrackDirector` (§5.7).
pub fn read_director(space: &ObjectSpace, track: ObjRef) -> Result<DirectorTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackDirector the reader refuses: {e}"), TICK1_RECORD);
    let mut cuts = Vec::new();
    match scalar_prop_opt(space, track, "CutTrack").map_err(data)? {
        None => {}
        Some((Value::Array(items), decl)) if matches!(decl.kind, PropKind::Array(_)) => {
            for item in items.iter() {
                let time = match struct_field_decl(space, item, "Time") {
                    Some((Value::Float(f), d))
                        if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() =>
                    {
                        *f
                    }
                    Some((Value::Float(_), _)) => return Err(data("CutTrack: Time is not finite".into())),
                    _ => return Err(data("CutTrack: Time is not a scalar float".into())),
                };
                let transition_time = match struct_field_decl(space, item, "TransitionTime") {
                    None => 0.0,
                    Some((Value::Float(f), d))
                        if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() =>
                    {
                        *f
                    }
                    Some((Value::Float(_), _)) => return Err(data("CutTrack: TransitionTime is not finite".into())),
                    _ => return Err(data("CutTrack: TransitionTime is not a scalar float".into())),
                };
                let target_cam_group = match struct_field_decl(space, item, "TargetCamGroup") {
                    Some((Value::Name(n), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Name) => {
                        space.names.text(*n).into_owned()
                    }
                    _ => return Err(data("CutTrack: TargetCamGroup is not a scalar name".into())),
                };
                cuts.push(DirectorCut { time, transition_time, target_cam_group });
            }
        }
        Some((other, _)) => return Err(data(format!("CutTrack holds {}, expected array", other.kind_name()))),
    }
    let simulate_camera_cuts_on_clients =
        optional_bool(space, track, "bSimulateCameraCutsOnClients", false).map_err(data)?;
    Ok(DirectorTrack { cuts, simulate_camera_cuts_on_clients })
}

// ------------------------------------------------------------------------------------------------------ Director & Presentation tracks (L6-7)

/// Minimum/maximum clamp bounds for `InterpTrackSlomo` time-dilation scale (UNVERIFIED in game).
pub const SLOMO_MIN_SCALE: f32 = 0.01;
pub const SLOMO_MAX_SCALE: f32 = 10.0;

/// Decoded `Engine.InterpTrackSlomo` (inherits `InterpTrackFloatBase.FloatTrack`; UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct SlomoTrack {
    pub curve: FloatCurve,
}

impl SlomoTrack {
    /// Evaluates the time-dilation scale at `t`, defaulting to `1.0` when empty and clamped to
    /// `[SLOMO_MIN_SCALE, SLOMO_MAX_SCALE]` (UNVERIFIED in game).
    pub fn eval_scale(&self, t: f32) -> f32 {
        let raw = self.curve.eval_or(t, 1.0);
        if raw.is_finite() { raw.clamp(SLOMO_MIN_SCALE, SLOMO_MAX_SCALE) } else { 1.0 }
    }
}

/// Reads an `Engine.InterpTrackSlomo` (`FloatTrack`; UNVERIFIED in game).
pub fn read_slomo(space: &ObjectSpace, track: ObjRef) -> Result<SlomoTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackSlomo the reader refuses: {e}"), TICK1_RECORD);
    let curve = float_curve(space, track, "FloatTrack").map_err(data)?;
    Ok(SlomoTrack { curve })
}

/// Decoded `Engine.InterpTrackFade` (inherits `InterpTrackFloatBase.FloatTrack`; UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct FadeTrack {
    pub curve: FloatCurve,
    pub persist_fade: bool,
}

impl FadeTrack {
    /// Evaluates fade alpha at `t`, defaulting to `0.0` when empty and clamped to `[0.0, 1.0]` (UNVERIFIED in game).
    pub fn eval_alpha(&self, t: f32) -> f32 {
        let raw = self.curve.eval_or(t, 0.0);
        if raw.is_finite() { raw.clamp(0.0, 1.0) } else { 0.0 }
    }
}

/// Reads an `Engine.InterpTrackFade` (`FloatTrack`, optional `bPersistFade`; UNVERIFIED in game).
pub fn read_fade(space: &ObjectSpace, track: ObjRef) -> Result<FadeTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackFade the reader refuses: {e}"), TICK1_RECORD);
    let curve = float_curve(space, track, "FloatTrack").map_err(data)?;
    let persist_fade = optional_bool(space, track, "bPersistFade", false).map_err(data)?;
    Ok(FadeTrack { curve, persist_fade })
}

/// Decoded `Engine.InterpTrackColorScale` (inherits `InterpTrackVectorBase.VectorTrack`; UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct ColorScaleTrack {
    pub curve: Curve,
}

impl ColorScaleTrack {
    /// Evaluates the RGB color scale at `t` (unclamped so HDR flashes above 1.0 pass through), defaulting to
    /// `[1.0, 1.0, 1.0]` when empty or non-finite (UNVERIFIED in game).
    pub fn eval_scale(&self, t: f32) -> [f32; 3] {
        let raw = self.curve.eval_or(t, [1.0, 1.0, 1.0]);
        if raw.iter().all(|v| v.is_finite()) { raw } else { [1.0, 1.0, 1.0] }
    }
}

/// Reads an `Engine.InterpTrackColorScale` (`VectorTrack`; UNVERIFIED in game).
pub fn read_color_scale(space: &ObjectSpace, track: ObjRef) -> Result<ColorScaleTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackColorScale the reader refuses: {e}"), TICK1_RECORD);
    let curve = match scalar_prop_opt(space, track, "VectorTrack").map_err(data)? {
        None => Curve::default(),
        Some(_) => curve(space, track, "VectorTrack").map_err(data)?,
    };
    Ok(ColorScaleTrack { curve })
}

/// One key of `Engine.InterpTrackAnimControl.AnimSeqs` (UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimControlKey {
    pub start_time: f32,
    pub seq_name: String,
    pub start_offset: f32,
    pub end_offset: f32,
    pub play_rate: f32,
    pub looping: bool,
    pub reverse: bool,
}

/// Decoded `Engine.InterpTrackAnimControl` (UNVERIFIED in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnimControlTrack {
    pub keys: Vec<AnimControlKey>,
    pub slot_name: String,
    pub enable_root_motion: bool,
}

impl AnimControlTrack {
    /// Evaluates the active animation key at `t`, returning `(seq_name, time_sec, play_rate, looping)` for the latest
    /// key with `start_time <= t` (UNVERIFIED in game).
    pub fn eval_at(&self, t: f32) -> Option<(&str, f32, f32, bool)> {
        if !t.is_finite() {
            return None;
        }
        let mut chosen: Option<&AnimControlKey> = None;
        for key in &self.keys {
            if key.start_time.is_finite() && key.start_time <= t {
                chosen = Some(key);
            }
        }
        let k = chosen?;
        if k.seq_name.is_empty() || k.seq_name == "None" {
            return None;
        }
        let play_rate = if k.play_rate.is_finite() && k.play_rate > 0.0 { k.play_rate } else { 1.0 };
        let start_offset = if k.start_offset.is_finite() && k.start_offset >= 0.0 { k.start_offset } else { 0.0 };
        let elapsed = (t - k.start_time).max(0.0);
        let time_sec = start_offset + elapsed * play_rate;
        if !time_sec.is_finite() {
            return None;
        }
        Some((k.seq_name.as_str(), time_sec, play_rate, k.looping))
    }
}

fn opt_struct_float(space: &ObjectSpace, v: &Value, field: &str, default: f32) -> Result<f32, String> {
    match struct_field_decl(space, v, field) {
        None => Ok(default),
        Some((Value::Float(f), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() => Ok(*f),
        Some((Value::Float(_), _)) => Err(format!("{field} is not finite")),
        Some(_) => Err(format!("{field} is not a scalar float")),
    }
}

fn opt_struct_bool(space: &ObjectSpace, v: &Value, field: &str, default: bool) -> Result<bool, String> {
    match struct_field_decl(space, v, field) {
        None => Ok(default),
        Some((Value::Bool(b), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Bool) => Ok(*b),
        Some(_) => Err(format!("{field} is not a scalar bool")),
    }
}

/// Reads an `Engine.InterpTrackAnimControl` (`AnimSeqs`, optional `SlotName`, `bEnableRootMotion`; UNVERIFIED in game).
pub fn read_anim_control(space: &ObjectSpace, track: ObjRef) -> Result<AnimControlTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackAnimControl the reader refuses: {e}"), TICK1_RECORD);
    let enable_root_motion = optional_bool(space, track, "bEnableRootMotion", false).map_err(data)?;
    let slot_name = match scalar_prop_opt(space, track, "SlotName").map_err(data)? {
        None => String::new(),
        Some((Value::Name(n), decl)) if matches!(decl.kind, PropKind::Name) => {
            let text = space.names.text(*n);
            if text == "None" { String::new() } else { text.into_owned() }
        }
        Some((Value::Str(s), decl)) if matches!(decl.kind, PropKind::Str) => s.to_string(),
        Some((other, _)) => return Err(data(format!("SlotName holds {}, expected name or str", other.kind_name()))),
    };
    let mut keys = Vec::new();
    match scalar_prop_opt(space, track, "AnimSeqs").map_err(data)? {
        None => {}
        Some((Value::Array(items), decl)) if matches!(decl.kind, PropKind::Array(_)) => {
            for item in items.iter() {
                let start_time = match struct_field_decl(space, item, "StartTime") {
                    Some((Value::Float(f), d))
                        if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() =>
                    {
                        *f
                    }
                    Some((Value::Float(_), _)) => return Err(data("AnimSeqs: StartTime is not finite".into())),
                    _ => return Err(data("AnimSeqs: StartTime is not a scalar float".into())),
                };
                let seq_name = match struct_field_decl(space, item, "AnimSeqName") {
                    Some((Value::Name(n), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Name) => {
                        let text = space.names.text(*n);
                        if text == "None" { String::new() } else { text.into_owned() }
                    }
                    Some((Value::Str(s), d)) if d.array_dim == 1 && matches!(d.kind, PropKind::Str) => s.to_string(),
                    _ => return Err(data("AnimSeqs: AnimSeqName is not a scalar name or str".into())),
                };
                let start_offset = opt_struct_float(space, item, "AnimStartOffset", 0.0).map_err(data)?;
                let end_offset = opt_struct_float(space, item, "AnimEndOffset", 0.0).map_err(data)?;
                let play_rate = opt_struct_float(space, item, "AnimPlayRate", 1.0).map_err(data)?;
                let looping = opt_struct_bool(space, item, "bLooping", false).map_err(data)?;
                let reverse = opt_struct_bool(space, item, "bReverse", false).map_err(data)?;
                keys.push(AnimControlKey {
                    start_time,
                    seq_name,
                    start_offset,
                    end_offset,
                    play_rate,
                    looping,
                    reverse,
                });
            }
        }
        Some((other, _)) => return Err(data(format!("AnimSeqs holds {}, expected array", other.kind_name()))),
    }
    Ok(AnimControlTrack { keys, slot_name, enable_root_motion })
}

/// One key of `Engine.InterpTrackAkEvent.AkEvents` (UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct AkEventKey {
    pub time: f32,
    pub event_name: String,
}

/// Decoded `Engine.InterpTrackAkEvent` (UNVERIFIED in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AkEventTrack {
    pub keys: Vec<AkEventKey>,
}

/// Runtime instance of an [`AkEventTrack`], edge-triggering on half-open intervals like [`EventTrackInst`]
/// (`NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md` §5.5, UNVERIFIED in game).
#[derive(Debug, Clone, PartialEq)]
pub struct AkEventTrackInst {
    pub track: AkEventTrack,
    pub last_update_position: f32,
}

impl AkEventTrackInst {
    pub fn new(track: AkEventTrack, start_position: f32) -> AkEventTrackInst {
        AkEventTrackInst { track, last_update_position: start_position }
    }

    /// Evaluates fired `(time_sec, event_name)` triggers on a step to `new_pos` using the same half-open interval
    /// semantics as [`EventTrackInst::eval_step`] (skipping firing when `jump` is true per §5.5) and updates
    /// `last_update_position`.
    pub fn eval_step(
        &mut self,
        new_pos: f32,
        length: f32,
        reverse: bool,
        playing: bool,
        jump: bool,
    ) -> Vec<(f32, String)> {
        if !new_pos.is_finite() || !length.is_finite() {
            return Vec::new();
        }
        let last = if self.last_update_position.is_finite() { self.last_update_position } else { 0.0 };
        if jump {
            self.last_update_position = new_pos;
            return Vec::new();
        }
        let safe_length = length.max(0.0);
        let backwards = reverse || (!playing && new_pos < last);
        let mut fired = Vec::new();
        if !backwards {
            let end = if new_pos >= safe_length { new_pos + 0.0001 } else { new_pos };
            for key in &self.track.keys {
                if key.time.is_finite() && !key.event_name.is_empty() && last <= key.time && key.time < end {
                    fired.push((key.time, key.event_name.clone()));
                }
            }
        } else {
            let start = if new_pos <= 0.0 { -0.0001 } else { new_pos };
            for key in &self.track.keys {
                if key.time.is_finite() && !key.event_name.is_empty() && start < key.time && key.time <= last {
                    fired.push((key.time, key.event_name.clone()));
                }
            }
        }
        self.last_update_position = new_pos;
        fired
    }
}

fn ak_event_name(space: &ObjectSpace, val: &Value) -> Result<String, String> {
    match val {
        Value::Object(None) => Ok(String::new()),
        Value::Object(Some(ev)) => {
            if let Ok(Some((Value::Name(n), decl))) = scalar_prop_opt(space, *ev, "WwiseName")
                && matches!(decl.kind, PropKind::Name)
            {
                let text = space.names.text(*n);
                if text != "None" && !text.is_empty() {
                    return Ok(text.into_owned());
                }
            } else if let Ok(Some((Value::Str(s), decl))) = scalar_prop_opt(space, *ev, "WwiseName")
                && matches!(decl.kind, PropKind::Str)
                && !s.is_empty()
            {
                return Ok(s.to_string());
            }
            let obj = space.heap.get(*ev).map_err(|e| format!("AkEvents.Event: {e}"))?;
            Ok(space.names.text(obj.name).into_owned())
        }
        Value::Name(n) => {
            let text = space.names.text(*n);
            Ok(if text == "None" { String::new() } else { text.into_owned() })
        }
        Value::Str(s) => Ok(s.to_string()),
        other => Err(format!("AkEvents: Event holds {}, expected object/name/str", other.kind_name())),
    }
}

/// Reads an `Engine.InterpTrackAkEvent` (`AkEvents`; UNVERIFIED in game).
pub fn read_ak_event(space: &ObjectSpace, track: ObjRef) -> Result<AkEventTrack, NotYet> {
    let data = |e: String| NotYet::not_read(format!("an InterpTrackAkEvent the reader refuses: {e}"), TICK1_RECORD);
    let mut keys = Vec::new();
    match scalar_prop_opt(space, track, "AkEvents").map_err(data)? {
        None => {}
        Some((Value::Array(items), decl)) if matches!(decl.kind, PropKind::Array(_)) => {
            for item in items.iter() {
                let time = match struct_field_decl(space, item, "Time") {
                    Some((Value::Float(f), d))
                        if d.array_dim == 1 && matches!(d.kind, PropKind::Float) && f.is_finite() =>
                    {
                        *f
                    }
                    Some((Value::Float(_), _)) => return Err(data("AkEvents: Time is not finite".into())),
                    _ => return Err(data("AkEvents: Time is not a scalar float".into())),
                };
                let event_name = match struct_field_decl(space, item, "Event") {
                    None => String::new(),
                    Some((v, d)) if d.array_dim == 1 => ak_event_name(space, v).map_err(data)?,
                    Some((_, d)) => return Err(data(format!("AkEvents: Event has array_dim {}", d.array_dim))),
                };
                keys.push(AkEventKey { time, event_name });
            }
        }
        Some((other, _)) => return Err(data(format!("AkEvents holds {}, expected array", other.kind_name()))),
    }
    Ok(AkEventTrack { keys })
}

/// Decoded `Engine.InterpTrackFloatMaterialParam` (`ParamName`, `FloatTrack`; UNVERIFIED in game).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FloatMaterialParamTrack {
    pub param_name: String,
    pub curve: FloatCurve,
}

/// Reads an `Engine.InterpTrackFloatMaterialParam` (`ParamName`, `FloatTrack`; UNVERIFIED in game).
pub fn read_float_material_param(space: &ObjectSpace, track: ObjRef) -> Result<FloatMaterialParamTrack, NotYet> {
    let data = |e: String| {
        NotYet::not_read(format!("an InterpTrackFloatMaterialParam the reader refuses: {e}"), TICK1_RECORD)
    };
    let param_name = match scalar_prop_opt(space, track, "ParamName").map_err(data)? {
        None => String::new(),
        Some((Value::Name(n), decl)) if matches!(decl.kind, PropKind::Name) => {
            let text = space.names.text(*n);
            if text == "None" { String::new() } else { text.into_owned() }
        }
        Some((Value::Str(s), decl)) if matches!(decl.kind, PropKind::Str) => s.to_string(),
        Some((other, _)) => return Err(data(format!("ParamName holds {}, expected name or str", other.kind_name()))),
    };
    let curve = float_curve(space, track, "FloatTrack").map_err(data)?;
    Ok(FloatMaterialParamTrack { param_name, curve })
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod l6_7_tests {
    use super::*;
    use ow_object::heap::Origin;
    use ow_object::ids::ClassId;
    use ow_object::layout::PropertyDecl;

    fn define_struct(space: &mut ObjectSpace, path: &str, fields: &[(&str, PropKind)]) -> ow_object::ids::StructId {
        let decls = fields.iter().map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone())).collect();
        space.classes.define_struct(path, None, decls).unwrap()
    }

    fn define_class(
        space: &mut ObjectSpace,
        path: &str,
        parent: Option<ClassId>,
        fields: &[(&str, PropKind)],
    ) -> ClassId {
        let decls = fields.iter().map(|(n, k)| PropertyDecl::new(space.names.intern(n), k.clone())).collect();
        space.classes.define(path, parent, decls).unwrap()
    }

    fn write_prop(space: &mut ObjectSpace, o: ObjRef, name: &str, val: Value) {
        let cls = space.heap.get(o).unwrap().class;
        let p = space.prop(cls, name).unwrap();
        space.write(o, PropAddr::scalar(p), val).unwrap();
    }

    #[test]
    fn slomo_fade_color_scale_eval_curves_and_clamps() {
        let slomo = SlomoTrack {
            curve: FloatCurve {
                keys: vec![
                    FloatKey { time: 0.0, value: 1.0, arrive: 0.0, leave: 0.0, mode: Mode::Constant },
                    FloatKey { time: 2.0, value: 0.10, arrive: 0.0, leave: 0.0, mode: Mode::Constant },
                    FloatKey { time: 3.0, value: 0.0, arrive: 0.0, leave: 0.0, mode: Mode::Constant },
                    FloatKey { time: 4.0, value: 50.0, arrive: 0.0, leave: 0.0, mode: Mode::Constant },
                ],
                broken: false,
            },
        };
        assert_eq!(slomo.eval_scale(1.0), 1.0);
        assert!((slomo.eval_scale(2.5) - 0.10).abs() < 1e-6);
        assert_eq!(slomo.eval_scale(3.5), SLOMO_MIN_SCALE);
        assert_eq!(slomo.eval_scale(4.5), SLOMO_MAX_SCALE);
        assert_eq!(SlomoTrack { curve: FloatCurve::default() }.eval_scale(0.0), 1.0);

        let fade = FadeTrack {
            curve: FloatCurve {
                keys: vec![
                    FloatKey { time: 0.0, value: 1.0, arrive: 0.0, leave: 0.0, mode: Mode::Linear },
                    FloatKey { time: 2.0, value: 0.0, arrive: 0.0, leave: 0.0, mode: Mode::Linear },
                ],
                broken: false,
            },
            persist_fade: true,
        };
        assert!((fade.eval_alpha(1.0) - 0.5).abs() < 1e-6);
        assert_eq!(FadeTrack { curve: FloatCurve::default(), persist_fade: false }.eval_alpha(0.0), 0.0);

        let color_scale = ColorScaleTrack {
            curve: Curve {
                keys: vec![
                    Key { time: 0.0, value: [1.0, 1.0, 1.0], arrive: [0.0; 3], leave: [0.0; 3], mode: Mode::Constant },
                    Key { time: 1.0, value: [3.0, 3.0, 3.0], arrive: [0.0; 3], leave: [0.0; 3], mode: Mode::Constant },
                ],
                broken: false,
            },
        };
        assert_eq!(color_scale.eval_scale(0.5), [1.0, 1.0, 1.0]);
        assert_eq!(color_scale.eval_scale(1.0), [3.0, 3.0, 3.0]);
        assert_eq!(ColorScaleTrack { curve: Curve::default() }.eval_scale(0.0), [1.0, 1.0, 1.0]);
    }

    #[test]
    fn anim_control_and_ak_event_interval_semantics() {
        let anim = AnimControlTrack {
            keys: vec![
                AnimControlKey {
                    start_time: 1.0,
                    seq_name: "Synth_Intro".into(),
                    start_offset: 0.25,
                    end_offset: 0.0,
                    play_rate: 2.0,
                    looping: true,
                    reverse: false,
                },
                AnimControlKey {
                    start_time: 4.0,
                    seq_name: "Synth_Roar".into(),
                    start_offset: 0.0,
                    end_offset: 0.0,
                    play_rate: 1.0,
                    looping: false,
                    reverse: false,
                },
            ],
            slot_name: "MatineeSlot".into(),
            enable_root_motion: false,
        };
        assert_eq!(anim.eval_at(0.5), None);
        let (seq, t, rate, looping) = anim.eval_at(1.5).unwrap();
        assert_eq!((seq, rate, looping), ("Synth_Intro", 2.0, true));
        assert!((t - 1.25).abs() < 1e-6);
        let (seq2, t2, rate2, looping2) = anim.eval_at(4.25).unwrap();
        assert_eq!((seq2, rate2, looping2), ("Synth_Roar", 1.0, false));
        assert!((t2 - 0.25).abs() < 1e-6);

        let mut ak = AkEventTrackInst::new(
            AkEventTrack {
                keys: vec![
                    AkEventKey { time: 0.0, event_name: "Cue_Start".into() },
                    AkEventKey { time: 1.0, event_name: "Cue_Mid".into() },
                    AkEventKey { time: 2.0, event_name: "Cue_End".into() },
                ],
            },
            0.0,
        );
        // Half-open [0.0, 1.0) fires Cue_Start only, not Cue_Mid.
        assert_eq!(ak.eval_step(1.0, 2.0, false, true, false), vec![(0.0, "Cue_Start".into())]);
        // Jump suppresses audio triggers while advancing last_update_position.
        assert!(ak.eval_step(1.5, 2.0, false, true, true).is_empty());
        // Reaching length=2.0 nudges end by +0.0001 so Cue_End fires once.
        assert_eq!(ak.eval_step(2.0, 2.0, false, true, false), vec![(2.0, "Cue_End".into())]);
        // Reverse step from 2.0 -> 0.5 fires Cue_Mid on (0.5, 2.0] (Wait: Cue_End at 2.0 is also <= 2.0).
        let rev = ak.eval_step(0.5, 2.0, true, true, false);
        assert_eq!(rev, vec![(1.0, "Cue_Mid".into()), (2.0, "Cue_End".into())]);
    }

    #[test]
    fn readers_decode_synthetic_director_and_presentation_tracks() {
        let mut space = ObjectSpace::new();
        let mode_enum = space
            .classes
            .define_enum(
                "Core.Object.EInterpCurveMode",
                [
                    "CIM_Linear",
                    "CIM_CurveAuto",
                    "CIM_Constant",
                    "CIM_CurveUser",
                    "CIM_CurveBreak",
                    "CIM_CurveAutoClamped",
                ]
                .into_iter()
                .map(|s| space.names.intern(s))
                .collect(),
            )
            .unwrap();
        let obj_cls = define_class(&mut space, "Core.Object", None, &[]);
        let any_obj = PropKind::Object { class: obj_cls };
        let vec_ty = define_struct(&mut space, "Core.Object.Vector", &[
            ("X", PropKind::Float),
            ("Y", PropKind::Float),
            ("Z", PropKind::Float),
        ]);
        let fpt_ty = define_struct(&mut space, "Core.Object.InterpCurvePointFloat", &[
            ("InVal", PropKind::Float),
            ("OutVal", PropKind::Float),
            ("ArriveTangent", PropKind::Float),
            ("LeaveTangent", PropKind::Float),
            ("InterpMode", PropKind::Byte { enum_: Some(mode_enum) }),
        ]);
        let fcv_ty = define_struct(&mut space, "Core.Object.InterpCurveFloat", &[
            ("Points", PropKind::Array(Box::new(PropKind::Struct(fpt_ty)))),
        ]);
        let vpt_ty = define_struct(&mut space, "Core.Object.InterpCurvePointVector", &[
            ("InVal", PropKind::Float),
            ("OutVal", PropKind::Struct(vec_ty)),
            ("ArriveTangent", PropKind::Struct(vec_ty)),
            ("LeaveTangent", PropKind::Struct(vec_ty)),
            ("InterpMode", PropKind::Byte { enum_: Some(mode_enum) }),
        ]);
        let vcv_ty = define_struct(&mut space, "Core.Object.InterpCurveVector", &[
            ("Points", PropKind::Array(Box::new(PropKind::Struct(vpt_ty)))),
        ]);
        let anim_key_ty = define_struct(&mut space, "Engine.InterpTrackAnimControl.AnimControlTrackKey", &[
            ("StartTime", PropKind::Float),
            ("AnimSeqName", PropKind::Name),
            ("AnimStartOffset", PropKind::Float),
            ("AnimPlayRate", PropKind::Float),
            ("bLooping", PropKind::Bool),
        ]);
        let ak_key_ty = define_struct(&mut space, "Engine.InterpTrackAkEvent.AkEventTrackKey", &[
            ("Time", PropKind::Float),
            ("Event", any_obj.clone()),
        ]);

        let slomo_cls = define_class(&mut space, "Engine.InterpTrackSlomo", Some(obj_cls), &[
            ("FloatTrack", PropKind::Struct(fcv_ty)),
        ]);
        let fade_cls = define_class(&mut space, "Engine.InterpTrackFade", Some(obj_cls), &[
            ("FloatTrack", PropKind::Struct(fcv_ty)),
            ("bPersistFade", PropKind::Bool),
        ]);
        let cs_cls = define_class(&mut space, "Engine.InterpTrackColorScale", Some(obj_cls), &[
            ("VectorTrack", PropKind::Struct(vcv_ty)),
        ]);
        let fmp_cls = define_class(&mut space, "Engine.InterpTrackFloatMaterialParam", Some(obj_cls), &[
            ("ParamName", PropKind::Name),
            ("FloatTrack", PropKind::Struct(fcv_ty)),
        ]);
        let anim_cls = define_class(&mut space, "Engine.InterpTrackAnimControl", Some(obj_cls), &[
            ("AnimSeqs", PropKind::Array(Box::new(PropKind::Struct(anim_key_ty)))),
            ("bEnableRootMotion", PropKind::Bool),
        ]);
        let ak_cls = define_class(&mut space, "Engine.InterpTrackAkEvent", Some(obj_cls), &[
            ("AkEvents", PropKind::Array(Box::new(PropKind::Struct(ak_key_ty)))),
        ]);
        let ak_asset_cls = define_class(&mut space, "Engine.AkEvent", Some(obj_cls), &[
            ("WwiseName", PropKind::Str),
        ]);

        let mk_fcurve = |keys: &[(f32, f32)]| {
            let pts = keys
                .iter()
                .map(|&(t, v)| {
                    Value::structure(fpt_ty, vec![
                        Value::Float(t),
                        Value::Float(v),
                        Value::Float(0.0),
                        Value::Float(0.0),
                        Value::Byte(0),
                    ])
                })
                .collect();
            Value::structure(fcv_ty, vec![Value::array(pts)])
        };
        let mk_vec = |v: [f32; 3]| Value::structure(vec_ty, vec![Value::Float(v[0]), Value::Float(v[1]), Value::Float(v[2])]);
        let mk_vcurve = |keys: &[(f32, [f32; 3])]| {
            let pts = keys
                .iter()
                .map(|&(t, v)| {
                    Value::structure(vpt_ty, vec![
                        Value::Float(t),
                        mk_vec(v),
                        mk_vec([0.0; 3]),
                        mk_vec([0.0; 3]),
                        Value::Byte(0),
                    ])
                })
                .collect();
            Value::structure(vcv_ty, vec![Value::array(pts)])
        };

        let slomo_o = space.alloc(slomo_cls, "Slomo_0", None, Origin::Runtime).unwrap();
        write_prop(&mut space, slomo_o, "FloatTrack", mk_fcurve(&[(0.0, 0.10)]));
        assert!((read_slomo(&space, slomo_o).unwrap().eval_scale(0.0) - 0.10).abs() < 1e-6);

        let fade_o = space.alloc(fade_cls, "Fade_0", None, Origin::Runtime).unwrap();
        write_prop(&mut space, fade_o, "FloatTrack", mk_fcurve(&[(0.0, 0.75)]));
        write_prop(&mut space, fade_o, "bPersistFade", Value::Bool(true));
        let fade = read_fade(&space, fade_o).unwrap();
        assert!(fade.persist_fade);
        assert!((fade.eval_alpha(0.0) - 0.75).abs() < 1e-6);

        let cs_o = space.alloc(cs_cls, "ColorScale_0", None, Origin::Runtime).unwrap();
        write_prop(&mut space, cs_o, "VectorTrack", mk_vcurve(&[(0.0, [3.0, 3.0, 3.0])]));
        assert_eq!(read_color_scale(&space, cs_o).unwrap().eval_scale(0.0), [3.0, 3.0, 3.0]);

        let fmp_o = space.alloc(fmp_cls, "Fmp_0", None, Origin::Runtime).unwrap();
        let pname = space.names.intern("p_fade");
        write_prop(&mut space, fmp_o, "ParamName", Value::Name(pname));
        write_prop(&mut space, fmp_o, "FloatTrack", mk_fcurve(&[(0.0, 0.0), (1.0, 1.0)]));
        let fmp = read_float_material_param(&space, fmp_o).unwrap();
        assert_eq!(fmp.param_name, "p_fade");
        assert!((fmp.curve.eval_or(0.5, 0.0) - 0.5).abs() < 1e-6);

        let anim_o = space.alloc(anim_cls, "Anim_0", None, Origin::Runtime).unwrap();
        let seq_n = space.names.intern("Seq_Wave");
        let akey = Value::structure(anim_key_ty, vec![
            Value::Float(0.2),
            Value::Name(seq_n),
            Value::Float(0.1),
            Value::Float(1.5),
            Value::Bool(true),
        ]);
        write_prop(&mut space, anim_o, "AnimSeqs", Value::array(vec![akey]));
        let anim = read_anim_control(&space, anim_o).unwrap();
        assert_eq!(anim.keys.len(), 1);
        assert_eq!(anim.keys[0].seq_name, "Seq_Wave");

        let ak_asset = space.alloc(ak_asset_cls, "Ak_Synth_Cue", None, Origin::Runtime).unwrap();
        write_prop(&mut space, ak_asset, "WwiseName", Value::Str("Play_Synth_Cue".into()));
        let ak_o = space.alloc(ak_cls, "Ak_0", None, Origin::Runtime).unwrap();
        let ak_key = Value::structure(ak_key_ty, vec![Value::Float(0.4), Value::Object(Some(ak_asset))]);
        write_prop(&mut space, ak_o, "AkEvents", Value::array(vec![ak_key]));
        let ak = read_ak_event(&space, ak_o).unwrap();
        assert_eq!(ak.keys, vec![AkEventKey { time: 0.4, event_name: "Play_Synth_Cue".into() }]);
    }
}
