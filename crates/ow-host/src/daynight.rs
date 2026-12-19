//! Real cooked UE3 Pandora Day/Night Matinee decoder and evaluator (Lane PERF-1).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Outdoor lighting sublevels (`*_Light.upk`) drive Pandora's Day/Night lighting through a cooked
//! `Engine.InterpData` Matinee sequence whose `Engine.InterpGroup` children (`DirectionalLight`,
//! `SkyLight`, `Fog`, `SkyColor`) hold `Engine.InterpTrackColorProp`, `Engine.InterpTrackFloatProp`,
//! and `Engine.InterpTrackFloatMaterialParam` tracks. Every track is decoded dynamically at runtime
//! from the installed packages via `ow_package::props::read_tagged` using a scoped [`ArrayTyper`]
//! (no hardcoded keyframe payloads, no invented offsets).
//!
//! **Color space:** UE3 `InterpTrackColorProp` stores linear RGB floats in
//! `VectorTrack.Points[].OutVal` (`X=R, Y=G, Z=B`), matching `NATIVE_HOST_TICK1_PHYSICS_AND_MATINEE.md`
//! section 5.3 and empirically confirmed against the live `Borderlands2.exe` `Glacial_P` capture
//! (2026-12-15) where `FLinearColor -> FColor` (`pow(c, 1/2.2) * 255`) reproduces the live
//! directional light and sky light colours.
//!
//! **Verification status:**
//! - `Glacial_P` opening lighting driven by `Glacial_Light`'s `InterpData` at the twilight /
//!   early-morning window (~0.36 of cycle duration under linear curve evaluation, matching live
//!   cool-blue sun, deep-blue sky, and `Fog` brightness/start distance) was confirmed in the
//!   2026-12-15 `Borderlands2.exe` `bl-sdk` session.
//! - Cubic Hermite evaluation (`ArriveTangent` / `LeaveTangent` / `InterpMode`, matching
//!   `crates/ow-host/src/world/matinee/track.rs`), live runtime progression rate, and initial
//!   cycle times on maps other than `Glacial_P` remain **UNVERIFIED** in the running game.

use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropValue};

use crate::lighting::{HeightFog, SceneLights};
use crate::scene::Scene;

/// Fallback cycle duration (seconds) when `InterpData.InterpLength` and all keyframe times are `<= 0`.
const FALLBACK_CYCLE_DURATION: f32 = 1.0;

/// Normalized cycle position (`t / duration`) for `Glacial_P`'s opening twilight/early-morning
/// arctic lighting, confirmed against live `Borderlands2.exe` (`bl-sdk` session, 2026-12-15).
pub const GLACIAL_INITIAL_CYCLE_FRACTION: f32 = 0.36;

/// Normalized cycle position (`t / duration`) for `SouthernShelf_P`'s crisp sunlit daytime anchor
/// on `SouthernShelf_Light`'s 200 s Day/Night Matinee cycle (**UNVERIFIED**).
pub const SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION: f32 = 0.0;

/// Default normalized cycle position (`t / duration`) for `Sanctuary_P` and other sunlit maps
/// (`0.0` preserves Sanctuary's crisp daytime lighting at frame 0 while allowing live progression;
/// **UNVERIFIED**).
pub const DEFAULT_DAYTIME_CYCLE_FRACTION: f32 = 0.0;

/// Default real-time duration (seconds) of one full Pandora day/night Matinee cycle in `--play`
/// (`24 minutes = 1440 s`, **UNVERIFIED** host pacing stand-in; never mutates simulation state).
pub const DEFAULT_PANDORA_DAY_REAL_SECONDS: f32 = 24.0 * 60.0;

/// Scoped `ArrayTyper` for UE3 Matinee `InterpData`, `InterpGroup`, and `InterpTrack*` tagged
/// property streams. Unknown arrays remain `PropValue::Raw` without failing.
struct DayNightArrayTyper;

impl ArrayTyper for DayNightArrayTyper {
    fn element(&self, scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "InterpGroups" | "InterpTracks" => Some(ElementType::Object),
            "EventTrack" => Some(ElementType::Struct("EventTrackKey".to_string())),
            "Points" if scope.owner == "InterpCurveVector" => {
                Some(ElementType::Struct("InterpCurvePointVector".to_string()))
            }
            "Points" if scope.owner == "InterpCurveFloat" => {
                Some(ElementType::Struct("InterpCurvePointFloat".to_string()))
            }
            _ => None,
        }
    }
}

/// Number of uniform cubic Hermite subdivisions baked per curved segment when lowering cooked
/// `InterpCurveFloat` / `InterpCurveVector` tangents into [`FloatCurve`] / [`ColorCurve`]
/// (`<= 0.00012 * |f''|` error while keeping zero-allocation `sample()` and struct-literal
/// backwards compatibility; **UNVERIFIED**).
const HERMITE_BAKE_SUBDIVISIONS: usize = 32;

/// UE3 `EInterpCurveMode` interpolation mode for a Matinee Day/Night keyframe segment
/// (matching `crates/ow-host/src/world/matinee/track.rs::Mode`; **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DayNightInterpMode {
    /// `CIM_Linear` (ordinal 0): piecewise-linear interpolation between adjacent keys.
    #[default]
    Linear,
    /// `CIM_Constant` (ordinal 2): step-hold `a.value` across `[a.time, b.time)`.
    Constant,
    /// `CIM_CurveAuto` / `CIM_CurveUser` / `CIM_CurveBreak` / `CIM_CurveAutoClamped`:
    /// cubic Hermite interpolation using `a.leave_tangent` and `b.arrive_tangent` scaled by `dt`
    /// (falling back cleanly to linear when both tangents are zero).
    Curve,
}

impl DayNightInterpMode {
    fn from_name(name: &str) -> Option<Self> {
        match prop_leaf(name) {
            "CIM_Linear" => Some(Self::Linear),
            "CIM_Constant" => Some(Self::Constant),
            "CIM_CurveAuto" | "CIM_CurveUser" | "CIM_CurveBreak" | "CIM_CurveAutoClamped" => {
                Some(Self::Curve)
            }
            _ => None,
        }
    }

    fn from_byte(ord: u8) -> Option<Self> {
        match ord {
            0 => Some(Self::Linear),
            2 => Some(Self::Constant),
            1 | 3 | 4 | 5 => Some(Self::Curve),
            _ => None,
        }
    }
}

/// One scalar keyframe of a cooked `InterpCurveFloat` (`InVal`, `OutVal`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatKeyframe {
    pub time: f32,
    pub value: f32,
}

/// Full cooked UE3 `InterpCurvePointFloat` keyframe carrying `ArriveTangent`, `LeaveTangent`,
/// and `InterpMode` for cubic Hermite / step-constant evaluation (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FloatHermiteKeyframe {
    pub time: f32,
    pub value: f32,
    pub arrive_tangent: f32,
    pub leave_tangent: f32,
    pub mode: DayNightInterpMode,
}

/// One linear-RGB color keyframe of a cooked `InterpCurveVector` (`InVal`, `OutVal.[X, Y, Z]`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorKeyframe {
    pub time: f32,
    pub rgb: [f32; 3],
}

/// Full cooked UE3 `InterpCurvePointVector` keyframe carrying `ArriveTangent`, `LeaveTangent`,
/// and `InterpMode` for cubic Hermite / step-constant evaluation (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorHermiteKeyframe {
    pub time: f32,
    pub rgb: [f32; 3],
    pub arrive_tangent: [f32; 3],
    pub leave_tangent: [f32; 3],
    pub mode: DayNightInterpMode,
}

/// Evaluates one scalar segment `[a, b]` at normalized `s` (`0.0..=1.0`) using UE3 cubic Hermite
/// basis functions (matching `crates/ow-host/src/world/matinee/track.rs`), holding `a_val` for
/// `Constant` and falling back cleanly to linear for `Linear` or zero tangents (**UNVERIFIED**).
fn eval_hermite_segment_scalar(
    a_val: f32,
    b_val: f32,
    a_leave: f32,
    b_arrive: f32,
    dt: f32,
    s: f32,
    mode: DayNightInterpMode,
) -> f32 {
    match mode {
        DayNightInterpMode::Constant => a_val,
        DayNightInterpMode::Linear => a_val + (b_val - a_val) * s,
        DayNightInterpMode::Curve => {
            if !a_leave.is_finite() || !b_arrive.is_finite() || (a_leave == 0.0 && b_arrive == 0.0) {
                a_val + (b_val - a_val) * s
            } else {
                let s2 = s * s;
                let s3 = s2 * s;
                let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
                let h10 = s3 - 2.0 * s2 + s;
                let h01 = -2.0 * s3 + 3.0 * s2;
                let h11 = s3 - s2;
                h00 * a_val + h10 * (dt * a_leave) + h11 * (dt * b_arrive) + h01 * b_val
            }
        }
    }
}

/// Evaluates an arbitrary (possibly unsorted) slice of [`FloatHermiteKeyframe`]s at `t` using
/// UE3 cubic Hermite tangents (`ArriveTangent` / `LeaveTangent`), `CIM_Constant` step holds,
/// and clean linear fallback when tangents are zero or `CIM_Linear` (**UNVERIFIED**).
pub fn eval_float_hermite(keys: &[FloatHermiteKeyframe], t: f32) -> Option<f32> {
    if !t.is_finite() {
        return None;
    }
    let mut first: Option<(usize, FloatHermiteKeyframe)> = None;
    let mut last: Option<(usize, FloatHermiteKeyframe)> = None;
    let mut prev: Option<(usize, FloatHermiteKeyframe)> = None;
    let mut next: Option<(usize, FloatHermiteKeyframe)> = None;

    for (idx, &kf) in keys.iter().enumerate() {
        if !kf.time.is_finite() || !kf.value.is_finite() {
            continue;
        }
        if first.is_none_or(|(_, f)| kf.time < f.time) {
            first = Some((idx, kf));
        }
        if last.is_none_or(|(_, l)| kf.time >= l.time) {
            last = Some((idx, kf));
        }
        if kf.time <= t && prev.is_none_or(|(pi, p)| kf.time > p.time || (kf.time == p.time && idx > pi)) {
            prev = Some((idx, kf));
        }
        if kf.time >= t && next.is_none_or(|(ni, n)| kf.time < n.time || (kf.time == n.time && idx < ni)) {
            next = Some((idx, kf));
        }
    }

    let (_, f) = first?;
    let (_, l) = last?;
    if t <= f.time {
        return Some(f.value);
    }
    if t >= l.time {
        return Some(l.value);
    }
    let (_, a) = prev?;
    let (_, b) = next?;
    if a.time == t || b.time <= a.time {
        return Some(a.value);
    }
    let dt = b.time - a.time;
    if !dt.is_finite() || dt <= 0.0 {
        return Some(a.value);
    }
    let s = ((t - a.time) / dt).clamp(0.0, 1.0);
    let out = eval_hermite_segment_scalar(
        a.value,
        b.value,
        a.leave_tangent,
        b.arrive_tangent,
        dt,
        s,
        a.mode,
    );
    out.is_finite().then_some(out)
}

/// Evaluates an arbitrary (possibly unsorted) slice of [`ColorHermiteKeyframe`]s at `t` using
/// UE3 cubic Hermite tangents (`ArriveTangent` / `LeaveTangent`), `CIM_Constant` step holds,
/// and clean linear fallback when tangents are zero or `CIM_Linear`, clamping negative RGB
/// channels to `0.0` (**UNVERIFIED**).
pub fn eval_color_hermite(keys: &[ColorHermiteKeyframe], t: f32) -> Option<[f32; 3]> {
    if !t.is_finite() {
        return None;
    }
    let mut first: Option<(usize, ColorHermiteKeyframe)> = None;
    let mut last: Option<(usize, ColorHermiteKeyframe)> = None;
    let mut prev: Option<(usize, ColorHermiteKeyframe)> = None;
    let mut next: Option<(usize, ColorHermiteKeyframe)> = None;

    for (idx, &kf) in keys.iter().enumerate() {
        if !kf.time.is_finite() || !kf.rgb.iter().all(|c| c.is_finite()) {
            continue;
        }
        if first.is_none_or(|(_, f)| kf.time < f.time) {
            first = Some((idx, kf));
        }
        if last.is_none_or(|(_, l)| kf.time >= l.time) {
            last = Some((idx, kf));
        }
        if kf.time <= t && prev.is_none_or(|(pi, p)| kf.time > p.time || (kf.time == p.time && idx > pi)) {
            prev = Some((idx, kf));
        }
        if kf.time >= t && next.is_none_or(|(ni, n)| kf.time < n.time || (kf.time == n.time && idx < ni)) {
            next = Some((idx, kf));
        }
    }

    let (_, f) = first?;
    let (_, l) = last?;
    let clamp_nonneg = |rgb: [f32; 3]| [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
    if t <= f.time {
        return Some(clamp_nonneg(f.rgb));
    }
    if t >= l.time {
        return Some(clamp_nonneg(l.rgb));
    }
    let (_, a) = prev?;
    let (_, b) = next?;
    if a.time == t || b.time <= a.time {
        return Some(clamp_nonneg(a.rgb));
    }
    let dt = b.time - a.time;
    if !dt.is_finite() || dt <= 0.0 {
        return Some(clamp_nonneg(a.rgb));
    }
    let s = ((t - a.time) / dt).clamp(0.0, 1.0);
    let out = std::array::from_fn(|j| {
        eval_hermite_segment_scalar(
            a.rgb[j],
            b.rgb[j],
            a.leave_tangent[j],
            b.arrive_tangent[j],
            dt,
            s,
            a.mode,
        )
        .max(0.0)
    });
    out.iter().all(|c| c.is_finite()).then_some(out)
}

/// A scalar Matinee curve (`InterpCurveFloat`) with finite-guarded, allocation-free sorted sampling.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FloatCurve {
    pub points: Vec<FloatKeyframe>,
}

impl FloatCurve {
    /// Builds a [`FloatCurve`] from UE3 Hermite keyframes (`ArriveTangent` / `LeaveTangent` /
    /// `InterpMode`), baking non-linear cubic Hermite segments and `CIM_Constant` step holds
    /// cleanly into `points` while leaving `CIM_Linear` and zero-tangent segments untouched
    /// (**UNVERIFIED**).
    pub fn from_hermite_keys(keys: &[FloatHermiteKeyframe]) -> FloatCurve {
        let mut valid: Vec<FloatHermiteKeyframe> = keys
            .iter()
            .copied()
            .filter(|k| k.time.is_finite() && k.value.is_finite())
            .collect();
        if valid.is_empty() {
            return FloatCurve::default();
        }
        valid.sort_by(|a, b| a.time.total_cmp(&b.time));
        let mut points = Vec::with_capacity(valid.len());
        for i in 0..valid.len() {
            let a = valid[i];
            points.push(FloatKeyframe {
                time: a.time,
                value: a.value,
            });
            if let Some(&b) = valid.get(i + 1) {
                let dt = b.time - a.time;
                if !dt.is_finite() || dt <= 0.0 {
                    continue;
                }
                match a.mode {
                    DayNightInterpMode::Constant => {
                        let hold_t = b.time.next_down();
                        if hold_t.is_finite() && hold_t > a.time {
                            points.push(FloatKeyframe {
                                time: hold_t,
                                value: a.value,
                            });
                        }
                    }
                    DayNightInterpMode::Curve
                        if a.leave_tangent.is_finite()
                            && b.arrive_tangent.is_finite()
                            && (a.leave_tangent != 0.0 || b.arrive_tangent != 0.0) =>
                    {
                        for step in 1..HERMITE_BAKE_SUBDIVISIONS {
                            let s = step as f32 / HERMITE_BAKE_SUBDIVISIONS as f32;
                            let t = a.time + dt * s;
                            let v = eval_hermite_segment_scalar(
                                a.value,
                                b.value,
                                a.leave_tangent,
                                b.arrive_tangent,
                                dt,
                                s,
                                DayNightInterpMode::Curve,
                            );
                            if t.is_finite() && v.is_finite() {
                                points.push(FloatKeyframe { time: t, value: v });
                            }
                        }
                    }
                    DayNightInterpMode::Linear | DayNightInterpMode::Curve => {}
                }
            }
        }
        FloatCurve { points }
    }

    /// Evaluates the curve at `t` using finite-guarded sorted interpolation (preserving baked
    /// cubic Hermite tangents and `CIM_Constant` steps decoded by [`DayNightCycle::extract`]).
    ///
    /// Returns `None` if `t` is non-finite or no finite keyframes exist. Handles unsorted inputs
    /// without heap allocation, clamping outside `[min_time, max_time]`.
    pub fn sample(&self, t: f32) -> Option<f32> {
        if !t.is_finite() {
            return None;
        }
        let mut first: Option<(usize, FloatKeyframe)> = None;
        let mut last: Option<(usize, FloatKeyframe)> = None;
        let mut prev: Option<(usize, FloatKeyframe)> = None;
        let mut next: Option<(usize, FloatKeyframe)> = None;

        for (idx, &kf) in self.points.iter().enumerate() {
            if !kf.time.is_finite() || !kf.value.is_finite() {
                continue;
            }
            if first.is_none_or(|(_, f)| kf.time < f.time) {
                first = Some((idx, kf));
            }
            if last.is_none_or(|(_, l)| kf.time >= l.time) {
                last = Some((idx, kf));
            }
            if kf.time <= t && prev.is_none_or(|(pi, p)| kf.time > p.time || (kf.time == p.time && idx > pi)) {
                prev = Some((idx, kf));
            }
            if kf.time >= t && next.is_none_or(|(ni, n)| kf.time < n.time || (kf.time == n.time && idx < ni)) {
                next = Some((idx, kf));
            }
        }

        let (_, f) = first?;
        let (_, l) = last?;
        if t <= f.time {
            return Some(f.value);
        }
        if t >= l.time {
            return Some(l.value);
        }
        let (_, a) = prev?;
        let (_, b) = next?;
        if a.time == t || b.time <= a.time {
            return Some(a.value);
        }
        let dt = b.time - a.time;
        if !dt.is_finite() || dt <= 0.0 {
            return Some(a.value);
        }
        let alpha = ((t - a.time) / dt).clamp(0.0, 1.0);
        let out = a.value + (b.value - a.value) * alpha;
        out.is_finite().then_some(out)
    }

    fn max_time(&self) -> f32 {
        self.points
            .iter()
            .filter(|k| k.time.is_finite() && k.value.is_finite())
            .map(|k| k.time)
            .fold(0.0f32, f32::max)
    }
}

/// A linear-RGB color Matinee curve (`InterpCurveVector`) with finite-guarded, allocation-free sorted sampling.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ColorCurve {
    pub points: Vec<ColorKeyframe>,
}

impl ColorCurve {
    /// Builds a [`ColorCurve`] from UE3 Hermite keyframes (`ArriveTangent` / `LeaveTangent` /
    /// `InterpMode`), baking non-linear cubic Hermite segments and `CIM_Constant` step holds
    /// cleanly into `points` while leaving `CIM_Linear` and zero-tangent segments untouched
    /// (**UNVERIFIED**).
    pub fn from_hermite_keys(keys: &[ColorHermiteKeyframe]) -> ColorCurve {
        let mut valid: Vec<ColorHermiteKeyframe> = keys
            .iter()
            .copied()
            .filter(|k| k.time.is_finite() && k.rgb.iter().all(|c| c.is_finite()))
            .collect();
        if valid.is_empty() {
            return ColorCurve::default();
        }
        valid.sort_by(|a, b| a.time.total_cmp(&b.time));
        let clamp_nonneg = |rgb: [f32; 3]| [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
        let mut points = Vec::with_capacity(valid.len());
        for i in 0..valid.len() {
            let a = valid[i];
            let a_rgb = clamp_nonneg(a.rgb);
            points.push(ColorKeyframe {
                time: a.time,
                rgb: a_rgb,
            });
            if let Some(&b) = valid.get(i + 1) {
                let dt = b.time - a.time;
                if !dt.is_finite() || dt <= 0.0 {
                    continue;
                }
                match a.mode {
                    DayNightInterpMode::Constant => {
                        let hold_t = b.time.next_down();
                        if hold_t.is_finite() && hold_t > a.time {
                            points.push(ColorKeyframe {
                                time: hold_t,
                                rgb: a_rgb,
                            });
                        }
                    }
                    DayNightInterpMode::Curve => {
                        let has_tangent = (0..3).any(|j| {
                            a.leave_tangent[j].is_finite()
                                && b.arrive_tangent[j].is_finite()
                                && (a.leave_tangent[j] != 0.0 || b.arrive_tangent[j] != 0.0)
                        });
                        if has_tangent {
                            let b_rgb = clamp_nonneg(b.rgb);
                            for step in 1..HERMITE_BAKE_SUBDIVISIONS {
                                let s = step as f32 / HERMITE_BAKE_SUBDIVISIONS as f32;
                                let t = a.time + dt * s;
                                let rgb = std::array::from_fn(|j| {
                                    eval_hermite_segment_scalar(
                                        a_rgb[j],
                                        b_rgb[j],
                                        a.leave_tangent[j],
                                        b.arrive_tangent[j],
                                        dt,
                                        s,
                                        DayNightInterpMode::Curve,
                                    )
                                    .max(0.0)
                                });
                                if t.is_finite() && rgb.iter().all(|c| c.is_finite()) {
                                    points.push(ColorKeyframe { time: t, rgb });
                                }
                            }
                        }
                    }
                    DayNightInterpMode::Linear => {}
                }
            }
        }
        ColorCurve { points }
    }

    /// Evaluates the curve at `t` using finite-guarded sorted interpolation (preserving baked
    /// cubic Hermite tangents and `CIM_Constant` steps decoded by [`DayNightCycle::extract`]).
    ///
    /// Returns `None` if `t` is non-finite or no finite keyframes exist. Handles unsorted inputs
    /// without heap allocation, clamping outside `[min_time, max_time]` and clamping negative
    /// channels to `0.0`.
    pub fn sample(&self, t: f32) -> Option<[f32; 3]> {
        if !t.is_finite() {
            return None;
        }
        let mut first: Option<(usize, ColorKeyframe)> = None;
        let mut last: Option<(usize, ColorKeyframe)> = None;
        let mut prev: Option<(usize, ColorKeyframe)> = None;
        let mut next: Option<(usize, ColorKeyframe)> = None;

        for (idx, &kf) in self.points.iter().enumerate() {
            if !kf.time.is_finite() || !kf.rgb.iter().all(|c| c.is_finite()) {
                continue;
            }
            if first.is_none_or(|(_, f)| kf.time < f.time) {
                first = Some((idx, kf));
            }
            if last.is_none_or(|(_, l)| kf.time >= l.time) {
                last = Some((idx, kf));
            }
            if kf.time <= t && prev.is_none_or(|(pi, p)| kf.time > p.time || (kf.time == p.time && idx > pi)) {
                prev = Some((idx, kf));
            }
            if kf.time >= t && next.is_none_or(|(ni, n)| kf.time < n.time || (kf.time == n.time && idx < ni)) {
                next = Some((idx, kf));
            }
        }

        let (_, f) = first?;
        let (_, l) = last?;
        let clamp_nonneg = |rgb: [f32; 3]| [rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)];
        if t <= f.time {
            return Some(clamp_nonneg(f.rgb));
        }
        if t >= l.time {
            return Some(clamp_nonneg(l.rgb));
        }
        let (_, a) = prev?;
        let (_, b) = next?;
        if a.time == t || b.time <= a.time {
            return Some(clamp_nonneg(a.rgb));
        }
        let dt = b.time - a.time;
        if !dt.is_finite() || dt <= 0.0 {
            return Some(clamp_nonneg(a.rgb));
        }
        let alpha = ((t - a.time) / dt).clamp(0.0, 1.0);
        let out = [
            (a.rgb[0] + (b.rgb[0] - a.rgb[0]) * alpha).max(0.0),
            (a.rgb[1] + (b.rgb[1] - a.rgb[1]) * alpha).max(0.0),
            (a.rgb[2] + (b.rgb[2] - a.rgb[2]) * alpha).max(0.0),
        ];
        out.iter().all(|c| c.is_finite()).then_some(out)
    }

    fn max_time(&self) -> f32 {
        self.points
            .iter()
            .filter(|k| k.time.is_finite() && k.rgb.iter().all(|c| c.is_finite()))
            .map(|k| k.time)
            .fold(0.0f32, f32::max)
    }
}

/// Decoded cooked UE3 Day/Night Matinee curves extracted from a scene's lighting level.
#[derive(Debug, Clone, PartialEq)]
pub struct DayNightCycle {
    /// Cycle length in seconds (from `InterpData.InterpLength` or max keyframe `InVal`, sanitized `> 0.0`).
    pub duration: f32,
    /// `DirectionalLight` -> `LightColor` (linear RGB).
    pub sun_color: Option<ColorCurve>,
    /// `DirectionalLight` -> `Brightness`.
    pub sun_brightness: Option<FloatCurve>,
    /// `SkyLight` -> `LightColor` (linear RGB).
    pub sky_upper_color: Option<ColorCurve>,
    /// `SkyLight` -> `Brightness`.
    pub sky_upper_brightness: Option<FloatCurve>,
    /// `SkyLight` -> `LowerColor` (linear RGB).
    pub sky_lower_color: Option<ColorCurve>,
    /// `SkyLight` -> `LowerBrightness`.
    pub sky_lower_brightness: Option<FloatCurve>,
    /// `Fog` -> `LightColor` (linear RGB).
    pub fog_color: Option<ColorCurve>,
    /// `Fog` -> `Density`.
    pub fog_density: Option<FloatCurve>,
    /// `Fog` -> `LightBrightness`.
    pub fog_brightness: Option<FloatCurve>,
    /// `Fog` -> `StartDistance`.
    pub fog_start: Option<FloatCurve>,
    /// `Fog` -> `Height`.
    pub fog_height: Option<FloatCurve>,
    /// `SkyColor` -> `Time_of_Day` material scalar parameter, if present.
    pub sky_time_of_day: Option<FloatCurve>,
}

/// Evaluated snapshot of a [`DayNightCycle`] at one point in time.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DayNightSample {
    /// Wrapped cycle time in seconds (`0.0..duration`).
    pub time_sec: f32,
    /// Normalized cycle progress in `0.0..1.0`.
    pub normalized_time: f32,
    pub sun_color: Option<[f32; 3]>,
    pub sun_brightness: Option<f32>,
    pub sky_upper_color: Option<[f32; 3]>,
    pub sky_upper_brightness: Option<f32>,
    pub sky_lower_color: Option<[f32; 3]>,
    pub sky_lower_brightness: Option<f32>,
    pub fog_color: Option<[f32; 3]>,
    pub fog_density: Option<f32>,
    pub fog_brightness: Option<f32>,
    pub fog_start: Option<f32>,
    pub fog_height: Option<f32>,
    pub sky_time_of_day: Option<f32>,
}

/// Extended cooked UE3 Day/Night Matinee curves beyond the 12 core sun/sky/height-fog curves
/// (decoded from `InterpData_2` and companion `BuildingLights` / `BuildingLights2` `InterpData`s
/// such as `Sanctuary_Light`'s 200 s cycle; **UNVERIFIED** live in the running game).
///
/// Kept as a companion struct to [`DayNightCycle`] so all existing callers and struct-literal
/// fixtures remain 100% backwards-compatible.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DayNightExtendedCurves {
    /// `DirectionalLight` -> `TimeOfDayDiffuseColor` (linear RGB).
    pub sun_tod_diffuse_color: Option<ColorCurve>,
    /// `DirectionalLight` -> `TimeOfDayDiffuseBrightness`.
    pub sun_tod_diffuse_brightness: Option<FloatCurve>,
    /// `DirectionalLight` -> `TimeOfDaySpecularColor` (linear RGB).
    pub sun_tod_specular_color: Option<ColorCurve>,
    /// `DirectionalLight` -> `TimeOfDaySpecularBrightness`.
    pub sun_tod_specular_brightness: Option<FloatCurve>,
    /// `SkyColor` -> `sky_brightness` material scalar parameter.
    pub sky_brightness: Option<FloatCurve>,
    /// `SkyColor` -> `p_CouldBrightness` / `p_CloudBrightness` material scalar parameter.
    pub cloud_brightness: Option<FloatCurve>,
    /// `SkyColor` -> `cloud_cap_opacity` material scalar parameter.
    pub cloud_cap_opacity: Option<FloatCurve>,
    /// `SkyColor` -> `Sun_spot_brightness` material scalar parameter.
    pub sun_spot_brightness: Option<FloatCurve>,
    /// `Aurora` -> `p_EnableAurara` / `p_EnableAurora` material scalar parameter.
    pub enable_aurora: Option<FloatCurve>,
    /// `FogExponential` -> `LightInscatteringColor` (linear RGB).
    pub exp_fog_inscattering_color: Option<ColorCurve>,
    /// `FogExponential` -> `OppositeLightColor` (linear RGB).
    pub exp_fog_opposite_color: Option<ColorCurve>,
    /// `FogExponential` -> `FogDensity`.
    pub exp_fog_density: Option<FloatCurve>,
    /// `FogExponential` -> `StartDistance`.
    pub exp_fog_start_distance: Option<FloatCurve>,
    /// `FogExponential` -> `FogMaxOpacity`.
    pub exp_fog_max_opacity: Option<FloatCurve>,
    /// `FogExponential` -> `FogHeightFalloff`.
    pub exp_fog_height_falloff: Option<FloatCurve>,
    /// `FogExponential` -> `LightInscatteringBrightness`.
    pub exp_fog_inscattering_brightness: Option<FloatCurve>,
    /// `FogExponential` -> `OppositeLightBrightness`.
    pub exp_fog_opposite_brightness: Option<FloatCurve>,
    /// `Moon` -> `p_moonTime` material scalar parameter.
    pub moon_time: Option<FloatCurve>,
    /// `Moon` -> `p_DarkColor` material scalar parameter.
    pub moon_dark_color: Option<FloatCurve>,
    /// `Moon` -> `Time_of_Day` material scalar parameter.
    pub moon_time_of_day: Option<FloatCurve>,
    /// `Moon` -> `p_moonTimeBaseShadow` material scalar parameter.
    pub moon_base_shadow: Option<FloatCurve>,
    /// `Moon` -> `Horizion_track_color_multiplier` / `Horizon_track_color_multiplier` vector parameter.
    pub moon_horizon_color_multiplier: Option<ColorCurve>,
    /// Direct animated `BuildingLights` vector curve when authored as a multi-keyframe track.
    pub building_lights: Option<ColorCurve>,
    /// Direct animated `BuildingLights2` vector curve when authored as a multi-keyframe track.
    pub building_lights2: Option<ColorCurve>,
    /// Nighttime ON linear RGB decoded from companion `BuildingLights` `InterpData` exports.
    pub building_lights_on_color: Option<[f32; 3]>,
    /// Daytime OFF linear RGB decoded from companion `BuildingLights` `InterpData` exports.
    pub building_lights_off_color: Option<[f32; 3]>,
    /// Nighttime ON linear RGB decoded from companion `BuildingLights2` `InterpData` exports.
    pub building_lights2_on_color: Option<[f32; 3]>,
    /// Daytime OFF linear RGB decoded from companion `BuildingLights2` `InterpData` exports.
    pub building_lights2_off_color: Option<[f32; 3]>,
    /// Cycle timestamp (seconds) of the `DirectionalLight` `"LightsOn"` `InterpTrackEvent`.
    pub lights_on_time: Option<f32>,
    /// Cycle timestamp (seconds) of the `DirectionalLight` `"LightsOff"` `InterpTrackEvent`.
    pub lights_off_time: Option<f32>,
}

impl DayNightExtendedCurves {
    /// Counts how many extended curves / companion building-light definitions were decoded.
    pub fn track_count(&self) -> usize {
        usize::from(self.sun_tod_diffuse_color.is_some())
            + usize::from(self.sun_tod_diffuse_brightness.is_some())
            + usize::from(self.sun_tod_specular_color.is_some())
            + usize::from(self.sun_tod_specular_brightness.is_some())
            + usize::from(self.sky_brightness.is_some())
            + usize::from(self.cloud_brightness.is_some())
            + usize::from(self.cloud_cap_opacity.is_some())
            + usize::from(self.sun_spot_brightness.is_some())
            + usize::from(self.enable_aurora.is_some())
            + usize::from(self.exp_fog_inscattering_color.is_some())
            + usize::from(self.exp_fog_opposite_color.is_some())
            + usize::from(self.exp_fog_density.is_some())
            + usize::from(self.exp_fog_start_distance.is_some())
            + usize::from(self.exp_fog_max_opacity.is_some())
            + usize::from(self.exp_fog_height_falloff.is_some())
            + usize::from(self.exp_fog_inscattering_brightness.is_some())
            + usize::from(self.exp_fog_opposite_brightness.is_some())
            + usize::from(self.moon_time.is_some())
            + usize::from(self.moon_dark_color.is_some())
            + usize::from(self.moon_time_of_day.is_some())
            + usize::from(self.moon_base_shadow.is_some())
            + usize::from(self.moon_horizon_color_multiplier.is_some())
            + usize::from(
                self.building_lights.is_some()
                    || self.building_lights_on_color.is_some()
                    || self.building_lights_off_color.is_some(),
            )
            + usize::from(
                self.building_lights2.is_some()
                    || self.building_lights2_on_color.is_some()
                    || self.building_lights2_off_color.is_some(),
            )
    }

    /// Evaluates a companion `BuildingLights` / `BuildingLights2` channel at wrapped `time_sec`.
    fn sample_building_channel(
        curve: Option<&ColorCurve>,
        on_color: Option<[f32; 3]>,
        off_color: Option<[f32; 3]>,
        lights_on: Option<f32>,
        lights_off: Option<f32>,
        wrapped_time: f32,
        duration: f32,
    ) -> Option<[f32; 3]> {
        if let Some(c) = curve
            && c.points.len() >= 2
        {
            return c.sample(wrapped_time);
        }
        if on_color.is_some() || off_color.is_some() {
            let off = off_color.unwrap_or([0.0, 0.0, 0.0]);
            let on = on_color.unwrap_or(off);
            if let (Some(t_on), Some(t_off)) = (lights_on, lights_off)
                && t_on.is_finite()
                && t_off.is_finite()
                && duration.is_finite()
                && duration > 0.0
            {
                let on_w = wrap_cycle_time(t_on, duration);
                let off_w = wrap_cycle_time(t_off, duration);
                let is_on = if on_w < off_w {
                    wrapped_time >= on_w && wrapped_time < off_w
                } else if on_w > off_w {
                    wrapped_time >= on_w || wrapped_time < off_w
                } else {
                    false
                };
                return Some(if is_on { on } else { off });
            }
            return Some(off);
        }
        curve.and_then(|c| c.sample(wrapped_time))
    }
}

/// Full evaluated snapshot combining [`DayNightSample`] with extended sky/cloud/aurora/moon/
/// exponential-fog/building-lights parameters (**UNVERIFIED** live in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DayNightExtendedSample {
    /// Core 12-track sun/sky/height-fog/Time_of_Day sample.
    pub base: DayNightSample,
    pub sun_tod_diffuse_color: Option<[f32; 3]>,
    pub sun_tod_diffuse_brightness: Option<f32>,
    pub sun_tod_specular_color: Option<[f32; 3]>,
    pub sun_tod_specular_brightness: Option<f32>,
    pub sky_brightness: Option<f32>,
    pub cloud_brightness: Option<f32>,
    pub cloud_cap_opacity: Option<f32>,
    pub sun_spot_brightness: Option<f32>,
    pub enable_aurora: Option<f32>,
    pub exp_fog_inscattering_color: Option<[f32; 3]>,
    pub exp_fog_opposite_color: Option<[f32; 3]>,
    pub exp_fog_density: Option<f32>,
    pub exp_fog_start_distance: Option<f32>,
    pub exp_fog_max_opacity: Option<f32>,
    pub exp_fog_height_falloff: Option<f32>,
    pub exp_fog_inscattering_brightness: Option<f32>,
    pub exp_fog_opposite_brightness: Option<f32>,
    pub moon_time: Option<f32>,
    pub moon_dark_color: Option<f32>,
    pub moon_time_of_day: Option<f32>,
    pub moon_base_shadow: Option<f32>,
    pub moon_horizon_color_multiplier: Option<[f32; 3]>,
    pub building_lights: Option<[f32; 3]>,
    pub building_lights2: Option<[f32; 3]>,
}

fn wrap_cycle_time(time_sec: f32, dur: f32) -> f32 {
    if !time_sec.is_finite() || !dur.is_finite() || dur <= 0.0 {
        return 0.0;
    }
    let rem = time_sec % dur;
    let pos = if rem < 0.0 { rem + dur } else { rem };
    if pos == 0.0 || pos >= dur || !pos.is_finite() {
        0.0
    } else {
        pos
    }
}

impl DayNightCycle {
    /// Dynamically extracts the cooked Day/Night `Engine.InterpData` Matinee curves from `scene`'s
    /// loaded level packages (preferring `*_Light` lighting sublevels and selecting the candidate
    /// with the most recognized lighting/fog tracks). Returns `None` when no lighting Matinee exists.
    pub fn extract(defs: &mut DefStore, space: &mut ObjectSpace, scene: &Scene) -> Option<DayNightCycle> {
        Self::extract_with_extended(defs, space, scene).map(|(cycle, _)| cycle)
    }

    /// Dynamically extracts both the core [`DayNightCycle`] and its companion
    /// [`DayNightExtendedCurves`] (including `TimeOfDayDiffuseColor` / `TimeOfDayDiffuseBrightness`,
    /// `SkyColor` sky/cloud/sun-spot params, `Aurora` `p_EnableAurara`, `FogExponential`, `Moon`,
    /// and companion `BuildingLights` / `BuildingLights2` `InterpData`s + `LightsOn`/`LightsOff`
    /// events; **UNVERIFIED** live).
    pub fn extract_with_extended(
        defs: &mut DefStore,
        _space: &mut ObjectSpace,
        scene: &Scene,
    ) -> Option<(DayNightCycle, DayNightExtendedCurves)> {
        let mut best: Option<(usize, usize, bool, ow_package::PackageId, DayNightCycle, DayNightExtendedCurves)> = None;

        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            let is_light_level = is_light_level_name(&level.name);
            let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);

            for index in 1..=count {
                let Ok(entry) = pkg.object(index) else {
                    continue;
                };
                if entry.class == 0 {
                    continue;
                }
                let Ok(class_path) = pkg.path_of(entry.class) else {
                    continue;
                };
                if class_leaf(&class_path) != "InterpData" {
                    continue;
                }
                if let Some((track_count, cycle, ext)) = decode_interp_data(pkg, index) {
                    let ext_count = ext.track_count();
                    let replace = match &best {
                        None => true,
                        Some((best_tracks, best_ext, best_light, _, _, _)) => {
                            (is_light_level, track_count, ext_count) > (*best_light, *best_tracks, *best_ext)
                        }
                    };
                    if replace {
                        best = Some((track_count, ext_count, is_light_level, level.package, cycle, ext));
                    }
                }
            }
        }

        let (_, _, _, winning_pkg_id, cycle, mut extended) = best?;
        let winning_pkg = defs.packages().get(winning_pkg_id);
        merge_companion_building_lights(winning_pkg, &mut extended);
        Some((cycle, extended))
    }

    /// Returns a sanitized positive cycle duration in seconds.
    pub fn sanitized_duration(&self) -> f32 {
        if self.duration.is_finite() && self.duration > 0.0 {
            self.duration
        } else {
            self.max_keyframe_time().max(FALLBACK_CYCLE_DURATION)
        }
    }

    /// Evaluates every decoded core curve at `time_sec`, wrapping cleanly modulo `duration`
    /// (including negative and large times; non-finite `time_sec` wraps to `0.0`).
    pub fn sample_at(&self, time_sec: f32) -> DayNightSample {
        let dur = self.sanitized_duration();
        let wrapped = wrap_cycle_time(time_sec, dur);
        let normalized_time = (wrapped / dur).clamp(0.0, 1.0);
        DayNightSample {
            time_sec: wrapped,
            normalized_time,
            sun_color: self.sun_color.as_ref().and_then(|c| c.sample(wrapped)),
            sun_brightness: self.sun_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            sky_upper_color: self.sky_upper_color.as_ref().and_then(|c| c.sample(wrapped)),
            sky_upper_brightness: self.sky_upper_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            sky_lower_color: self.sky_lower_color.as_ref().and_then(|c| c.sample(wrapped)),
            sky_lower_brightness: self.sky_lower_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            fog_color: self.fog_color.as_ref().and_then(|c| c.sample(wrapped)),
            fog_density: self.fog_density.as_ref().and_then(|c| c.sample(wrapped)),
            fog_brightness: self.fog_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            fog_start: self.fog_start.as_ref().and_then(|c| c.sample(wrapped)),
            fog_height: self.fog_height.as_ref().and_then(|c| c.sample(wrapped)),
            sky_time_of_day: self.sky_time_of_day.as_ref().and_then(|c| c.sample(wrapped)),
        }
    }

    /// Evaluates both the core [`DayNightCycle`] and extended [`DayNightExtendedCurves`] at
    /// `time_sec` (wrapping cleanly modulo `duration`; **UNVERIFIED** live).
    pub fn sample_extended_at(
        &self,
        extended: &DayNightExtendedCurves,
        time_sec: f32,
    ) -> DayNightExtendedSample {
        let base = self.sample_at(time_sec);
        let dur = self.sanitized_duration();
        let wrapped = base.time_sec;
        DayNightExtendedSample {
            base,
            sun_tod_diffuse_color: extended
                .sun_tod_diffuse_color
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            sun_tod_diffuse_brightness: extended
                .sun_tod_diffuse_brightness
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            sun_tod_specular_color: extended
                .sun_tod_specular_color
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            sun_tod_specular_brightness: extended
                .sun_tod_specular_brightness
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            sky_brightness: extended.sky_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            cloud_brightness: extended.cloud_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            cloud_cap_opacity: extended.cloud_cap_opacity.as_ref().and_then(|c| c.sample(wrapped)),
            sun_spot_brightness: extended
                .sun_spot_brightness
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            enable_aurora: extended.enable_aurora.as_ref().and_then(|c| c.sample(wrapped)),
            exp_fog_inscattering_color: extended
                .exp_fog_inscattering_color
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_opposite_color: extended
                .exp_fog_opposite_color
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_density: extended.exp_fog_density.as_ref().and_then(|c| c.sample(wrapped)),
            exp_fog_start_distance: extended
                .exp_fog_start_distance
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_max_opacity: extended
                .exp_fog_max_opacity
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_height_falloff: extended
                .exp_fog_height_falloff
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_inscattering_brightness: extended
                .exp_fog_inscattering_brightness
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_opposite_brightness: extended
                .exp_fog_opposite_brightness
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            moon_time: extended.moon_time.as_ref().and_then(|c| c.sample(wrapped)),
            moon_dark_color: extended.moon_dark_color.as_ref().and_then(|c| c.sample(wrapped)),
            moon_time_of_day: extended.moon_time_of_day.as_ref().and_then(|c| c.sample(wrapped)),
            moon_base_shadow: extended.moon_base_shadow.as_ref().and_then(|c| c.sample(wrapped)),
            moon_horizon_color_multiplier: extended
                .moon_horizon_color_multiplier
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            building_lights: DayNightExtendedCurves::sample_building_channel(
                extended.building_lights.as_ref(),
                extended.building_lights_on_color,
                extended.building_lights_off_color,
                extended.lights_on_time,
                extended.lights_off_time,
                wrapped,
                dur,
            ),
            building_lights2: DayNightExtendedCurves::sample_building_channel(
                extended.building_lights2.as_ref(),
                extended.building_lights2_on_color,
                extended.building_lights2_off_color,
                extended.lights_on_time,
                extended.lights_off_time,
                wrapped,
                dur,
            ),
        }
    }

    /// Clean opt-in daytime anchor timestamp (`duration * DEFAULT_DAYTIME_CYCLE_FRACTION = 0.0`)
    /// so `Sanctuary_P`, `SouthernShelf_P`, and other sunlit maps start in crisp daylight without
    /// starting in pitch night (**UNVERIFIED**).
    pub fn daytime_anchor_time(&self) -> f32 {
        self.sanitized_duration() * DEFAULT_DAYTIME_CYCLE_FRACTION
    }

    /// Returns the initial cycle time (seconds) for `map_name`.
    ///
    /// - On `Glacial_P`, returns `duration * GLACIAL_INITIAL_CYCLE_FRACTION` (~0.36), reproducing
    ///   the live-confirmed cool arctic twilight/early-morning lighting from the 2026-12-15
    ///   `Borderlands2.exe` `bl-sdk` session.
    /// - On `SouthernShelf_P`, returns `duration * SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION` (`0.0`,
    ///   matching [`Self::daytime_anchor_time`]) for `SouthernShelf_Light`'s crisp sunlit daytime
    ///   anchor (**UNVERIFIED**).
    /// - On `Sanctuary_P` and other maps, returns [`Self::daytime_anchor_time`]
    ///   (`duration * DEFAULT_DAYTIME_CYCLE_FRACTION = 0.0`), preserving Sanctuary's crisp sunlit
    ///   daytime lighting while allowing live progression (**UNVERIFIED**).
    pub fn initial_time_for_map(&self, map_name: &str) -> f32 {
        let dur = self.sanitized_duration();
        let frac = initial_cycle_fraction_for_map(map_name);
        if frac == DEFAULT_DAYTIME_CYCLE_FRACTION {
            self.daytime_anchor_time()
        } else {
            dur * frac
        }
    }

    /// Counts how many individual curves were decoded in this cycle.
    pub fn track_count(&self) -> usize {
        usize::from(self.sun_color.is_some())
            + usize::from(self.sun_brightness.is_some())
            + usize::from(self.sky_upper_color.is_some())
            + usize::from(self.sky_upper_brightness.is_some())
            + usize::from(self.sky_lower_color.is_some())
            + usize::from(self.sky_lower_brightness.is_some())
            + usize::from(self.fog_color.is_some())
            + usize::from(self.fog_density.is_some())
            + usize::from(self.fog_brightness.is_some())
            + usize::from(self.fog_start.is_some())
            + usize::from(self.fog_height.is_some())
            + usize::from(self.sky_time_of_day.is_some())
    }

    fn max_keyframe_time(&self) -> f32 {
        let mut max_t = 0.0f32;
        for c in [
            self.sun_color.as_ref(),
            self.sky_upper_color.as_ref(),
            self.sky_lower_color.as_ref(),
            self.fog_color.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            max_t = max_t.max(c.max_time());
        }
        for c in [
            self.sun_brightness.as_ref(),
            self.sky_upper_brightness.as_ref(),
            self.sky_lower_brightness.as_ref(),
            self.fog_density.as_ref(),
            self.fog_brightness.as_ref(),
            self.fog_start.as_ref(),
            self.fog_height.as_ref(),
            self.sky_time_of_day.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            max_t = max_t.max(c.max_time());
        }
        max_t
    }
}

/// Normalized initial cycle fraction (`t / duration` in `0.0..1.0`) for `map_name`.
///
/// - `Glacial_P` / `GlacialIntro_P`: [`GLACIAL_INITIAL_CYCLE_FRACTION`] (`0.36`, live-confirmed
///   arctic twilight).
/// - `SouthernShelf_P`: [`SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION`] (`0.0`, sunlit daytime anchor
///   for `SouthernShelf_Light`'s 200 s cycle; **UNVERIFIED**).
/// - `Sanctuary_P` and all other maps: [`DEFAULT_DAYTIME_CYCLE_FRACTION`] (`0.0`; **UNVERIFIED**).
pub fn initial_cycle_fraction_for_map(map_name: &str) -> f32 {
    if is_glacial_map(map_name) {
        GLACIAL_INITIAL_CYCLE_FRACTION
    } else if is_southern_shelf_map(map_name) {
        SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION
    } else {
        DEFAULT_DAYTIME_CYCLE_FRACTION
    }
}

/// Whether `SceneLights::read` should apply `DayNightCycle::initial_time_for_map` automatically on
/// load:
/// - `Glacial_P`: `true` (applies live-confirmed twilight `0.36`).
/// - `SouthernShelf_P`: `true` (applies `SouthernShelf_Light`'s crisp sunlit daytime anchor `0.0`;
///   **UNVERIFIED**).
/// - `Sanctuary_P` and other maps: `false` (leaves `Sanctuary_P` static daytime lighting untouched).
pub fn should_apply_initial_on_load(map_name: &str) -> bool {
    is_glacial_map(map_name) || is_southern_shelf_map(map_name)
}

/// Finds the index of the streaming `*_Light` (non-Kismet, non-exponential) [`HeightFog`] layer
/// in `height_fogs` driven by the Day/Night `Fog` Matinee group.
///
/// Prefers a non-Kismet, non-exponential `*_Light` level fog, falling back to the first
/// non-Kismet, non-exponential fog; never selects a `kismet_activated == true` persistent fog
/// (preserving e.g. `Glacial_P.HeightFog_0`).
pub(crate) fn target_height_fog_index(height_fogs: &[HeightFog]) -> Option<usize> {
    height_fogs
        .iter()
        .position(|hf| !hf.kismet_activated && !hf.is_exponential && is_light_level_name(&hf.level))
        .or_else(|| {
            height_fogs
                .iter()
                .position(|hf| !hf.kismet_activated && !hf.is_exponential)
        })
}

/// Applies `sample` onto `lights.sun`, `lights.sky`, and the streaming `*_Light` `HeightFog` layer
/// in `lights.height_fogs` / `lights.height_fog`, leaving Kismet-activated persistent layers
/// (`kismet_activated == true`, e.g. `Glacial_P.HeightFog_0`) strictly untouched.
pub fn apply_daynight_sample(lights: &mut SceneLights, sample: &DayNightSample) {
    lights.day_night_applied = true;
    if let Some(sun) = lights.sun.as_mut() {
        if let Some(rgb) = sanitize_nonneg_rgb(sample.sun_color) {
            sun.color = rgb;
        }
        if let Some(b) = sanitize_nonneg_f32(sample.sun_brightness) {
            sun.brightness = b;
        }
    }
    if let Some(sky) = lights.sky.as_mut() {
        if let Some(rgb) = sanitize_nonneg_rgb(sample.sky_upper_color) {
            sky.color = rgb;
        }
        if let Some(b) = sanitize_nonneg_f32(sample.sky_upper_brightness) {
            sky.brightness = b;
        }
        if let Some(rgb) = sanitize_nonneg_rgb(sample.sky_lower_color) {
            sky.lower_color = rgb;
        }
        if let Some(b) = sanitize_nonneg_f32(sample.sky_lower_brightness) {
            sky.lower_brightness = b;
        }
    }
    if !lights.height_fogs.is_empty() {
        if let Some(idx) = target_height_fog_index(&lights.height_fogs) {
            apply_sample_to_height_fog(&mut lights.height_fogs[idx], sample);
        }
        lights.height_fog = lights.height_fogs.first().cloned();
    } else if let Some(hf) = lights.height_fog.as_mut()
        && !hf.kismet_activated
        && !hf.is_exponential
    {
        apply_sample_to_height_fog(hf, sample);
    }
}

/// Applies an extended [`DayNightExtendedSample`] onto `lights`: updates core sun/sky/height-fog
/// via [`apply_daynight_sample`] and updates any non-Kismet exponential [`HeightFog`] layer from
/// `FogExponential` curves when present (**UNVERIFIED** live).
pub fn apply_daynight_extended_sample(lights: &mut SceneLights, sample: &DayNightExtendedSample) {
    apply_daynight_sample(lights, &sample.base);
    if let Some(exp_idx) = lights
        .height_fogs
        .iter()
        .position(|hf| !hf.kismet_activated && hf.is_exponential && is_light_level_name(&hf.level))
        .or_else(|| {
            lights
                .height_fogs
                .iter()
                .position(|hf| !hf.kismet_activated && hf.is_exponential)
        })
    {
        apply_extended_to_exp_fog(&mut lights.height_fogs[exp_idx], sample);
        lights.height_fog = lights.height_fogs.first().cloned();
    } else if let Some(hf) = lights.height_fog.as_mut()
        && !hf.kismet_activated
        && hf.is_exponential
    {
        apply_extended_to_exp_fog(hf, sample);
    }
}

fn apply_extended_to_exp_fog(hf: &mut HeightFog, sample: &DayNightExtendedSample) {
    if let Some(rgb) = sanitize_nonneg_rgb(sample.exp_fog_inscattering_color)
        .or_else(|| sanitize_nonneg_rgb(sample.exp_fog_opposite_color))
    {
        hf.color = rgb;
    }
    if let Some(d) = sample.exp_fog_density.filter(|v| v.is_finite() && *v > 0.0) {
        hf.density = d;
    }
    if let Some(b) = sanitize_nonneg_f32(sample.exp_fog_inscattering_brightness)
        .or_else(|| sanitize_nonneg_f32(sample.exp_fog_opposite_brightness))
    {
        hf.brightness = b;
    }
    if let Some(start) = sanitize_nonneg_f32(sample.exp_fog_start_distance) {
        hf.start_distance = start;
        if hf.extinction_distance.is_finite() {
            hf.extinction_distance = hf.extinction_distance.max(start);
        }
    }
    if let Some(falloff) = sanitize_nonneg_f32(sample.exp_fog_height_falloff) {
        hf.height_falloff = Some(falloff);
    }
    if let Some(max_op) = sample
        .exp_fog_max_opacity
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0))
    {
        hf.max_opacity = Some(max_op);
    }
}

fn apply_sample_to_height_fog(hf: &mut HeightFog, sample: &DayNightSample) {
    if let Some(rgb) = sanitize_nonneg_rgb(sample.fog_color) {
        hf.color = rgb;
    }
    if let Some(d) = sample.fog_density.filter(|v| v.is_finite() && *v > 0.0) {
        hf.density = d;
    }
    if let Some(b) = sanitize_nonneg_f32(sample.fog_brightness) {
        hf.brightness = b;
    }
    if let Some(start) = sanitize_nonneg_f32(sample.fog_start) {
        hf.start_distance = start;
        if hf.extinction_distance.is_finite() {
            hf.extinction_distance = hf.extinction_distance.max(start);
        }
    }
    if let Some(height) = sample.fog_height.filter(|v| v.is_finite()) {
        hf.height = height;
    }
}

fn sanitize_nonneg_f32(v: Option<f32>) -> Option<f32> {
    v.filter(|x| x.is_finite() && *x >= 0.0)
}

fn sanitize_nonneg_rgb(v: Option<[f32; 3]>) -> Option<[f32; 3]> {
    let rgb = v?;
    if rgb.iter().all(|c| c.is_finite()) {
        Some([rgb[0].max(0.0), rgb[1].max(0.0), rgb[2].max(0.0)])
    } else {
        None
    }
}

fn strip_upk_suffix(name: &str) -> &str {
    let trimmed = name.trim();
    if trimmed.len() >= 4 && trimmed.as_bytes()[trimmed.len() - 4..].eq_ignore_ascii_case(b".upk") {
        &trimmed[..trimmed.len() - 4]
    } else {
        trimmed
    }
}

fn is_light_level_name(name: &str) -> bool {
    let stem = strip_upk_suffix(name);
    stem.len() >= 6 && stem.as_bytes()[stem.len() - 6..].eq_ignore_ascii_case(b"_light")
}

fn is_glacial_map(map_name: &str) -> bool {
    matches!(
        strip_upk_suffix(map_name).to_ascii_lowercase().as_str(),
        "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro"
    )
}

/// Returns `true` when `map_name` names Southern Shelf (`SouthernShelf_P`, `SouthernShelf`, or
/// `Southern_Shelf`, ignoring `.upk` suffix, surrounding whitespace, and ASCII case; **UNVERIFIED**).
pub fn is_southern_shelf_map(map_name: &str) -> bool {
    matches!(
        strip_upk_suffix(map_name).to_ascii_lowercase().as_str(),
        "southernshelf_p" | "southernshelf" | "southern_shelf" | "southern_shelf_p"
    )
}

fn class_leaf(class_path: &str) -> &str {
    class_path.rsplit('.').next().unwrap_or(class_path)
}

fn prop_leaf(prop_name: &str) -> &str {
    prop_name.rsplit('.').next().unwrap_or(prop_name)
}

fn decode_interp_data(
    pkg: &Package,
    data_idx: i32,
) -> Option<(usize, DayNightCycle, DayNightExtendedCurves)> {
    let tagged = props::read_tagged(
        pkg,
        data_idx,
        PropertyPrefix::Ordinary.bytes(),
        &DayNightArrayTyper,
    )
    .ok()?;

    let interp_length = tagged.entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        ("InterpLength", PropValue::Float(f)) if f.is_finite() && *f > 0.0 => Some(*f),
        _ => None,
    });

    let mut group_indices: Vec<i32> = tagged
        .entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("InterpGroups", PropValue::Array(items)) => Some(
                items
                    .iter()
                    .filter_map(|v| match v {
                        PropValue::Object(idx) if *idx > 0 => Some(*idx),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap_or_default();

    // Fallback: direct child InterpGroup exports when InterpGroups array is absent.
    if group_indices.is_empty() {
        let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for idx in 1..=count {
            let Ok(obj) = pkg.object(idx) else {
                continue;
            };
            if obj.outer == data_idx
                && obj.class != 0
                && pkg.path_of(obj.class).ok().as_deref().map(class_leaf) == Some("InterpGroup")
            {
                group_indices.push(idx);
            }
        }
    }

    let mut cycle = DayNightCycle {
        duration: interp_length.unwrap_or(0.0),
        sun_color: None,
        sun_brightness: None,
        sky_upper_color: None,
        sky_upper_brightness: None,
        sky_lower_color: None,
        sky_lower_brightness: None,
        fog_color: None,
        fog_density: None,
        fog_brightness: None,
        fog_start: None,
        fog_height: None,
        sky_time_of_day: None,
    };
    let mut extended = DayNightExtendedCurves::default();

    for grp_idx in group_indices {
        decode_interp_group(pkg, grp_idx, &mut cycle, &mut extended);
    }

    let track_count = cycle.track_count();
    if track_count == 0 {
        return None;
    }

    // Require at least one primary lighting or fog track so non-DayNight Matinees (e.g. generic
    // material parameter animations) are not mistaken for a Day/Night lighting cycle.
    let has_lighting_track = cycle.sun_color.is_some()
        || cycle.sun_brightness.is_some()
        || cycle.sky_upper_color.is_some()
        || cycle.sky_upper_brightness.is_some()
        || cycle.fog_color.is_some()
        || cycle.fog_density.is_some()
        || cycle.fog_brightness.is_some()
        || cycle.fog_start.is_some();
    if !has_lighting_track {
        return None;
    }

    if !cycle.duration.is_finite() || cycle.duration <= 0.0 {
        cycle.duration = cycle.max_keyframe_time().max(FALLBACK_CYCLE_DURATION);
    }

    Some((track_count, cycle, extended))
}

/// Scans sibling `InterpData` exports in `pkg` (such as `Sanctuary_Light`'s `InterpData_0/3/4/5`)
/// for `BuildingLights` and `BuildingLights2` `InterpTrackVectorMaterialParam` states and merges
/// their ON/OFF colours (or animated curves) into `extended`.
fn merge_companion_building_lights(pkg: &Package, extended: &mut DayNightExtendedCurves) {
    let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut scratch_cycle = DayNightCycle {
        duration: 0.0,
        sun_color: None,
        sun_brightness: None,
        sky_upper_color: None,
        sky_upper_brightness: None,
        sky_lower_color: None,
        sky_lower_brightness: None,
        fog_color: None,
        fog_density: None,
        fog_brightness: None,
        fog_start: None,
        fog_height: None,
        sky_time_of_day: None,
    };

    for index in 1..=count {
        let Ok(entry) = pkg.object(index) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(entry.class) else {
            continue;
        };
        if class_leaf(&class_path) != "InterpData" {
            continue;
        }
        let Ok(tagged) = props::read_tagged(
            pkg,
            index,
            PropertyPrefix::Ordinary.bytes(),
            &DayNightArrayTyper,
        ) else {
            continue;
        };
        let mut group_indices: Vec<i32> = tagged
            .entries
            .iter()
            .find_map(|e| match (e.name.as_str(), &e.value) {
                ("InterpGroups", PropValue::Array(items)) => Some(
                    items
                        .iter()
                        .filter_map(|v| match v {
                            PropValue::Object(idx) if *idx > 0 => Some(*idx),
                            _ => None,
                        })
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .unwrap_or_default();
        if group_indices.is_empty() {
            for g_idx in 1..=count {
                let Ok(obj) = pkg.object(g_idx) else {
                    continue;
                };
                if obj.outer == index
                    && obj.class != 0
                    && pkg.path_of(obj.class).ok().as_deref().map(class_leaf) == Some("InterpGroup")
                {
                    group_indices.push(g_idx);
                }
            }
        }

        for grp_idx in group_indices {
            let Ok(grp_tagged) = props::read_tagged(
                pkg,
                grp_idx,
                PropertyPrefix::Ordinary.bytes(),
                &DayNightArrayTyper,
            ) else {
                continue;
            };
            let group_name = grp_tagged.entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
                ("GroupName", PropValue::Name(s)) | ("GroupName", PropValue::Str(s)) => Some(s.as_str()),
                _ => None,
            });
            if matches!(
                group_name.and_then(classify_group_name),
                Some(DayNightGroupKind::BuildingLights | DayNightGroupKind::BuildingLights2)
            ) {
                decode_interp_group(pkg, grp_idx, &mut scratch_cycle, extended);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DayNightGroupKind {
    DirectionalLight,
    SkyLight,
    Fog,
    FogExponential,
    SkyColor,
    Aurora,
    Moon,
    BuildingLights,
    BuildingLights2,
}

fn classify_group_name(name: &str) -> Option<DayNightGroupKind> {
    match name.trim().to_ascii_lowercase().as_str() {
        "directionallight" => Some(DayNightGroupKind::DirectionalLight),
        "skylight" => Some(DayNightGroupKind::SkyLight),
        "fog" => Some(DayNightGroupKind::Fog),
        "fogexponential" => Some(DayNightGroupKind::FogExponential),
        "skycolor" => Some(DayNightGroupKind::SkyColor),
        "aurora" => Some(DayNightGroupKind::Aurora),
        "moon" => Some(DayNightGroupKind::Moon),
        "buildinglights" => Some(DayNightGroupKind::BuildingLights),
        "buildinglights2" => Some(DayNightGroupKind::BuildingLights2),
        _ => None,
    }
}

fn decode_interp_group(
    pkg: &Package,
    grp_idx: i32,
    cycle: &mut DayNightCycle,
    extended: &mut DayNightExtendedCurves,
) {
    let Ok(tagged) = props::read_tagged(
        pkg,
        grp_idx,
        PropertyPrefix::Ordinary.bytes(),
        &DayNightArrayTyper,
    ) else {
        return;
    };

    let group_name = tagged.entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        ("GroupName", PropValue::Name(s)) | ("GroupName", PropValue::Str(s)) => Some(s.as_str()),
        _ => None,
    });
    let Some(group_kind) = group_name.and_then(classify_group_name) else {
        return;
    };

    let mut track_indices: Vec<i32> = tagged
        .entries
        .iter()
        .find_map(|e| match (e.name.as_str(), &e.value) {
            ("InterpTracks", PropValue::Array(items)) => Some(
                items
                    .iter()
                    .filter_map(|v| match v {
                        PropValue::Object(idx) if *idx > 0 => Some(*idx),
                        _ => None,
                    })
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .unwrap_or_default();

    // Fallback: direct child track exports when InterpTracks array is absent.
    if track_indices.is_empty() {
        let count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
        for idx in 1..=count {
            let Ok(obj) = pkg.object(idx) else {
                continue;
            };
            if obj.outer == grp_idx && obj.class != 0 {
                track_indices.push(idx);
            }
        }
    }

    for trk_idx in track_indices {
        decode_interp_track(pkg, trk_idx, group_kind, cycle, extended);
    }
}

fn decode_interp_track(
    pkg: &Package,
    trk_idx: i32,
    group_kind: DayNightGroupKind,
    cycle: &mut DayNightCycle,
    extended: &mut DayNightExtendedCurves,
) {
    let Ok(obj) = pkg.object(trk_idx) else {
        return;
    };
    if obj.class == 0 {
        return;
    }
    let Ok(cls_path) = pkg.path_of(obj.class) else {
        return;
    };
    let cls_leaf = class_leaf(&cls_path);
    if !matches!(
        cls_leaf,
        "InterpTrackColorProp"
            | "InterpTrackFloatProp"
            | "InterpTrackFloatMaterialParam"
            | "InterpTrackVectorMaterialParam"
            | "InterpTrackEvent"
    ) {
        return;
    }

    let Ok(tagged) = props::read_tagged(
        pkg,
        trk_idx,
        PropertyPrefix::Ordinary.bytes(),
        &DayNightArrayTyper,
    ) else {
        return;
    };

    // Respect disabled tracks.
    let disabled = tagged.entries.iter().any(|e| {
        e.name == "bDisableTrack" && matches!(e.value, PropValue::Bool(true))
    });
    if disabled {
        return;
    }

    match cls_leaf {
        "InterpTrackColorProp" => {
            let Some(prop_name) = find_name_or_str(&tagged.entries, "PropertyName") else {
                return;
            };
            let leaf = prop_leaf(prop_name).to_ascii_lowercase();
            let Some(curve) = decode_color_curve(&tagged.entries, "VectorTrack") else {
                return;
            };
            match (group_kind, leaf.as_str()) {
                (DayNightGroupKind::DirectionalLight, "lightcolor") if cycle.sun_color.is_none() => {
                    cycle.sun_color = Some(curve);
                }
                (DayNightGroupKind::DirectionalLight, "timeofdaydiffusecolor")
                    if extended.sun_tod_diffuse_color.is_none() =>
                {
                    extended.sun_tod_diffuse_color = Some(curve);
                }
                (DayNightGroupKind::DirectionalLight, "timeofdayspecularcolor")
                    if extended.sun_tod_specular_color.is_none() =>
                {
                    extended.sun_tod_specular_color = Some(curve);
                }
                (DayNightGroupKind::SkyLight, "lightcolor") if cycle.sky_upper_color.is_none() => {
                    cycle.sky_upper_color = Some(curve);
                }
                (DayNightGroupKind::SkyLight, "lowercolor") if cycle.sky_lower_color.is_none() => {
                    cycle.sky_lower_color = Some(curve);
                }
                (DayNightGroupKind::Fog, "lightcolor") if cycle.fog_color.is_none() => {
                    cycle.fog_color = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "lightinscatteringcolor")
                    if extended.exp_fog_inscattering_color.is_none() =>
                {
                    extended.exp_fog_inscattering_color = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "oppositelightcolor")
                    if extended.exp_fog_opposite_color.is_none() =>
                {
                    extended.exp_fog_opposite_color = Some(curve);
                }
                _ => {}
            }
        }
        "InterpTrackFloatProp" => {
            let Some(prop_name) = find_name_or_str(&tagged.entries, "PropertyName") else {
                return;
            };
            let leaf = prop_leaf(prop_name).to_ascii_lowercase();
            let Some(curve) = decode_float_curve(&tagged.entries, "FloatTrack") else {
                return;
            };
            match (group_kind, leaf.as_str()) {
                (DayNightGroupKind::DirectionalLight, "brightness")
                    if cycle.sun_brightness.is_none() =>
                {
                    cycle.sun_brightness = Some(curve);
                }
                (DayNightGroupKind::DirectionalLight, "timeofdaydiffusebrightness")
                    if extended.sun_tod_diffuse_brightness.is_none() =>
                {
                    extended.sun_tod_diffuse_brightness = Some(curve);
                }
                (DayNightGroupKind::DirectionalLight, "timeofdayspecularbrightness")
                    if extended.sun_tod_specular_brightness.is_none() =>
                {
                    extended.sun_tod_specular_brightness = Some(curve);
                }
                (DayNightGroupKind::SkyLight, "brightness")
                    if cycle.sky_upper_brightness.is_none() =>
                {
                    cycle.sky_upper_brightness = Some(curve);
                }
                (DayNightGroupKind::SkyLight, "lowerbrightness")
                    if cycle.sky_lower_brightness.is_none() =>
                {
                    cycle.sky_lower_brightness = Some(curve);
                }
                (DayNightGroupKind::Fog, "density") if cycle.fog_density.is_none() => {
                    cycle.fog_density = Some(curve);
                }
                (DayNightGroupKind::Fog, "lightbrightness") if cycle.fog_brightness.is_none() => {
                    cycle.fog_brightness = Some(curve);
                }
                (DayNightGroupKind::Fog, "startdistance") if cycle.fog_start.is_none() => {
                    cycle.fog_start = Some(curve);
                }
                (DayNightGroupKind::Fog, "height") if cycle.fog_height.is_none() => {
                    cycle.fog_height = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "fogdensity")
                    if extended.exp_fog_density.is_none() =>
                {
                    extended.exp_fog_density = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "startdistance")
                    if extended.exp_fog_start_distance.is_none() =>
                {
                    extended.exp_fog_start_distance = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "fogmaxopacity")
                    if extended.exp_fog_max_opacity.is_none() =>
                {
                    extended.exp_fog_max_opacity = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "fogheightfalloff")
                    if extended.exp_fog_height_falloff.is_none() =>
                {
                    extended.exp_fog_height_falloff = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "lightinscatteringbrightness")
                    if extended.exp_fog_inscattering_brightness.is_none() =>
                {
                    extended.exp_fog_inscattering_brightness = Some(curve);
                }
                (DayNightGroupKind::FogExponential, "oppositelightbrightness")
                    if extended.exp_fog_opposite_brightness.is_none() =>
                {
                    extended.exp_fog_opposite_brightness = Some(curve);
                }
                _ => {}
            }
        }
        "InterpTrackFloatMaterialParam" => {
            let Some(param_name) = find_name_or_str(&tagged.entries, "ParamName") else {
                return;
            };
            let leaf = prop_leaf(param_name).to_ascii_lowercase();
            let Some(curve) = decode_float_curve(&tagged.entries, "FloatTrack") else {
                return;
            };
            match (group_kind, leaf.as_str()) {
                (DayNightGroupKind::SkyColor, "time_of_day") if cycle.sky_time_of_day.is_none() => {
                    cycle.sky_time_of_day = Some(curve);
                }
                (DayNightGroupKind::SkyColor, "sky_brightness")
                    if extended.sky_brightness.is_none() =>
                {
                    extended.sky_brightness = Some(curve);
                }
                (DayNightGroupKind::SkyColor, "p_couldbrightness" | "p_cloudbrightness")
                    if extended.cloud_brightness.is_none() =>
                {
                    extended.cloud_brightness = Some(curve);
                }
                (DayNightGroupKind::SkyColor, "cloud_cap_opacity")
                    if extended.cloud_cap_opacity.is_none() =>
                {
                    extended.cloud_cap_opacity = Some(curve);
                }
                (DayNightGroupKind::SkyColor, "sun_spot_brightness")
                    if extended.sun_spot_brightness.is_none() =>
                {
                    extended.sun_spot_brightness = Some(curve);
                }
                (DayNightGroupKind::Aurora, "p_enableaurara" | "p_enableaurora")
                    if extended.enable_aurora.is_none() =>
                {
                    extended.enable_aurora = Some(curve);
                }
                (DayNightGroupKind::Moon, "p_moontime") if extended.moon_time.is_none() => {
                    extended.moon_time = Some(curve);
                }
                (DayNightGroupKind::Moon, "p_darkcolor") if extended.moon_dark_color.is_none() => {
                    extended.moon_dark_color = Some(curve);
                }
                (DayNightGroupKind::Moon, "time_of_day") if extended.moon_time_of_day.is_none() => {
                    extended.moon_time_of_day = Some(curve);
                }
                (DayNightGroupKind::Moon, "p_moontimebaseshadow")
                    if extended.moon_base_shadow.is_none() =>
                {
                    extended.moon_base_shadow = Some(curve);
                }
                _ => {}
            }
        }
        "InterpTrackVectorMaterialParam" => {
            let Some(param_name) = find_name_or_str(&tagged.entries, "ParamName") else {
                return;
            };
            let leaf = prop_leaf(param_name).to_ascii_lowercase();
            let Some(curve) = decode_color_curve(&tagged.entries, "VectorTrack") else {
                return;
            };
            match (group_kind, leaf.as_str()) {
                (
                    DayNightGroupKind::Moon,
                    "horizion_track_color_multiplier" | "horizon_track_color_multiplier",
                ) if extended.moon_horizon_color_multiplier.is_none() => {
                    extended.moon_horizon_color_multiplier = Some(curve);
                }
                (DayNightGroupKind::BuildingLights, "buildinglights") => {
                    record_building_lights_curve(
                        curve,
                        &mut extended.building_lights,
                        &mut extended.building_lights_on_color,
                        &mut extended.building_lights_off_color,
                    );
                }
                (DayNightGroupKind::BuildingLights2, "buildinglights" | "buildinglights2") => {
                    record_building_lights_curve(
                        curve,
                        &mut extended.building_lights2,
                        &mut extended.building_lights2_on_color,
                        &mut extended.building_lights2_off_color,
                    );
                }
                _ => {}
            }
        }
        "InterpTrackEvent" => {
            if group_kind != DayNightGroupKind::DirectionalLight {
                return;
            }
            let Some(events) = tagged.entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
                ("EventTrack", PropValue::Array(items)) => Some(items.as_slice()),
                _ => None,
            }) else {
                return;
            };
            for item in events {
                let PropValue::Struct { fields, .. } = item else {
                    continue;
                };
                let ev_time = fields.iter().find_map(|f| match (f.name.as_str(), &f.value) {
                    ("Time", PropValue::Float(v)) if v.is_finite() => Some(*v),
                    _ => None,
                });
                let ev_name = find_name_or_str(fields, "EventName");
                if let (Some(t), Some(name)) = (ev_time, ev_name) {
                    match name.trim().to_ascii_lowercase().as_str() {
                        "lightson" if extended.lights_on_time.is_none() => {
                            extended.lights_on_time = Some(t);
                        }
                        "lightsoff" if extended.lights_off_time.is_none() => {
                            extended.lights_off_time = Some(t);
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => {}
    }
}

/// Records either an animated multi-keyframe `BuildingLights` curve or a 1-keyframe companion
/// ON/OFF state (as cooked in `Sanctuary_Light`'s `InterpData_0/3/4/5`).
fn record_building_lights_curve(
    curve: ColorCurve,
    curve_slot: &mut Option<ColorCurve>,
    on_slot: &mut Option<[f32; 3]>,
    off_slot: &mut Option<[f32; 3]>,
) {
    if curve.points.len() >= 2 {
        if curve_slot.is_none() {
            *curve_slot = Some(curve);
        }
        return;
    }
    if let Some(first) = curve.points.first() {
        let rgb = [
            first.rgb[0].max(0.0),
            first.rgb[1].max(0.0),
            first.rgb[2].max(0.0),
        ];
        let peak = rgb[0].max(rgb[1]).max(rgb[2]);
        if peak > 1e-4 {
            if on_slot.is_none() {
                *on_slot = Some(rgb);
            }
        } else if off_slot.is_none() {
            *off_slot = Some(rgb);
        }
        if curve_slot.is_none() {
            *curve_slot = Some(curve);
        }
    }
}

fn find_name_or_str<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        (n, PropValue::Name(s)) | (n, PropValue::Str(s)) if n == name => Some(s.as_str()),
        _ => None,
    })
}

fn parse_interp_mode(value: &PropValue) -> Option<DayNightInterpMode> {
    match value {
        PropValue::Enum(s) | PropValue::Name(s) | PropValue::Str(s) => {
            DayNightInterpMode::from_name(s)
        }
        PropValue::Byte(b) => DayNightInterpMode::from_byte(*b),
        _ => None,
    }
}

fn decode_float_curve(entries: &[PropEntry], prop_name: &str) -> Option<FloatCurve> {
    let fields = entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        (n, PropValue::Struct { fields, .. }) if n == prop_name => Some(fields.as_slice()),
        _ => None,
    })?;
    let raw_points = fields.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        ("Points", PropValue::Array(items)) => Some(items.as_slice()),
        _ => None,
    })?;

    let mut keys = Vec::with_capacity(raw_points.len());
    for item in raw_points {
        let PropValue::Struct { fields: pfields, .. } = item else {
            continue;
        };
        let mut time = 0.0f32;
        let mut value = 0.0f32;
        let mut arrive_tangent = 0.0f32;
        let mut leave_tangent = 0.0f32;
        let mut mode = DayNightInterpMode::Linear;
        let mut valid = true;
        for f in pfields {
            match (f.name.as_str(), &f.value) {
                ("InVal", PropValue::Float(v)) => {
                    if v.is_finite() {
                        time = *v;
                    } else {
                        valid = false;
                    }
                }
                ("OutVal", PropValue::Float(v)) => {
                    if v.is_finite() {
                        value = *v;
                    } else {
                        valid = false;
                    }
                }
                ("ArriveTangent", PropValue::Float(v)) if v.is_finite() => {
                    arrive_tangent = *v;
                }
                ("LeaveTangent", PropValue::Float(v)) if v.is_finite() => {
                    leave_tangent = *v;
                }
                ("InterpMode", val) => {
                    if let Some(m) = parse_interp_mode(val) {
                        mode = m;
                    }
                }
                _ => {}
            }
        }
        if valid {
            keys.push(FloatHermiteKeyframe {
                time,
                value,
                arrive_tangent,
                leave_tangent,
                mode,
            });
        }
    }
    if keys.is_empty() {
        return None;
    }
    let curve = FloatCurve::from_hermite_keys(&keys);
    (!curve.points.is_empty()).then_some(curve)
}

fn decode_color_curve(entries: &[PropEntry], prop_name: &str) -> Option<ColorCurve> {
    let fields = entries.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        (n, PropValue::Struct { fields, .. }) if n == prop_name => Some(fields.as_slice()),
        _ => None,
    })?;
    let raw_points = fields.iter().find_map(|e| match (e.name.as_str(), &e.value) {
        ("Points", PropValue::Array(items)) => Some(items.as_slice()),
        _ => None,
    })?;

    let mut keys = Vec::with_capacity(raw_points.len());
    for item in raw_points {
        let PropValue::Struct { fields: pfields, .. } = item else {
            continue;
        };
        let mut time = 0.0f32;
        let mut rgb = [0.0f32; 3];
        let mut arrive_tangent = [0.0f32; 3];
        let mut leave_tangent = [0.0f32; 3];
        let mut mode = DayNightInterpMode::Linear;
        let mut valid = true;
        for f in pfields {
            match (f.name.as_str(), &f.value) {
                ("InVal", PropValue::Float(v)) => {
                    if v.is_finite() {
                        time = *v;
                    } else {
                        valid = false;
                    }
                }
                ("OutVal", PropValue::Struct { fields: vfields, .. }) => {
                    if let Some(vec3) = extract_vec3(vfields) {
                        rgb = [vec3[0].max(0.0), vec3[1].max(0.0), vec3[2].max(0.0)];
                    } else {
                        valid = false;
                    }
                }
                ("ArriveTangent", PropValue::Struct { fields: vfields, .. }) => {
                    if let Some(vec3) = extract_vec3(vfields) {
                        arrive_tangent = vec3;
                    }
                }
                ("LeaveTangent", PropValue::Struct { fields: vfields, .. }) => {
                    if let Some(vec3) = extract_vec3(vfields) {
                        leave_tangent = vec3;
                    }
                }
                ("InterpMode", val) => {
                    if let Some(m) = parse_interp_mode(val) {
                        mode = m;
                    }
                }
                _ => {}
            }
        }
        if valid {
            keys.push(ColorHermiteKeyframe {
                time,
                rgb,
                arrive_tangent,
                leave_tangent,
                mode,
            });
        }
    }
    if keys.is_empty() {
        return None;
    }
    let curve = ColorCurve::from_hermite_keys(&keys);
    (!curve.points.is_empty()).then_some(curve)
}

fn extract_vec3(fields: &[PropEntry]) -> Option<[f32; 3]> {
    let axis = |name: &str| {
        fields.iter().find_map(|e| match (e.name.as_str(), &e.value) {
            (n, PropValue::Float(v)) if n == name && v.is_finite() => Some(*v),
            _ => None,
        })
    };
    if let (Some(x), Some(y), Some(z)) = (axis("X"), axis("Y"), axis("Z")) {
        return Some([x, y, z]);
    }
    Some([axis("R")?, axis("G")?, axis("B")?])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::{HeightFog, SkyLight, Sun};
    use crate::scene::{Scene, SceneAssets, SceneLevel};
    use ow_core::units::Rotator;
    use ow_core::{PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{PackageBuilder, container};

    fn vec3_bytes(v: [f32; 3]) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&v[0].to_le_bytes());
        out[4..8].copy_from_slice(&v[1].to_le_bytes());
        out[8..12].copy_from_slice(&v[2].to_le_bytes());
        out
    }

    fn build_float_point(b: &mut PackageBuilder, in_val: f32, out_val: f32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(b.float_tag("InVal", in_val));
        bytes.extend(b.float_tag("OutVal", out_val));
        bytes.extend(b.none());
        bytes
    }

    fn build_vector_point(b: &mut PackageBuilder, in_val: f32, out_rgb: [f32; 3]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(b.float_tag("InVal", in_val));
        bytes.extend(b.struct_tag("OutVal", "Vector", &vec3_bytes(out_rgb)));
        bytes.extend(b.none());
        bytes
    }

    fn build_float_track_payload(
        b: &mut PackageBuilder,
        key_tag: &str,
        prop_name: &str,
        keys: &[(f32, f32)],
    ) -> Vec<u8> {
        let mut pts_raw = Vec::new();
        for &(t, v) in keys {
            pts_raw.extend(build_float_point(b, t, v));
        }
        let mut curve_body = Vec::new();
        curve_body.extend(b.array_tag("Points", keys.len() as i32, &pts_raw));
        curve_body.extend(b.none());

        let mut payload = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        payload.extend(b.name_tag(key_tag, prop_name));
        payload.extend(b.struct_tag("FloatTrack", "InterpCurveFloat", &curve_body));
        payload.extend(b.none());
        payload
    }

    fn build_color_track_payload(
        b: &mut PackageBuilder,
        prop_name: &str,
        keys: &[(f32, [f32; 3])],
    ) -> Vec<u8> {
        let mut pts_raw = Vec::new();
        for &(t, rgb) in keys {
            pts_raw.extend(build_vector_point(b, t, rgb));
        }
        let mut curve_body = Vec::new();
        curve_body.extend(b.array_tag("Points", keys.len() as i32, &pts_raw));
        curve_body.extend(b.none());

        let mut payload = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        payload.extend(b.name_tag("PropertyName", prop_name));
        payload.extend(b.struct_tag("VectorTrack", "InterpCurveVector", &curve_body));
        payload.extend(b.none());
        payload
    }

    fn build_obj_array_bytes(indices: &[i32]) -> Vec<u8> {
        let mut out = Vec::with_capacity(indices.len() * 4);
        for &idx in indices {
            out.extend_from_slice(&idx.to_le_bytes());
        }
        out
    }

    #[test]
    fn float_and_color_curves_interpolate_unsorted_clamped_and_guard_non_finite() {
        // Empty and non-finite queries return None.
        assert_eq!(FloatCurve::default().sample(1.0), None);
        assert_eq!(ColorCurve::default().sample(1.0), None);

        // Unsorted keys with NaN/Inf poisoned entries are ignored cleanly.
        let fc = FloatCurve {
            points: vec![
                FloatKeyframe { time: 20.0, value: 4.0 },
                FloatKeyframe { time: f32::NAN, value: 999.0 },
                FloatKeyframe { time: 0.0, value: 0.0 },
                FloatKeyframe { time: 10.0, value: f32::INFINITY },
                FloatKeyframe { time: 10.0, value: 2.0 },
            ],
        };
        assert_eq!(fc.sample(f32::NAN), None);
        assert_eq!(fc.sample(f32::INFINITY), None);
        assert_eq!(fc.sample(-5.0), Some(0.0));
        assert!((fc.sample(5.0).unwrap() - 1.0).abs() < 1e-6);
        assert!((fc.sample(15.0).unwrap() - 3.0).abs() < 1e-6);
        assert_eq!(fc.sample(50.0), Some(4.0));

        // ColorCurve clamps negative channels to 0 and interpolates unsorted keyframes accurately.
        let cc = ColorCurve {
            points: vec![
                ColorKeyframe { time: 10.0, rgb: [0.2, 0.4, 0.8] },
                ColorKeyframe { time: 0.0, rgb: [-0.5, 0.0, 1.0] },
                ColorKeyframe { time: 5.0, rgb: [f32::NAN, 0.5, 0.5] },
            ],
        };
        assert_eq!(cc.sample(f32::NAN), None);
        assert_eq!(cc.sample(-1.0), Some([0.0, 0.0, 1.0]));
        let mid = cc.sample(5.0).unwrap();
        assert!((mid[0] - 0.0).abs() < 1e-6 && (mid[1] - 0.2).abs() < 1e-6 && (mid[2] - 0.9).abs() < 1e-6, "{mid:?}");
        assert_eq!(cc.sample(10.0), Some([0.2, 0.4, 0.8]));
    }

    #[test]
    fn sample_at_wraps_modulo_duration_cleanly() {
        let cycle = DayNightCycle {
            duration: 100.0,
            sun_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe { time: 0.0, rgb: [1.0, 1.0, 1.0] },
                    ColorKeyframe { time: 50.0, rgb: [0.0, 0.5, 1.0] },
                    ColorKeyframe { time: 100.0, rgb: [1.0, 1.0, 1.0] },
                ],
            }),
            sun_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 4.0 },
                    FloatKeyframe { time: 50.0, value: 2.0 },
                    FloatKeyframe { time: 100.0, value: 4.0 },
                ],
            }),
            sky_upper_color: None,
            sky_upper_brightness: None,
            sky_lower_color: None,
            sky_lower_brightness: None,
            fog_color: None,
            fog_density: None,
            fog_brightness: None,
            fog_start: None,
            fog_height: None,
            sky_time_of_day: None,
        };

        // Positive wrap: 125.0 mod 100.0 == 25.0.
        let s_pos = cycle.sample_at(125.0);
        assert!((s_pos.time_sec - 25.0).abs() < 1e-5);
        assert!((s_pos.normalized_time - 0.25).abs() < 1e-5);
        assert!((s_pos.sun_brightness.unwrap() - 3.0).abs() < 1e-5);
        let rgb = s_pos.sun_color.unwrap();
        assert!((rgb[0] - 0.5).abs() < 1e-5 && (rgb[1] - 0.75).abs() < 1e-5 && (rgb[2] - 1.0).abs() < 1e-5);

        // Negative wrap: -25.0 mod 100.0 == 75.0.
        let s_neg = cycle.sample_at(-25.0);
        assert!((s_neg.time_sec - 75.0).abs() < 1e-5);
        assert!((s_neg.sun_brightness.unwrap() - 3.0).abs() < 1e-5);

        // Non-finite input wraps safely to 0.0.
        let s_nan = cycle.sample_at(f32::NAN);
        assert_eq!(s_nan.time_sec, 0.0);
        assert_eq!(s_nan.sun_brightness, Some(4.0));

        // Initial time mapping: Glacial gets twilight fraction; Sanctuary gets daytime 0.0.
        assert!((cycle.initial_time_for_map("Glacial_P") - 100.0 * GLACIAL_INITIAL_CYCLE_FRACTION).abs() < 1e-4);
        assert_eq!(cycle.initial_time_for_map("Sanctuary_P"), 0.0);
    }

    #[test]
    fn decodes_synthetic_daynight_interp_data_and_preserves_kismet_fog() {
        // Synthetic lighting sublevel containing InterpData with DirectionalLight, SkyLight, Fog,
        // and SkyColor groups (invented values only, AGENTS.md rule 9).
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_data = b.add_import("Core", "Class", pkg_engine, "InterpData");
        let cls_group = b.add_import("Core", "Class", pkg_engine, "InterpGroup");
        let cls_color = b.add_import("Core", "Class", pkg_engine, "InterpTrackColorProp");
        let cls_float = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatProp");
        let cls_mat_param = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatMaterialParam");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        // DirectionalLight tracks (testing both component-prefixed and bare property names, plus
        // an unrelated TimeOfDayDiffuseColor track that must NOT shadow LightColor).
        let sun_diffuse_p = build_color_track_payload(
            &mut b,
            "DominantDirectionalLightComponent0.TimeOfDayDiffuseColor",
            &[(0.0, [0.9, 0.1, 0.1])],
        );
        let sun_diffuse = b.add_export(cls_color, "SunDiffuseIgnored", sun_diffuse_p);

        let sun_color_p = build_color_track_payload(
            &mut b,
            "DominantDirectionalLightComponent0.LightColor",
            &[(0.0, [1.0, 0.9, 0.8]), (100.0, [0.1, 0.3, 0.9]), (200.0, [1.0, 0.9, 0.8])],
        );
        let sun_color = b.add_export(cls_color, "SunColorTrack", sun_color_p);

        let sun_bright_p = build_float_track_payload(
            &mut b,
            "PropertyName",
            "Brightness",
            &[(0.0, 5.0), (100.0, 2.0), (200.0, 5.0)],
        );
        let sun_bright = b.add_export(cls_float, "SunBrightTrack", sun_bright_p);

        // SkyLight tracks
        let sky_up_c_p = build_color_track_payload(
            &mut b,
            "SkyLightComponent0.LightColor",
            &[(0.0, [0.4, 0.6, 0.9]), (100.0, [0.02, 0.1, 0.5])],
        );
        let sky_up_c = b.add_export(cls_color, "SkyUpColor", sky_up_c_p);

        let sky_up_b_p = build_float_track_payload(
            &mut b,
            "PropertyName",
            "Brightness",
            &[(0.0, 1.2), (100.0, 1.8)],
        );
        let sky_up_b = b.add_export(cls_float, "SkyUpBright", sky_up_b_p);

        let sky_lo_c_p = build_color_track_payload(
            &mut b,
            "SkyLightComponent0.LowerColor",
            &[(0.0, [0.2, 0.3, 0.4]), (100.0, [0.05, 0.15, 0.35])],
        );
        let sky_lo_c = b.add_export(cls_color, "SkyLoColor", sky_lo_c_p);

        let sky_lo_b_p = build_float_track_payload(
            &mut b,
            "PropertyName",
            "SkyLightComponent0.LowerBrightness",
            &[(0.0, 0.15), (100.0, 0.25)],
        );
        let sky_lo_b = b.add_export(cls_float, "SkyLoBright", sky_lo_b_p);

        // Fog tracks
        let fog_c_p = build_color_track_payload(
            &mut b,
            "HeightFogComponent0.LightColor",
            &[(0.0, [0.6, 0.7, 0.9]), (100.0, [0.1, 0.35, 0.75])],
        );
        let fog_c = b.add_export(cls_color, "FogColor", fog_c_p);

        let fog_d_p = build_float_track_payload(
            &mut b,
            "PropertyName",
            "HeightFogComponent0.Density",
            &[(0.0, 1.5e-5), (100.0, 3.0e-5)],
        );
        let fog_d = b.add_export(cls_float, "FogDensity", fog_d_p);

        let fog_b_p = build_float_track_payload(
            &mut b,
            "PropertyName",
            "HeightFogComponent0.LightBrightness",
            &[(0.0, 1.0), (100.0, 0.4)],
        );
        let fog_b = b.add_export(cls_float, "FogBright", fog_b_p);

        let fog_s_p = build_float_track_payload(
            &mut b,
            "PropertyName",
            "HeightFogComponent0.StartDistance",
            &[(0.0, 3_000.0), (100.0, 6_500.0)],
        );
        let fog_s = b.add_export(cls_float, "FogStart", fog_s_p);

        let fog_h_p = build_float_track_payload(
            &mut b,
            "PropertyName",
            "HeightFogComponent0.Height",
            &[(0.0, 8_000.0), (100.0, 12_000.0)],
        );
        let fog_h = b.add_export(cls_float, "FogHeight", fog_h_p);

        // SkyColor material scalar track
        let tod_p = build_float_track_payload(
            &mut b,
            "ParamName",
            "Time_of_Day",
            &[(0.0, 75.0), (100.0, 130.0)],
        );
        let tod = b.add_export(cls_mat_param, "SkyTod", tod_p);

        // Build groups
        let make_group = |b: &mut PackageBuilder, gname: &str, tracks: &[i32]| -> i32 {
            let mut p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            p.extend(b.name_tag("GroupName", gname));
            p.extend(b.array_tag("InterpTracks", tracks.len() as i32, &build_obj_array_bytes(tracks)));
            p.extend(b.none());
            let name = format!("InterpGroup_{gname}");
            b.add_export(cls_group, &name, p)
        };
        let g_sun = make_group(&mut b, "DirectionalLight", &[sun_diffuse, sun_color, sun_bright]);
        let g_sky = make_group(&mut b, "SkyLight", &[sky_up_c, sky_up_b, sky_lo_c, sky_lo_b]);
        let g_fog = make_group(&mut b, "Fog", &[fog_c, fog_d, fog_b, fog_s, fog_h]);
        let g_tod = make_group(&mut b, "SkyColor", &[tod]);

        let groups = [g_sun, g_sky, g_fog, g_tod];
        let mut data_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        data_p.extend(b.float_tag("InterpLength", 200.0));
        data_p.extend(b.array_tag("InterpGroups", groups.len() as i32, &build_obj_array_bytes(&groups)));
        data_p.extend(b.none());
        let data_exp = b.add_export(cls_data, "InterpData_0", data_p);
        b.set_outer(data_exp, pers);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_daynight_synth_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthArctic_Light.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthArctic_Light").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthArctic_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthArctic_Light".into(),
            package: pkg_id,
        });

        let cycle = DayNightCycle::extract(&mut defs, &mut space, &scene)
            .expect("should decode synthetic DayNightCycle");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(cycle.duration, 200.0);
        assert_eq!(cycle.track_count(), 12);

        let sample = cycle.sample_at(100.0);
        assert_eq!(sample.sun_color, Some([0.1, 0.3, 0.9]));
        assert_eq!(sample.sun_brightness, Some(2.0));
        assert_eq!(sample.sky_upper_color, Some([0.02, 0.1, 0.5]));
        assert_eq!(sample.sky_upper_brightness, Some(1.8));
        assert_eq!(sample.sky_lower_color, Some([0.05, 0.15, 0.35]));
        assert_eq!(sample.sky_lower_brightness, Some(0.25));
        assert_eq!(sample.fog_color, Some([0.1, 0.35, 0.75]));
        assert_eq!(sample.fog_density, Some(3.0e-5));
        assert_eq!(sample.fog_brightness, Some(0.4));
        assert_eq!(sample.fog_start, Some(6_500.0));
        assert_eq!(sample.fog_height, Some(12_000.0));
        assert_eq!(sample.sky_time_of_day, Some(130.0));

        // apply_daynight_sample updates sun, sky, and *_Light HeightFog while leaving
        // Kismet-activated persistent HeightFog_0 strictly intact!
        let persistent_fog = HeightFog {
            path: "TheWorld.PersistentLevel.HeightFog_0.HeightFogComponent_0".into(),
            level: "SynthArctic_P".into(),
            height: 1_500.0,
            color: [0.05, 0.25, 0.95],
            brightness: 1.0,
            density: 0.000_3,
            start_distance: 0.0,
            extinction_distance: 100_000.0,
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: true,
        };
        let light_fog = HeightFog {
            path: "TheWorld.PersistentLevel.HeightFog_0.HeightFogComponent_0".into(),
            level: "SynthArctic_Light".into(),
            height: 8_000.0,
            color: [0.6, 0.7, 0.9],
            brightness: 1.0,
            density: 1.5e-5,
            start_distance: 3_000.0,
            extinction_distance: 100_000.0,
            is_exponential: false,
            height_falloff: None,
            max_opacity: None,
            kismet_activated: false,
        };
        let mut lights = SceneLights::default();
        lights.sun = Some(Sun {
            path: "Sun".into(),
            level: "SynthArctic_Light".into(),
            rotation: Rotator::new(-8192, 0, 0),
            color: [1.0, 1.0, 1.0],
            brightness: 5.0,
            tags_at: 0,
            light_guid: None,
        });
        lights.sky = Some(SkyLight {
            path: "Sky".into(),
            level: "SynthArctic_Light".into(),
            color: [0.5, 0.5, 0.5],
            brightness: 1.0,
            lower_color: [0.2, 0.2, 0.2],
            lower_brightness: 0.1,
        });
        lights.height_fogs = vec![persistent_fog.clone(), light_fog];
        lights.height_fog = Some(persistent_fog.clone());

        apply_daynight_sample(&mut lights, &sample);

        assert_eq!(lights.sun.as_ref().unwrap().color, [0.1, 0.3, 0.9]);
        assert_eq!(lights.sun.as_ref().unwrap().brightness, 2.0);
        assert_eq!(lights.sky.as_ref().unwrap().color, [0.02, 0.1, 0.5]);
        assert_eq!(lights.sky.as_ref().unwrap().brightness, 1.8);
        assert_eq!(lights.sky.as_ref().unwrap().lower_color, [0.05, 0.15, 0.35]);
        assert_eq!(lights.sky.as_ref().unwrap().lower_brightness, 0.25);
        // Persistent Kismet-activated HeightFog_0 MUST remain untouched.
        assert_eq!(lights.height_fogs[0], persistent_fog);
        assert_eq!(lights.height_fog.as_ref(), Some(&persistent_fog));
        // Streaming *_Light HeightFog MUST receive the Matinee sample.
        assert_eq!(lights.height_fogs[1].color, [0.1, 0.35, 0.75]);
        assert_eq!(lights.height_fogs[1].density, 3.0e-5);
        assert_eq!(lights.height_fogs[1].brightness, 0.4);
        assert_eq!(lights.height_fogs[1].start_distance, 6_500.0);
        assert_eq!(lights.height_fogs[1].height, 12_000.0);
    }

    #[test]
    fn cubic_hermite_evaluates_smooth_tangents_vs_constant_step_and_linear_fallback() {
        // 1. Direct FloatHermiteKeyframe evaluation:
        //    - Segment [0, 10] with Curve mode and steep positive LeaveTangent=2.0 / ArriveTangent=-2.0
        //      arcs smoothly well above the linear midpoint (0.5).
        //    - Segment [10, 20] with CIM_Constant holds 1.0 until t=20.0, then steps to 5.0.
        //    - Segment [20, 30] with Curve mode and zero tangents falls back cleanly to linear.
        let fkeys = [
            FloatHermiteKeyframe {
                time: 0.0,
                value: 0.0,
                arrive_tangent: 0.0,
                leave_tangent: 2.0,
                mode: DayNightInterpMode::Curve,
            },
            FloatHermiteKeyframe {
                time: 10.0,
                value: 1.0,
                arrive_tangent: -2.0,
                leave_tangent: 0.0,
                mode: DayNightInterpMode::Constant,
            },
            FloatHermiteKeyframe {
                time: 20.0,
                value: 5.0,
                arrive_tangent: 0.0,
                leave_tangent: 0.0,
                mode: DayNightInterpMode::Curve,
            },
            FloatHermiteKeyframe {
                time: 30.0,
                value: 9.0,
                arrive_tangent: 0.0,
                leave_tangent: 0.0,
                mode: DayNightInterpMode::Linear,
            },
        ];
        // Exact Hermite at s = 0.5: h00=0.5, h10=0.125, h01=0.5, h11=-0.125, dt=10.0:
        // 0.5*0 + 0.125*(10*2) + (-0.125)*(10*-2) + 0.5*1 = 2.5 + 2.5 + 0.5 = 5.5 (vs linear 0.5).
        let mid_direct = eval_float_hermite(&fkeys, 5.0).unwrap();
        assert!((mid_direct - 5.5).abs() < 1e-5, "expected exact Hermite 5.5, got {mid_direct}");
        // CIM_Constant holds 1.0 across [10.0, 20.0), jumps to 5.0 at 20.0.
        assert_eq!(eval_float_hermite(&fkeys, 10.0), Some(1.0));
        assert_eq!(eval_float_hermite(&fkeys, 15.0), Some(1.0));
        assert_eq!(eval_float_hermite(&fkeys, 19.999), Some(1.0));
        assert_eq!(eval_float_hermite(&fkeys, 20.0), Some(5.0));
        // Zero-tangent Curve falls back cleanly to linear (midpoint 7.0, quarter 6.0).
        assert!((eval_float_hermite(&fkeys, 22.5).unwrap() - 6.0).abs() < 1e-5);
        assert!((eval_float_hermite(&fkeys, 25.0).unwrap() - 7.0).abs() < 1e-5);

        // Baked FloatCurve matches direct Hermite, CIM_Constant step, and linear fallback.
        let baked_f = FloatCurve::from_hermite_keys(&fkeys);
        assert!((baked_f.sample(5.0).unwrap() - 5.5).abs() < 1e-3);
        assert_eq!(baked_f.sample(15.0), Some(1.0));
        assert_eq!(baked_f.sample(19.999), Some(1.0));
        assert_eq!(baked_f.sample(20.0), Some(5.0));
        assert!((baked_f.sample(22.5).unwrap() - 6.0).abs() < 1e-5);

        // 2. ColorHermiteKeyframe evaluation: smooth tangent bow + non-negative clamp + CIM_Constant.
        let ckeys = [
            ColorHermiteKeyframe {
                time: 0.0,
                rgb: [0.0, 0.2, 0.4],
                arrive_tangent: [0.0; 3],
                leave_tangent: [0.4, 0.0, -0.5],
                mode: DayNightInterpMode::Curve,
            },
            ColorHermiteKeyframe {
                time: 10.0,
                rgb: [0.4, 0.6, 0.4],
                arrive_tangent: [-0.4, 0.0, 0.5],
                leave_tangent: [0.0; 3],
                mode: DayNightInterpMode::Constant,
            },
            ColorHermiteKeyframe {
                time: 20.0,
                rgb: [1.0, 1.0, 1.0],
                arrive_tangent: [0.0; 3],
                leave_tangent: [0.0; 3],
                mode: DayNightInterpMode::Linear,
            },
        ];
        let cmid = eval_color_hermite(&ckeys, 5.0).unwrap();
        // R: 0.5*0 + 0.125*4 + (-0.125)*(-4) + 0.5*0.4 = 1.2; G: linear 0.4; B: clamped >= 0.0 (0.4 - 1.25 -> 0.0).
        assert!((cmid[0] - 1.2).abs() < 1e-5, "{cmid:?}");
        assert!((cmid[1] - 0.4).abs() < 1e-5, "{cmid:?}");
        assert_eq!(cmid[2], 0.0, "negative Hermite overshoot must clamp to 0.0: {cmid:?}");
        assert_eq!(eval_color_hermite(&ckeys, 19.5), Some([0.4, 0.6, 0.4]));
        assert_eq!(eval_color_hermite(&ckeys, 20.0), Some([1.0, 1.0, 1.0]));

        let baked_c = ColorCurve::from_hermite_keys(&ckeys);
        let bmid = baked_c.sample(5.0).unwrap();
        assert!((bmid[0] - 1.2).abs() < 1e-3 && (bmid[1] - 0.4).abs() < 1e-3 && bmid[2] == 0.0, "{bmid:?}");
        assert_eq!(baked_c.sample(19.5), Some([0.4, 0.6, 0.4]));
        assert_eq!(baked_c.sample(20.0), Some([1.0, 1.0, 1.0]));
    }

    #[test]
    fn decodes_synthetic_hermite_tangents_and_constant_interp_mode_from_package() {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_data = b.add_import("Core", "Class", pkg_engine, "InterpData");
        let cls_group = b.add_import("Core", "Class", pkg_engine, "InterpGroup");
        let cls_float = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatProp");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        // Build a synthetic Brightness track with:
        //   t=0 (val=1.0, LeaveTangent=0.8, CIM_CurveUser) -> t=10 (val=1.0, ArriveTangent=-0.8, CIM_Constant) -> t=20 (val=4.0, CIM_Linear)
        let mut pts_raw = Vec::new();
        pts_raw.extend(b.float_tag("InVal", 0.0));
        pts_raw.extend(b.float_tag("OutVal", 1.0));
        pts_raw.extend(b.float_tag("LeaveTangent", 0.8));
        pts_raw.extend(b.enum_tag("InterpMode", "EInterpCurveMode", "CIM_CurveUser"));
        pts_raw.extend(b.none());

        pts_raw.extend(b.float_tag("InVal", 10.0));
        pts_raw.extend(b.float_tag("OutVal", 1.0));
        pts_raw.extend(b.float_tag("ArriveTangent", -0.8));
        pts_raw.extend(b.enum_tag("InterpMode", "EInterpCurveMode", "CIM_Constant"));
        pts_raw.extend(b.none());

        pts_raw.extend(b.float_tag("InVal", 20.0));
        pts_raw.extend(b.float_tag("OutVal", 4.0));
        pts_raw.extend(b.enum_tag("InterpMode", "EInterpCurveMode", "CIM_Linear"));
        pts_raw.extend(b.none());

        let mut curve_body = Vec::new();
        curve_body.extend(b.array_tag("Points", 3, &pts_raw));
        curve_body.extend(b.none());

        let mut trk_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        trk_p.extend(b.name_tag("PropertyName", "Brightness"));
        trk_p.extend(b.struct_tag("FloatTrack", "InterpCurveFloat", &curve_body));
        trk_p.extend(b.none());
        let trk = b.add_export(cls_float, "SunBrightHermite", trk_p);

        let mut grp_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        grp_p.extend(b.name_tag("GroupName", "DirectionalLight"));
        grp_p.extend(b.array_tag("InterpTracks", 1, &build_obj_array_bytes(&[trk])));
        grp_p.extend(b.none());
        let grp = b.add_export(cls_group, "InterpGroup_DirectionalLight", grp_p);

        let mut data_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        data_p.extend(b.float_tag("InterpLength", 20.0));
        data_p.extend(b.array_tag("InterpGroups", 1, &build_obj_array_bytes(&[grp])));
        data_p.extend(b.none());
        let data_exp = b.add_export(cls_data, "InterpData_Hermite", data_p);
        b.set_outer(data_exp, pers);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_daynight_hermite_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthHermite_Light.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthHermite_Light").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthHermite_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthHermite_Light".into(),
            package: pkg_id,
        });

        let cycle = DayNightCycle::extract(&mut defs, &mut space, &scene)
            .expect("should decode synthetic Hermite DayNightCycle");
        let _ = std::fs::remove_dir_all(&dir);

        // At t=5.0 (s=0.5): Hermite = 1.0 + 0.125*(10*0.8) + (-0.125)*(10*-0.8) = 3.0 (linear would be 1.0!).
        let s_curve = cycle.sample_at(5.0).sun_brightness.unwrap();
        assert!((s_curve - 3.0).abs() < 1e-3, "expected Hermite bow ~3.0, got {s_curve}");
        // At t=15.0 and t=19.99: CIM_Constant holds 1.0 (linear would be 2.5 / 4.0!).
        assert_eq!(cycle.sample_at(15.0).sun_brightness, Some(1.0));
        assert_eq!(cycle.sample_at(19.99).sun_brightness, Some(1.0));
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn installed_glacial_light_decodes_daynight_and_matches_live_twilight() {
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let name = PackageName::parse("Glacial_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("Glacial_P scene");

        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let cycle = lights
            .day_night
            .as_ref()
            .expect("Glacial_P must decode DayNightCycle from Glacial_Light");
        assert!(cycle.duration > 0.0 && cycle.duration.is_finite());
        assert_eq!(cycle.track_count(), 12);

        let t0 = cycle.initial_time_for_map(&scene.map);
        let sample = cycle.sample_at(t0);
        let to_srgb_byte = |c: f32| -> u8 {
            (ow_core::num::pow_f32(c.clamp(0.0, 1.0), 1.0 / 2.2) * 255.0).round() as u8
        };
        let sun_bytes = sample.sun_color.unwrap().map(to_srgb_byte);
        let sky_bytes = sample.sky_upper_color.unwrap().map(to_srgb_byte);
        let fog_start = sample.fog_start.unwrap();
        let fog_bright = sample.fog_brightness.unwrap();

        // Live Borderlands2.exe (2026-12-15) confirmed cool arctic twilight values on Glacial_P.
        assert!(
            (i32::from(sun_bytes[0]) - 78).abs() <= 4
                && (i32::from(sun_bytes[1]) - 143).abs() <= 4
                && (i32::from(sun_bytes[2]) - 241).abs() <= 4,
            "sun_bytes={sun_bytes:?}"
        );
        assert!(
            sky_bytes[2] >= 175 && sky_bytes[0] <= 30 && (i32::from(sky_bytes[1]) - 86).abs() <= 6,
            "sky_bytes={sky_bytes:?}"
        );
        assert!((fog_start - 6_700.0).abs() <= 250.0, "fog_start={fog_start}");
        assert!((fog_bright - 0.40).abs() <= 0.02, "fog_bright={fog_bright}");

        // PostProcessVolume priority fix: Glacial_P.PostProcessVolume_0 (priority 1.0) wins.
        let pp = lights.post_process.as_ref().expect("Glacial_P post_process");
        assert!(pp.source.starts_with("Glacial_P:"), "got {}", pp.source);
        assert_eq!(pp.priority, 1.0);
        assert_eq!(pp.desaturation, 0.0);
        assert!((pp.mid_tones[2] - 0.8).abs() < 1e-4, "{:?}", pp.mid_tones);
    }

    #[test]
    fn decodes_extended_sanctuary_style_tracks_building_lights_and_daytime_anchor() {
        // Synthetic 200 s lighting sublevel exercising every extended InterpData_2 track
        // (TimeOfDayDiffuseColor/Brightness, sky_brightness, p_CouldBrightness, cloud_cap_opacity,
        // Sun_spot_brightness, p_EnableAurara, FogExponential, Moon p_moonTime, LightsOn/LightsOff
        // events) plus companion BuildingLights / BuildingLights2 InterpData exports (invented
        // values only, AGENTS.md rule 9).
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_data = b.add_import("Core", "Class", pkg_engine, "InterpData");
        let cls_group = b.add_import("Core", "Class", pkg_engine, "InterpGroup");
        let cls_color = b.add_import("Core", "Class", pkg_engine, "InterpTrackColorProp");
        let cls_float = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatProp");
        let cls_fmat = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatMaterialParam");
        let cls_vmat = b.add_import("Core", "Class", pkg_engine, "InterpTrackVectorMaterialParam");
        let cls_event = b.add_import("Core", "Class", pkg_engine, "InterpTrackEvent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        let build_vec_mat_payload =
            |b: &mut PackageBuilder, param_name: &str, keys: &[(f32, [f32; 3])]| -> Vec<u8> {
                let mut pts_raw = Vec::new();
                for &(t, rgb) in keys {
                    pts_raw.extend(build_vector_point(b, t, rgb));
                }
                let mut curve_body = Vec::new();
                curve_body.extend(b.array_tag("Points", keys.len() as i32, &pts_raw));
                curve_body.extend(b.none());
                let mut payload = vec![0u8; PropertyPrefix::Ordinary.bytes()];
                payload.extend(b.name_tag("ParamName", param_name));
                payload.extend(b.struct_tag("VectorTrack", "InterpCurveVector", &curve_body));
                payload.extend(b.none());
                payload
            };

        let make_group = |b: &mut PackageBuilder, gname: &str, exp_name: &str, tracks: &[i32]| -> i32 {
            let mut p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            p.extend(b.name_tag("GroupName", gname));
            p.extend(b.array_tag("InterpTracks", tracks.len() as i32, &build_obj_array_bytes(tracks)));
            p.extend(b.none());
            b.add_export(cls_group, exp_name, p)
        };

        let add_color = |b: &mut PackageBuilder, name: &str, prop: &str, keys: &[(f32, [f32; 3])]| -> i32 {
            let p = build_color_track_payload(b, prop, keys);
            b.add_export(cls_color, name, p)
        };
        let add_float = |b: &mut PackageBuilder, cls: i32, name: &str, key_tag: &str, prop: &str, keys: &[(f32, f32)]| -> i32 {
            let p = build_float_track_payload(b, key_tag, prop, keys);
            b.add_export(cls, name, p)
        };
        let add_vec_mat = |b: &mut PackageBuilder, name: &str, param: &str, keys: &[(f32, [f32; 3])]| -> i32 {
            let p = build_vec_mat_payload(b, param, keys);
            b.add_export(cls_vmat, name, p)
        };

        // 1. DirectionalLight group: LightColor, Brightness, TimeOfDayDiffuseColor,
        //    TimeOfDayDiffuseBrightness, plus LightsOn (10 s) / LightsOff (110 s) event track.
        let t_sun_c = add_color(
            &mut b,
            "SunColor",
            "DominantDirectionalLightComponent0.LightColor",
            &[(0.0, [1.0, 0.95, 0.85]), (60.0, [0.1, 0.2, 0.6]), (200.0, [1.0, 0.95, 0.85])],
        );
        let t_sun_b = add_float(
            &mut b,
            cls_float,
            "SunBright",
            "PropertyName",
            "Brightness",
            &[(0.0, 6.0), (60.0, 1.0), (200.0, 6.0)],
        );
        let t_tod_diff_c = add_color(
            &mut b,
            "SunTodDiffColor",
            "DominantDirectionalLightComponent0.TimeOfDayDiffuseColor",
            &[(0.0, [0.25, 0.45, 0.9]), (100.0, [0.85, 0.55, 0.25]), (200.0, [0.25, 0.45, 0.9])],
        );
        let t_tod_diff_b = add_float(
            &mut b,
            cls_float,
            "SunTodDiffBright",
            "PropertyName",
            "DominantDirectionalLightComponent0.TimeOfDayDiffuseBrightness",
            &[(0.0, 0.08), (100.0, 0.24), (200.0, 0.08)],
        );
        let mut ev_raw = Vec::new();
        for &(t, ev_name) in &[(10.0f32, "LightsOn"), (110.0f32, "LightsOff")] {
            ev_raw.extend(b.float_tag("Time", t));
            ev_raw.extend(b.name_tag("EventName", ev_name));
            ev_raw.extend(b.none());
        }
        let mut ev_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        ev_pay.extend(b.array_tag("EventTrack", 2, &ev_raw));
        ev_pay.extend(b.none());
        let t_lights_ev = b.add_export(cls_event, "LightsEvents", ev_pay);
        let g_sun = make_group(
            &mut b,
            "DirectionalLight",
            "Grp_Dir",
            &[t_sun_c, t_sun_b, t_tod_diff_c, t_tod_diff_b, t_lights_ev],
        );

        // 2. SkyColor group: Time_of_Day, sky_brightness, p_CouldBrightness, cloud_cap_opacity, Sun_spot_brightness.
        let t_tod = add_float(&mut b, cls_fmat, "SkyTod", "ParamName", "Time_of_Day", &[(0.0, 75.0), (200.0, 175.0)]);
        let t_sky_b = add_float(&mut b, cls_fmat, "SkyBright", "ParamName", "sky_brightness", &[(0.0, 9.0), (100.0, 2.0), (200.0, 9.0)]);
        let t_cloud_b = add_float(&mut b, cls_fmat, "CloudBright", "ParamName", "p_CouldBrightness", &[(0.0, 0.2), (100.0, 0.8), (200.0, 0.2)]);
        let t_cloud_op = add_float(&mut b, cls_fmat, "CloudCapOpacity", "ParamName", "cloud_cap_opacity", &[(0.0, 1.0), (100.0, 0.3), (200.0, 1.0)]);
        let t_sun_spot = add_float(&mut b, cls_fmat, "SunSpotBright", "ParamName", "Sun_spot_brightness", &[(0.0, 45.0), (100.0, 5.0), (200.0, 45.0)]);
        let g_sky = make_group(
            &mut b,
            "SkyColor",
            "Grp_SkyColor",
            &[t_tod, t_sky_b, t_cloud_b, t_cloud_op, t_sun_spot],
        );

        // 3. Aurora group: p_EnableAurara.
        let t_aurora = add_float(&mut b, cls_fmat, "AuroraEnable", "ParamName", "p_EnableAurara", &[(0.0, 0.0), (60.0, 1.0), (200.0, 0.0)]);
        let g_aurora = make_group(&mut b, "Aurora", "Grp_Aurora", &[t_aurora]);

        // 4. FogExponential group.
        let t_ef_in = add_color(
            &mut b,
            "ExpFogInscatter",
            "HeightFogComponent0.LightInscatteringColor",
            &[(0.0, [0.15, 0.45, 0.95]), (100.0, [0.05, 0.15, 0.45])],
        );
        let t_ef_den = add_float(&mut b, cls_float, "ExpFogDensity", "PropertyName", "HeightFogComponent0.FogDensity", &[(0.0, 0.05), (100.0, 0.15)]);
        let t_ef_op = add_float(&mut b, cls_float, "ExpFogMaxOp", "PropertyName", "HeightFogComponent0.FogMaxOpacity", &[(0.0, 0.4), (100.0, 0.8)]);
        let t_ef_fall = add_float(&mut b, cls_float, "ExpFogFalloff", "PropertyName", "HeightFogComponent0.FogHeightFalloff", &[(0.0, 1.5), (100.0, 2.5)]);
        let t_ef_start = add_float(&mut b, cls_float, "ExpFogStart", "PropertyName", "HeightFogComponent0.StartDistance", &[(0.0, 4000.0), (100.0, 6000.0)]);
        let g_exp_fog = make_group(
            &mut b,
            "FogExponential",
            "Grp_ExpFog",
            &[t_ef_in, t_ef_den, t_ef_op, t_ef_fall, t_ef_start],
        );

        // 5. Moon group: p_moonTime + Horizion_track_color_multiplier.
        let t_moon = add_float(&mut b, cls_fmat, "MoonTime", "ParamName", "p_moonTime", &[(0.0, 0.0), (200.0, 1.0)]);
        let t_moon_hz = add_vec_mat(&mut b, "MoonHorizon", "Horizion_track_color_multiplier", &[(0.0, [10.0, 10.0, 10.0]), (200.0, [14.0, 14.0, 14.0])]);
        let g_moon = make_group(&mut b, "Moon", "Grp_Moon", &[t_moon, t_moon_hz]);

        // Main InterpData_2 (200 s cycle).
        let groups_main = [g_sun, g_sky, g_aurora, g_exp_fog, g_moon];
        let mut d_main_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        d_main_p.extend(b.float_tag("InterpLength", 200.0));
        d_main_p.extend(b.array_tag("InterpGroups", groups_main.len() as i32, &build_obj_array_bytes(&groups_main)));
        d_main_p.extend(b.none());
        let d_main = b.add_export(cls_data, "InterpData_2", d_main_p);
        b.set_outer(d_main, pers);

        // 6. Companion BuildingLights (OFF + ON) and BuildingLights2 (ON) InterpData exports.
        let make_bldg_data = |b: &mut PackageBuilder, dname: &str, gname: &str, rgb: [f32; 3]| {
            let trk_p = build_vec_mat_payload(b, "BuildingLights", &[(0.0, rgb)]);
            let trk = b.add_export(cls_vmat, &format!("Trk_{dname}"), trk_p);
            let grp = make_group(b, gname, &format!("Grp_{dname}"), &[trk]);
            let mut dp = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            dp.extend(b.array_tag("InterpGroups", 1, &build_obj_array_bytes(&[grp])));
            dp.extend(b.none());
            let d = b.add_export(cls_data, dname, dp);
            b.set_outer(d, pers);
        };
        make_bldg_data(&mut b, "InterpData_0", "BuildingLights", [0.0, 0.0, 0.0]);
        make_bldg_data(&mut b, "InterpData_3", "BuildingLights", [0.55, 0.42, 0.24]);
        make_bldg_data(&mut b, "InterpData_5", "BuildingLights2", [0.48, 0.36, 0.20]);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_s22_daynight_ext_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthTown_Light.upk", &pkg_bytes)];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let pkg_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthTown_Light").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthTown_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthTown_Light".into(),
            package: pkg_id,
        });

        let (cycle, ext) = DayNightCycle::extract_with_extended(&mut defs, &mut space, &scene)
            .expect("should decode cycle + extended Sanctuary-style tracks");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(cycle.duration, 200.0);
        assert_eq!(cycle.daytime_anchor_time(), 0.0);
        assert_eq!(cycle.initial_time_for_map("Sanctuary_P"), 0.0);
        assert!(!should_apply_initial_on_load("Sanctuary_P"));
        assert!(should_apply_initial_on_load("Glacial_P"));
        assert!((cycle.initial_time_for_map("Glacial_P") - 72.0).abs() < 1e-4);

        // Daytime sample at t = 0.0: bright sun, BuildingLights OFF, aurora OFF, moon_time 0.0.
        let day = cycle.sample_extended_at(&ext, cycle.daytime_anchor_time());
        assert_eq!(day.base.sun_brightness, Some(6.0));
        assert_eq!(day.sun_tod_diffuse_color, Some([0.25, 0.45, 0.9]));
        assert_eq!(day.sun_tod_diffuse_brightness, Some(0.08));
        assert_eq!(day.sky_brightness, Some(9.0));
        assert_eq!(day.cloud_brightness, Some(0.2));
        assert_eq!(day.cloud_cap_opacity, Some(1.0));
        assert_eq!(day.sun_spot_brightness, Some(45.0));
        assert_eq!(day.enable_aurora, Some(0.0));
        assert_eq!(day.moon_time, Some(0.0));
        assert_eq!(day.moon_horizon_color_multiplier, Some([10.0, 10.0, 10.0]));
        assert_eq!(day.exp_fog_density, Some(0.05));
        assert_eq!(day.building_lights, Some([0.0, 0.0, 0.0]));
        assert_eq!(day.building_lights2, Some([0.0, 0.0, 0.0]));

        // Nighttime sample at t = 60.0 (inside LightsOn=10..LightsOff=110): BuildingLights ON, aurora ON!
        let night = cycle.sample_extended_at(&ext, 60.0);
        assert_eq!(night.enable_aurora, Some(1.0));
        assert_eq!(night.building_lights, Some([0.55, 0.42, 0.24]));
        assert_eq!(night.building_lights2, Some([0.48, 0.36, 0.20]));
        assert!((night.moon_time.unwrap() - 0.3).abs() < 1e-5);

        // Afternoon sample at t = 150.0 (past LightsOff=110): BuildingLights back OFF!
        let afternoon = cycle.sample_extended_at(&ext, 150.0);
        assert_eq!(afternoon.building_lights, Some([0.0, 0.0, 0.0]));
        assert_eq!(afternoon.building_lights2, Some([0.0, 0.0, 0.0]));

        // apply_daynight_extended_sample updates exponential HeightFog while preserving Kismet fog.
        let mut lights = SceneLights::default();
        let exp_fog = HeightFog {
            path: "ExpFog".into(),
            level: "SynthTown_Light".into(),
            is_exponential: true,
            ..Default::default()
        };
        lights.height_fogs = vec![exp_fog];
        let mid = cycle.sample_extended_at(&ext, 100.0);
        apply_daynight_extended_sample(&mut lights, &mid);
        assert_eq!(lights.height_fogs[0].density, 0.15);
        assert_eq!(lights.height_fogs[0].max_opacity, Some(0.8));
        assert_eq!(lights.height_fogs[0].height_falloff, Some(2.5));
        assert_eq!(lights.height_fogs[0].start_distance, 6000.0);
    }

    #[test]
    fn southern_shelf_map_uses_daytime_anchor_while_glacial_and_sanctuary_stay_invariant() {
        // `is_southern_shelf_map` matches canonical & alias stems cleanly (case/whitespace/`.upk` insensitive).
        for matching in [
            "SouthernShelf_P",
            "southernshelf_p",
            "SouthernShelf_P.upk",
            "SouthernShelf",
            "southernshelf",
            "southern_shelf",
            "  Southern_Shelf.upk ",
        ] {
            assert!(
                is_southern_shelf_map(matching),
                "expected is_southern_shelf_map({matching:?}) == true"
            );
            assert!(
                should_apply_initial_on_load(matching),
                "expected should_apply_initial_on_load({matching:?}) == true"
            );
            assert_eq!(
                initial_cycle_fraction_for_map(matching),
                SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION
            );
            assert_eq!(initial_cycle_fraction_for_map(matching), 0.0);
        }

        // Non-SouthernShelf maps do not match `is_southern_shelf_map`.
        for non_matching in ["Glacial_P", "Sanctuary_P", "Cove_P", "Ice_P", ""] {
            assert!(
                !is_southern_shelf_map(non_matching),
                "expected is_southern_shelf_map({non_matching:?}) == false"
            );
        }

        // Synthetic 200 s day/night cycle matching SouthernShelf_Light's duration.
        let cycle = DayNightCycle {
            duration: 200.0,
            sun_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe {
                        time: 0.0,
                        rgb: [0.95, 0.90, 0.80],
                    },
                    ColorKeyframe {
                        time: 100.0,
                        rgb: [0.10, 0.14, 0.25],
                    },
                ],
            }),
            sun_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe {
                        time: 0.0,
                        value: 3.0,
                    },
                    FloatKeyframe {
                        time: 100.0,
                        value: 0.2,
                    },
                ],
            }),
            sky_upper_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe {
                        time: 0.0,
                        rgb: [0.20, 0.35, 0.60],
                    },
                    ColorKeyframe {
                        time: 100.0,
                        rgb: [0.02, 0.04, 0.08],
                    },
                ],
            }),
            sky_upper_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe {
                        time: 0.0,
                        value: 0.9,
                    },
                    FloatKeyframe {
                        time: 100.0,
                        value: 0.15,
                    },
                ],
            }),
            sky_lower_color: None,
            sky_lower_brightness: None,
            fog_color: None,
            fog_density: Some(FloatCurve {
                points: vec![
                    FloatKeyframe {
                        time: 0.0,
                        value: 2.5e-6,
                    },
                    FloatKeyframe {
                        time: 100.0,
                        value: 8.0e-6,
                    },
                ],
            }),
            fog_brightness: None,
            fog_start: None,
            fog_height: None,
            sky_time_of_day: None,
        };

        // SouthernShelf_P anchors at crisp sunlit daytime (0.0 s), Glacial_P stays at twilight
        // (0.36 * 200 = 72.0 s), and Sanctuary_P stays at 0.0 s with should_apply_initial_on_load == false.
        assert_eq!(cycle.initial_time_for_map("SouthernShelf_P"), 0.0);
        assert_eq!(cycle.initial_time_for_map("SouthernShelf_P"), cycle.daytime_anchor_time());
        assert!((cycle.initial_time_for_map("Glacial_P") - 72.0).abs() < 1.0e-4);
        assert_eq!(initial_cycle_fraction_for_map("Glacial_P"), GLACIAL_INITIAL_CYCLE_FRACTION);
        assert!(should_apply_initial_on_load("Glacial_P"));
        assert_eq!(cycle.initial_time_for_map("Sanctuary_P"), 0.0);
        assert_eq!(initial_cycle_fraction_for_map("Sanctuary_P"), DEFAULT_DAYTIME_CYCLE_FRACTION);
        assert!(!should_apply_initial_on_load("Sanctuary_P"));

        // Applying the initial SouthernShelf_P sample sets sunlit daytime values onto SceneLights.
        let mut lights = SceneLights::default();
        lights.sun = Some(Sun {
            path: "SynthSun".into(),
            level: "SouthernShelf_Light".into(),
            rotation: Rotator::new(-8192, 0, 0),
            color: [0.1, 0.1, 0.1],
            brightness: 0.1,
            tags_at: 0,
            light_guid: None,
        });
        lights.sky = Some(SkyLight {
            path: "SynthSky".into(),
            level: "SouthernShelf_Light".into(),
            color: [0.05, 0.05, 0.05],
            brightness: 0.1,
            lower_color: [0.05, 0.05, 0.05],
            lower_brightness: 0.1,
        });
        lights.height_fogs = vec![HeightFog {
            path: "SynthFog".into(),
            level: "SouthernShelf_Light".into(),
            density: 1.0e-4,
            ..Default::default()
        }];
        let sample = cycle.sample_at(cycle.initial_time_for_map("SouthernShelf_P"));
        apply_daynight_sample(&mut lights, &sample);
        assert!(lights.day_night_applied);
        assert_eq!(lights.sun.as_ref().unwrap().brightness, 3.0);
        assert_eq!(lights.sky.as_ref().unwrap().brightness, 0.9);
        assert!((lights.height_fogs[0].density - 2.5e-6).abs() < 1.0e-9);
    }

    #[test]
    #[ignore = "reads the installed game (OW_BL2_ROOT)"]
    fn installed_sanctuary_light_decodes_full_200s_daynight_extended_tracks() {
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let install = crate::find_install(&root).expect("BL2 install");
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let name = PackageName::parse("Sanctuary_P").unwrap();
        let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("Sanctuary_P scene");
        let lights = SceneLights::read(&mut defs, &mut space, &scene);

        let cycle = lights
            .day_night
            .as_ref()
            .expect("Sanctuary_P must decode DayNightCycle from Sanctuary_Light");
        let ext = lights
            .day_night_extended
            .as_ref()
            .expect("Sanctuary_P must decode DayNightExtendedCurves from Sanctuary_Light");
        assert!((cycle.duration - 200.0).abs() < 1e-3, "duration={}", cycle.duration);
        assert_eq!(cycle.track_count(), 12);
        assert!(ext.sun_tod_diffuse_color.is_some());
        assert!(ext.sun_tod_diffuse_brightness.is_some());
        assert!(ext.sky_brightness.is_some());
        assert!(ext.cloud_brightness.is_some());
        assert!(ext.cloud_cap_opacity.is_some());
        assert!(ext.sun_spot_brightness.is_some());
        assert!(ext.enable_aurora.is_some());
        assert!(ext.exp_fog_density.is_some());
        assert!(ext.moon_time.is_some());
        assert!(ext.building_lights_on_color.is_some());
        assert!(ext.building_lights2_on_color.is_some());
        assert!(ext.lights_on_time.is_some() && ext.lights_off_time.is_some());

        // Daytime anchor (0.0 s) starts in sunlit daytime with building lights OFF.
        let s_day = lights
            .sample_day_night_extended(cycle.daytime_anchor_time())
            .expect("extended daytime sample");
        assert!(s_day.base.sun_brightness.unwrap() > 5.0);
        assert_eq!(s_day.building_lights, Some([0.0, 0.0, 0.0]));

        // Nighttime window (midpoint between LightsOn and LightsOff) turns BuildingLights ON.
        let mid_night = 0.5 * (ext.lights_on_time.unwrap() + ext.lights_off_time.unwrap());
        let s_night = lights
            .sample_day_night_extended(mid_night)
            .expect("extended night sample");
        let bl = s_night.building_lights.expect("BuildingLights at night");
        assert!(bl[0] > 0.1 && bl[1] > 0.1 && bl[2] > 0.1, "night building_lights={bl:?}");
    }
}
