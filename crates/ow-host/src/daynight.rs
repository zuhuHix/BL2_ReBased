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
//! - `Glacial_P` opening lighting driven by `Glacial_Light`'s `InterpData` at `0.2095` of cycle
//!   duration (`t = 41.90 s` on the 200 s cycle) under UE3 cubic Hermite evaluation (including
//!   zero-tangent `CIM_CurveAutoClamped` smoothstep segments), `SouthernShelf_P` (`t ~ 1.51 s`
//!   near map-start `0.0`), and `Sanctuary_P` (`t ~ 1.41 s` near map-start `0.0`), plus static
//!   preservation of `HeightFogComponent.Height` across Matinee updates, were confirmed against
//!   live `Borderlands2.exe` `bl-sdk` captures (matching all live directional, sky-light, and
//!   height-fog tracks to within <= 1 LSB / < 0.01%).
//! - Live runtime progression rate and `SkyColor.Time_of_Day` period-100 strip-axis scaling
//!   (`0..100` -> `0..256` column axis in `render.rs`) are calibrated against the cooked BL2 sky
//!   transition strip and live screenshots; exact native sky-material shader constants remain
//!   **UNVERIFIED** in the running game.
//! - Extended Pandoran 24-hour C1-continuous sky/lighting biome curves ([`PandoraSkyPreset`],
//!   [`PandoraTimePeriod`], [`PandoraLightingSample`]) and celestial sky-layer state
//!   ([`CelestialSkyState`]: scrolling cloud parallax UVs, Helios H-station orbital pose &
//!   Hyperion eye beacon pulse, Elpis moon orbit/phasing & night moonlight directional fill;
//!   Lane WC-8) remain **UNVERIFIED** artistic host models.

use ow_core::num::{asin_f64, cos_f64, exp_f64, sin_f64, sqrt_f64};
use ow_defs::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropValue};

use crate::lighting::{HeightFog, SceneLights};
use crate::scene::Scene;

/// Fallback cycle duration (seconds) when `InterpData.InterpLength` and all keyframe times are `<= 0`.
const FALLBACK_CYCLE_DURATION: f32 = 1.0;

/// Normalized cycle position (`t / duration`) for `Glacial_P`'s opening twilight arctic lighting
/// (`41.90 s / 200.0 s = 0.2095`), confirmed against live `Borderlands2.exe` `bl-sdk` captures
/// under true UE3 cubic Hermite evaluation (matches all 10 live directional, sky, and height-fog
/// tracks to <= 1 LSB / < 0.01%).
pub const GLACIAL_INITIAL_CYCLE_FRACTION: f32 = 0.2095;

/// Period of cooked `SkyColor.Time_of_Day` `InterpTrackFloatMaterialParam` curves across BL2
/// lighting sublevels (`75.0` daytime -> `90.0` sunset -> `125.0` twilight/night -> `145.0`
/// sunrise -> `175.0` afternoon wrapping seamlessly back to `75.0 mod 100.0`; confirmed against
/// `Glacial_Light`, `SouthernShelf_Light`, and `Sanctuary_Light` cooked tracks and sky strip).
pub const SKY_TIME_OF_DAY_COOKED_PERIOD: f32 = 100.0;

/// Width of the host sky-strip `Time_of_Day` axis expected by `render.rs::normalize_sky_time_column`
/// (`SKY_TIME_AXIS = 256.0`; **UNVERIFIED**).
pub const SKY_STRIP_TIME_AXIS: f32 = 256.0;

/// Maps a cooked UE3 `SkyColor.Time_of_Day` scalar (period `100.0`, where `75.0`/`175.0` is bright
/// daytime blue sky, `90.0` is sunset, `125.0` is deep twilight/night, and `145.0` is sunrise) onto
/// the host sky-strip axis `[0.0, 256.0)` consumed by `render.rs::normalize_sky_time_column`.
///
/// Non-finite inputs return `0.0`.
pub fn sky_time_of_day_to_strip_axis(raw_tod: f32) -> f32 {
    if !raw_tod.is_finite() {
        return 0.0;
    }
    let wrapped = wrap_f64_period(f64::from(raw_tod), f64::from(SKY_TIME_OF_DAY_COOKED_PERIOD));
    let mapped = (wrapped / f64::from(SKY_TIME_OF_DAY_COOKED_PERIOD))
        * f64::from(SKY_STRIP_TIME_AXIS);
    let out = mapped as f32;
    if !out.is_finite() || out >= SKY_STRIP_TIME_AXIS || out == 0.0 {
        0.0
    } else {
        out
    }
}

/// Normalized cycle position (`t / duration`) for `SouthernShelf_P`'s crisp sunlit daytime anchor
/// on `SouthernShelf_Light`'s 200 s Day/Night Matinee cycle (**UNVERIFIED**).
pub const SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION: f32 = 0.0;

/// Normalized cycle position (`t / duration`) for `Ice_P` (Three Horns - Divide) on
/// `Ice_Light.upk`'s 200 s Day/Night Matinee cycle (`0.0` daytime anchor; **UNVERIFIED**).
pub const ICE_INITIAL_CYCLE_FRACTION: f32 = 0.0;

/// Normalized cycle position (`t / duration`) for `Menumap`'s sunlit Pandora daytime anchor
/// (`0.0 s / 200.0 s = 0.0`, where `Sun` is `[1.0, 1.0, 1.0]`, `SkyLight` upper brightness is
/// `1.0`, `GBXDominantLightmapDiffuseColor` brightness is `0.10`, `cloud_brightness` is `1.0`,
/// and `SkyColor.Time_of_Day` is `192.0` on `Menumap`'s 200 s `DayNightCycle`; **UNVERIFIED**).
pub const MENUMAP_INITIAL_CYCLE_FRACTION: f32 = 0.0;

/// Normalized cycle position (`t / duration`) for `Sanctuary_P` on `Sanctuary_Light.upk`'s 200 s
/// Day/Night Matinee cycle (`0.0 s / 200.0 s = 0.0`, crisp warm midday anchor at map start:
/// `DominantDirectionalLight_1` `Brightness = 7.0`, `SkyLightToggleable_0` `Brightness = 1.0`,
/// `HeightFog_0` `Density = 7e-6` / `StartDistance = 5000.0 uu`, advancing cleanly through the
/// live `Borderlands2.exe` `ref_05` capture at `t ~ 1.4 s`; confirmed against cooked
/// `Sanctuary_Light.upk` and recorded `ref_05` telemetry).
pub const SANCTUARY_INITIAL_CYCLE_FRACTION: f32 = 0.0;

/// Default normalized cycle position (`t / duration`) for other sunlit maps (`0.0` preserves crisp
/// daytime lighting at frame 0 while allowing live progression; **UNVERIFIED**).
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
    /// (zero tangents still evaluate cubic Hermite smoothstep `3s^2 - 2s^3`, matching UE3
    /// `CIM_CurveAutoClamped` confirmed live across `Glacial_P`, `SouthernShelf_P`, and `Sanctuary_P`).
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
/// `Constant` and linear interpolation for `Linear`. For `Curve` (`CIM_CurveAutoClamped`, etc.),
/// zero tangents still evaluate cubic Hermite smoothstep `h00*a + h01*b` (confirmed against live
/// `Borderlands2.exe` captures on `Glacial_P`, `SouthernShelf_P`, and `Sanctuary_P`).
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
            let m0 = if a_leave.is_finite() { a_leave } else { 0.0 };
            let m1 = if b_arrive.is_finite() { b_arrive } else { 0.0 };
            let s2 = s * s;
            let s3 = s2 * s;
            let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
            let h10 = s3 - 2.0 * s2 + s;
            let h01 = -2.0 * s3 + 3.0 * s2;
            let h11 = s3 - s2;
            h00 * a_val + h10 * (dt * m0) + h11 * (dt * m1) + h01 * b_val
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
                    DayNightInterpMode::Curve => {
                        let m0 = if a.leave_tangent.is_finite() {
                            a.leave_tangent
                        } else {
                            0.0
                        };
                        let m1 = if b.arrive_tangent.is_finite() {
                            b.arrive_tangent
                        } else {
                            0.0
                        };
                        if a.value != b.value || m0 != 0.0 || m1 != 0.0 {
                            for step in 1..HERMITE_BAKE_SUBDIVISIONS {
                                let s = step as f32 / HERMITE_BAKE_SUBDIVISIONS as f32;
                                let t = a.time + dt * s;
                                let v = eval_hermite_segment_scalar(
                                    a.value,
                                    b.value,
                                    m0,
                                    m1,
                                    dt,
                                    s,
                                    DayNightInterpMode::Curve,
                                );
                                if t.is_finite() && v.is_finite() {
                                    points.push(FloatKeyframe { time: t, value: v });
                                }
                            }
                        }
                    }
                    DayNightInterpMode::Linear => {}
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

    /// Evaluates the curve periodically over `[0.0, period)` using C1-continuous monotonic
    /// cubic Hermite (periodic PCHIP) interpolation so wrap-around across `period -> 0.0`
    /// has zero value or slope discontinuity and never overshoots keyframe bounds (**UNVERIFIED**).
    ///
    /// Returns `None` if `t` or `period` is non-finite, `period <= 0.0`, or no finite keyframes exist.
    pub fn sample_periodic_smooth(&self, t: f32, period: f32) -> Option<f32> {
        if !t.is_finite() || !period.is_finite() || period <= 0.0 {
            return None;
        }
        let period_f64 = f64::from(period);
        let mut sorted: Vec<(f64, f64)> = self
            .points
            .iter()
            .filter(|k| k.time.is_finite() && k.value.is_finite())
            .map(|k| (f64::from(k.time), f64::from(k.value)))
            .collect();
        if sorted.is_empty() {
            return None;
        }
        if sorted.len() == 1 {
            return Some(sorted[0].1 as f32);
        }
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (times, vals) = collapse_periodic_scalar_knots(&sorted, period_f64);
        if times.is_empty() {
            return None;
        }
        let wrapped = wrap_f64_period(f64::from(t), period_f64);
        let out = eval_periodic_pchip_scalar(&times, &vals, period_f64, wrapped) as f32;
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
                        let b_rgb = clamp_nonneg(b.rgb);
                        let non_constant = (0..3).any(|j| {
                            let m0 = if a.leave_tangent[j].is_finite() {
                                a.leave_tangent[j]
                            } else {
                                0.0
                            };
                            let m1 = if b.arrive_tangent[j].is_finite() {
                                b.arrive_tangent[j]
                            } else {
                                0.0
                            };
                            a_rgb[j] != b_rgb[j] || m0 != 0.0 || m1 != 0.0
                        });
                        if non_constant {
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

    /// Evaluates the color curve periodically over `[0.0, period)` using C1-continuous monotonic
    /// cubic Hermite (periodic PCHIP) interpolation per RGB channel so wrap-around across
    /// `period -> 0.0` has zero discontinuity and stays non-negative without overshoot (**UNVERIFIED**).
    ///
    /// Returns `None` if `t` or `period` is non-finite, `period <= 0.0`, or no finite keyframes exist.
    pub fn sample_periodic_smooth(&self, t: f32, period: f32) -> Option<[f32; 3]> {
        if !t.is_finite() || !period.is_finite() || period <= 0.0 {
            return None;
        }
        let period_f64 = f64::from(period);
        let mut sorted: Vec<(f64, [f64; 3])> = self
            .points
            .iter()
            .filter(|k| k.time.is_finite() && k.rgb.iter().all(|c| c.is_finite()))
            .map(|k| {
                (
                    f64::from(k.time),
                    [
                        f64::from(k.rgb[0].max(0.0)),
                        f64::from(k.rgb[1].max(0.0)),
                        f64::from(k.rgb[2].max(0.0)),
                    ],
                )
            })
            .collect();
        if sorted.is_empty() {
            return None;
        }
        if sorted.len() == 1 {
            let rgb = sorted[0].1;
            return Some([rgb[0] as f32, rgb[1] as f32, rgb[2] as f32]);
        }
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        let (times, ch0, ch1, ch2) = collapse_periodic_color_knots(&sorted, period_f64);
        if times.is_empty() {
            return None;
        }
        let wrapped = wrap_f64_period(f64::from(t), period_f64);
        let out = [
            (eval_periodic_pchip_scalar(&times, &ch0, period_f64, wrapped) as f32).max(0.0),
            (eval_periodic_pchip_scalar(&times, &ch1, period_f64, wrapped) as f32).max(0.0),
            (eval_periodic_pchip_scalar(&times, &ch2, period_f64, wrapped) as f32).max(0.0),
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
            sun_brightness: clamp_nonneg_opt(
                self.sun_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            ),
            sky_upper_color: self.sky_upper_color.as_ref().and_then(|c| c.sample(wrapped)),
            sky_upper_brightness: clamp_nonneg_opt(
                self.sky_upper_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            sky_lower_color: self.sky_lower_color.as_ref().and_then(|c| c.sample(wrapped)),
            sky_lower_brightness: clamp_nonneg_opt(
                self.sky_lower_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            fog_color: self.fog_color.as_ref().and_then(|c| c.sample(wrapped)),
            fog_density: clamp_nonneg_opt(
                self.fog_density.as_ref().and_then(|c| c.sample(wrapped)),
            ),
            fog_brightness: clamp_nonneg_opt(
                self.fog_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            ),
            fog_start: clamp_nonneg_opt(
                self.fog_start.as_ref().and_then(|c| c.sample(wrapped)),
            ),
            // Confirmed across all 4 live Borderlands2.exe captures (Glacial spawn/midlevel,
            // SouthernShelf, Sanctuary): UE3 UHeightFogComponent::SetParentToWorld locks Height to
            // the placed actor's world Z whenever the component reattaches, so Matinee's Fog.Height
            // track never overrides HeightFog.height at runtime (raw curve remains on `self.fog_height`).
            fog_height: None,
            sky_time_of_day: self
                .sky_time_of_day
                .as_ref()
                .and_then(|c| c.sample(wrapped))
                .map(sky_time_of_day_to_strip_axis),
        }
    }

    /// Evaluates every decoded core curve at `time_sec` using C1-continuous periodic PCHIP
    /// interpolation across `[0.0, duration)` so transitions across keyframe boundaries and the
    /// `duration -> 0.0` wrap have zero discontinuities or overshoot (**UNVERIFIED**).
    pub fn sample_smooth_at(&self, time_sec: f32) -> DayNightSample {
        let dur = self.sanitized_duration();
        let wrapped = wrap_cycle_time(time_sec, dur);
        let normalized_time = (wrapped / dur).clamp(0.0, 1.0);
        DayNightSample {
            time_sec: wrapped,
            normalized_time,
            sun_color: self
                .sun_color
                .as_ref()
                .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            sun_brightness: clamp_nonneg_opt(
                self.sun_brightness
                    .as_ref()
                    .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            ),
            sky_upper_color: self
                .sky_upper_color
                .as_ref()
                .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            sky_upper_brightness: clamp_nonneg_opt(
                self.sky_upper_brightness
                    .as_ref()
                    .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            ),
            sky_lower_color: self
                .sky_lower_color
                .as_ref()
                .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            sky_lower_brightness: clamp_nonneg_opt(
                self.sky_lower_brightness
                    .as_ref()
                    .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            ),
            fog_color: self
                .fog_color
                .as_ref()
                .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            fog_density: clamp_nonneg_opt(
                self.fog_density
                    .as_ref()
                    .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            ),
            fog_brightness: clamp_nonneg_opt(
                self.fog_brightness
                    .as_ref()
                    .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            ),
            fog_start: clamp_nonneg_opt(
                self.fog_start
                    .as_ref()
                    .and_then(|c| c.sample_periodic_smooth(wrapped, dur)),
            ),
            // Confirmed live in Borderlands2.exe: HeightFog.height stays at the placed actor Z.
            fog_height: None,
            // Sample SkyColor.Time_of_Day directly before mapping period-100 -> 256 strip axis:
            // cooked curves sweep monotonically 75 -> 175 (equal mod 100), so periodic knot
            // collapsing would erroneously average endpoints 75 and 175 into 125 (midnight)!
            sky_time_of_day: self
                .sky_time_of_day
                .as_ref()
                .and_then(|c| c.sample(wrapped))
                .map(sky_time_of_day_to_strip_axis),
        }
    }

    /// Evaluates the smooth core cooked tracks together with the matched Pandoran biome atmosphere
    /// ([`PandoraLightingSample`]) and celestial sky state ([`CelestialSkyState`]) at cycle time
    /// `time_sec` and real-time clock `elapsed_sec` (**UNVERIFIED**).
    ///
    /// Maps `normalized_time = 0.0` (cooked daytime anchor) to Pandoran noon (`12.0h`), `0.36`
    /// (`Glacial_P` opening) to twilight (`20.64h`), and `0.50` to midnight (`0.0h`).
    pub fn sample_celestial_at(
        &self,
        preset: PandoraSkyPreset,
        time_sec: f32,
        elapsed_sec: f64,
    ) -> (DayNightSample, PandoraLightingSample, CelestialSkyState) {
        let sample = self.sample_smooth_at(time_sec);
        let hour = cycle_fraction_to_hour(sample.normalized_time);
        let atmosphere = evaluate_pandora_lighting(preset, hour);
        let celestial = CelestialSkyState::from_atmosphere(&atmosphere, elapsed_sec);
        (sample, atmosphere, celestial)
    }

    /// Evaluates the cooked core + extended curves (`p_EnableAurara`, `p_CouldBrightness`,
    /// `cloud_cap_opacity`, `Sun_spot_brightness`, `Time_of_Day`) together with the matched
    /// Pandoran biome atmosphere and celestial sky state at `time_sec` and `elapsed_sec`
    /// (**UNVERIFIED**).
    pub fn sample_celestial_extended_at(
        &self,
        extended: &DayNightExtendedCurves,
        preset: PandoraSkyPreset,
        time_sec: f32,
        elapsed_sec: f64,
    ) -> (DayNightExtendedSample, PandoraLightingSample, CelestialSkyState) {
        let ext_sample = self.sample_extended_at(extended, time_sec);
        let hour = cycle_fraction_to_hour(ext_sample.base.normalized_time);
        let atmosphere = evaluate_pandora_lighting(preset, hour);
        let celestial = CelestialSkyState::from_atmosphere(&atmosphere, elapsed_sec)
            .with_cooked_extended(&ext_sample);
        (ext_sample, atmosphere, celestial)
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
            sun_tod_diffuse_brightness: clamp_nonneg_opt(
                extended
                    .sun_tod_diffuse_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            sun_tod_specular_color: extended
                .sun_tod_specular_color
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            sun_tod_specular_brightness: clamp_nonneg_opt(
                extended
                    .sun_tod_specular_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            sky_brightness: clamp_nonneg_opt(
                extended.sky_brightness.as_ref().and_then(|c| c.sample(wrapped)),
            ),
            cloud_brightness: clamp_nonneg_opt(
                extended
                    .cloud_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            cloud_cap_opacity: clamp_unit_opt(
                extended
                    .cloud_cap_opacity
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            sun_spot_brightness: clamp_nonneg_opt(
                extended
                    .sun_spot_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            enable_aurora: clamp_unit_opt(
                extended.enable_aurora.as_ref().and_then(|c| c.sample(wrapped)),
            ),
            exp_fog_inscattering_color: extended
                .exp_fog_inscattering_color
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_opposite_color: extended
                .exp_fog_opposite_color
                .as_ref()
                .and_then(|c| c.sample(wrapped)),
            exp_fog_density: clamp_nonneg_opt(
                extended
                    .exp_fog_density
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            exp_fog_start_distance: clamp_nonneg_opt(
                extended
                    .exp_fog_start_distance
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            exp_fog_max_opacity: clamp_unit_opt(
                extended
                    .exp_fog_max_opacity
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            exp_fog_height_falloff: clamp_nonneg_opt(
                extended
                    .exp_fog_height_falloff
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            exp_fog_inscattering_brightness: clamp_nonneg_opt(
                extended
                    .exp_fog_inscattering_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
            exp_fog_opposite_brightness: clamp_nonneg_opt(
                extended
                    .exp_fog_opposite_brightness
                    .as_ref()
                    .and_then(|c| c.sample(wrapped)),
            ),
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
    /// - On `Glacial_P`, returns `duration * GLACIAL_INITIAL_CYCLE_FRACTION` (`0.2095` = `41.90 s`
    ///   on the 200 s cycle), reproducing the live-confirmed cool arctic twilight lighting from
    ///   `Borderlands2.exe`.
    /// - On `SouthernShelf_P`, returns `duration * SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION` (`0.0`,
    ///   matching [`Self::daytime_anchor_time`]) for `SouthernShelf_Light`'s crisp sunlit daytime
    ///   anchor (**UNVERIFIED**).
    /// - On `Sanctuary_P`, returns `duration * SANCTUARY_INITIAL_CYCLE_FRACTION` (`0.0`, matching
    ///   [`Self::daytime_anchor_time`]) for `Sanctuary_Light`'s crisp warm midday map-start anchor
    ///   (advancing cleanly through live `ref_05` at `t ~ 1.4 s`).
    /// - On other maps, returns [`Self::daytime_anchor_time`]
    ///   (`duration * DEFAULT_DAYTIME_CYCLE_FRACTION = 0.0`; **UNVERIFIED**).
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
/// - `Glacial_P` / `GlacialIntro_P`: [`GLACIAL_INITIAL_CYCLE_FRACTION`] (`0.2095`, live-confirmed
///   arctic twilight at `41.90 s / 200 s`).
/// - `SouthernShelf_P`: [`SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION`] (`0.0`, sunlit daytime anchor
///   for `SouthernShelf_Light`'s 200 s cycle; **UNVERIFIED**).
/// - `Ice_P`: [`ICE_INITIAL_CYCLE_FRACTION`] (`0.0`, initial daytime anchor for `Ice_Light`'s
///   200 s cycle; **UNVERIFIED**).
/// - `Sanctuary_P`: [`SANCTUARY_INITIAL_CYCLE_FRACTION`] (`0.0`, sunlit midday map-start anchor
///   for `Sanctuary_Light`'s 200 s cycle, advancing through live `ref_05` at `t ~ 1.4 s`).
/// - `Menumap`: [`MENUMAP_INITIAL_CYCLE_FRACTION`] (`0.0`, sunlit Pandora daytime anchor on
///   `Menumap`'s 200 s cycle; **UNVERIFIED**).
/// - All other maps: [`DEFAULT_DAYTIME_CYCLE_FRACTION`] (`0.0`; **UNVERIFIED**).
pub fn initial_cycle_fraction_for_map(map_name: &str) -> f32 {
    if is_glacial_map(map_name) {
        GLACIAL_INITIAL_CYCLE_FRACTION
    } else if is_southern_shelf_map(map_name) {
        SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION
    } else if is_ice_map(map_name) {
        ICE_INITIAL_CYCLE_FRACTION
    } else if is_sanctuary_map(map_name) {
        SANCTUARY_INITIAL_CYCLE_FRACTION
    } else if crate::pause_movie::is_front_end_menu_map(map_name) {
        MENUMAP_INITIAL_CYCLE_FRACTION
    } else {
        DEFAULT_DAYTIME_CYCLE_FRACTION
    }
}

/// Whether `SceneLights::read` should apply `DayNightCycle::initial_time_for_map` automatically on
/// load:
/// - `Glacial_P`: `true` (applies live-confirmed twilight `0.2095` = `41.90 s / 200 s`).
/// - `SouthernShelf_P`: `true` (applies `SouthernShelf_Light`'s crisp sunlit daytime anchor `0.0`,
///   matching live `Borderlands2.exe` map start).
/// - `Ice_P`: `true` (applies `Ice_Light.upk`'s 200 s Day/Night Matinee initial sun, sky, fog,
///   aurora, and light-shaft state at [`ICE_INITIAL_CYCLE_FRACTION`]; initial start time
///   **UNVERIFIED**).
/// - `Sanctuary_P`: `true` (applies `Sanctuary_Light.upk`'s 200 s Day/Night Matinee warm midday
///   anchor at [`SANCTUARY_INITIAL_CYCLE_FRACTION`] = `0.0`, driving initial sun, sky, height fog,
///   and extended Matinee tracks to match `Borderlands2.exe` map start before `ref_05` at `t ~ 1.4 s`).
/// - `Menumap`: `true` (applies [`MENUMAP_INITIAL_CYCLE_FRACTION`] so the front-end menu map
///   receives its cooked Pandora Day/Night sun, sky, and fog instead of raw CDO defaults;
///   **UNVERIFIED**).
/// - Other maps: `false` (leaves non-First-Hour maps on static export lighting until explicitly
///   opted in).
pub fn should_apply_initial_on_load(map_name: &str) -> bool {
    is_glacial_map(map_name)
        || is_southern_shelf_map(map_name)
        || is_ice_map(map_name)
        || is_sanctuary_map(map_name)
        || crate::pause_movie::is_front_end_menu_map(map_name)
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
        if let Some(idx) = target_height_fog_index(&lights.height_fogs)
            && let Some(hf) = lights.height_fogs.get_mut(idx)
        {
            apply_sample_to_height_fog(hf, sample);
        }
        lights.height_fog = lights.height_fogs.first().cloned();
    } else if let Some(hf) = lights.height_fog.as_mut()
        && !hf.kismet_activated
        && !hf.is_exponential
    {
        apply_sample_to_height_fog(hf, sample);
    }
}

/// Computes exact BL2 `GBXDominantLightmapDiffuseColor` (`D_tod`) and
/// `GBXDominantLightmapSpecularColor` (`S_tod`) from `DominantDirectionalLightComponent`
/// properties (`basepass_fog_sky_spec.md` §1.3; verified against compiled SM3 shaders & CPU
/// uniform builder, **UNVERIFIED** live frame parity):
///
/// - `denom = DominantLightmassBrightness` when finite and `|denom| > 1e-6`, else safe fallback `1.0`.
/// - `ratio = Brightness^2 / denom`
/// - `D_tod = sRGBToLinear(TimeOfDayDiffuseColor) * TimeOfDayDiffuseBrightness * ratio`
/// - `S_tod = sRGBToLinear(TimeOfDaySpecularColor) * TimeOfDaySpecularBrightness * ratio`
pub fn compute_dominant_lightmap_tod(
    brightness: f32,
    dominant_lightmass_brightness: f32,
    tod_diffuse_color: [f32; 3],
    tod_diffuse_brightness: f32,
    tod_specular_color: [f32; 3],
    tod_specular_brightness: f32,
) -> ([f32; 3], [f32; 3]) {
    let b = sanitize_nonneg_f32(Some(brightness)).unwrap_or(0.0);
    let denom = if dominant_lightmass_brightness.is_finite()
        && dominant_lightmass_brightness.abs() > 1e-6
    {
        dominant_lightmass_brightness.abs()
    } else {
        1.0
    };
    let ratio = ((b * b) / denom).clamp(0.0, 1.0e4);
    let d_col = sanitize_nonneg_rgb(Some(tod_diffuse_color)).unwrap_or([0.0; 3]);
    let s_col = sanitize_nonneg_rgb(Some(tod_specular_color)).unwrap_or([0.0; 3]);
    let d_bright = sanitize_nonneg_f32(Some(tod_diffuse_brightness)).unwrap_or(0.0);
    let s_bright = sanitize_nonneg_f32(Some(tod_specular_brightness)).unwrap_or(0.0);
    let d_tod = [0, 1, 2].map(|k| (d_col[k] * d_bright * ratio).clamp(0.0, 64.0));
    let s_tod = [0, 1, 2].map(|k| (s_col[k] * s_bright * ratio).clamp(0.0, 64.0));
    (d_tod, s_tod)
}

/// Applies an extended [`DayNightExtendedSample`] onto `lights`: updates core sun/sky/height-fog
/// via [`apply_daynight_sample`], updates `Sun`'s Time-of-Day lightmap diffuse/specular parameters
/// and `lights.sky_matinee`, and updates any non-Kismet exponential [`HeightFog`] layer from
/// `FogExponential` curves when present (**UNVERIFIED** live).
pub fn apply_daynight_extended_sample(lights: &mut SceneLights, sample: &DayNightExtendedSample) {
    apply_daynight_sample(lights, &sample.base);
    if let Some(rgb) = sanitize_nonneg_rgb(sample.sun_tod_diffuse_color) {
        lights.sun_tod.tod_diffuse_color = rgb;
    }
    if let Some(b) = sanitize_nonneg_f32(sample.sun_tod_diffuse_brightness) {
        lights.sun_tod.tod_diffuse_brightness = b;
    }
    if let Some(rgb) = sanitize_nonneg_rgb(sample.sun_tod_specular_color) {
        lights.sun_tod.tod_specular_color = rgb;
    }
    if let Some(b) = sanitize_nonneg_f32(sample.sun_tod_specular_brightness) {
        lights.sun_tod.tod_specular_brightness = b;
    }
    lights.sky_matinee = Some(crate::lighting::SkyMatineeParams {
        sky_brightness: sanitize_nonneg_f32(sample.sky_brightness),
        cloud_brightness: sanitize_nonneg_f32(sample.cloud_brightness),
        cloud_cap_opacity: sanitize_nonneg_f32(sample.cloud_cap_opacity).map(|v| v.clamp(0.0, 1.0)),
        sun_spot_brightness: sanitize_nonneg_f32(sample.sun_spot_brightness),
        enable_aurora: sanitize_nonneg_f32(sample.enable_aurora),
        sky_time_of_day: sample.base.sky_time_of_day.filter(|v| v.is_finite()),
    });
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
        if let Some(hf) = lights.height_fogs.get_mut(exp_idx) {
            apply_extended_to_exp_fog(hf, sample);
        }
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
    // Cooked DayNightCycle::sample_at / sample_smooth_at emit `fog_height: None` (confirmed across
    // all 4 live Borderlands2.exe captures where UE3 UHeightFogComponent::SetParentToWorld locks
    // Height to the placed actor's world Z), while an explicit manual `sample.fog_height: Some(h)`
    // stays consistent with `render.rs::HeightFogValues::with_daynight_sample`.
    if let Some(height) = sample.fog_height.filter(|v| v.is_finite()) {
        hf.height = height;
    }
}

fn clamp_nonneg_opt(v: Option<f32>) -> Option<f32> {
    v.filter(|x| x.is_finite()).map(|x| x.max(0.0))
}

fn clamp_unit_opt(v: Option<f32>) -> Option<f32> {
    v.filter(|x| x.is_finite()).map(|x| x.clamp(0.0, 1.0))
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
    let suffix_start = trimmed.len().saturating_sub(4);
    if trimmed.len() >= 4
        && trimmed
            .as_bytes()
            .get(suffix_start..)
            .is_some_and(|s| s.eq_ignore_ascii_case(b".upk"))
    {
        trimmed.get(..suffix_start).unwrap_or(trimmed)
    } else {
        trimmed
    }
}

fn is_light_level_name(name: &str) -> bool {
    let stem = strip_upk_suffix(name);
    let suffix_start = stem.len().saturating_sub(6);
    stem.len() >= 6
        && stem
            .as_bytes()
            .get(suffix_start..)
            .is_some_and(|s| s.eq_ignore_ascii_case(b"_light"))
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

/// Returns `true` when `map_name` names Three Horns - Divide (`Ice_P` or `Ice`, ignoring `.upk`
/// suffix, surrounding whitespace, and ASCII case; token-safe so `IceEast_P`, `IceCanyon_P`, and
/// `Cove_P_Ice` do not match; **UNVERIFIED**).
pub fn is_ice_map(map_name: &str) -> bool {
    matches!(
        strip_upk_suffix(map_name).to_ascii_lowercase().as_str(),
        "ice_p" | "ice"
    )
}

/// Returns `true` when `map_name` names landed Sanctuary (`Sanctuary_P` or `Sanctuary`, ignoring
/// `.upk` suffix, surrounding whitespace, and ASCII case; token-safe so `SanctuaryAir_P`,
/// `SanctuaryHole_P`, and `Cove_P_Sanctuary` do not match; **UNVERIFIED**).
pub fn is_sanctuary_map(map_name: &str) -> bool {
    matches!(
        strip_upk_suffix(map_name).to_ascii_lowercase().as_str(),
        "sanctuary_p" | "sanctuary"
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
        "aurora" | "auroura" => Some(DayNightGroupKind::Aurora),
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

// =================================================================================================
// Wave C Lane WC-8: Extended Smooth Pandoran 24h Sky/Lighting Curves, Scrolling Cloud Parameters,
// Helios H-Station Orbital Beacon & Elpis Moon Phasing (UNVERIFIED artistic host models).
// =================================================================================================

/// Length of one full Pandoran day in clock hours (`0.0..24.0`; **UNVERIFIED**).
pub const HOURS_PER_PANDORA_DAY: f32 = 24.0;

/// Minimum readable per-channel linear RGB night ambient floor so shadowed geometry never clips
/// to pitch-black `[0.0, 0.0, 0.0]` at night (**UNVERIFIED** host visual readability floor).
pub const MIN_NIGHT_AMBIENT_COLOR_FLOOR: f32 = 0.04;

/// Minimum readable upper hemisphere sky-light brightness at night (**UNVERIFIED**).
pub const MIN_NIGHT_SKY_UPPER_BRIGHTNESS: f32 = 0.22;

/// Minimum readable lower hemisphere ground-bounce brightness at night (**UNVERIFIED**).
pub const MIN_NIGHT_SKY_LOWER_BRIGHTNESS: f32 = 0.10;

/// Iconic apparent angular radius (radians, ~8.3 deg radius / ~16.6 deg diameter) of Pandora's
/// moon Elpis in the sky dome (**UNVERIFIED** artistic host scale).
pub const ELPIS_BASE_ANGULAR_RADIUS_RAD: f32 = 0.145;

/// Translucent emerald-green/cyan-teal primary aurora borealis ribbon tint for `Glacial_P`'s
/// arctic twilight sky (calibrated against live captures; **UNVERIFIED** host visual approximation).
pub const AURORA_GLACIAL_PRIMARY_RGB: [f32; 3] = [0.18, 0.92, 0.72];

/// Translucent violet-cyan secondary aurora borealis curtain accent tint for `Glacial_P`'s arctic
/// twilight sky (calibrated against live captures; **UNVERIFIED** host visual approximation).
pub const AURORA_GLACIAL_SECONDARY_RGB: [f32; 3] = [0.46, 0.34, 0.96];

/// Subtle cyan-teal primary aurora ribbon tint for temperate Pandoran highlands (**UNVERIFIED**).
pub const AURORA_HIGHLANDS_PRIMARY_RGB: [f32; 3] = [0.22, 0.76, 0.72];

/// Subtle violet secondary aurora accent tint for temperate Pandoran highlands (**UNVERIFIED**).
pub const AURORA_HIGHLANDS_SECONDARY_RGB: [f32; 3] = [0.50, 0.36, 0.88];

/// High-level 4-phase day/night classification for lighting warmth and UI/audio hooks (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DayNightPhase {
    /// Early morning transition (`05:00..08:00`).
    Dawn,
    /// Full daylight (`08:00..18:00`).
    Day,
    /// Evening sunset/twilight transition (`18:00..21:00`).
    Dusk,
    /// Deep night (`21:00..05:00`, wrapping across `00:00`).
    Night,
}

impl DayNightPhase {
    /// Classifies a 24-hour Pandoran clock hour (`0.0..24.0`, wrapped cleanly; non-finite -> `Day`).
    pub fn from_hour(hour_0_to_24: f32) -> Self {
        if !hour_0_to_24.is_finite() {
            return Self::Day;
        }
        let h = wrap_hour_24(hour_0_to_24);
        if (5.0..8.0).contains(&h) {
            Self::Dawn
        } else if (8.0..18.0).contains(&h) {
            Self::Day
        } else if (18.0..21.0).contains(&h) {
            Self::Dusk
        } else {
            Self::Night
        }
    }

    /// Classifies a normalized cooked Matinee cycle fraction (`0.0` = noon/day, `0.25` = dusk,
    /// `0.50` = midnight/night, `0.75` = dawn; wrapped modulo `1.0`, non-finite -> `Day`).
    pub fn from_normalized_time(normalized_time: f32) -> Self {
        if !normalized_time.is_finite() {
            return Self::Day;
        }
        Self::from_hour(cycle_fraction_to_hour(normalized_time))
    }
}

/// Evaluates a smooth sun-elevation warmth factor in `0.0..=1.0` from normalized cycle time
/// (`0.0` = noon, `0.25` = dusk, `0.50` = midnight, `0.75` = dawn; peaking softly at Dawn/Dusk
/// for golden-hour warmth tinting across `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and
/// `Sanctuary_P`; **UNVERIFIED** host curve).
pub fn sun_elevation_warmth(normalized_time: f32) -> f32 {
    if !normalized_time.is_finite() {
        return 0.0;
    }
    let frac = wrap_f64_period(f64::from(normalized_time), 1.0);
    let angle = frac * std::f64::consts::TAU;
    // cos(angle) = +1 at noon, 0 at dawn/dusk, -1 at midnight.
    let elev = cos_f64(angle);
    // Gaussian-like bell centered on horizon (elev == 0.0), zeroed smoothly near deep night/noon.
    let warmth = exp_f64(-(elev * elev) / (2.0 * 0.28 * 0.28));
    (warmth as f32).clamp(0.0, 1.0)
}

/// Linearly blends two optional RGB colors by `alpha` in `0.0..=1.0`.
fn blend_opt_rgb(a: Option<[f32; 3]>, b: Option<[f32; 3]>, alpha: f32) -> Option<[f32; 3]> {
    match (a, b) {
        (Some(x), Some(y)) => {
            let t = alpha.clamp(0.0, 1.0);
            let out = [
                (x[0] + (y[0] - x[0]) * t).max(0.0),
                (x[1] + (y[1] - x[1]) * t).max(0.0),
                (x[2] + (y[2] - x[2]) * t).max(0.0),
            ];
            out.iter().all(|c| c.is_finite()).then_some(out)
        }
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

/// Linearly blends two optional scalars by `alpha` in `0.0..=1.0`.
fn blend_opt_f32(a: Option<f32>, b: Option<f32>, alpha: f32) -> Option<f32> {
    match (a, b) {
        (Some(x), Some(y)) => {
            let t = alpha.clamp(0.0, 1.0);
            let out = x + (y - x) * t;
            out.is_finite().then_some(out)
        }
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

/// Evaluates [`DayNightCycle`] at `time_sec` with an explicit smoothstep wrap-blend window near
/// the `duration -> 0.0` seam so even curves whose raw endpoints mismatch wrap continuously.
impl DayNightCycle {
    /// Classifies the current [`DayNightPhase`] at `time_sec` (**UNVERIFIED**).
    pub fn phase_at(&self, time_sec: f32) -> DayNightPhase {
        let dur = self.sanitized_duration();
        let wrapped = wrap_cycle_time(time_sec, dur);
        DayNightPhase::from_normalized_time((wrapped / dur).clamp(0.0, 1.0))
    }

    /// Evaluates the core cycle with explicit smooth wrap-blending inside `seam_blend_fraction`
    /// (`0.0..=0.25`, clamped; default recommended `0.04`) of `duration` around the
    /// `t = duration -> 0.0` boundary (**UNVERIFIED** host continuity guard).
    pub fn sample_seam_blended_at(
        &self,
        time_sec: f32,
        seam_blend_fraction: f32,
    ) -> DayNightSample {
        let dur = self.sanitized_duration();
        let wrapped = wrap_cycle_time(time_sec, dur);
        let base = self.sample_at(wrapped);
        let frac = if seam_blend_fraction.is_finite() {
            seam_blend_fraction.clamp(0.0, 0.25)
        } else {
            0.04
        };
        let window = dur * frac;
        if window <= 1e-4 {
            return base;
        }
        let dist_to_end = dur - wrapped;
        let near_end = dist_to_end < window;
        let near_start = wrapped < window;
        if !near_end && !near_start {
            return base;
        }
        // Symmetric blend across [dur - window, dur) and [0, window) toward the midpoint of
        // the start/end endpoints so value at dur-eps smoothly equals value at 0+eps.
        let s_start = self.sample_at(0.0);
        let s_end = self.sample_at((dur - 1e-4).max(0.0));
        let alpha = if near_end {
            // 0 at (dur - window), 1.0 at dur (meets midpoint continuously).
            let u = ((window - dist_to_end) / window).clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        } else {
            // 1.0 at 0 (meets midpoint continuously), 0 at window.
            let u = ((window - wrapped) / window).clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        };
        let mid_rgb = |a: Option<[f32; 3]>, b: Option<[f32; 3]>| blend_opt_rgb(a, b, 0.5);
        let mid_f32 = |a: Option<f32>, b: Option<f32>| blend_opt_f32(a, b, 0.5);
        DayNightSample {
            time_sec: base.time_sec,
            normalized_time: base.normalized_time,
            sun_color: blend_opt_rgb(base.sun_color, mid_rgb(s_end.sun_color, s_start.sun_color), alpha),
            sun_brightness: blend_opt_f32(
                base.sun_brightness,
                mid_f32(s_end.sun_brightness, s_start.sun_brightness),
                alpha,
            ),
            sky_upper_color: blend_opt_rgb(
                base.sky_upper_color,
                mid_rgb(s_end.sky_upper_color, s_start.sky_upper_color),
                alpha,
            ),
            sky_upper_brightness: blend_opt_f32(
                base.sky_upper_brightness,
                mid_f32(s_end.sky_upper_brightness, s_start.sky_upper_brightness),
                alpha,
            ),
            sky_lower_color: blend_opt_rgb(
                base.sky_lower_color,
                mid_rgb(s_end.sky_lower_color, s_start.sky_lower_color),
                alpha,
            ),
            sky_lower_brightness: blend_opt_f32(
                base.sky_lower_brightness,
                mid_f32(s_end.sky_lower_brightness, s_start.sky_lower_brightness),
                alpha,
            ),
            fog_color: blend_opt_rgb(base.fog_color, mid_rgb(s_end.fog_color, s_start.fog_color), alpha),
            fog_density: blend_opt_f32(
                base.fog_density,
                mid_f32(s_end.fog_density, s_start.fog_density),
                alpha,
            ),
            fog_brightness: blend_opt_f32(
                base.fog_brightness,
                mid_f32(s_end.fog_brightness, s_start.fog_brightness),
                alpha,
            ),
            fog_start: blend_opt_f32(base.fog_start, mid_f32(s_end.fog_start, s_start.fog_start), alpha),
            fog_height: None,
            // Preserve periodic SkyColor.Time_of_Day unblended (75 -> 175 mod 100).
            sky_time_of_day: base.sky_time_of_day,
        }
    }
}

/// Semantic Pandoran day/night period along the 24-hour clock (**UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PandoraTimePeriod {
    /// Deep Pandoran night (`22:30..04:00`, wrapping across `00:00`).
    Midnight,
    /// Cool pre-dawn blue hour (`04:00..05:45`).
    PreDawn,
    /// Low-angle Pandoran sunrise (`05:45..08:00`).
    Sunrise,
    /// Bright high-sun daytime (`08:00..16:00`).
    Midday,
    /// Warm late-afternoon golden hour (`16:00..18:15`).
    GoldenHour,
    /// Dramatic Pandoran sunset (`18:15..20:00`).
    Sunset,
    /// Atmospheric twilight / dusk (`20:00..22:30`).
    Twilight,
}

impl PandoraTimePeriod {
    /// Classifies `hour_0_to_24` (wrapped cleanly into `[0.0, 24.0)`) into its Pandoran period
    /// (**UNVERIFIED**).
    pub fn from_hour(hour_0_to_24: f32) -> Self {
        let h = wrap_hour_24(hour_0_to_24);
        if !(4.0..22.5).contains(&h) {
            Self::Midnight
        } else if h < 5.75 {
            Self::PreDawn
        } else if h < 8.0 {
            Self::Sunrise
        } else if h < 16.0 {
            Self::Midday
        } else if h < 18.25 {
            Self::GoldenHour
        } else if h < 20.0 {
            Self::Sunset
        } else {
            Self::Twilight
        }
    }
}

/// Per-biome atmospheric & sky curve preset for Pandora (**UNVERIFIED** artistic host presets).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PandoraSkyPreset {
    /// Crisp icy-blue arctic skies & twilight (`Glacial_P`, `GlacialIntro_P`, `SouthernShelf_P`,
    /// `Ice_P`, `Frost_P`, `TundraExpress_P`).
    ArcticGlacial,
    /// Temperate Pandoran highlands & Sanctuary (`Sanctuary_P`, `SanctuaryAir_P`, `Grass_P`,
    /// `Outwash_P`, `Dam_P`, `Lake_P`, `Cove_P`) with warm golden sunset & violet-amber twilight.
    PandoranHighlands,
    /// General Pandoran arid/badlands fallback for other outdoor maps.
    #[default]
    Default,
}

impl PandoraSkyPreset {
    /// Convenience alias for `Sanctuary_P`'s temperate highland preset (**UNVERIFIED**).
    pub const fn sanctuary() -> Self {
        Self::PandoranHighlands
    }

    /// Selects the biome sky preset for `map_name` (ignoring `.upk` suffix, surrounding whitespace,
    /// and ASCII case; **UNVERIFIED**).
    pub fn for_map(map_name: &str) -> Self {
        let stem = strip_upk_suffix(map_name).to_ascii_lowercase();
        if is_glacial_map(&stem)
            || is_southern_shelf_map(&stem)
            || is_ice_map(&stem)
            || matches!(
                stem.as_str(),
                "iceeast_p"
                    | "icecanyon_p"
                    | "frost_p"
                    | "frost"
                    | "tundraexpress_p"
                    | "tundratrain_p"
                    | "southern_shelf_bay_p"
                    | "cove_p_ice"
            )
        {
            Self::ArcticGlacial
        } else if is_sanctuary_map(&stem)
            || matches!(
                stem.as_str(),
                "sanctuaryair_p"
                    | "grass_p"
                    | "grass_cliffs_p"
                    | "grass_lynchwood_p"
                    | "outwash_p"
                    | "dam_p"
                    | "damtop_p"
                    | "lake_p"
                    | "cove_p"
            )
        {
            Self::PandoranHighlands
        } else {
            Self::Default
        }
    }
}

/// Smooth C1-continuous Pandoran 24-hour atmospheric & lighting snapshot evaluated from a biome
/// preset (**UNVERIFIED** artistic host model).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PandoraLightingSample {
    /// Wrapped Pandoran clock hour in `[0.0, 24.0)`.
    pub hour: f32,
    /// Normalized day progress `hour / 24.0` in `[0.0, 1.0)`.
    pub normalized_day: f32,
    /// Semantic Pandoran time-of-day period.
    pub period: PandoraTimePeriod,
    /// Biome preset that produced this sample.
    pub preset: PandoraSkyPreset,
    /// Unit direction **toward** the sun in UE3 world space (`X` forward, `Y` right, `Z` up).
    pub sun_dir: [f32; 3],
    /// Solar elevation angle in radians (`[-PI/2, +PI/2]`).
    pub sun_elevation_rad: f32,
    /// Smooth `[0.0, 1.0]` daylight weight (`0.0` below horizon at night, `1.0` in full day).
    pub sun_above_horizon_weight: f32,
    /// Linear RGB directional sun colour.
    pub sun_color: [f32; 3],
    /// Directional sun brightness (`>= 0.0`).
    pub sun_brightness: f32,
    /// Linear RGB upper-hemisphere sky ambient colour (always `>= MIN_NIGHT_AMBIENT_COLOR_FLOOR`).
    pub sky_upper_color: [f32; 3],
    /// Upper-hemisphere sky ambient brightness (always `>= MIN_NIGHT_SKY_UPPER_BRIGHTNESS`).
    pub sky_upper_brightness: f32,
    /// Linear RGB lower-hemisphere ground-bounce colour (always `>= MIN_NIGHT_AMBIENT_COLOR_FLOOR`).
    pub sky_lower_color: [f32; 3],
    /// Lower-hemisphere ground-bounce brightness (always `>= MIN_NIGHT_SKY_LOWER_BRIGHTNESS`).
    pub sky_lower_brightness: f32,
    /// Linear RGB zenith sky-dome tint.
    pub sky_zenith_tint: [f32; 3],
    /// Linear RGB horizon sky-dome tint.
    pub sky_horizon_tint: [f32; 3],
    /// Linear RGB atmospheric height-fog colour modulation tint.
    pub fog_color_tint: [f32; 3],
    /// Smooth positive atmospheric fog density multiplier (`> 0.0`).
    pub fog_density_scale: f32,
    /// Smooth `[0.0, 1.0]` cloud cover density.
    pub cloud_coverage: f32,
    /// Linear RGB cloud layer tint.
    pub cloud_tint_rgb: [f32; 3],
    /// Smooth sunlit cloud brightness multiplier (`> 1.0` in crisp daytime, lifted on
    /// `ArcticGlacial` midday for `SouthernShelf_P`'s bright sunlit sky; **UNVERIFIED**).
    pub cloud_brightness: f32,
    /// Smooth `[0.0, 1.0]` sunlit horizon/cloud scatter glow peaking in crisp daytime (**UNVERIFIED**).
    pub sunlit_horizon_glow: f32,
    /// Smooth `[0.0, 1.0]` aurora borealis ribbon prominence (strong in `ArcticGlacial` twilight
    /// and night; `0.0` in bright daytime; **UNVERIFIED**).
    pub aurora_intensity: f32,
    /// Smooth `[0.0, 1.0]` crisp pinpoint starfield visibility in twilight & night skies (**UNVERIFIED**).
    pub star_visibility: f32,
    /// Smooth `[0.0, 1.0]` night darkness factor (`1.0` at deep night, `0.0` at full midday).
    pub night_factor: f32,
}

/// Deterministic, time-driven Pandoran celestial & sky-layer evaluation state computed purely via
/// `ow_core::num::*` (**UNVERIFIED** artistic host model for `render.rs` / `play/drawer.rs`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CelestialSkyState {
    /// Wrapped Pandoran clock hour in `[0.0, 24.0)`.
    pub hour: f32,
    /// Semantic Pandoran time-of-day period.
    pub period: PandoraTimePeriod,
    /// Biome preset used to evaluate sky/cloud/moon tinting.
    pub preset: PandoraSkyPreset,
    /// Unit direction **toward** the sun in UE3 world space (`X` forward, `Y` right, `Z` up).
    pub sun_dir: [f32; 3],
    /// Linear RGB zenith sky-dome tint.
    pub sky_zenith_tint: [f32; 3],
    /// Linear RGB horizon sky-dome tint.
    pub sky_horizon_tint: [f32; 3],
    /// Primary cloud layer scrolling UV offset in `[0.0, 1.0)^2` (wrapped in `f64` for drift-free
    /// stability over arbitrarily large elapsed times).
    pub cloud_uv_offset_primary: [f32; 2],
    /// Secondary parallax cloud layer scrolling UV offset in `[0.0, 1.0)^2` (sheared wind vector).
    pub cloud_uv_offset_secondary: [f32; 2],
    /// Smooth `[0.0, 1.0]` cloud layer coverage density.
    pub cloud_coverage: f32,
    /// Linear RGB cloud layer tint.
    pub cloud_tint_rgb: [f32; 3],
    /// Smooth sunlit cloud brightness multiplier (boosted in `ArcticGlacial` daytime for
    /// `SouthernShelf_P`'s luminous sunlit clouds; **UNVERIFIED**).
    pub cloud_brightness: f32,
    /// Smooth `[0.0, 1.0]` sunlit horizon/cloud scatter glow peaking in crisp daytime (**UNVERIFIED**).
    pub sunlit_horizon_glow: f32,
    /// Smooth `[0.0, 1.0]` translucent aurora borealis ribbon intensity (modulated by cooked
    /// `p_EnableAurara` when attached; **UNVERIFIED**).
    pub aurora_intensity: f32,
    /// Linear RGB primary aurora borealis ribbon tint (emerald-green / cyan-teal on `Glacial_P`;
    /// **UNVERIFIED**).
    pub aurora_primary_rgb: [f32; 3],
    /// Linear RGB secondary aurora borealis curtain accent tint (violet / cyan on `Glacial_P`;
    /// **UNVERIFIED**).
    pub aurora_secondary_rgb: [f32; 3],
    /// Wrapped `[0.0, 1.0)` slow aurora ribbon undulation phase computed in `f64` precision
    /// (**UNVERIFIED**).
    pub aurora_ribbon_phase: f32,
    /// Smooth `[0.0, 1.0]` crisp pinpoint starfield visibility across the upper twilight/night sky
    /// (**UNVERIFIED**).
    pub star_visibility: f32,
    /// Wrapped `[0.0, 1.0)` gentle star scintillation phase computed in `f64` precision (**UNVERIFIED**).
    pub star_twinkle_phase: f32,
    /// Unit direction toward Hyperion's orbital Helios H-station (`Z > 0`, gentle orbital libration).
    pub helios_dir: [f32; 3],
    /// Smooth `[0.25, 1.0]` pulsing Hyperion central eye beacon intensity.
    pub helios_beacon_pulse: f32,
    /// Linear RGB Hyperion eye beacon colour (blending crimson to hot amber with `helios_beacon_pulse`).
    pub helios_beacon_color_rgb: [f32; 3],
    /// Smooth `[0.0, 1.0]` Helios visibility/glow prominence (stronger at dusk & night).
    pub helios_visibility: f32,
    /// Unit direction toward Pandora's massive moon Elpis in UE3 world space.
    pub elpis_dir: [f32; 3],
    /// Apparent angular radius of Elpis in radians (~8.3 deg radius).
    pub elpis_angular_radius_rad: f32,
    /// Smooth `[0.0, 1.0]` lunar phase illumination fraction.
    pub elpis_phase_0_to_1: f32,
    /// Linear RGB atmospheric rim/crater tint for Elpis.
    pub elpis_rim_tint: [f32; 3],
    /// Smooth `[0.0, 1.0]` night-time directional moonlight blend weight (`0.0` during daytime,
    /// rising smoothly as the sun sets below the horizon while Elpis is above the horizon).
    pub moonlight_weight: f32,
    /// Linear RGB night-time directional moonlight fill colour.
    pub moonlight_color_rgb: [f32; 3],
    /// Night-time directional moonlight fill brightness (`>= 0.0`, `0.0` during midday).
    pub moonlight_brightness: f32,
}

impl CelestialSkyState {
    /// Evaluates the full Pandoran celestial & sky-layer state for `(preset, hour_0_to_24, elapsed_sec)`
    /// (**UNVERIFIED**).
    pub fn evaluate(preset: PandoraSkyPreset, hour_0_to_24: f32, elapsed_sec: f64) -> Self {
        let atmosphere = evaluate_pandora_lighting(preset, hour_0_to_24);
        Self::from_atmosphere(&atmosphere, elapsed_sec)
    }

    /// Evaluates the full Pandoran celestial & sky-layer state for `map_name` using
    /// [`PandoraSkyPreset::for_map`] (**UNVERIFIED**).
    pub fn evaluate_for_map(map_name: &str, hour_0_to_24: f32, elapsed_sec: f64) -> Self {
        Self::evaluate(PandoraSkyPreset::for_map(map_name), hour_0_to_24, elapsed_sec)
    }

    /// Builds [`CelestialSkyState`] directly from an already-evaluated [`PandoraLightingSample`]
    /// and real-time clock `elapsed_sec` (**UNVERIFIED**).
    pub fn from_atmosphere(atmosphere: &PandoraLightingSample, elapsed_sec: f64) -> Self {
        let safe_elapsed = if elapsed_sec.is_finite() { elapsed_sec } else { 0.0 };
        let hour_f64 = f64::from(wrap_hour_24(atmosphere.hour));
        let hour_rad = (hour_f64 / 24.0) * std::f64::consts::TAU;

        // 1. Parallax scrolling cloud UV drift wrapped in f64 precision (zero wrap glitches even at 100_000+ s).
        //    Secondary layer carries a distinct phase offset and slightly incommensurate shear velocity so the
        //    two cloud sheets stay visually staggered at t = 0 and across arbitrary elapsed durations.
        let (wind_primary, wind_secondary) = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => ([0.00653_f64, -0.00281_f64], [0.00317_f64, -0.00239_f64]),
            PandoraSkyPreset::PandoranHighlands => ([0.00383_f64, 0.00143_f64], [0.00193_f64, -0.00091_f64]),
            PandoraSkyPreset::Default => ([0.00457_f64, 0.00103_f64], [0.00233_f64, -0.00113_f64]),
        };
        let cloud_uv_offset_primary = [
            wrap_unit_phase_f64(safe_elapsed, wind_primary[0], 0.0),
            wrap_unit_phase_f64(safe_elapsed, wind_primary[1], 0.0),
        ];
        let cloud_uv_offset_secondary = [
            wrap_unit_phase_f64(safe_elapsed, wind_secondary[0], 0.37),
            wrap_unit_phase_f64(safe_elapsed, wind_secondary[1], 0.61),
        ];

        // 2. Helios H-station: high-altitude Pandoran geostationary-like anchor + gentle orbital libration.
        let helios_base_az = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => -1.08_f64,
            PandoraSkyPreset::PandoranHighlands => -1.18_f64,
            PandoraSkyPreset::Default => -1.14_f64,
        };
        let helios_base_el = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => 0.74_f64,
            PandoraSkyPreset::PandoranHighlands => 0.80_f64,
            PandoraSkyPreset::Default => 0.78_f64,
        };
        let helios_lib_az = 0.030 * sin_f64(wrap_radians_f64(safe_elapsed, 1.0 / 360.0, 0.0))
            + 0.012 * cos_f64(hour_rad);
        let helios_lib_el = 0.018 * cos_f64(wrap_radians_f64(safe_elapsed, 1.0 / 240.0, 0.2))
            + 0.008 * sin_f64(hour_rad);
        let helios_dir = spherical_unit_vec3(helios_base_az + helios_lib_az, helios_base_el + helios_lib_el);

        // Pulsing Hyperion eye beacon (3.6 s primary heartbeat + 1.8 s harmonic), crimson -> amber.
        let p1 = sin_f64(wrap_radians_f64(safe_elapsed, 1.0 / 3.6, 0.0));
        let p2 = sin_f64(wrap_radians_f64(safe_elapsed, 1.0 / 1.8, 0.18));
        let pulse_01 = (0.5 + 0.40 * p1 + 0.10 * p2).clamp(0.0, 1.0);
        let helios_beacon_pulse = (0.25 + 0.75 * pulse_01) as f32;
        let helios_beacon_color_rgb = [
            1.0_f32,
            (0.16 + 0.28 * pulse_01) as f32,
            (0.05 + 0.06 * pulse_01) as f32,
        ];
        // Clearly visible silhouette by day (~0.42), glowing dramatically by dusk/night (~0.98).
        let dusk_night = 1.0 - f64::from(atmosphere.sun_above_horizon_weight.clamp(0.0, 1.0));
        let helios_visibility = (0.42 + 0.56 * dusk_night).clamp(0.0, 1.0) as f32;

        // 3. Elpis moon: iconic huge Pandoran lunar arc counter-phased to the sun, azimuth-offset from Helios.
        let elpis_theta = ((hour_f64 - 18.0) / 24.0) * std::f64::consts::TAU;
        let elpis_az = 0.98_f64;
        let elpis_max_el = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => 0.92_f64,
            PandoraSkyPreset::PandoranHighlands => 0.98_f64,
            PandoraSkyPreset::Default => 0.95_f64,
        };
        let elpis_dir = orbit_unit_vec3(elpis_theta, elpis_az, elpis_max_el);

        // Subtle orbital libration on apparent angular radius (~8.3 deg +/- 0.23 deg).
        let perigee_wave = cos_f64(wrap_radians_f64(
            safe_elapsed,
            1.0 / (5.0 * f64::from(DEFAULT_PANDORA_DAY_REAL_SECONDS)),
            0.0,
        ));
        let elpis_angular_radius_rad =
            (f64::from(ELPIS_BASE_ANGULAR_RADIUS_RAD) + 0.004 * perigee_wave) as f32;

        // Smooth C-infinity lunar phase illumination in [0.06, 0.98] without clamp corners.
        let sun_dot_elpis = (f64::from(atmosphere.sun_dir[0]) * f64::from(elpis_dir[0])
            + f64::from(atmosphere.sun_dir[1]) * f64::from(elpis_dir[1])
            + f64::from(atmosphere.sun_dir[2]) * f64::from(elpis_dir[2]))
        .clamp(-1.0, 1.0);
        let geom_phase = 0.5 * (1.0 - sun_dot_elpis);
        let synodic_01 = 0.5
            + 0.5
                * sin_f64(wrap_radians_f64(
                    safe_elapsed,
                    1.0 / (7.0 * f64::from(DEFAULT_PANDORA_DAY_REAL_SECONDS)),
                    0.25,
                ));
        let elpis_phase_0_to_1 = (0.06 + 0.82 * geom_phase + 0.10 * synodic_01) as f32;

        // Biome-appropriate Elpis atmospheric rim tint, subtly warmed near sunset/sunrise horizon.
        let horizon_scatter =
            (1.0 - f64::from(elpis_dir[2]).abs()).clamp(0.0, 1.0) * (1.0 - f64::from(atmosphere.night_factor) * 0.5);
        let base_rim = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => [0.56_f64, 0.80_f64, 1.00_f64],
            PandoraSkyPreset::PandoranHighlands => [0.72_f64, 0.78_f64, 0.96_f64],
            PandoraSkyPreset::Default => [0.66_f64, 0.75_f64, 0.94_f64],
        };
        let warm_rim = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => [0.62_f64, 0.76_f64, 0.98_f64],
            PandoraSkyPreset::PandoranHighlands => [0.94_f64, 0.76_f64, 0.72_f64],
            PandoraSkyPreset::Default => [0.90_f64, 0.74_f64, 0.68_f64],
        };
        let rim_w = (horizon_scatter * 0.35).clamp(0.0, 1.0);
        let elpis_rim_tint = [
            (base_rim[0] + (warm_rim[0] - base_rim[0]) * rim_w) as f32,
            (base_rim[1] + (warm_rim[1] - base_rim[1]) * rim_w) as f32,
            (base_rim[2] + (warm_rim[2] - base_rim[2]) * rim_w) as f32,
        ];

        // 4. Night-time moonlight directional fill blending smoothly as sun drops below horizon.
        let sun_below = smootherstep_f64(0.06, -0.14, f64::from(atmosphere.sun_dir[2]));
        let elpis_up = smootherstep_f64(-0.18, 0.14, f64::from(elpis_dir[2]));
        let moonlight_weight = (sun_below * elpis_up).clamp(0.0, 1.0) as f32;
        let (moonlight_color_rgb, moon_peak_brightness) = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => ([0.38_f32, 0.62_f32, 1.00_f32], 0.95_f64),
            PandoraSkyPreset::PandoranHighlands => ([0.46_f32, 0.60_f32, 0.92_f32], 0.78_f64),
            PandoraSkyPreset::Default => ([0.44_f32, 0.58_f32, 0.88_f32], 0.74_f64),
        };
        let phase_scale = 0.55 + 0.45 * f64::from(elpis_phase_0_to_1);
        let moonlight_brightness = (f64::from(moonlight_weight) * moon_peak_brightness * phase_scale) as f32;

        // 5. Arctic aurora borealis ribbon palette & drift phase + pinpoint starfield twinkle phase
        //    wrapped in f64 precision so long sessions stay drift-free (UNVERIFIED host calibration).
        let (aurora_primary_rgb, aurora_secondary_rgb) = match atmosphere.preset {
            PandoraSkyPreset::ArcticGlacial => (AURORA_GLACIAL_PRIMARY_RGB, AURORA_GLACIAL_SECONDARY_RGB),
            PandoraSkyPreset::PandoranHighlands => (AURORA_HIGHLANDS_PRIMARY_RGB, AURORA_HIGHLANDS_SECONDARY_RGB),
            PandoraSkyPreset::Default => (AURORA_HIGHLANDS_PRIMARY_RGB, AURORA_HIGHLANDS_SECONDARY_RGB),
        };
        let aurora_ribbon_phase = wrap_unit_phase_f64(safe_elapsed, 1.0 / 92.0, 0.13);
        let star_twinkle_phase = wrap_unit_phase_f64(safe_elapsed, 1.0 / 11.5, 0.29);

        Self {
            hour: atmosphere.hour,
            period: atmosphere.period,
            preset: atmosphere.preset,
            sun_dir: normalize_unit_vec3_or(atmosphere.sun_dir, [0.0, 0.0, 1.0]),
            sky_zenith_tint: sanitize_nonneg_rgb(Some(atmosphere.sky_zenith_tint)).unwrap_or([0.0; 3]),
            sky_horizon_tint: sanitize_nonneg_rgb(Some(atmosphere.sky_horizon_tint)).unwrap_or([0.0; 3]),
            cloud_uv_offset_primary,
            cloud_uv_offset_secondary,
            cloud_coverage: if atmosphere.cloud_coverage.is_finite() {
                atmosphere.cloud_coverage.clamp(0.0, 1.0)
            } else {
                0.0
            },
            cloud_tint_rgb: sanitize_nonneg_rgb(Some(atmosphere.cloud_tint_rgb)).unwrap_or([0.0; 3]),
            cloud_brightness: if atmosphere.cloud_brightness.is_finite() {
                atmosphere.cloud_brightness.clamp(0.25, 2.0)
            } else {
                1.0
            },
            sunlit_horizon_glow: if atmosphere.sunlit_horizon_glow.is_finite() {
                atmosphere.sunlit_horizon_glow.clamp(0.0, 1.0)
            } else {
                0.0
            },
            aurora_intensity: if atmosphere.aurora_intensity.is_finite() {
                atmosphere.aurora_intensity.clamp(0.0, 1.0)
            } else {
                0.0
            },
            aurora_primary_rgb,
            aurora_secondary_rgb,
            aurora_ribbon_phase,
            star_visibility: if atmosphere.star_visibility.is_finite() {
                atmosphere.star_visibility.clamp(0.0, 1.0)
            } else {
                0.0
            },
            star_twinkle_phase,
            helios_dir,
            helios_beacon_pulse,
            helios_beacon_color_rgb,
            helios_visibility,
            elpis_dir,
            elpis_angular_radius_rad,
            elpis_phase_0_to_1,
            elpis_rim_tint,
            moonlight_weight,
            moonlight_color_rgb,
            moonlight_brightness,
        }
    }

    /// Refines this [`CelestialSkyState`] using decoded cooked UE3 Matinee extended parameters
    /// (`p_EnableAurara`, `SkyColor.Time_of_Day`, `p_CouldBrightness`, `cloud_cap_opacity`, and
    /// `Sun_spot_brightness`; **UNVERIFIED** host visual calibration):
    /// - When cooked `enable_aurora` (`p_EnableAurara`) is present:
    ///   - `<= 1e-4` cleanly suppresses daytime aurora (`aurora_intensity = 0.0`).
    ///   - `> 1e-4` drives translucent green/violet/cyan aurora ribbons (preserving `Glacial_P`'s
    ///     signature arctic aurora even when `GLACIAL_INITIAL_CYCLE_FRACTION = 0.2095` sits at
    ///     cooked `Time_of_Day ~ 125` twilight!).
    /// - When cooked `sky_time_of_day` indicates deep twilight/night (strip axis around `64.0`),
    ///   lifts `star_visibility` cleanly into the arctic twilight starfield range and tempers
    ///   `sunlit_horizon_glow`; in crisp daytime (strip axis around `192.0`), boosts sunlit cloud
    ///   brightness and horizon scatter glow (matching `SouthernShelf_P`'s bright daytime sky).
    pub fn with_cooked_extended(&self, ext: &DayNightExtendedSample) -> Self {
        let mut out = *self;

        let cooked_twilight = ext
            .base
            .sky_time_of_day
            .filter(|v| v.is_finite())
            .map(sky_strip_axis_twilight_factor);

        if let Some(tw) = cooked_twilight {
            let day_w = (1.0 - tw).clamp(0.0, 1.0);
            if tw > 0.35 {
                let star_floor = match out.preset {
                    PandoraSkyPreset::ArcticGlacial => 0.78 * tw,
                    PandoraSkyPreset::PandoranHighlands => 0.62 * tw,
                    PandoraSkyPreset::Default => 0.65 * tw,
                };
                out.star_visibility = out.star_visibility.max(star_floor).clamp(0.0, 1.0);
                out.sunlit_horizon_glow = (out.sunlit_horizon_glow * day_w).clamp(0.0, 1.0);
                // Align sky zenith/horizon/cloud tints and base cloud brightness with the biome's
                // twilight palette when cooked `SkyColor.Time_of_Day` places the scene in twilight
                // (e.g. Glacial_P at 41.90 s / 200 s where raw cycle fraction maps to 17.03 h;
                // UNVERIFIED host calibration).
                let tw_atmo = evaluate_pandora_lighting(out.preset, 21.25);
                let blend_w = ((tw - 0.35) / 0.65).clamp(0.0, 1.0);
                let lerp3 = |a: [f32; 3], b: [f32; 3], w: f32| -> [f32; 3] {
                    [
                        (a[0] + (b[0] - a[0]) * w).max(0.0),
                        (a[1] + (b[1] - a[1]) * w).max(0.0),
                        (a[2] + (b[2] - a[2]) * w).max(0.0),
                    ]
                };
                out.sky_zenith_tint = lerp3(out.sky_zenith_tint, tw_atmo.sky_zenith_tint, blend_w);
                out.sky_horizon_tint = lerp3(out.sky_horizon_tint, tw_atmo.sky_horizon_tint, blend_w);
                out.cloud_tint_rgb = lerp3(out.cloud_tint_rgb, tw_atmo.cloud_tint_rgb, blend_w);
                out.cloud_brightness = (out.cloud_brightness
                    + (tw_atmo.cloud_brightness - out.cloud_brightness) * blend_w)
                    .clamp(0.30, 2.0);
            } else if day_w > 0.65 {
                // Crisp daytime sky (e.g. SouthernShelf_P at strip axis ~192): suppress stars and
                // daytime aurora fallback, and boost sunlit arctic cloud / horizon glow.
                out.star_visibility = (out.star_visibility * (1.0 - day_w)).clamp(0.0, 1.0);
                if ext.enable_aurora.is_none() {
                    out.aurora_intensity = 0.0;
                }
                if matches!(out.preset, PandoraSkyPreset::ArcticGlacial) {
                    out.cloud_brightness = out.cloud_brightness.max(1.38 * day_w);
                    out.sunlit_horizon_glow = out.sunlit_horizon_glow.max(0.84 * day_w).clamp(0.0, 1.0);
                }
            }
        }

        if let Some(raw_aurora) = ext.enable_aurora.filter(|v| v.is_finite()) {
            let a = raw_aurora.clamp(0.0, 1.0);
            if a <= 1e-4 {
                out.aurora_intensity = 0.0;
            } else {
                let biome_gain = match out.preset {
                    PandoraSkyPreset::ArcticGlacial => 0.92,
                    PandoraSkyPreset::PandoranHighlands => 0.62,
                    PandoraSkyPreset::Default => 0.55,
                };
                out.aurora_intensity = (a * biome_gain).clamp(0.0, 1.0);
                if matches!(out.preset, PandoraSkyPreset::ArcticGlacial) {
                    out.aurora_primary_rgb = AURORA_GLACIAL_PRIMARY_RGB;
                    out.aurora_secondary_rgb = AURORA_GLACIAL_SECONDARY_RGB;
                    // Active Glacial aurora accompanies a readable twilight starfield.
                    out.star_visibility = out.star_visibility.max(a * 0.72).clamp(0.0, 1.0);
                }
            }
        } else if let Some(tw) = cooked_twilight
            && matches!(out.preset, PandoraSkyPreset::ArcticGlacial)
            && tw > 0.50
        {
            out.aurora_intensity = out.aurora_intensity.max((tw - 0.35) * 1.30).clamp(0.0, 0.90);
        }

        if let Some(cb) = ext.cloud_brightness.filter(|v| v.is_finite() && *v >= 0.0) {
            // Cooked `p_CouldBrightness` modulates cloud luminance; preserve crisp sunlit lift in
            // bright daytime while honoring cooked twilight dimming (e.g. Glacial_P cb ~ 0.004).
            let tw = cooked_twilight.unwrap_or(0.0).clamp(0.0, 1.0);
            let base_floor = 0.85 - 0.40 * tw;
            let day_scale = 1.0 + 0.35 * (1.0 - tw);
            let cooked_lift = (base_floor + cb * 0.65).clamp(0.35, 1.85) * day_scale;
            out.cloud_brightness = (0.5 * out.cloud_brightness + 0.5 * cooked_lift).clamp(0.30, 2.0);
        }

        if let Some(cap) = ext.cloud_cap_opacity.filter(|v| v.is_finite()) {
            let cap_clamped = cap.clamp(0.0, 1.0);
            out.cloud_coverage = (out.cloud_coverage * (0.45 + 0.55 * cap_clamped)).clamp(0.0, 1.0);
        }

        if let Some(spot) = ext.sun_spot_brightness.filter(|v| v.is_finite() && *v >= 0.0) {
            let spot_norm = (spot / 45.0).clamp(0.0, 1.0);
            let day_gate = cooked_twilight.map_or(1.0, |tw| (1.0 - tw).clamp(0.0, 1.0));
            out.sunlit_horizon_glow = out
                .sunlit_horizon_glow
                .max(spot_norm * 0.92 * day_gate)
                .clamp(0.0, 1.0);
        }

        out
    }

    /// Computes the smoothly crossfaded dominant directional light `(dir_toward_light, color_rgb,
    /// brightness)` by blending solar light above the horizon with Elpis moonlight directional fill
    /// when the sun drops below the horizon (**UNVERIFIED**).
    ///
    /// Guarantees a finite unit-length `dir_toward_light`, finite non-negative `color_rgb`, and
    /// finite non-negative `brightness` with zero snap across sunrise/sunset or midnight.
    pub fn effective_directional_light(
        &self,
        sun_color: [f32; 3],
        sun_brightness: f32,
    ) -> ([f32; 3], [f32; 3], f32) {
        let s_col = sanitize_nonneg_rgb(Some(sun_color)).unwrap_or([1.0, 1.0, 1.0]);
        let s_raw_b = if sun_brightness.is_finite() && sun_brightness > 0.0 {
            sun_brightness
        } else {
            0.0
        };
        let sun_w = smootherstep_f64(-0.02, 0.16, f64::from(self.sun_dir[2])) as f32;
        let s_bright = s_raw_b * sun_w;
        let m_col = sanitize_nonneg_rgb(Some(self.moonlight_color_rgb)).unwrap_or([0.45, 0.60, 0.92]);
        let m_bright = if self.moonlight_brightness.is_finite() && self.moonlight_brightness > 0.0 {
            self.moonlight_brightness
        } else {
            0.0
        };

        let total_b = s_bright + m_bright;
        let moon_mix = if total_b > 1e-6 {
            (m_bright / total_b).clamp(0.0, 1.0)
        } else {
            self.moonlight_weight.clamp(0.0, 1.0)
        };

        // Smooth radiance-weighted direction blend with a gentle upward crossover arc so the
        // blended direction stays strictly finite, unit-length, and above the horizon at twilight.
        let s_dir = normalize_unit_vec3_or(self.sun_dir, [0.0, 0.0, 1.0]);
        let m_dir = normalize_unit_vec3_or(self.elpis_dir, [0.0, 0.0, 1.0]);
        let w = f64::from(moon_mix);
        let arc_z = 0.16 * w * (1.0 - w);
        let blended_raw = [
            f64::from(s_dir[0]) * (1.0 - w) + f64::from(m_dir[0]) * w,
            f64::from(s_dir[1]) * (1.0 - w) + f64::from(m_dir[1]) * w,
            f64::from(s_dir[2]) * (1.0 - w) + f64::from(m_dir[2]) * w + arc_z,
        ];
        let dir = normalize_unit_vec3_f64_or(blended_raw, [0.0, 0.0, 1.0]);

        let color = [
            (s_col[0] + (m_col[0] - s_col[0]) * moon_mix).max(0.0),
            (s_col[1] + (m_col[1] - s_col[1]) * moon_mix).max(0.0),
            (s_col[2] + (m_col[2] - s_col[2]) * moon_mix).max(0.0),
        ];
        (dir, color, total_b.max(0.0))
    }
}

/// Wraps any finite Pandoran hour cleanly into `[0.0, 24.0)` in `f64` precision (non-finite -> `0.0`).
pub fn wrap_hour_24(hour: f32) -> f32 {
    if !hour.is_finite() {
        return 0.0;
    }
    let wrapped = wrap_f64_period(f64::from(hour), 24.0);
    let out = wrapped as f32;
    if !out.is_finite() || out >= 24.0 || out == 0.0 {
        0.0
    } else {
        out
    }
}

/// Converts a Pandoran clock hour (`0.0..24.0`) to a normalized day fraction in `[0.0, 1.0)`.
pub fn hour_to_normalized(hour: f32) -> f32 {
    (wrap_hour_24(hour) / HOURS_PER_PANDORA_DAY).clamp(0.0, 1.0)
}

/// Converts a normalized day fraction (`0.0..1.0`, wrapping cleanly) to a Pandoran clock hour in
/// `[0.0, 24.0)`.
pub fn normalized_to_hour(normalized: f32) -> f32 {
    if !normalized.is_finite() {
        return 0.0;
    }
    let frac = wrap_f64_period(f64::from(normalized), 1.0);
    let out = (frac * 24.0) as f32;
    if !out.is_finite() || out >= 24.0 || out == 0.0 {
        0.0
    } else {
        out
    }
}

/// Maps a cooked UE3 Day/Night Matinee cycle fraction (`0.0` = sunlit daytime anchor, `0.36` =
/// `Glacial_P` twilight, `0.50` = midnight) onto the 24-hour Pandoran clock (`12.0h` = midday,
/// `20.64h` = twilight, `0.0h` = midnight; **UNVERIFIED**).
pub fn cycle_fraction_to_hour(normalized_cycle: f32) -> f32 {
    if !normalized_cycle.is_finite() {
        return 12.0;
    }
    let frac = wrap_f64_period(f64::from(normalized_cycle), 1.0);
    let h = wrap_f64_period(12.0 + frac * 24.0, 24.0) as f32;
    if !h.is_finite() || h >= 24.0 || h == 0.0 {
        0.0
    } else {
        h
    }
}

/// Inverse of [`cycle_fraction_to_hour`]: maps a 24-hour Pandoran clock hour (`0.0..24.0`) onto
/// a cooked Matinee cycle fraction (`12.0h -> 0.0`, `0.0h -> 0.5`; **UNVERIFIED**).
pub fn hour_to_cycle_fraction(hour_0_to_24: f32) -> f32 {
    if !hour_0_to_24.is_finite() {
        return 0.0;
    }
    let frac = wrap_f64_period((f64::from(hour_0_to_24) - 12.0) / 24.0, 1.0) as f32;
    if !frac.is_finite() || frac >= 1.0 || frac == 0.0 {
        0.0
    } else {
        frac
    }
}

/// Evaluates the smooth C1-continuous Pandoran 24-hour sky & lighting curves for `(preset,
/// hour_0_to_24)` across all 7 periods (`Midnight`, `PreDawn`, `Sunrise`, `Midday`, `GoldenHour`,
/// `Sunset`, `Twilight`; **UNVERIFIED**).
pub fn evaluate_pandora_lighting(preset: PandoraSkyPreset, hour_0_to_24: f32) -> PandoraLightingSample {
    let hour = wrap_hour_24(hour_0_to_24);
    let hour_f64 = f64::from(hour);
    let normalized_day = (hour / HOURS_PER_PANDORA_DAY).clamp(0.0, 1.0);
    let period = PandoraTimePeriod::from_hour(hour);

    // Smooth C-infinity solar orbit on an inclined Pandoran ecliptic plane.
    let (sun_az, sun_max_el) = match preset {
        PandoraSkyPreset::ArcticGlacial => (0.35_f64, 0.80_f64),
        PandoraSkyPreset::PandoranHighlands => (0.42_f64, 1.12_f64),
        PandoraSkyPreset::Default => (0.38_f64, 1.01_f64),
    };
    let sun_theta = ((hour_f64 - 6.0) / 24.0) * std::f64::consts::TAU;
    let sun_dir = orbit_unit_vec3(sun_theta, sun_az, sun_max_el);
    let sun_z = f64::from(sun_dir[2]).clamp(-1.0, 1.0);
    let sun_elevation_rad = asin_f64(sun_z) as f32;
    let sun_above_horizon_weight = smootherstep_f64(-0.04, 0.18, sun_z) as f32;
    let night_factor = (1.0 - f64::from(sun_above_horizon_weight)).clamp(0.0, 1.0) as f32;

    let keys = preset_keyframes(preset);
    let eval_f = |pick: fn(&PandoraPeriodKeyframe) -> f32| -> f32 {
        eval_period_table_scalar(keys, hour_f64, pick)
    };
    let eval_rgb = |pick: fn(&PandoraPeriodKeyframe) -> [f32; 3]| -> [f32; 3] {
        [
            eval_period_table_scalar(keys, hour_f64, |k| pick(k)[0]).max(0.0),
            eval_period_table_scalar(keys, hour_f64, |k| pick(k)[1]).max(0.0),
            eval_period_table_scalar(keys, hour_f64, |k| pick(k)[2]).max(0.0),
        ]
    };

    let sun_color = eval_rgb(|k| k.sun_color);
    let sun_brightness = eval_f(|k| k.sun_brightness).max(0.0);
    let sky_upper_color = eval_rgb(|k| k.sky_upper_color).map(|c| c.max(MIN_NIGHT_AMBIENT_COLOR_FLOOR));
    let sky_upper_brightness = eval_f(|k| k.sky_upper_brightness).max(MIN_NIGHT_SKY_UPPER_BRIGHTNESS);
    let sky_lower_color = eval_rgb(|k| k.sky_lower_color).map(|c| c.max(MIN_NIGHT_AMBIENT_COLOR_FLOOR));
    let sky_lower_brightness = eval_f(|k| k.sky_lower_brightness).max(MIN_NIGHT_SKY_LOWER_BRIGHTNESS);
    let sky_zenith_tint = eval_rgb(|k| k.sky_zenith_tint);
    let sky_horizon_tint = eval_rgb(|k| k.sky_horizon_tint);
    let fog_color_tint = eval_rgb(|k| k.fog_color_tint);
    let fog_density_scale = eval_f(|k| k.fog_density_scale).max(0.05);
    let cloud_coverage = eval_f(|k| k.cloud_coverage).clamp(0.0, 1.0);
    let cloud_tint_rgb = eval_rgb(|k| k.cloud_tint_rgb);
    let cloud_brightness = eval_f(|k| k.cloud_brightness).clamp(0.25, 2.0);
    let sunlit_horizon_glow = eval_f(|k| k.sunlit_horizon_glow).clamp(0.0, 1.0);
    let aurora_intensity = eval_f(|k| k.aurora_intensity).clamp(0.0, 1.0);
    let star_visibility = eval_f(|k| k.star_visibility).clamp(0.0, 1.0);

    PandoraLightingSample {
        hour,
        normalized_day,
        period,
        preset,
        sun_dir,
        sun_elevation_rad,
        sun_above_horizon_weight,
        sun_color,
        sun_brightness,
        sky_upper_color,
        sky_upper_brightness,
        sky_lower_color,
        sky_lower_brightness,
        sky_zenith_tint,
        sky_horizon_tint,
        fog_color_tint,
        fog_density_scale,
        cloud_coverage,
        cloud_tint_rgb,
        cloud_brightness,
        sunlit_horizon_glow,
        aurora_intensity,
        star_visibility,
        night_factor,
    }
}

/// Maps a host sky-strip column (`0.0..256.0`, produced by [`sky_time_of_day_to_strip_axis`]) to a
/// smooth `[0.0, 1.0]` twilight/night factor where `64.0` (`Time_of_Day = 125`, `Glacial_P` deep
/// arctic twilight) yields `1.0` and `192.0` (`Time_of_Day = 75`/`175`, `SouthernShelf_P` midday)
/// yields `0.0` (**UNVERIFIED** host calibration).
pub fn sky_strip_axis_twilight_factor(strip_axis_0_to_256: f32) -> f32 {
    if !strip_axis_0_to_256.is_finite() {
        return 0.0;
    }
    let wrapped = wrap_f64_period(f64::from(strip_axis_0_to_256), f64::from(SKY_STRIP_TIME_AXIS));
    // Cosine centered at 64.0 (deep twilight = +1.0) and 192.0 (bright midday = -1.0).
    let angle = ((wrapped - 64.0) / f64::from(SKY_STRIP_TIME_AXIS)) * std::f64::consts::TAU;
    let raw = 0.5 + 0.5 * cos_f64(angle);
    smootherstep_f64(0.18, 0.86, raw) as f32
}

/// Evaluates the translucent green/cyan + violet arching aurora borealis ribbon RGB radiance at
/// sky-dome direction `(azimuth_rad, elevation_rad)` from `state` (**UNVERIFIED** host visual
/// approximation calibrated to `Glacial_P`'s arching sky ribbons).
///
/// Returns `[0.0, 0.0, 0.0]` whenever `aurora_intensity <= 1e-4`, below horizon (`elevation <= 0.06`),
/// or for non-finite inputs.
pub fn evaluate_glacial_aurora_ribbon(
    azimuth_rad: f32,
    elevation_rad: f32,
    state: &CelestialSkyState,
) -> [f32; 3] {
    if !azimuth_rad.is_finite()
        || !elevation_rad.is_finite()
        || !state.aurora_intensity.is_finite()
        || state.aurora_intensity <= 1e-4
    {
        return [0.0, 0.0, 0.0];
    }
    let el = f64::from(elevation_rad);
    if el <= 0.06 || el >= 1.48 {
        return [0.0, 0.0, 0.0];
    }
    let az = f64::from(azimuth_rad);
    let safe_phase = if state.aurora_ribbon_phase.is_finite() {
        f64::from(state.aurora_ribbon_phase)
    } else {
        0.0
    };
    let phase = safe_phase * std::f64::consts::TAU;

    // Primary arching emerald-green/cyan curtain meandering across the upper arctic sky dome.
    let arch_el_1 = 0.44 + 0.14 * sin_f64(az * 1.85 + phase) + 0.06 * cos_f64(az * 3.6 - phase * 1.4);
    let d1 = el - arch_el_1;
    // Asymmetric vertical curtain: crisp luminous lower edge fading upward into a soft veil.
    let width1 = if d1 >= 0.0 { 0.18 } else { 0.055 };
    let curtain1 = exp_f64(-(d1 * d1) / (width1 * width1));
    let ripple1 = 0.65 + 0.35 * sin_f64(az * 7.0 + phase * 2.0 + sin_f64(az * 2.5));

    // Secondary higher violet-cyan ribbon arcing slightly offset from the primary green curtain.
    let arch_el_2 = 0.62 + 0.12 * cos_f64(az * 1.45 - phase * 0.8 + 0.9) + 0.05 * sin_f64(az * 4.1 + phase);
    let d2 = el - arch_el_2;
    let width2 = if d2 >= 0.0 { 0.16 } else { 0.065 };
    let curtain2 = exp_f64(-(d2 * d2) / (width2 * width2)) * 0.72;
    let ripple2 = 0.60 + 0.40 * cos_f64(az * 5.5 - phase * 1.7);

    let horizon_gate = smootherstep_f64(0.08, 0.24, el) * smootherstep_f64(1.42, 1.05, el);
    let intensity = f64::from(state.aurora_intensity.clamp(0.0, 1.0)) * horizon_gate;
    let w1 = curtain1 * ripple1 * intensity;
    let w2 = (curtain2 * ripple2 + curtain1 * smootherstep_f64(0.03, 0.22, d1) * 0.42) * intensity;

    let p = state.aurora_primary_rgb;
    let s = state.aurora_secondary_rgb;
    let clean = |c: f32| if c.is_finite() && c > 0.0 { f64::from(c) } else { 0.0 };
    [
        (clean(p[0]) * w1 + clean(s[0]) * w2) as f32,
        (clean(p[1]) * w1 + clean(s[1]) * w2) as f32,
        (clean(p[2]) * w1 + clean(s[2]) * w2) as f32,
    ]
}

/// Evaluates the horizon-faded pinpoint starfield density (`0.0..=1.0`) at sky elevation
/// `elevation_rad` from `state` (**UNVERIFIED** host visual approximation).
pub fn evaluate_sky_star_density(elevation_rad: f32, state: &CelestialSkyState) -> f32 {
    if !elevation_rad.is_finite() || !state.star_visibility.is_finite() || state.star_visibility <= 1e-4
    {
        return 0.0;
    }
    let el = f64::from(elevation_rad);
    if el <= 0.04 {
        return 0.0;
    }
    let horizon_clear = smootherstep_f64(0.05, 0.36, el);
    // Keep stars subtly visible through thin arctic clouds while attenuating under heavy overcast.
    let cloud_cov = if state.cloud_coverage.is_finite() {
        state.cloud_coverage.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let cloud_atten = 1.0 - 0.55 * f64::from(cloud_cov);
    (f64::from(state.star_visibility.clamp(0.0, 1.0)) * horizon_clear * cloud_atten).clamp(0.0, 1.0)
        as f32
}

/// Evaluates [`evaluate_pandora_lighting`] using [`PandoraSkyPreset::for_map`] (**UNVERIFIED**).
pub fn evaluate_pandora_lighting_for_map(map_name: &str, hour_0_to_24: f32) -> PandoraLightingSample {
    evaluate_pandora_lighting(PandoraSkyPreset::for_map(map_name), hour_0_to_24)
}

/// Evaluates [`CelestialSkyState::evaluate`] for `(preset, hour_0_to_24, elapsed_sec)` (**UNVERIFIED**).
pub fn evaluate_celestial_sky(
    preset: PandoraSkyPreset,
    hour_0_to_24: f32,
    elapsed_sec: f64,
) -> CelestialSkyState {
    CelestialSkyState::evaluate(preset, hour_0_to_24, elapsed_sec)
}

// --- Periodic C1 PCHIP & Celestial Math Helpers (ow_core::num only; N3-clean) ---

fn wrap_f64_period(x: f64, period: f64) -> f64 {
    if !x.is_finite() || !period.is_finite() || period <= 0.0 {
        return 0.0;
    }
    let r = x.rem_euclid(period);
    if !r.is_finite() || r >= period || r == 0.0 {
        0.0
    } else {
        r
    }
}

fn wrap_unit_phase_f64(elapsed_sec: f64, rate_per_sec: f64, phase_offset: f64) -> f32 {
    if !elapsed_sec.is_finite() || !rate_per_sec.is_finite() || !phase_offset.is_finite() {
        return 0.0;
    }
    let prod = elapsed_sec * rate_per_sec + phase_offset;
    if !prod.is_finite() {
        return 0.0;
    }
    let frac = prod.rem_euclid(1.0);
    if !frac.is_finite() || frac >= 1.0 || frac == 0.0 {
        0.0
    } else {
        let out = frac as f32;
        if out >= 1.0 || !out.is_finite() { 0.0 } else { out }
    }
}

fn wrap_radians_f64(elapsed_sec: f64, cycles_per_sec: f64, phase_offset_cycles: f64) -> f64 {
    if !elapsed_sec.is_finite()
        || !cycles_per_sec.is_finite()
        || !phase_offset_cycles.is_finite()
    {
        return 0.0;
    }
    let prod = elapsed_sec * cycles_per_sec + phase_offset_cycles;
    if !prod.is_finite() {
        return 0.0;
    }
    let cycles = prod.rem_euclid(1.0);
    if !cycles.is_finite() {
        0.0
    } else {
        cycles * std::f64::consts::TAU
    }
}

/// Quintic C2 smootherstep (`6t^5 - 15t^4 + 10t^3`), supporting both ascending and descending ramps.
fn smootherstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    if !x.is_finite() || !edge0.is_finite() || !edge1.is_finite() {
        return 0.0;
    }
    let span = edge1 - edge0;
    if span == 0.0 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / span).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

fn normalize_unit_vec3_f64_or(v: [f64; 3], fallback: [f32; 3]) -> [f32; 3] {
    if !v.iter().all(|c| c.is_finite()) {
        return fallback;
    }
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return fallback;
    }
    let inv = 1.0 / sqrt_f64(len_sq);
    let out = [(v[0] * inv) as f32, (v[1] * inv) as f32, (v[2] * inv) as f32];
    if out.iter().all(|c| c.is_finite()) {
        out
    } else {
        fallback
    }
}

fn normalize_unit_vec3_or(v: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
    normalize_unit_vec3_f64_or([f64::from(v[0]), f64::from(v[1]), f64::from(v[2])], fallback)
}

/// Computes a unit direction on an inclined great-circle orbit (`theta = 0` rising on horizon,
/// `theta = PI/2` at peak elevation `max_el_rad`).
fn orbit_unit_vec3(theta_rad: f64, azimuth_rad: f64, max_el_rad: f64) -> [f32; 3] {
    let ca = cos_f64(azimuth_rad);
    let sa = sin_f64(azimuth_rad);
    let cp = cos_f64(max_el_rad);
    let sp = sin_f64(max_el_rad);
    let ct = cos_f64(theta_rad);
    let st = sin_f64(theta_rad);
    let u = [ca, sa, 0.0];
    let v = [-sa * cp, ca * cp, sp];
    normalize_unit_vec3_f64_or(
        [
            ct * u[0] + st * v[0],
            ct * u[1] + st * v[1],
            ct * u[2] + st * v[2],
        ],
        [0.0, 0.0, 1.0],
    )
}

/// Converts spherical `(azimuth_rad, elevation_rad)` to a normalized UE3 world-space unit vector.
fn spherical_unit_vec3(azimuth_rad: f64, elevation_rad: f64) -> [f32; 3] {
    let ce = cos_f64(elevation_rad);
    let se = sin_f64(elevation_rad);
    let ca = cos_f64(azimuth_rad);
    let sa = sin_f64(azimuth_rad);
    normalize_unit_vec3_f64_or([ce * ca, ce * sa, se], [0.0, 0.0, 1.0])
}

fn cyclic_dt(t_prev: f64, t_next: f64, period: f64) -> f64 {
    let d = t_next - t_prev;
    if d > 0.0 { d } else { d + period }
}

/// Computes the C1-continuous monotonic Fritsch-Carlson (PCHIP) periodic derivative at knot `k`.
fn periodic_pchip_slope(times: &[f64], vals: &[f64], period: f64, k: usize) -> f64 {
    let n = times.len();
    if n < 2 {
        return 0.0;
    }
    let prev = if k == 0 { n - 1 } else { k - 1 };
    let next = if k + 1 == n { 0 } else { k + 1 };
    let h_prev = cyclic_dt(times[prev], times[k], period);
    let h_next = cyclic_dt(times[k], times[next], period);
    if h_prev <= 1e-12 || h_next <= 1e-12 {
        return 0.0;
    }
    let s_prev = (vals[k] - vals[prev]) / h_prev;
    let s_next = (vals[next] - vals[k]) / h_next;
    if !s_prev.is_finite()
        || !s_next.is_finite()
        || s_prev == 0.0
        || s_next == 0.0
        || (s_prev > 0.0) != (s_next > 0.0)
    {
        return 0.0;
    }
    let w1 = 2.0 * h_next + h_prev;
    let w2 = h_next + 2.0 * h_prev;
    let denom = w1 / s_prev + w2 / s_next;
    if !denom.is_finite() || denom == 0.0 {
        0.0
    } else {
        (w1 + w2) / denom
    }
}

/// Evaluates a periodic C1-continuous monotonic cubic Hermite (PCHIP) spline at `t` in `[0, period)`
/// over strictly increasing knots `0 <= times[0] < ... < times[n-1] < period`.
fn eval_periodic_pchip_scalar(times: &[f64], vals: &[f64], period: f64, t: f64) -> f64 {
    let n = times.len();
    if n == 0 {
        return 0.0;
    }
    if n == 1 {
        return vals[0];
    }
    let (i, j, h, u) = if t < times[0] {
        let h = times[0] + period - times[n - 1];
        let u = if h > 1e-12 {
            ((t + period - times[n - 1]) / h).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (n - 1, 0, h, u)
    } else if t >= times[n - 1] {
        let h = times[0] + period - times[n - 1];
        let u = if h > 1e-12 {
            ((t - times[n - 1]) / h).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (n - 1, 0, h, u)
    } else {
        let mut idx = 0usize;
        while idx + 1 < n && times[idx + 1] <= t {
            idx += 1;
        }
        let h = times[idx + 1] - times[idx];
        let u = if h > 1e-12 {
            ((t - times[idx]) / h).clamp(0.0, 1.0)
        } else {
            0.0
        };
        (idx, idx + 1, h, u)
    };
    let m_i = periodic_pchip_slope(times, vals, period, i);
    let m_j = periodic_pchip_slope(times, vals, period, j);
    let u2 = u * u;
    let u3 = u2 * u;
    let h00 = 2.0 * u3 - 3.0 * u2 + 1.0;
    let h10 = u3 - 2.0 * u2 + u;
    let h01 = -2.0 * u3 + 3.0 * u2;
    let h11 = u3 - u2;
    let out = h00 * vals[i] + h10 * (h * m_i) + h01 * vals[j] + h11 * (h * m_j);
    if out.is_finite() { out } else { vals[i] }
}

/// Deduplicates and wraps sorted `(time, val)` knots into `[0, period)`, seamlessly folding any
/// duplicate endpoint at `t == period` into the knot at `t == 0` so periodic wrap never stalls.
fn collapse_periodic_scalar_knots(sorted: &[(f64, f64)], period: f64) -> (Vec<f64>, Vec<f64>) {
    let eps = (period * 1e-6).max(1e-9);
    let mut knots: Vec<(f64, f64)> = Vec::with_capacity(sorted.len());
    for &(raw_t, val) in sorted {
        let wrapped = wrap_f64_period(raw_t, period);
        if let Some(existing) = knots
            .iter_mut()
            .find(|(kt, _)| (*kt - wrapped).abs() <= eps || (period - (*kt - wrapped).abs()).abs() <= eps)
        {
            existing.1 = 0.5 * (existing.1 + val);
        } else {
            knots.push((wrapped, val));
        }
    }
    knots.sort_by(|a, b| a.0.total_cmp(&b.0));
    let times = knots.iter().map(|k| k.0).collect();
    let vals = knots.iter().map(|k| k.1).collect();
    (times, vals)
}

fn collapse_periodic_color_knots(
    sorted: &[(f64, [f64; 3])],
    period: f64,
) -> (Vec<f64>, Vec<f64>, Vec<f64>, Vec<f64>) {
    let eps = (period * 1e-6).max(1e-9);
    let mut knots: Vec<(f64, [f64; 3])> = Vec::with_capacity(sorted.len());
    for &(raw_t, rgb) in sorted {
        let wrapped = wrap_f64_period(raw_t, period);
        if let Some(existing) = knots
            .iter_mut()
            .find(|(kt, _)| (*kt - wrapped).abs() <= eps || (period - (*kt - wrapped).abs()).abs() <= eps)
        {
            existing.1 = [
                0.5 * (existing.1[0] + rgb[0]),
                0.5 * (existing.1[1] + rgb[1]),
                0.5 * (existing.1[2] + rgb[2]),
            ];
        } else {
            knots.push((wrapped, rgb));
        }
    }
    knots.sort_by(|a, b| a.0.total_cmp(&b.0));
    let times = knots.iter().map(|k| k.0).collect();
    let c0 = knots.iter().map(|k| k.1[0]).collect();
    let c1 = knots.iter().map(|k| k.1[1]).collect();
    let c2 = knots.iter().map(|k| k.1[2]).collect();
    (times, c0, c1, c2)
}

#[derive(Debug, Clone, Copy)]
struct PandoraPeriodKeyframe {
    hour: f64,
    sun_color: [f32; 3],
    sun_brightness: f32,
    sky_upper_color: [f32; 3],
    sky_upper_brightness: f32,
    sky_lower_color: [f32; 3],
    sky_lower_brightness: f32,
    sky_zenith_tint: [f32; 3],
    sky_horizon_tint: [f32; 3],
    fog_color_tint: [f32; 3],
    fog_density_scale: f32,
    cloud_coverage: f32,
    cloud_tint_rgb: [f32; 3],
    cloud_brightness: f32,
    sunlit_horizon_glow: f32,
    aurora_intensity: f32,
    star_visibility: f32,
}

fn eval_period_table_scalar(
    keys: &[PandoraPeriodKeyframe; 7],
    hour_f64: f64,
    pick: impl Fn(&PandoraPeriodKeyframe) -> f32,
) -> f32 {
    let times = [
        keys[0].hour,
        keys[1].hour,
        keys[2].hour,
        keys[3].hour,
        keys[4].hour,
        keys[5].hour,
        keys[6].hour,
    ];
    let vals = [
        f64::from(pick(&keys[0])),
        f64::from(pick(&keys[1])),
        f64::from(pick(&keys[2])),
        f64::from(pick(&keys[3])),
        f64::from(pick(&keys[4])),
        f64::from(pick(&keys[5])),
        f64::from(pick(&keys[6])),
    ];
    eval_periodic_pchip_scalar(&times, &vals, 24.0, hour_f64) as f32
}

fn preset_keyframes(preset: PandoraSkyPreset) -> &'static [PandoraPeriodKeyframe; 7] {
    match preset {
        PandoraSkyPreset::ArcticGlacial => &ARCTIC_GLACIAL_KEYFRAMES,
        PandoraSkyPreset::PandoranHighlands => &PANDORAN_HIGHLANDS_KEYFRAMES,
        PandoraSkyPreset::Default => &DEFAULT_PANDORA_KEYFRAMES,
    }
}

/// Crisp icy-blue arctic day/night curve keyframes for `Glacial_P` / `SouthernShelf_P` / `Ice_P`
/// with enhanced sunlit daytime cloud/horizon glow (`SouthernShelf_P`) and twilight/night emerald-
/// violet aurora + starfield (`Glacial_P`; invented artistic host curves; **UNVERIFIED**).
const ARCTIC_GLACIAL_KEYFRAMES: [PandoraPeriodKeyframe; 7] = [
    PandoraPeriodKeyframe {
        hour: 0.0,
        sun_color: [0.08, 0.16, 0.36],
        sun_brightness: 0.0,
        sky_upper_color: [0.10, 0.20, 0.46],
        sky_upper_brightness: 0.58,
        sky_lower_color: [0.07, 0.13, 0.28],
        sky_lower_brightness: 0.24,
        sky_zenith_tint: [0.04, 0.09, 0.24],
        sky_horizon_tint: [0.11, 0.22, 0.44],
        fog_color_tint: [0.09, 0.19, 0.40],
        fog_density_scale: 1.18,
        cloud_coverage: 0.28,
        cloud_tint_rgb: [0.18, 0.30, 0.56],
        cloud_brightness: 0.52,
        sunlit_horizon_glow: 0.0,
        aurora_intensity: 0.84,
        star_visibility: 0.95,
    },
    PandoraPeriodKeyframe {
        hour: 4.5,
        sun_color: [0.22, 0.38, 0.68],
        sun_brightness: 0.45,
        sky_upper_color: [0.14, 0.28, 0.58],
        sky_upper_brightness: 0.78,
        sky_lower_color: [0.09, 0.18, 0.36],
        sky_lower_brightness: 0.28,
        sky_zenith_tint: [0.08, 0.18, 0.42],
        sky_horizon_tint: [0.26, 0.40, 0.66],
        fog_color_tint: [0.18, 0.34, 0.62],
        fog_density_scale: 1.22,
        cloud_coverage: 0.36,
        cloud_tint_rgb: [0.32, 0.46, 0.72],
        cloud_brightness: 0.72,
        sunlit_horizon_glow: 0.18,
        aurora_intensity: 0.56,
        star_visibility: 0.58,
    },
    PandoraPeriodKeyframe {
        hour: 6.5,
        sun_color: [0.66, 0.78, 0.96],
        sun_brightness: 2.20,
        sky_upper_color: [0.24, 0.46, 0.80],
        sky_upper_brightness: 1.05,
        sky_lower_color: [0.16, 0.28, 0.48],
        sky_lower_brightness: 0.32,
        sky_zenith_tint: [0.16, 0.36, 0.70],
        sky_horizon_tint: [0.66, 0.76, 0.92],
        fog_color_tint: [0.42, 0.58, 0.82],
        fog_density_scale: 1.08,
        cloud_coverage: 0.52,
        cloud_tint_rgb: [0.78, 0.85, 0.96],
        cloud_brightness: 1.12,
        sunlit_horizon_glow: 0.58,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 12.0,
        sun_color: [0.88, 0.94, 1.00],
        sun_brightness: 3.80,
        sky_upper_color: [0.34, 0.58, 0.92],
        sky_upper_brightness: 1.25,
        sky_lower_color: [0.24, 0.38, 0.56],
        sky_lower_brightness: 0.36,
        sky_zenith_tint: [0.22, 0.48, 0.88],
        sky_horizon_tint: [0.82, 0.91, 1.00],
        fog_color_tint: [0.58, 0.74, 0.94],
        fog_density_scale: 0.88,
        cloud_coverage: 0.64,
        cloud_tint_rgb: [0.98, 0.99, 1.02],
        cloud_brightness: 1.42,
        sunlit_horizon_glow: 0.88,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 17.0,
        sun_color: [0.76, 0.82, 0.94],
        sun_brightness: 2.70,
        sky_upper_color: [0.26, 0.48, 0.82],
        sky_upper_brightness: 1.10,
        sky_lower_color: [0.18, 0.30, 0.50],
        sky_lower_brightness: 0.32,
        sky_zenith_tint: [0.16, 0.36, 0.72],
        sky_horizon_tint: [0.64, 0.74, 0.90],
        fog_color_tint: [0.42, 0.58, 0.82],
        fog_density_scale: 1.00,
        cloud_coverage: 0.52,
        cloud_tint_rgb: [0.82, 0.88, 0.96],
        cloud_brightness: 1.18,
        sunlit_horizon_glow: 0.62,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 19.0,
        sun_color: [0.46, 0.58, 0.86],
        sun_brightness: 1.45,
        sky_upper_color: [0.16, 0.34, 0.72],
        sky_upper_brightness: 1.15,
        sky_lower_color: [0.11, 0.22, 0.44],
        sky_lower_brightness: 0.28,
        sky_zenith_tint: [0.10, 0.24, 0.58],
        sky_horizon_tint: [0.38, 0.50, 0.78],
        fog_color_tint: [0.24, 0.42, 0.76],
        fog_density_scale: 1.12,
        cloud_coverage: 0.38,
        cloud_tint_rgb: [0.44, 0.56, 0.82],
        cloud_brightness: 0.78,
        sunlit_horizon_glow: 0.24,
        aurora_intensity: 0.28,
        star_visibility: 0.22,
    },
    PandoraPeriodKeyframe {
        hour: 21.25,
        sun_color: [0.08, 0.28, 0.88],
        sun_brightness: 0.65,
        sky_upper_color: [0.06, 0.19, 0.60],
        sky_upper_brightness: 1.25,
        sky_lower_color: [0.06, 0.17, 0.44],
        sky_lower_brightness: 0.24,
        sky_zenith_tint: [0.05, 0.14, 0.46],
        sky_horizon_tint: [0.10, 0.34, 0.78],
        fog_color_tint: [0.09, 0.31, 0.76],
        fog_density_scale: 1.16,
        cloud_coverage: 0.30,
        cloud_tint_rgb: [0.18, 0.38, 0.72],
        cloud_brightness: 0.58,
        sunlit_horizon_glow: 0.04,
        aurora_intensity: 0.88,
        star_visibility: 0.78,
    },
];

/// Warm golden-hour / amber sunset Pandoran highlands keyframes for `Sanctuary_P` and temperate
/// maps (invented artistic host curves; **UNVERIFIED**).
const PANDORAN_HIGHLANDS_KEYFRAMES: [PandoraPeriodKeyframe; 7] = [
    PandoraPeriodKeyframe {
        hour: 0.0,
        sun_color: [0.10, 0.14, 0.28],
        sun_brightness: 0.0,
        sky_upper_color: [0.10, 0.16, 0.32],
        sky_upper_brightness: 0.50,
        sky_lower_color: [0.07, 0.10, 0.18],
        sky_lower_brightness: 0.22,
        sky_zenith_tint: [0.05, 0.07, 0.18],
        sky_horizon_tint: [0.14, 0.16, 0.30],
        fog_color_tint: [0.11, 0.15, 0.28],
        fog_density_scale: 1.14,
        cloud_coverage: 0.30,
        cloud_tint_rgb: [0.20, 0.24, 0.40],
        cloud_brightness: 0.50,
        sunlit_horizon_glow: 0.0,
        aurora_intensity: 0.18,
        star_visibility: 0.86,
    },
    PandoraPeriodKeyframe {
        hour: 4.5,
        sun_color: [0.38, 0.32, 0.44],
        sun_brightness: 0.50,
        sky_upper_color: [0.18, 0.24, 0.46],
        sky_upper_brightness: 0.68,
        sky_lower_color: [0.12, 0.14, 0.24],
        sky_lower_brightness: 0.24,
        sky_zenith_tint: [0.10, 0.14, 0.34],
        sky_horizon_tint: [0.42, 0.34, 0.46],
        fog_color_tint: [0.28, 0.28, 0.44],
        fog_density_scale: 1.20,
        cloud_coverage: 0.40,
        cloud_tint_rgb: [0.44, 0.38, 0.52],
        cloud_brightness: 0.70,
        sunlit_horizon_glow: 0.16,
        aurora_intensity: 0.08,
        star_visibility: 0.46,
    },
    PandoraPeriodKeyframe {
        hour: 6.5,
        sun_color: [0.98, 0.64, 0.34],
        sun_brightness: 2.60,
        sky_upper_color: [0.34, 0.48, 0.76],
        sky_upper_brightness: 0.95,
        sky_lower_color: [0.24, 0.22, 0.20],
        sky_lower_brightness: 0.30,
        sky_zenith_tint: [0.20, 0.36, 0.68],
        sky_horizon_tint: [0.92, 0.60, 0.34],
        fog_color_tint: [0.76, 0.58, 0.44],
        fog_density_scale: 1.06,
        cloud_coverage: 0.50,
        cloud_tint_rgb: [0.94, 0.70, 0.48],
        cloud_brightness: 1.05,
        sunlit_horizon_glow: 0.48,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 12.0,
        sun_color: [1.00, 0.95, 0.84],
        sun_brightness: 4.60,
        sky_upper_color: [0.36, 0.58, 0.88],
        sky_upper_brightness: 1.15,
        sky_lower_color: [0.28, 0.28, 0.26],
        sky_lower_brightness: 0.34,
        sky_zenith_tint: [0.20, 0.46, 0.84],
        sky_horizon_tint: [0.76, 0.82, 0.88],
        fog_color_tint: [0.66, 0.74, 0.84],
        fog_density_scale: 0.85,
        cloud_coverage: 0.62,
        cloud_tint_rgb: [0.96, 0.94, 0.90],
        cloud_brightness: 1.22,
        sunlit_horizon_glow: 0.62,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 17.0,
        sun_color: [1.00, 0.66, 0.28],
        sun_brightness: 3.20,
        sky_upper_color: [0.36, 0.46, 0.72],
        sky_upper_brightness: 1.00,
        sky_lower_color: [0.30, 0.24, 0.18],
        sky_lower_brightness: 0.32,
        sky_zenith_tint: [0.22, 0.36, 0.68],
        sky_horizon_tint: [0.96, 0.62, 0.28],
        fog_color_tint: [0.84, 0.62, 0.38],
        fog_density_scale: 0.98,
        cloud_coverage: 0.58,
        cloud_tint_rgb: [0.98, 0.72, 0.40],
        cloud_brightness: 1.10,
        sunlit_horizon_glow: 0.54,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 19.0,
        sun_color: [0.98, 0.42, 0.16],
        sun_brightness: 1.65,
        sky_upper_color: [0.32, 0.28, 0.52],
        sky_upper_brightness: 0.86,
        sky_lower_color: [0.24, 0.16, 0.16],
        sky_lower_brightness: 0.26,
        sky_zenith_tint: [0.18, 0.20, 0.46],
        sky_horizon_tint: [0.94, 0.40, 0.20],
        fog_color_tint: [0.82, 0.44, 0.28],
        fog_density_scale: 1.08,
        cloud_coverage: 0.48,
        cloud_tint_rgb: [0.94, 0.48, 0.28],
        cloud_brightness: 0.82,
        sunlit_horizon_glow: 0.26,
        aurora_intensity: 0.0,
        star_visibility: 0.14,
    },
    PandoraPeriodKeyframe {
        hour: 21.25,
        sun_color: [0.42, 0.28, 0.44],
        sun_brightness: 0.45,
        sky_upper_color: [0.18, 0.18, 0.40],
        sky_upper_brightness: 0.66,
        sky_lower_color: [0.12, 0.11, 0.20],
        sky_lower_brightness: 0.24,
        sky_zenith_tint: [0.10, 0.11, 0.30],
        sky_horizon_tint: [0.46, 0.28, 0.38],
        fog_color_tint: [0.30, 0.24, 0.38],
        fog_density_scale: 1.12,
        cloud_coverage: 0.36,
        cloud_tint_rgb: [0.42, 0.30, 0.44],
        cloud_brightness: 0.56,
        sunlit_horizon_glow: 0.04,
        aurora_intensity: 0.10,
        star_visibility: 0.54,
    },
];

/// General arid/badlands Pandoran day/night keyframes for fallback outdoor maps (invented artistic
/// host curves; **UNVERIFIED**).
const DEFAULT_PANDORA_KEYFRAMES: [PandoraPeriodKeyframe; 7] = [
    PandoraPeriodKeyframe {
        hour: 0.0,
        sun_color: [0.10, 0.14, 0.26],
        sun_brightness: 0.0,
        sky_upper_color: [0.10, 0.15, 0.30],
        sky_upper_brightness: 0.48,
        sky_lower_color: [0.08, 0.10, 0.16],
        sky_lower_brightness: 0.20,
        sky_zenith_tint: [0.05, 0.08, 0.18],
        sky_horizon_tint: [0.15, 0.16, 0.28],
        fog_color_tint: [0.12, 0.15, 0.26],
        fog_density_scale: 1.10,
        cloud_coverage: 0.24,
        cloud_tint_rgb: [0.18, 0.22, 0.36],
        cloud_brightness: 0.48,
        sunlit_horizon_glow: 0.0,
        aurora_intensity: 0.0,
        star_visibility: 0.88,
    },
    PandoraPeriodKeyframe {
        hour: 4.5,
        sun_color: [0.36, 0.34, 0.42],
        sun_brightness: 0.45,
        sky_upper_color: [0.18, 0.24, 0.44],
        sky_upper_brightness: 0.66,
        sky_lower_color: [0.12, 0.14, 0.20],
        sky_lower_brightness: 0.24,
        sky_zenith_tint: [0.10, 0.16, 0.34],
        sky_horizon_tint: [0.40, 0.34, 0.42],
        fog_color_tint: [0.28, 0.28, 0.40],
        fog_density_scale: 1.16,
        cloud_coverage: 0.32,
        cloud_tint_rgb: [0.42, 0.38, 0.48],
        cloud_brightness: 0.68,
        sunlit_horizon_glow: 0.14,
        aurora_intensity: 0.0,
        star_visibility: 0.48,
    },
    PandoraPeriodKeyframe {
        hour: 6.5,
        sun_color: [0.96, 0.68, 0.38],
        sun_brightness: 2.50,
        sky_upper_color: [0.34, 0.50, 0.74],
        sky_upper_brightness: 0.94,
        sky_lower_color: [0.26, 0.22, 0.18],
        sky_lower_brightness: 0.30,
        sky_zenith_tint: [0.22, 0.38, 0.66],
        sky_horizon_tint: [0.88, 0.62, 0.38],
        fog_color_tint: [0.74, 0.60, 0.44],
        fog_density_scale: 1.04,
        cloud_coverage: 0.40,
        cloud_tint_rgb: [0.90, 0.72, 0.50],
        cloud_brightness: 1.02,
        sunlit_horizon_glow: 0.44,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 12.0,
        sun_color: [1.00, 0.94, 0.80],
        sun_brightness: 4.40,
        sky_upper_color: [0.38, 0.58, 0.84],
        sky_upper_brightness: 1.12,
        sky_lower_color: [0.30, 0.28, 0.22],
        sky_lower_brightness: 0.34,
        sky_zenith_tint: [0.22, 0.48, 0.82],
        sky_horizon_tint: [0.80, 0.80, 0.78],
        fog_color_tint: [0.72, 0.72, 0.70],
        fog_density_scale: 0.86,
        cloud_coverage: 0.48,
        cloud_tint_rgb: [0.94, 0.92, 0.86],
        cloud_brightness: 1.15,
        sunlit_horizon_glow: 0.55,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 17.0,
        sun_color: [0.98, 0.68, 0.32],
        sun_brightness: 3.10,
        sky_upper_color: [0.36, 0.46, 0.70],
        sky_upper_brightness: 0.98,
        sky_lower_color: [0.30, 0.24, 0.18],
        sky_lower_brightness: 0.32,
        sky_zenith_tint: [0.22, 0.36, 0.66],
        sky_horizon_tint: [0.92, 0.64, 0.34],
        fog_color_tint: [0.82, 0.62, 0.40],
        fog_density_scale: 0.96,
        cloud_coverage: 0.44,
        cloud_tint_rgb: [0.94, 0.72, 0.44],
        cloud_brightness: 1.04,
        sunlit_horizon_glow: 0.48,
        aurora_intensity: 0.0,
        star_visibility: 0.0,
    },
    PandoraPeriodKeyframe {
        hour: 19.0,
        sun_color: [0.94, 0.46, 0.20],
        sun_brightness: 1.55,
        sky_upper_color: [0.30, 0.28, 0.50],
        sky_upper_brightness: 0.84,
        sky_lower_color: [0.22, 0.16, 0.16],
        sky_lower_brightness: 0.26,
        sky_zenith_tint: [0.16, 0.20, 0.44],
        sky_horizon_tint: [0.88, 0.44, 0.24],
        fog_color_tint: [0.76, 0.46, 0.30],
        fog_density_scale: 1.06,
        cloud_coverage: 0.36,
        cloud_tint_rgb: [0.88, 0.50, 0.32],
        cloud_brightness: 0.78,
        sunlit_horizon_glow: 0.22,
        aurora_intensity: 0.0,
        star_visibility: 0.16,
    },
    PandoraPeriodKeyframe {
        hour: 21.25,
        sun_color: [0.36, 0.28, 0.46],
        sun_brightness: 0.45,
        sky_upper_color: [0.16, 0.20, 0.42],
        sky_upper_brightness: 0.64,
        sky_lower_color: [0.11, 0.12, 0.20],
        sky_lower_brightness: 0.22,
        sky_zenith_tint: [0.09, 0.12, 0.32],
        sky_horizon_tint: [0.40, 0.28, 0.40],
        fog_color_tint: [0.28, 0.24, 0.38],
        fog_density_scale: 1.10,
        cloud_coverage: 0.28,
        cloud_tint_rgb: [0.38, 0.30, 0.44],
        cloud_brightness: 0.54,
        sunlit_horizon_glow: 0.03,
        aurora_intensity: 0.0,
        star_visibility: 0.56,
    },
];

/// Compact pure-CPU diagnostic snapshot for one sampled timestamp of a [`DayNightCycle`]
/// (**UNVERIFIED** host-side parity audit helper).
#[derive(Debug, Clone, PartialEq)]
pub struct DayNightSampleAudit {
    pub label: &'static str,
    pub time_sec: f32,
    pub normalized_time: f32,
    pub sun_dir_unit_ok: bool,
    pub colors_finite_nonneg: bool,
    pub scalars_finite_nonneg: bool,
    pub aurora_intensity: f32,
    pub star_visibility: f32,
    pub sky_time_of_day: Option<f32>,
}

/// Compact pure-CPU summary produced by [`audit_cycle`] across dawn/noon/dusk/midnight/wrap-seam
/// and degenerate edge timestamps (**UNVERIFIED** host-side parity audit helper).
#[derive(Debug, Clone, PartialEq)]
pub struct DayNightAuditSummary {
    pub duration_sec: f32,
    pub core_tracks: usize,
    pub extended_tracks: usize,
    pub has_enable_aurora: bool,
    pub has_sky_time_of_day: bool,
    pub samples: Vec<DayNightSampleAudit>,
    pub edge_inputs_finite: bool,
    pub all_invariants_ok: bool,
}

fn vec3_unit_ok(v: [f32; 3]) -> bool {
    if !v.iter().all(|c| c.is_finite()) {
        return false;
    }
    let len_sq = f64::from(v[0]) * f64::from(v[0])
        + f64::from(v[1]) * f64::from(v[1])
        + f64::from(v[2]) * f64::from(v[2]);
    let len = sqrt_f64(len_sq);
    len.is_finite() && (len - 1.0).abs() <= 1e-3
}

fn opt_rgb_ok(rgb: Option<[f32; 3]>) -> bool {
    rgb.is_none_or(|c| c.iter().all(|v| v.is_finite() && *v >= 0.0))
}

fn opt_f32_nonneg_ok(v: Option<f32>) -> bool {
    v.is_none_or(|x| x.is_finite() && x >= 0.0)
}

fn opt_f32_unit_ok(v: Option<f32>) -> bool {
    v.is_none_or(|x| x.is_finite() && (0.0..=1.0).contains(&x))
}

/// Pure-CPU multi-timestamp audit of a [`DayNightCycle`] (and optional [`DayNightExtendedCurves`])
/// over noon, dusk, midnight, dawn, wrap-seam (`duration - 0.05` and `0.05`), plus degenerate
/// `NaN`/`Inf`/`-Inf`/negative/huge timestamps (**UNVERIFIED** host-side parity audit helper).
pub fn audit_cycle(
    cycle: &DayNightCycle,
    extended: Option<&DayNightExtendedCurves>,
    preset: PandoraSkyPreset,
) -> DayNightAuditSummary {
    let dur = cycle.sanitized_duration();
    let empty_ext = DayNightExtendedCurves::default();
    let ext = extended.unwrap_or(&empty_ext);
    let probes: [(&'static str, f32); 6] = [
        ("noon", 0.0),
        ("dusk", dur * 0.25),
        ("midnight", dur * 0.50),
        ("dawn", dur * 0.75),
        ("seam_end", (dur - 0.05).max(0.0)),
        ("seam_start", 0.05_f32.min(dur)),
    ];

    let mut samples = Vec::with_capacity(probes.len());
    let mut all_ok = dur.is_finite() && dur > 0.0;

    for (label, t) in probes {
        let (ext_sample, atmo, cel) = cycle.sample_celestial_extended_at(ext, preset, t, t as f64);
        let base = &ext_sample.base;
        let (eff_dir, eff_col, eff_b) = cel.effective_directional_light(
            base.sun_color.unwrap_or(atmo.sun_color),
            base.sun_brightness.unwrap_or(atmo.sun_brightness),
        );
        let sun_dir_unit_ok = vec3_unit_ok(atmo.sun_dir)
            && vec3_unit_ok(cel.sun_dir)
            && vec3_unit_ok(cel.helios_dir)
            && vec3_unit_ok(cel.elpis_dir)
            && vec3_unit_ok(eff_dir);
        let colors_finite_nonneg = opt_rgb_ok(base.sun_color)
            && opt_rgb_ok(base.sky_upper_color)
            && opt_rgb_ok(base.sky_lower_color)
            && opt_rgb_ok(base.fog_color)
            && opt_rgb_ok(ext_sample.exp_fog_inscattering_color)
            && opt_rgb_ok(ext_sample.exp_fog_opposite_color)
            && opt_rgb_ok(Some(atmo.sun_color))
            && opt_rgb_ok(Some(atmo.sky_upper_color))
            && opt_rgb_ok(Some(atmo.sky_lower_color))
            && opt_rgb_ok(Some(atmo.fog_color_tint))
            && opt_rgb_ok(Some(eff_col));
        let scalars_finite_nonneg = base.time_sec.is_finite()
            && base.time_sec >= 0.0
            && base.time_sec < dur
            && base.normalized_time.is_finite()
            && (0.0..=1.0).contains(&base.normalized_time)
            && opt_f32_nonneg_ok(base.sun_brightness)
            && opt_f32_nonneg_ok(base.sky_upper_brightness)
            && opt_f32_nonneg_ok(base.sky_lower_brightness)
            && opt_f32_nonneg_ok(base.fog_density)
            && opt_f32_nonneg_ok(base.fog_brightness)
            && opt_f32_nonneg_ok(base.fog_start)
            && opt_f32_nonneg_ok(ext_sample.exp_fog_density)
            && opt_f32_nonneg_ok(ext_sample.exp_fog_start_distance)
            && opt_f32_unit_ok(ext_sample.exp_fog_max_opacity)
            && opt_f32_nonneg_ok(ext_sample.exp_fog_height_falloff)
            && opt_f32_unit_ok(ext_sample.enable_aurora)
            && opt_f32_unit_ok(ext_sample.cloud_cap_opacity)
            && eff_b.is_finite()
            && eff_b >= 0.0
            && cel.aurora_intensity.is_finite()
            && (0.0..=1.0).contains(&cel.aurora_intensity)
            && cel.star_visibility.is_finite()
            && (0.0..=1.0).contains(&cel.star_visibility)
            && base
                .sky_time_of_day
                .is_none_or(|v| v.is_finite() && (0.0..SKY_STRIP_TIME_AXIS).contains(&v));
        all_ok &= sun_dir_unit_ok && colors_finite_nonneg && scalars_finite_nonneg;
        samples.push(DayNightSampleAudit {
            label,
            time_sec: base.time_sec,
            normalized_time: base.normalized_time,
            sun_dir_unit_ok,
            colors_finite_nonneg,
            scalars_finite_nonneg,
            aurora_intensity: cel.aurora_intensity,
            star_visibility: cel.star_visibility,
            sky_time_of_day: base.sky_time_of_day,
        });
    }

    let edge_inputs_finite = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        -dur * 3.25 - 0.125,
        dur * 1_000.0 + 12.5,
        1.0e20_f32,
    ]
    .into_iter()
    .all(|t| {
        let (ext_sample, atmo, cel) = cycle.sample_celestial_extended_at(ext, preset, t, f64::from(t));
        ext_sample.base.time_sec.is_finite()
            && ext_sample.base.time_sec >= 0.0
            && ext_sample.base.time_sec < dur
            && vec3_unit_ok(atmo.sun_dir)
            && vec3_unit_ok(cel.sun_dir)
            && vec3_unit_ok(cel.elpis_dir)
            && cel.aurora_intensity.is_finite()
            && opt_rgb_ok(ext_sample.base.sun_color)
            && opt_f32_nonneg_ok(ext_sample.base.sun_brightness)
    });
    all_ok &= edge_inputs_finite;

    DayNightAuditSummary {
        duration_sec: dur,
        core_tracks: cycle.track_count(),
        extended_tracks: ext.track_count(),
        has_enable_aurora: ext.enable_aurora.is_some(),
        has_sky_time_of_day: cycle.sky_time_of_day.is_some(),
        samples,
        edge_inputs_finite,
        all_invariants_ok: all_ok,
    }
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
        // Fog.Height is preserved on `cycle.fog_height` while `sample.fog_height` stays `None`
        // (matching live Borderlands2.exe where HeightFogComponent.Height stays at actor world Z).
        assert_eq!(sample.fog_height, None);
        assert_eq!(cycle.fog_height.as_ref().and_then(|c| c.sample(100.0)), Some(12_000.0));
        // Cooked SkyColor.Time_of_Day = 130.0 (period 100) maps to (30/100)*256 = 76.8 on strip axis.
        assert!(
            (sample.sky_time_of_day.unwrap() - sky_time_of_day_to_strip_axis(130.0)).abs() < 1e-4,
            "{:?}",
            sample.sky_time_of_day
        );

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
            ..Default::default()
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
            ..Default::default()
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
        // HeightFogComponent.Height stays at the placed actor's static world Z (8_000.0).
        assert_eq!(lights.height_fogs[1].height, 8_000.0);
    }

    #[test]
    fn cubic_hermite_evaluates_smooth_tangents_vs_constant_step_and_linear_fallback() {
        // 1. Direct FloatHermiteKeyframe evaluation:
        //    - Segment [0, 10] with Curve mode and steep positive LeaveTangent=2.0 / ArriveTangent=-2.0
        //      arcs smoothly well above the linear midpoint (0.5).
        //    - Segment [10, 20] with CIM_Constant holds 1.0 until t=20.0, then steps to 5.0.
        //    - Segment [20, 30] with Curve mode and zero tangents evaluates true UE3 cubic Hermite
        //      smoothstep `a + (b - a)*(3s^2 - 2s^3)` (matching live CIM_CurveAutoClamped captures).
        //    - Segment [30, 40] with CIM_Linear stays strictly linear.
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
            FloatHermiteKeyframe {
                time: 40.0,
                value: 13.0,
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
        // Zero-tangent Curve evaluates cubic smoothstep: at s=0.25 -> 5 + 4*(3/16 - 2/64) = 5.625, midpoint 7.0.
        assert!((eval_float_hermite(&fkeys, 22.5).unwrap() - 5.625).abs() < 1e-5);
        assert!((eval_float_hermite(&fkeys, 25.0).unwrap() - 7.0).abs() < 1e-5);
        // Explicit CIM_Linear stays strictly linear: at s=0.25 -> 9 + 4*0.25 = 10.0.
        assert!((eval_float_hermite(&fkeys, 32.5).unwrap() - 10.0).abs() < 1e-5);

        // Baked FloatCurve matches direct Hermite, CIM_Constant step, zero-tangent smoothstep, and Linear.
        let baked_f = FloatCurve::from_hermite_keys(&fkeys);
        assert!((baked_f.sample(5.0).unwrap() - 5.5).abs() < 1e-3);
        assert_eq!(baked_f.sample(15.0), Some(1.0));
        assert_eq!(baked_f.sample(19.999), Some(1.0));
        assert_eq!(baked_f.sample(20.0), Some(5.0));
        assert!((baked_f.sample(22.5).unwrap() - 5.625).abs() < 1e-4);
        assert!((baked_f.sample(32.5).unwrap() - 10.0).abs() < 1e-5);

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

        // Live Borderlands2.exe confirmed cool arctic twilight values on Glacial_P at t = 41.90 s
        // (0.2095 * 200 s) across all 10 live directional, sky-light, and height-fog tracks!
        let sun_b = sample.sun_brightness.unwrap();
        let sky_b = sample.sky_upper_brightness.unwrap();
        let low_b = sample.sky_lower_brightness.unwrap();
        let low_bytes = sample.sky_lower_color.unwrap().map(to_srgb_byte);
        let fog_bytes = sample.fog_color.unwrap().map(to_srgb_byte);
        let fog_d = sample.fog_density.unwrap();
        assert!((sun_b - 2.5627).abs() <= 0.02, "sun_b={sun_b}");
        assert!(
            (i32::from(sun_bytes[0]) - 78).abs() <= 2
                && (i32::from(sun_bytes[1]) - 143).abs() <= 2
                && (i32::from(sun_bytes[2]) - 241).abs() <= 2,
            "sun_bytes={sun_bytes:?}"
        );
        assert!((sky_b - 1.7813).abs() <= 0.02, "sky_b={sky_b}");
        assert!(
            (i32::from(sky_bytes[0]) - 11).abs() <= 2
                && (i32::from(sky_bytes[1]) - 86).abs() <= 2
                && (i32::from(sky_bytes[2]) - 182).abs() <= 2,
            "sky_bytes={sky_bytes:?}"
        );
        assert!((low_b - 0.20).abs() <= 0.01, "low_b={low_b}");
        assert!(
            (i32::from(low_bytes[0]) - 70).abs() <= 2
                && (i32::from(low_bytes[1]) - 114).abs() <= 2
                && (i32::from(low_bytes[2]) - 203).abs() <= 2,
            "low_bytes={low_bytes:?}"
        );
        assert!(
            (i32::from(fog_bytes[0]) - 49).abs() <= 2
                && (i32::from(fog_bytes[1]) - 143).abs() <= 2
                && (i32::from(fog_bytes[2]) - 223).abs() <= 2,
            "fog_bytes={fog_bytes:?}"
        );
        assert!((fog_d - 3.667e-5).abs() <= 5.0e-7, "fog_d={fog_d}");
        assert!((fog_start - 6_700.0).abs() <= 25.0, "fog_start={fog_start}");
        assert!((fog_bright - 0.40).abs() <= 0.01, "fog_bright={fog_bright}");
        // HeightFogComponent.Height stays locked at Glacial_Light's placed actor Z (9835.98 uu).
        let light_fog = lights
            .height_fogs
            .iter()
            .find(|hf| hf.level.eq_ignore_ascii_case("Glacial_Light"))
            .expect("Glacial_Light HeightFog");
        assert!((light_fog.height - 9_835.984).abs() < 1.0, "height={}", light_fog.height);
        // SkyColor.Time_of_Day at t=41.90 s (~125 mod 100 = 25 -> 64.0 on 256-axis = deep twilight).
        let tod_axis = sample.sky_time_of_day.expect("sky_time_of_day");
        assert!((tod_axis - 64.0).abs() <= 4.0, "tod_axis={tod_axis}");
        // Glacial_Light "Auroura" group now decodes enable_aurora cleanly.
        assert!(
            lights
                .day_night_extended
                .as_ref()
                .and_then(|e| e.enable_aurora.as_ref())
                .is_some(),
            "Glacial_Light Auroura track must decode"
        );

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
        assert!(should_apply_initial_on_load("Sanctuary_P"));
        assert!(should_apply_initial_on_load("sanctuary_p.upk"));
        assert!(!should_apply_initial_on_load("SanctuaryAir_P"));
        assert!(!should_apply_initial_on_load("Cove_P"));
        assert!(should_apply_initial_on_load("Glacial_P"));
        assert!(should_apply_initial_on_load("Menumap"));
        assert!(should_apply_initial_on_load("menumap.upk"));
        assert_eq!(initial_cycle_fraction_for_map("Menumap"), 0.0);
        assert_eq!(initial_cycle_fraction_for_map("menumap.upk"), 0.0);
        assert_eq!(
            initial_cycle_fraction_for_map("Sanctuary_P"),
            SANCTUARY_INITIAL_CYCLE_FRACTION
        );
        assert!((cycle.initial_time_for_map("Glacial_P") - 200.0 * GLACIAL_INITIAL_CYCLE_FRACTION).abs() < 1e-4);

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

        // SouthernShelf_P anchors at crisp sunlit daytime (0.0 s), Glacial_P anchors at live-confirmed
        // twilight (0.2095 * 200 = 41.90 s), and Sanctuary_P anchors at crisp sunlit midday (0.0 s)
        // with should_apply_initial_on_load == true (non-First-Hour maps like Cove_P stay false).
        assert_eq!(cycle.initial_time_for_map("SouthernShelf_P"), 0.0);
        assert_eq!(cycle.initial_time_for_map("SouthernShelf_P"), cycle.daytime_anchor_time());
        assert!((cycle.initial_time_for_map("Glacial_P") - 200.0 * GLACIAL_INITIAL_CYCLE_FRACTION).abs() < 1.0e-4);
        assert_eq!(initial_cycle_fraction_for_map("Glacial_P"), GLACIAL_INITIAL_CYCLE_FRACTION);
        assert!(should_apply_initial_on_load("Glacial_P"));
        assert_eq!(cycle.initial_time_for_map("Sanctuary_P"), 0.0);
        assert_eq!(initial_cycle_fraction_for_map("Sanctuary_P"), SANCTUARY_INITIAL_CYCLE_FRACTION);
        assert!(should_apply_initial_on_load("Sanctuary_P"));
        assert!(!should_apply_initial_on_load("Cove_P"));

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
        assert!(
            lights.day_night_applied,
            "Sanctuary_P must apply Sanctuary_Light Matinee initial daytime anchor on load"
        );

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

    fn vec3_len(v: [f32; 3]) -> f64 {
        let x = f64::from(v[0]);
        let y = f64::from(v[1]);
        let z = f64::from(v[2]);
        ow_core::num::sqrt_f64(x * x + y * y + z * z)
    }

    fn max_abs_diff3(a: [f32; 3], b: [f32; 3]) -> f32 {
        (a[0] - b[0])
            .abs()
            .max((a[1] - b[1]).abs())
            .max((a[2] - b[2]).abs())
    }

    #[test]
    fn pandora_c1_wrap_around_continuity_across_midnight_and_periodic_curves() {
        let presets = [
            PandoraSkyPreset::ArcticGlacial,
            PandoraSkyPreset::PandoranHighlands,
            PandoraSkyPreset::Default,
        ];
        let elapsed = 123.45_f64;

        for preset in presets {
            // C0 continuity across 23.99h -> 0.00h -> 0.01h (zero jump in color, direction, or celestial state).
            let a_before = evaluate_pandora_lighting(preset, 23.99);
            let a_zero = evaluate_pandora_lighting(preset, 0.00);
            let a_after = evaluate_pandora_lighting(preset, 0.01);
            let c_before = CelestialSkyState::from_atmosphere(&a_before, elapsed);
            let c_zero = CelestialSkyState::from_atmosphere(&a_zero, elapsed);
            let c_after = CelestialSkyState::from_atmosphere(&a_after, elapsed);

            assert!(
                max_abs_diff3(a_before.sun_dir, a_zero.sun_dir) < 0.01,
                "sun_dir jump before midnight for {preset:?}: {:?} vs {:?}",
                a_before.sun_dir,
                a_zero.sun_dir
            );
            assert!(
                max_abs_diff3(a_zero.sun_dir, a_after.sun_dir) < 0.01,
                "sun_dir jump after midnight for {preset:?}: {:?} vs {:?}",
                a_zero.sun_dir,
                a_after.sun_dir
            );
            assert!(max_abs_diff3(c_before.elpis_dir, c_zero.elpis_dir) < 0.01);
            assert!(max_abs_diff3(c_zero.elpis_dir, c_after.elpis_dir) < 0.01);
            assert!(max_abs_diff3(c_before.helios_dir, c_zero.helios_dir) < 0.005);
            assert!(max_abs_diff3(c_zero.helios_dir, c_after.helios_dir) < 0.005);

            for (label, v_pre, v_mid, v_post) in [
                ("sun_color", a_before.sun_color, a_zero.sun_color, a_after.sun_color),
                ("sky_upper", a_before.sky_upper_color, a_zero.sky_upper_color, a_after.sky_upper_color),
                ("sky_lower", a_before.sky_lower_color, a_zero.sky_lower_color, a_after.sky_lower_color),
                ("zenith", a_before.sky_zenith_tint, a_zero.sky_zenith_tint, a_after.sky_zenith_tint),
                ("horizon", a_before.sky_horizon_tint, a_zero.sky_horizon_tint, a_after.sky_horizon_tint),
                ("fog", a_before.fog_color_tint, a_zero.fog_color_tint, a_after.fog_color_tint),
                ("cloud_tint", c_before.cloud_tint_rgb, c_zero.cloud_tint_rgb, c_after.cloud_tint_rgb),
                ("elpis_rim", c_before.elpis_rim_tint, c_zero.elpis_rim_tint, c_after.elpis_rim_tint),
            ] {
                assert!(
                    max_abs_diff3(v_pre, v_mid) < 0.015 && max_abs_diff3(v_mid, v_post) < 0.015,
                    "{label} color jump across midnight for {preset:?}: pre={v_pre:?} mid={v_mid:?} post={v_post:?}"
                );
            }

            // C1 slope continuity across 23.999h -> 0.000h -> 0.001h (left & right derivatives match).
            let eps = 0.001_f32;
            let p_l = evaluate_pandora_lighting(preset, 24.0 - eps);
            let p_0 = evaluate_pandora_lighting(preset, 0.0);
            let p_r = evaluate_pandora_lighting(preset, eps);
            for ch in 0..3 {
                let d_left = (p_0.sky_upper_color[ch] - p_l.sky_upper_color[ch]) / eps;
                let d_right = (p_r.sky_upper_color[ch] - p_0.sky_upper_color[ch]) / eps;
                assert!(
                    (d_left - d_right).abs() < 0.05,
                    "C1 slope mismatch on sky_upper_color[{ch}] for {preset:?}: left={d_left:?} right={d_right:?}"
                );
                let sd_left = (p_0.sun_dir[ch] - p_l.sun_dir[ch]) / eps;
                let sd_right = (p_r.sun_dir[ch] - p_0.sun_dir[ch]) / eps;
                assert!(
                    (sd_left - sd_right).abs() < 0.05,
                    "C1 slope mismatch on sun_dir[{ch}] for {preset:?}: left={sd_left:?} right={sd_right:?}"
                );
            }

            // Effective directional light (sun -> Elpis moonlight fill) stays continuous across midnight.
            let (ed_pre, ec_pre, eb_pre) =
                c_before.effective_directional_light(a_before.sun_color, a_before.sun_brightness);
            let (ed_0, ec_0, eb_0) =
                c_zero.effective_directional_light(a_zero.sun_color, a_zero.sun_brightness);
            let (ed_post, ec_post, eb_post) =
                c_after.effective_directional_light(a_after.sun_color, a_after.sun_brightness);
            assert!(max_abs_diff3(ed_pre, ed_0) < 0.01 && max_abs_diff3(ed_0, ed_post) < 0.01);
            assert!(max_abs_diff3(ec_pre, ec_0) < 0.01 && max_abs_diff3(ec_0, ec_post) < 0.01);
            assert!((eb_pre - eb_0).abs() < 0.01 && (eb_0 - eb_post).abs() < 0.01);
        }

        // Periodic C1 FloatCurve / ColorCurve / DayNightCycle::sample_smooth_at wrap continuity.
        let cycle = DayNightCycle {
            duration: 100.0,
            sun_color: Some(ColorCurve {
                points: vec![
                    ColorKeyframe { time: 0.0, rgb: [1.0, 0.9, 0.8] },
                    ColorKeyframe { time: 40.0, rgb: [0.3, 0.4, 0.8] },
                    ColorKeyframe { time: 70.0, rgb: [0.1, 0.2, 0.5] },
                    ColorKeyframe { time: 100.0, rgb: [1.0, 0.9, 0.8] },
                ],
            }),
            sun_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 4.0 },
                    FloatKeyframe { time: 50.0, value: 1.0 },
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
        let s_pre = cycle.sample_smooth_at(99.99);
        let s_0 = cycle.sample_smooth_at(0.0);
        let s_post = cycle.sample_smooth_at(0.01);
        let b_pre = s_pre.sun_brightness.unwrap();
        let b_0 = s_0.sun_brightness.unwrap();
        let b_post = s_post.sun_brightness.unwrap();
        assert!((b_pre - b_0).abs() < 1e-3 && (b_0 - b_post).abs() < 1e-3, "pre={b_pre:?} mid={b_0:?} post={b_post:?}");
        assert!(max_abs_diff3(s_pre.sun_color.unwrap(), s_0.sun_color.unwrap()) < 1e-3);
        assert!(max_abs_diff3(s_0.sun_color.unwrap(), s_post.sun_color.unwrap()) < 1e-3);
        // Zero overshoot: monotonic PCHIP stays inside [1.0, 4.0] across every sample.
        for step in 0..100 {
            let b = cycle.sample_smooth_at(step as f32).sun_brightness.unwrap();
            assert!((1.0 - 1e-5..=4.0 + 1e-5).contains(&b), "overshoot at step {step}: {b:?}");
        }
    }

    #[test]
    fn celestial_vectors_stay_unit_length_finite_across_24_hours_and_bad_inputs() {
        let presets = [
            PandoraSkyPreset::ArcticGlacial,
            PandoraSkyPreset::PandoranHighlands,
            PandoraSkyPreset::Default,
        ];
        for preset in presets {
            for h_idx in 0..48 {
                let hour = h_idx as f32 * 0.5;
                let elapsed = f64::from(h_idx) * 37.25;
                let atmo = evaluate_pandora_lighting(preset, hour);
                let sky = CelestialSkyState::from_atmosphere(&atmo, elapsed);

                // Every vector is finite and strictly unit-length.
                for (name, v) in [
                    ("sun_dir", sky.sun_dir),
                    ("elpis_dir", sky.elpis_dir),
                    ("helios_dir", sky.helios_dir),
                ] {
                    assert!(
                        v.iter().all(|c| c.is_finite()),
                        "{name} non-finite at hour={hour:?} preset={preset:?}: {v:?}"
                    );
                    let len = vec3_len(v);
                    assert!(
                        (len - 1.0).abs() < 1e-5,
                        "{name} not unit length at hour={hour:?} preset={preset:?}: len={len:?} v={v:?}"
                    );
                }

                // Effective blended directional light is also strictly unit-length and finite.
                let (eff_dir, eff_col, eff_b) =
                    sky.effective_directional_light(atmo.sun_color, atmo.sun_brightness);
                assert!(eff_dir.iter().all(|c| c.is_finite()));
                assert!((vec3_len(eff_dir) - 1.0).abs() < 1e-5, "eff_dir={eff_dir:?}");
                assert!(eff_col.iter().all(|c| c.is_finite() && *c >= 0.0));
                assert!(eff_b.is_finite() && eff_b >= 0.0);

                // Helios hangs high in Pandoran sky with bounded pulsing eye and visibility.
                assert!(sky.helios_dir[2] > 0.5, "helios_dir={:?}", sky.helios_dir);
                assert!((0.25..=1.0).contains(&sky.helios_beacon_pulse));
                assert!((0.0..=1.0).contains(&sky.helios_visibility));
                assert!(sky.helios_beacon_color_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));

                // Elpis angular radius, phase, and rim tint remain finite and bounded.
                assert!(sky.elpis_angular_radius_rad > 0.10 && sky.elpis_angular_radius_rad < 0.25);
                assert!((0.0..=1.0).contains(&sky.elpis_phase_0_to_1));
                assert!(sky.elpis_rim_tint.iter().all(|c| c.is_finite() && *c >= 0.0));
                assert!((0.0..=1.0).contains(&sky.moonlight_weight));
                assert!(sky.moonlight_brightness.is_finite() && sky.moonlight_brightness >= 0.0);
                assert!((0.0..=1.0).contains(&sky.cloud_coverage));
                assert!(sky.cloud_tint_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
            }

            // Helios visibility is strictly stronger at night/twilight than bright midday.
            let sky_day = evaluate_celestial_sky(preset, 12.0, 10.0);
            let sky_twilight = evaluate_celestial_sky(preset, 21.25, 10.0);
            let sky_night = evaluate_celestial_sky(preset, 0.0, 10.0);
            assert!(
                sky_night.helios_visibility > sky_day.helios_visibility + 0.35,
                "preset={preset:?} day={:?} night={:?}",
                sky_day.helios_visibility,
                sky_night.helios_visibility
            );
            assert!(sky_twilight.helios_visibility > sky_day.helios_visibility + 0.25);

            // Sun is overhead at Midday with zero moonlight; Elpis is overhead at Midnight with strong moonlight.
            assert!(sky_day.sun_dir[2] > 0.65 && sky_day.moonlight_weight == 0.0);
            assert!(sky_night.sun_dir[2] < -0.65 && sky_night.elpis_dir[2] > 0.65);
            assert!(sky_night.moonlight_weight > 0.95 && sky_night.moonlight_brightness > 0.4);
        }

        // Non-finite inputs degrade cleanly with finite unit vectors and zero NaN/Inf.
        let bad = evaluate_celestial_sky(PandoraSkyPreset::Default, f32::NAN, f64::INFINITY);
        assert!(bad.sun_dir.iter().all(|c| c.is_finite()));
        assert!((vec3_len(bad.sun_dir) - 1.0).abs() < 1e-5);
        assert!((vec3_len(bad.elpis_dir) - 1.0).abs() < 1e-5);
        assert!((vec3_len(bad.helios_dir) - 1.0).abs() < 1e-5);
        assert!(bad.cloud_uv_offset_primary.iter().all(|c| c.is_finite()));
        assert!(bad.cloud_uv_offset_secondary.iter().all(|c| c.is_finite()));
    }

    #[test]
    fn night_ambient_floor_and_warm_sunset_vs_cool_arctic_preset_differentiation() {
        // Map-to-preset selection classifies Glacial/SouthernShelf as ArcticGlacial and Sanctuary as PandoranHighlands.
        assert_eq!(PandoraSkyPreset::for_map("Glacial_P"), PandoraSkyPreset::ArcticGlacial);
        assert_eq!(PandoraSkyPreset::for_map("SouthernShelf_P.upk"), PandoraSkyPreset::ArcticGlacial);
        assert_eq!(PandoraSkyPreset::for_map("Sanctuary_P"), PandoraSkyPreset::PandoranHighlands);
        assert_eq!(PandoraSkyPreset::sanctuary(), PandoraSkyPreset::PandoranHighlands);
        assert_eq!(PandoraSkyPreset::for_map("SynthBadlands_P"), PandoraSkyPreset::Default);

        // All 7 Pandoran periods are visited across the 24-hour clock.
        assert_eq!(PandoraTimePeriod::from_hour(0.0), PandoraTimePeriod::Midnight);
        assert_eq!(PandoraTimePeriod::from_hour(23.5), PandoraTimePeriod::Midnight);
        assert_eq!(PandoraTimePeriod::from_hour(4.5), PandoraTimePeriod::PreDawn);
        assert_eq!(PandoraTimePeriod::from_hour(6.5), PandoraTimePeriod::Sunrise);
        assert_eq!(PandoraTimePeriod::from_hour(12.0), PandoraTimePeriod::Midday);
        assert_eq!(PandoraTimePeriod::from_hour(17.0), PandoraTimePeriod::GoldenHour);
        assert_eq!(PandoraTimePeriod::from_hour(19.0), PandoraTimePeriod::Sunset);
        assert_eq!(PandoraTimePeriod::from_hour(21.25), PandoraTimePeriod::Twilight);

        // Minimum night ambient floor across ALL 3 presets and ALL 24 hours: shadows stay readable, never 0.0.
        for preset in [
            PandoraSkyPreset::ArcticGlacial,
            PandoraSkyPreset::PandoranHighlands,
            PandoraSkyPreset::Default,
        ] {
            for h_idx in 0..48 {
                let h = h_idx as f32 * 0.5;
                let s = evaluate_pandora_lighting(preset, h);
                assert!(
                    s.sky_upper_brightness >= MIN_NIGHT_SKY_UPPER_BRIGHTNESS,
                    "upper brightness dipped below floor at h={h:?} {preset:?}: {:?}",
                    s.sky_upper_brightness
                );
                assert!(
                    s.sky_lower_brightness >= MIN_NIGHT_SKY_LOWER_BRIGHTNESS,
                    "lower brightness dipped below floor at h={h:?} {preset:?}: {:?}",
                    s.sky_lower_brightness
                );
                for ch in 0..3 {
                    assert!(
                        s.sky_upper_color[ch] >= MIN_NIGHT_AMBIENT_COLOR_FLOOR,
                        "upper color[{ch}] below floor at h={h:?} {preset:?}: {:?}",
                        s.sky_upper_color
                    );
                    assert!(
                        s.sky_lower_color[ch] >= MIN_NIGHT_AMBIENT_COLOR_FLOOR,
                        "lower color[{ch}] below floor at h={h:?} {preset:?}: {:?}",
                        s.sky_lower_color
                    );
                }
            }
        }

        // Warm Sanctuary sunset vs crisp icy-blue Arctic sunset & twilight differentiation.
        let sanctuary_sunset = evaluate_pandora_lighting_for_map("Sanctuary_P", 19.0);
        let arctic_sunset = evaluate_pandora_lighting_for_map("Glacial_P", 19.0);
        let arctic_twilight = evaluate_pandora_lighting_for_map("Glacial_P", 21.25);

        // Sanctuary sunset is strongly warm amber/crimson (R >> B).
        assert!(
            sanctuary_sunset.sun_color[0] > sanctuary_sunset.sun_color[2] * 3.0,
            "sanctuary sunset sun_color={:?}",
            sanctuary_sunset.sun_color
        );
        assert!(
            sanctuary_sunset.sky_horizon_tint[0] > sanctuary_sunset.sky_horizon_tint[2] * 3.0,
            "sanctuary sunset horizon={:?}",
            sanctuary_sunset.sky_horizon_tint
        );
        assert!(
            sanctuary_sunset.fog_color_tint[0] > sanctuary_sunset.fog_color_tint[2] * 2.0,
            "sanctuary sunset fog={:?}",
            sanctuary_sunset.fog_color_tint
        );

        // Arctic Glacial sunset & twilight stay authentically cool icy-blue (B > R).
        assert!(
            arctic_sunset.sun_color[2] > arctic_sunset.sun_color[0],
            "arctic sunset sun_color={:?}",
            arctic_sunset.sun_color
        );
        assert!(
            arctic_sunset.sky_horizon_tint[2] > arctic_sunset.sky_horizon_tint[0],
            "arctic sunset horizon={:?}",
            arctic_sunset.sky_horizon_tint
        );
        assert!(
            arctic_twilight.sky_upper_color[2] > arctic_twilight.sky_upper_color[0] * 4.0,
            "arctic twilight sky_upper={:?}",
            arctic_twilight.sky_upper_color
        );
        assert!(
            arctic_twilight.fog_color_tint[2] > arctic_twilight.fog_color_tint[0] * 3.0,
            "arctic twilight fog={:?}",
            arctic_twilight.fog_color_tint
        );
    }

    #[test]
    fn cloud_uv_parallax_drift_and_wrap_stability_over_huge_elapsed_times() {
        let huge_t = 100_000.0_f64;
        let dt = 0.016_f64; // one 60 Hz frame after >27 hours elapsed

        for preset in [
            PandoraSkyPreset::ArcticGlacial,
            PandoraSkyPreset::PandoranHighlands,
            PandoraSkyPreset::Default,
        ] {
            for t in [0.0, 1.0, 4_321.5, huge_t, huge_t + dt, 1_000_000.0, -50_000.0] {
                let s = evaluate_celestial_sky(preset, 14.0, t);
                for uv in [s.cloud_uv_offset_primary, s.cloud_uv_offset_secondary] {
                    assert!(
                        uv[0].is_finite() && uv[1].is_finite()
                            && (0.0..1.0).contains(&uv[0])
                            && (0.0..1.0).contains(&uv[1]),
                        "cloud UV out of [0,1) for {preset:?} at t={t:?}: {uv:?}"
                    );
                }
            }

            // Primary and secondary parallax layers drift smoothly and distinctly even at 100_000.0 s.
            let s0 = evaluate_celestial_sky(preset, 14.0, huge_t);
            let s1 = evaluate_celestial_sky(preset, 14.0, huge_t + dt);
            assert_ne!(
                s0.cloud_uv_offset_primary, s0.cloud_uv_offset_secondary,
                "primary and secondary cloud layers must have distinct parallax offsets"
            );
            let wrap_delta = |a: f32, b: f32| -> f32 {
                let mut d = b - a;
                if d > 0.5 {
                    d -= 1.0;
                } else if d < -0.5 {
                    d += 1.0;
                }
                d.abs()
            };
            let dp0 = wrap_delta(s0.cloud_uv_offset_primary[0], s1.cloud_uv_offset_primary[0]);
            let ds0 = wrap_delta(s0.cloud_uv_offset_secondary[0], s1.cloud_uv_offset_secondary[0]);
            assert!(
                dp0 > 1e-5 && dp0 < 1e-3 && ds0 > 1e-5 && ds0 < 1e-3,
                "cloud UV drift glitched at huge elapsed time for {preset:?}: dp0={dp0:?} ds0={ds0:?}"
            );
            assert!(
                dp0 > ds0,
                "primary layer should drift faster than secondary parallax layer: dp0={dp0:?} ds0={ds0:?}"
            );

            // Helios beacon continues pulsing cleanly without precision freeze at 100_000.0 s.
            let h_a = evaluate_celestial_sky(preset, 22.0, huge_t);
            let h_b = evaluate_celestial_sky(preset, 22.0, huge_t + 0.9);
            assert!(
                (h_a.helios_beacon_pulse - h_b.helios_beacon_pulse).abs() > 0.05,
                "Helios beacon froze at huge elapsed time: {:?} vs {:?}",
                h_a.helios_beacon_pulse,
                h_b.helios_beacon_pulse
            );
        }
    }

    #[test]
    fn p5_09_sky_time_of_day_period_100_maps_to_256_strip_axis_and_wraps_seamlessly() {
        // Cooked SkyColor.Time_of_Day runs on period 100.0:
        //   75.0 & 175.0 -> daytime blue sky (192.0 / 256.0 = u 0.75)
        //   90.0         -> sunset           (230.4 / 256.0 = u 0.90)
        //   125.0        -> deep twilight    ( 64.0 / 256.0 = u 0.25)
        //   145.0        -> golden sunrise   (115.2 / 256.0 = u 0.45)
        //   180.0        -> bright morning   (204.8 / 256.0 = u 0.80)
        assert!((sky_time_of_day_to_strip_axis(75.0) - 192.0).abs() < 1e-4);
        assert!((sky_time_of_day_to_strip_axis(175.0) - 192.0).abs() < 1e-4);
        assert!((sky_time_of_day_to_strip_axis(90.0) - 230.4).abs() < 1e-4);
        assert!((sky_time_of_day_to_strip_axis(125.0) - 64.0).abs() < 1e-4);
        assert!((sky_time_of_day_to_strip_axis(145.0) - 115.2).abs() < 1e-4);
        assert!((sky_time_of_day_to_strip_axis(180.0) - 204.8).abs() < 1e-4);
        assert_eq!(sky_time_of_day_to_strip_axis(0.0), 0.0);
        assert_eq!(sky_time_of_day_to_strip_axis(100.0), 0.0);
        assert_eq!(sky_time_of_day_to_strip_axis(f32::NAN), 0.0);
        assert_eq!(sky_time_of_day_to_strip_axis(f32::INFINITY), 0.0);
        // Negative values wrap cleanly modulo 100.0 (-25 == 75 -> 192.0).
        assert!((sky_time_of_day_to_strip_axis(-25.0) - 192.0).abs() < 1e-4);

        // Both sample_at and sample_smooth_at preserve daytime u=0.75 (192.0) at t=0 and t=199.99
        // without averaging endpoints 75 and 175 into 125 (midnight)!
        let cycle = DayNightCycle {
            duration: 200.0,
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
            sky_time_of_day: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 75.0 },
                    FloatKeyframe { time: 40.0, value: 125.0 },
                    FloatKeyframe { time: 100.0, value: 145.0 },
                    FloatKeyframe { time: 200.0, value: 175.0 },
                ],
            }),
        };
        let s0 = cycle.sample_at(0.0).sky_time_of_day.unwrap();
        let sm0 = cycle.sample_smooth_at(0.0).sky_time_of_day.unwrap();
        let s_end = cycle.sample_smooth_at(199.99).sky_time_of_day.unwrap();
        let s_twi = cycle.sample_at(40.0).sky_time_of_day.unwrap();
        assert!((s0 - 192.0).abs() < 1e-4, "s0={s0}");
        assert!((sm0 - 192.0).abs() < 1e-4, "sm0={sm0}");
        assert!((s_end - 192.0).abs() < 0.05, "s_end={s_end}");
        assert!((s_twi - 64.0).abs() < 1e-4, "s_twi={s_twi}");
    }

    #[test]
    fn p5_09_zero_tangent_curve_autoclamped_hermite_and_auroura_group_decode() {
        // Synthetic package with:
        //  1) CIM_CurveAutoClamped Brightness track with zero Leave/Arrive tangents (proving cubic
        //     smoothstep `3s^2 - 2s^3` is baked rather than linear fallback),
        //  2) "Auroura" misspelled group (as cooked in Glacial_Light & SouthernShelf_Light) holding
        //     `p_EnableAurara`,
        //  3) Fog Height track proving `apply_daynight_sample` preserves placed actor `Height`.
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_data = b.add_import("Core", "Class", pkg_engine, "InterpData");
        let cls_group = b.add_import("Core", "Class", pkg_engine, "InterpGroup");
        let cls_float = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatProp");
        let cls_fmat = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatMaterialParam");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        let mut pts_raw = Vec::new();
        for &(t, val) in &[(0.0f32, 2.0f32), (10.0, 6.0)] {
            pts_raw.extend(b.float_tag("InVal", t));
            pts_raw.extend(b.float_tag("OutVal", val));
            pts_raw.extend(b.float_tag("ArriveTangent", 0.0));
            pts_raw.extend(b.float_tag("LeaveTangent", 0.0));
            pts_raw.extend(b.enum_tag("InterpMode", "EInterpCurveMode", "CIM_CurveAutoClamped"));
            pts_raw.extend(b.none());
        }
        let mut curve_body = Vec::new();
        curve_body.extend(b.array_tag("Points", 2, &pts_raw));
        curve_body.extend(b.none());
        let mut trk_b = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        trk_b.extend(b.name_tag("PropertyName", "Brightness"));
        trk_b.extend(b.struct_tag("FloatTrack", "InterpCurveFloat", &curve_body));
        trk_b.extend(b.none());
        let exp_b = b.add_export(cls_float, "Trk_AutoClamped", trk_b);

        let mut g_dir_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        g_dir_p.extend(b.name_tag("GroupName", "DirectionalLight"));
        g_dir_p.extend(b.array_tag("InterpTracks", 1, &build_obj_array_bytes(&[exp_b])));
        g_dir_p.extend(b.none());
        let g_dir = b.add_export(cls_group, "Grp_Dir", g_dir_p);

        let aur_payload = build_float_track_payload(
            &mut b,
            "ParamName",
            "p_EnableAurara",
            &[(0.0, 0.0), (10.0, 1.0)],
        );
        let exp_aur = b.add_export(cls_fmat, "Trk_Auroura", aur_payload);
        let mut g_aur_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        g_aur_p.extend(b.name_tag("GroupName", "Auroura"));
        g_aur_p.extend(b.array_tag("InterpTracks", 1, &build_obj_array_bytes(&[exp_aur])));
        g_aur_p.extend(b.none());
        let g_aur = b.add_export(cls_group, "Grp_Auroura", g_aur_p);

        let mut data_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        data_p.extend(b.float_tag("InterpLength", 10.0));
        data_p.extend(b.array_tag("InterpGroups", 2, &build_obj_array_bytes(&[g_dir, g_aur])));
        data_p.extend(b.none());
        let d_exp = b.add_export(cls_data, "InterpData_Auto", data_p);
        b.set_outer(d_exp, pers);

        let pkg_bytes = container(&b.build(), 0x20000);
        let dir = std::env::temp_dir().join(format!("ow_p5_09_dn_auto_{}", std::process::id()));
        let files: Vec<(&str, &[u8])> = vec![("SynthAuto_Light.upk", &pkg_bytes)];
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
            .load(&PackageName::parse("SynthAuto_Light").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthAuto_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthAuto_Light".into(),
            package: pkg_id,
        });

        let (cycle, ext) = DayNightCycle::extract_with_extended(&mut defs, &mut space, &scene)
            .expect("should decode AutoClamped cycle + Auroura track");
        let _ = std::fs::remove_dir_all(&dir);

        // At t = 2.5 (s = 0.25): smoothstep = 2 + 4 * (3*0.0625 - 2*0.015625) = 2.625 (linear would be 3.0!).
        let s25 = cycle.sample_at(2.5).sun_brightness.unwrap();
        assert!((s25 - 2.625).abs() < 2e-3, "expected smoothstep 2.625, got {s25}");
        // At t = 7.5 (s = 0.75): smoothstep = 2 + 4 * 0.84375 = 5.375 (linear would be 5.0!).
        let s75 = cycle.sample_at(7.5).sun_brightness.unwrap();
        assert!((s75 - 5.375).abs() < 2e-3, "expected smoothstep 5.375, got {s75}");

        // Misspelled "Auroura" group decoded into extended.enable_aurora cleanly.
        assert!(ext.enable_aurora.is_some());
        let ext_mid = cycle.sample_extended_at(&ext, 5.0);
        assert!((ext_mid.enable_aurora.unwrap() - 0.5).abs() < 1e-4);
    }

    #[test]
    fn w6_8_glacial_aurora_and_starfield_vs_southern_shelf_sunlit_cloud_sky_evaluation() {
        // 1. Glacial_P arctic twilight (21.25h) & midnight (0.0h) exhibit vivid green/cyan/violet
        //    aurora borealis ribbons + crisp pinpoint stars, whereas SouthernShelf_P daytime
        //    (12.0h) exhibits lifted sunlit clouds, luminous horizon glow, and zero aurora/stars.
        let glacial_twilight = CelestialSkyState::evaluate_for_map("Glacial_P", 21.25, 18.0);
        let glacial_night = CelestialSkyState::evaluate_for_map("Glacial_P", 0.0, 18.0);
        let southern_day = CelestialSkyState::evaluate_for_map("SouthernShelf_P", 12.0, 18.0);

        assert!(
            glacial_twilight.aurora_intensity >= 0.80 && glacial_night.aurora_intensity >= 0.80,
            "Glacial twilight/night must drive strong aurora ribbons: twi={:?} night={:?}",
            glacial_twilight.aurora_intensity,
            glacial_night.aurora_intensity
        );
        assert!(
            glacial_twilight.star_visibility >= 0.70 && glacial_night.star_visibility >= 0.90,
            "Glacial twilight/night must expose pinpoint starfield: twi={:?} night={:?}",
            glacial_twilight.star_visibility,
            glacial_night.star_visibility
        );
        assert_eq!(glacial_twilight.aurora_primary_rgb, AURORA_GLACIAL_PRIMARY_RGB);
        assert_eq!(glacial_twilight.aurora_secondary_rgb, AURORA_GLACIAL_SECONDARY_RGB);
        assert!(
            glacial_twilight.aurora_primary_rgb[1] > glacial_twilight.aurora_primary_rgb[0] * 3.0,
            "primary Glacial aurora must carry translucent emerald-cyan tint: {:?}",
            glacial_twilight.aurora_primary_rgb
        );
        assert!(
            glacial_twilight.aurora_secondary_rgb[2] > glacial_twilight.aurora_secondary_rgb[1] * 2.0,
            "secondary Glacial aurora must carry violet-cyan accent: {:?}",
            glacial_twilight.aurora_secondary_rgb
        );

        // SouthernShelf_P sunlit midday sky: brighter sunlit clouds & horizon glow, zero aurora/stars.
        assert_eq!(southern_day.aurora_intensity, 0.0);
        assert_eq!(southern_day.star_visibility, 0.0);
        assert!(
            southern_day.cloud_brightness >= 1.35 && southern_day.sunlit_horizon_glow >= 0.80,
            "SouthernShelf daytime must lift sunlit cloud & horizon glow: bright={:?} glow={:?}",
            southern_day.cloud_brightness,
            southern_day.sunlit_horizon_glow
        );
        assert!(
            southern_day.cloud_tint_rgb[0] >= 0.95
                && southern_day.cloud_tint_rgb[1] >= 0.95
                && southern_day.sky_horizon_tint[0] >= 0.80,
            "SouthernShelf daytime horizon and clouds must stay luminous: cloud={:?} horizon={:?}",
            southern_day.cloud_tint_rgb,
            southern_day.sky_horizon_tint
        );
        // Stronger sunlit cloud/horizon glow than temperate highlands fallback.
        let highlands_day = CelestialSkyState::evaluate_for_map("Sanctuary_P", 12.0, 18.0);
        assert!(southern_day.cloud_brightness > highlands_day.cloud_brightness);
        assert!(southern_day.sunlit_horizon_glow > highlands_day.sunlit_horizon_glow);

        // 2. Aurora ribbon & starfield spatial evaluators: active in upper twilight sky, exact 0
        //    below horizon and in daytime, safe on NaN/Inf.
        let mut peak_green = 0.0f32;
        let mut peak_violet = 0.0f32;
        for step in 0..16 {
            let az = (step as f32) * 0.39;
            let mid_arch = evaluate_glacial_aurora_ribbon(az, 0.46, &glacial_twilight);
            let upper_arch = evaluate_glacial_aurora_ribbon(az, 0.64, &glacial_twilight);
            peak_green = peak_green.max(mid_arch[1]);
            peak_violet = peak_violet.max(upper_arch[2]);
            assert!(mid_arch.iter().all(|c| c.is_finite() && *c >= 0.0));
        }
        assert!(peak_green > 0.45 && peak_violet > 0.35, "aurora arches must glow green={peak_green:?} violet={peak_violet:?}");
        assert_eq!(evaluate_glacial_aurora_ribbon(0.5, -0.1, &glacial_twilight), [0.0, 0.0, 0.0]);
        assert_eq!(evaluate_glacial_aurora_ribbon(0.5, 0.5, &southern_day), [0.0, 0.0, 0.0]);
        assert_eq!(evaluate_glacial_aurora_ribbon(f32::NAN, 0.5, &glacial_twilight), [0.0, 0.0, 0.0]);

        let star_zenith = evaluate_sky_star_density(1.1, &glacial_twilight);
        let star_horizon = evaluate_sky_star_density(0.02, &glacial_twilight);
        assert!(star_zenith > 0.50 && star_horizon == 0.0, "zenith={star_zenith:?} horizon={star_horizon:?}");
        assert_eq!(evaluate_sky_star_density(1.1, &southern_day), 0.0);
        assert_eq!(evaluate_sky_star_density(f32::INFINITY, &glacial_twilight), 0.0);

        // 3. Cooked `p_EnableAurara` + `SkyColor.Time_of_Day` wiring on a synthetic 200 s cycle:
        //    even at GLACIAL_INITIAL_CYCLE_FRACTION (t = 41.90 s), cooked `Time_of_Day = 125`
        //    (strip axis 64.0) + `p_EnableAurara = 1.0` activate aurora & starfield cleanly, while
        //    SouthernShelf daytime (`t = 0.0`, `Time_of_Day = 75`, `p_EnableAurara = 0.0`) disables
        //    aurora & stars and keeps bright sunlit clouds!
        let cycle = DayNightCycle {
            duration: 200.0,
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
            sky_time_of_day: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 75.0 },
                    FloatKeyframe { time: 41.9, value: 125.0 },
                    FloatKeyframe { time: 200.0, value: 175.0 },
                ],
            }),
        };
        let ext = DayNightExtendedCurves {
            enable_aurora: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 0.0 },
                    FloatKeyframe { time: 41.9, value: 1.0 },
                    FloatKeyframe { time: 200.0, value: 0.0 },
                ],
            }),
            cloud_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 0.9 },
                    FloatKeyframe { time: 41.9, value: 0.25 },
                    FloatKeyframe { time: 200.0, value: 0.9 },
                ],
            }),
            cloud_cap_opacity: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 1.0 },
                    FloatKeyframe { time: 41.9, value: 0.4 },
                    FloatKeyframe { time: 200.0, value: 1.0 },
                ],
            }),
            sun_spot_brightness: Some(FloatCurve {
                points: vec![
                    FloatKeyframe { time: 0.0, value: 45.0 },
                    FloatKeyframe { time: 41.9, value: 2.0 },
                    FloatKeyframe { time: 200.0, value: 45.0 },
                ],
            }),
            ..Default::default()
        };

        assert!((sky_strip_axis_twilight_factor(64.0) - 1.0).abs() < 1e-4);
        assert!(sky_strip_axis_twilight_factor(192.0) < 1e-4);
        assert_eq!(sky_strip_axis_twilight_factor(f32::NAN), 0.0);

        let (ext_glac, _, sky_glac) = cycle.sample_celestial_extended_at(
            &ext,
            PandoraSkyPreset::ArcticGlacial,
            cycle.initial_time_for_map("Glacial_P"),
            100_000.0,
        );
        assert!((ext_glac.enable_aurora.unwrap() - 1.0).abs() < 1e-4);
        assert!(
            sky_glac.aurora_intensity >= 0.85 && sky_glac.star_visibility >= 0.70,
            "Glacial opening twilight with cooked p_EnableAurara=1 must activate aurora & stars: {sky_glac:?}"
        );
        assert!((0.0..1.0).contains(&sky_glac.aurora_ribbon_phase));
        assert!((0.0..1.0).contains(&sky_glac.star_twinkle_phase));

        let (ext_ss, _, sky_ss) = cycle.sample_celestial_extended_at(
            &ext,
            PandoraSkyPreset::ArcticGlacial,
            cycle.initial_time_for_map("SouthernShelf_P"),
            100_000.0,
        );
        assert_eq!(ext_ss.enable_aurora, Some(0.0));
        assert_eq!(sky_ss.aurora_intensity, 0.0);
        assert_eq!(sky_ss.star_visibility, 0.0);
        assert!(
            sky_ss.cloud_brightness >= 1.40 && sky_ss.sunlit_horizon_glow >= 0.85,
            "SouthernShelf daytime must keep bright sunlit cloud & horizon glow: {sky_ss:?}"
        );

        // 4. C0/C1 continuity across midnight for new aurora/star/cloud fields.
        let before = evaluate_pandora_lighting(PandoraSkyPreset::ArcticGlacial, 23.99);
        let zero = evaluate_pandora_lighting(PandoraSkyPreset::ArcticGlacial, 0.0);
        let after = evaluate_pandora_lighting(PandoraSkyPreset::ArcticGlacial, 0.01);
        assert!((before.aurora_intensity - zero.aurora_intensity).abs() < 0.01);
        assert!((zero.aurora_intensity - after.aurora_intensity).abs() < 0.01);
        assert!((before.star_visibility - zero.star_visibility).abs() < 0.01);
        assert!((zero.star_visibility - after.star_visibility).abs() < 0.01);
        assert!((before.cloud_brightness - zero.cloud_brightness).abs() < 0.01);
        assert!((zero.cloud_brightness - after.cloud_brightness).abs() < 0.01);
    }

    #[test]
    fn w8_3_dominant_lightmap_tod_ratio_zero_fallback_and_extended_apply() {
        // Exact B^2 / DominantLightmassBrightness scaling for D_tod and S_tod.
        let (d, s) = compute_dominant_lightmap_tod(3.0, 1.5, [0.5, 0.8, 1.0], 0.4, [1.0, 0.6, 0.2], 0.5);
        // ratio = 9.0 / 1.5 = 6.0 -> d = [1.2, 1.92, 2.4], s = [3.0, 1.8, 0.6].
        assert!((d[0] - 1.2).abs() < 1e-5 && (d[1] - 1.92).abs() < 1e-5 && (d[2] - 2.4).abs() < 1e-5);
        assert!((s[0] - 3.0).abs() < 1e-5 && (s[1] - 1.8).abs() < 1e-5 && (s[2] - 0.6).abs() < 1e-5);

        // Safe non-zero fallback (denom = 1.0) when DominantLightmassBrightness == 0.0 or NaN.
        let (dz, sz) = compute_dominant_lightmap_tod(2.0, 0.0, [0.5, 0.5, 0.5], 0.25, [1.0, 1.0, 1.0], 0.25);
        assert!((dz[0] - 0.5).abs() < 1e-5 && (sz[0] - 1.0).abs() < 1e-5);
        let (dn, _) = compute_dominant_lightmap_tod(2.0, f32::NAN, [0.5, 0.5, 0.5], 0.25, [1.0; 3], 0.25);
        assert!((dn[0] - 0.5).abs() < 1e-5);

        // apply_daynight_extended_sample updates SceneLights.sun_tod and sky_matinee.
        let mut lights = SceneLights::default();
        lights.sun = Some(Sun {
            path: "Sun".into(),
            level: "Syn_Light".into(),
            rotation: Rotator::new(-8192, 0, 0),
            color: [1.0, 1.0, 1.0],
            brightness: 2.0,
            tags_at: 0,
            light_guid: None,
        });
        let ext = DayNightExtendedSample {
            base: DayNightSample { sun_brightness: Some(4.0), sky_time_of_day: Some(64.0), ..Default::default() },
            sun_tod_diffuse_color: Some([0.2, 0.4, 0.8]),
            sun_tod_diffuse_brightness: Some(0.5),
            sun_tod_specular_color: Some([0.9, 0.7, 0.5]),
            sun_tod_specular_brightness: Some(0.25),
            sky_brightness: Some(3.5),
            cloud_brightness: Some(0.75),
            cloud_cap_opacity: Some(0.6),
            sun_spot_brightness: Some(8.0),
            enable_aurora: Some(1.0),
            ..Default::default()
        };
        apply_daynight_extended_sample(&mut lights, &ext);
        assert_eq!(lights.sun_tod.tod_diffuse_color, [0.2, 0.4, 0.8]);
        assert_eq!(lights.sun_tod.tod_diffuse_brightness, 0.5);
        assert_eq!(lights.sun_tod.tod_specular_color, [0.9, 0.7, 0.5]);
        assert_eq!(lights.sun_tod.tod_specular_brightness, 0.25);
        let sm = lights.sky_matinee.expect("sky_matinee populated");
        assert_eq!(sm.sky_brightness, Some(3.5));
        assert_eq!(sm.cloud_brightness, Some(0.75));
        assert_eq!(sm.sun_spot_brightness, Some(8.0));
        assert_eq!(sm.enable_aurora, Some(1.0));
        let (d_out, s_out) = lights.dominant_lightmap_tod();
        // B = 4.0, B_lm = 1.0 -> ratio = 16.0 -> d = [1.6, 3.2, 6.4], s = [3.6, 2.8, 2.0].
        assert!((d_out[0] - 1.6).abs() < 1e-4 && (d_out[2] - 6.4).abs() < 1e-4);
        assert!((s_out[0] - 3.6).abs() < 1e-4 && (s_out[2] - 2.0).abs() < 1e-4);
    }
}
