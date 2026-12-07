//! Owner: lane H-MATINEE (extended by lane H-WORLD-TICK1). Matinee tracks (`InterpTrackMove`, `InterpTrackEvent`,
//! and the `InterpTrack` wrapper gate) read by property name, with curve evaluation, move-frame pose composition,
//! and event-key interval evaluation from `NATIVE_KISMET_MATINEE.md`.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Decisions:
//! `docs/decisions/2026-11/2026-11-19-53-*`, `docs/decisions/2026-12/2026-12-07-NNN-*`.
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
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;

use crate::frame::{Affine, ToEngine, fits_f32, normalize_axis, rotator_axes, rotator_from_engine, to_f32};

/// The record this module implements from.
pub const RECORD: &str = "NATIVE_KISMET_MATINEE.md";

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
    /// The curve at time `t` (module notes).
    pub fn eval(&self, t: f32) -> [f32; 3] {
        let (Some(first), Some(last)) = (self.keys.first(), self.keys.last()) else {
            return [0.0; 3];
        };
        if self.keys.len() == 1 || t <= first.time {
            return first.value;
        }
        if t >= last.time {
            return last.value;
        }
        let i = self.keys.iter().position(|k| t < k.time).unwrap_or(self.keys.len() - 1);
        let (a, b) = (&self.keys[i - 1], &self.keys[i]);
        let dt = b.time - a.time;
        if dt <= 0.0 {
            return a.value;
        }
        let s = (t - a.time) / dt;
        match a.mode {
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

/// A movement track, read (module notes).
#[derive(Debug, Clone, PartialEq)]
pub struct MoveTrack {
    pub position: Curve,
    pub euler: Curve,
    pub frame: MoveFrame,
    pub rot_mode: RotMode,
    pub disable_movement: bool,
}

impl MoveTrack {
    /// The keyed location (uu) and rotation at time `t`, before the move frame (module notes). `bDisableMovement`
    /// evaluates at time 0.
    pub fn key_pose(&self, t: f32) -> ([f32; 3], Rotator) {
        let t = if self.disable_movement { 0.0 } else { t };
        let location = self.position.eval(t);
        let e = self.euler.eval(t);
        let units = |deg: f32| ow_core::num::trunc_i32_f64(f64::from(deg * 65536.0 / 360.0));
        (location, Rotator::new(units(e[1]), units(e[2]), units(e[0])))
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
        let last = self.last_update_position;
        let backwards = reverse || (jump && !playing && new_pos < last);
        let mut fired = Vec::new();
        if !backwards {
            let allowed = if jump { self.track.fire_jumping_forwards } else { self.track.fire_forwards };
            if allowed {
                let end = if new_pos >= length { new_pos + 0.0001 } else { new_pos };
                for key in &self.track.keys {
                    if last <= key.time && key.time < end {
                        fired.push(key.event_name.clone());
                    }
                }
            }
        } else {
            let allowed = !jump && self.track.fire_backwards;
            if allowed {
                let start = if new_pos <= 0.0 { -0.0001 } else { new_pos };
                for key in &self.track.keys {
                    if start < key.time && key.time <= last {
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
    let not_yet = |what: String| NotYet::not_read(what, RECORD);
    let data = |e: String| NotYet::not_read(format!("an InterpTrackMove the reader refuses: {e}"), RECORD);
    if optional_bool(space, track, "bUseQuatInterpolation", false).map_err(data)? {
        return Err(not_yet("an InterpTrackMove with quaternion interpolation".into()));
    }
    if let Some((val, decl)) = scalar_prop_opt(space, track, "SubTracks").map_err(data)? {
        if !matches!(decl.kind, PropKind::Array(_)) {
            return Err(data("SubTracks is not an array".into()));
        }
        if let Value::Array(subs) = val
            && !subs.is_empty()
        {
            return Err(not_yet("an InterpTrackMove with sub-tracks".into()));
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
            return Err(not_yet("an InterpTrackMove with lookup keys (a key that names a group)".into()));
        }
    }
    let frame = match enum_name(space, track, "MoveFrame").map_err(data)?.as_deref() {
        Some("IMF_World") => MoveFrame::World,
        Some("IMF_RelativeToInitial") => MoveFrame::RelativeToInitial,
        other => return Err(not_yet(format!("an InterpTrackMove with MoveFrame {other:?}"))),
    };
    let rot_mode = match enum_name(space, track, "RotMode").map_err(data)?.as_deref() {
        Some("IMR_Keyframed") => RotMode::Keyframed,
        Some("IMR_Ignore") => RotMode::Ignore,
        other => return Err(not_yet(format!("an InterpTrackMove with RotMode {other:?}"))),
    };
    let disable_movement = optional_bool(space, track, "bDisableMovement", false).map_err(data)?;
    Ok(MoveTrack {
        position: curve(space, track, "PosTrack").map_err(data)?,
        euler: curve(space, track, "EulerTrack").map_err(data)?,
        frame,
        rot_mode,
        disable_movement,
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

#[cfg(test)]
mod tests;
