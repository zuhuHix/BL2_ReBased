//! Wave 31B pure-CPU verification for 4-map 24-hour day/night continuity, celestial aurora curves,
//! ink edge guards, ambient VFX signatures, combat VFX, and lightmap sanitization across
//! `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`.
//!
//! AI-assisted (Antigravity / swarm worker w31-day-sky-aud).
//! Zero headless `wgpu::Instance`/`request_device`, zero external game payloads.

use ow_host::ambient_vfx::{
    AmbientBiomePalette, AmbientVfxState, AmbientWeatherPreset, CameraViewFilter,
    CoastalEmberSmokeProfile, MAX_AMBIENT_QUADS, MAX_SCREEN_SNOW_SPLATS,
    SanctuarySignFlickerProfile, ScreenSnowSplat, ScreenSplatEdge, WindDriftSnowProfile,
};
use ow_host::daynight::{
    CelestialSkyState, ColorCurve, ColorKeyframe, DayNightCycle, DayNightExtendedSample,
    FloatCurve, FloatKeyframe, GLACIAL_INITIAL_CYCLE_FRACTION, ICE_INITIAL_CYCLE_FRACTION,
    PandoraLightingSample, PandoraSkyPreset, SANCTUARY_INITIAL_CYCLE_FRACTION,
    SKY_STRIP_TIME_AXIS, SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION, compute_dominant_lightmap_tod,
    evaluate_glacial_aurora_ribbon, evaluate_pandora_lighting, evaluate_pandora_lighting_for_map,
    evaluate_sky_star_density, initial_cycle_fraction_for_map, should_apply_initial_on_load,
    sky_strip_axis_twilight_factor, sky_time_of_day_to_strip_axis, sun_elevation_warmth,
};
use ow_host::ink::{
    InkDistanceProfile, InkLiveOverrides, apply_willow_ink_pre_fog_hdr_rgb, apply_willow_ink_rgb,
    eval_willow_foreground_ink_edge, eval_willow_ink_edge, eval_willow_ink_edge_reverse_z_4tap,
    eval_willow_ink_edge_reverse_z_tuned, eval_willow_ink_fog_attenuation,
    eval_willow_ink_pair_convexity, eval_willow_ink_rel_depth_reverse_z,
};
use ow_host::lightmap::{
    MAX_LIGHTMAP_SCALE, SdfShadowParameters, clamp_lightmap_uv, is_valid_lightmap_uv_rect,
    sanitize_lightmap_bias, sanitize_lightmap_scale, sanitize_lightmap_scale_clamped,
    sanitize_lightmap_uv_rect, transform_and_clamp_lightmap_uv,
};
use ow_host::vfx::{
    ImpactSurfaceKind, VfxElement, VfxState,
    build_ambient_vfx_vertices, build_combat_alpha_vfx_vertices, build_impact_decal_vertices,
    build_screen_splat_vertices, build_screen_splat_vertices_into, build_vfx_vertices,
};

fn assert_all_f32_finite_bytes(bytes: &[u8], label: &str) {
    assert_eq!(
        bytes.len() % 4,
        0,
        "{label}: vertex byte buffer length must be a multiple of 4"
    );
    for (idx, chunk) in bytes.chunks_exact(4).enumerate() {
        let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        assert!(v.is_finite(), "{label}: non-finite f32 at word {idx}: {v}");
    }
}

fn assert_unit_vec3(v: [f32; 3], label: &str) {
    assert!(
        v.iter().all(|c| c.is_finite()),
        "{label}: vector has non-finite component: {v:?}"
    );
    let len_sq = f64::from(v[0]) * f64::from(v[0])
        + f64::from(v[1]) * f64::from(v[1])
        + f64::from(v[2]) * f64::from(v[2]);
    let len = ow_core::num::sqrt_f64(len_sq);
    assert!(
        (len - 1.0).abs() < 1e-3,
        "{label}: expected unit length, got {len} from {v:?}"
    );
}

fn assert_lighting_finite_and_bounded(s: &PandoraLightingSample, ctx: &str) {
    assert!(s.hour.is_finite() && (0.0..24.0).contains(&s.hour), "{ctx}: hour={}", s.hour);
    assert!(
        s.normalized_day.is_finite() && (0.0..=1.0).contains(&s.normalized_day),
        "{ctx}: normalized_day={}",
        s.normalized_day
    );
    assert_unit_vec3(s.sun_dir, &format!("{ctx}.sun_dir"));
    assert!(s.sun_elevation_rad.is_finite(), "{ctx}: sun_elevation_rad");
    assert!(
        s.sun_above_horizon_weight.is_finite() && (0.0..=1.0).contains(&s.sun_above_horizon_weight),
        "{ctx}: sun_above_horizon_weight"
    );
    for (name, rgb) in [
        ("sun_color", s.sun_color),
        ("sky_upper_color", s.sky_upper_color),
        ("sky_lower_color", s.sky_lower_color),
        ("sky_zenith_tint", s.sky_zenith_tint),
        ("sky_horizon_tint", s.sky_horizon_tint),
        ("fog_color_tint", s.fog_color_tint),
        ("cloud_tint_rgb", s.cloud_tint_rgb),
    ] {
        assert!(
            rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
            "{ctx}.{name}: {rgb:?}"
        );
    }
    assert!(s.sun_brightness.is_finite() && s.sun_brightness >= 0.0, "{ctx}: sun_brightness");
    assert!(
        s.sky_upper_brightness.is_finite() && s.sky_upper_brightness > 0.0,
        "{ctx}: sky_upper_brightness"
    );
    assert!(
        s.sky_lower_brightness.is_finite() && s.sky_lower_brightness > 0.0,
        "{ctx}: sky_lower_brightness"
    );
    assert!(
        s.fog_density_scale.is_finite() && s.fog_density_scale > 0.0,
        "{ctx}: fog_density_scale"
    );
    assert!(
        s.cloud_coverage.is_finite() && (0.0..=1.0).contains(&s.cloud_coverage),
        "{ctx}: cloud_coverage"
    );
    assert!(
        s.cloud_brightness.is_finite() && s.cloud_brightness >= 0.25,
        "{ctx}: cloud_brightness"
    );
    assert!(
        s.sunlit_horizon_glow.is_finite() && (0.0..=1.0).contains(&s.sunlit_horizon_glow),
        "{ctx}: sunlit_horizon_glow"
    );
    assert!(
        s.aurora_intensity.is_finite() && (0.0..=1.0).contains(&s.aurora_intensity),
        "{ctx}: aurora_intensity"
    );
    assert!(
        s.star_visibility.is_finite() && (0.0..=1.0).contains(&s.star_visibility),
        "{ctx}: star_visibility"
    );
    assert!(
        s.night_factor.is_finite() && (0.0..=1.0).contains(&s.night_factor),
        "{ctx}: night_factor"
    );
}

fn assert_celestial_finite_and_bounded(c: &CelestialSkyState, ctx: &str) {
    assert_unit_vec3(c.sun_dir, &format!("{ctx}.sun_dir"));
    assert_unit_vec3(c.helios_dir, &format!("{ctx}.helios_dir"));
    assert_unit_vec3(c.elpis_dir, &format!("{ctx}.elpis_dir"));
    assert!(c.hour.is_finite() && (0.0..24.0).contains(&c.hour), "{ctx}: hour");
    for uv in [c.cloud_uv_offset_primary, c.cloud_uv_offset_secondary] {
        assert!(uv.iter().all(|v| v.is_finite() && (0.0..1.0).contains(v)), "{ctx}: cloud_uv={uv:?}");
    }
    assert!(
        c.aurora_intensity.is_finite() && (0.0..=1.0).contains(&c.aurora_intensity),
        "{ctx}: aurora_intensity"
    );
    assert!(
        c.aurora_ribbon_phase.is_finite() && (0.0..1.0).contains(&c.aurora_ribbon_phase),
        "{ctx}: aurora_ribbon_phase"
    );
    assert!(
        c.star_visibility.is_finite() && (0.0..=1.0).contains(&c.star_visibility),
        "{ctx}: star_visibility"
    );
    assert!(
        c.star_twinkle_phase.is_finite() && (0.0..1.0).contains(&c.star_twinkle_phase),
        "{ctx}: star_twinkle_phase"
    );
    assert!(
        c.helios_beacon_pulse.is_finite() && (0.25..=1.0).contains(&c.helios_beacon_pulse),
        "{ctx}: helios_beacon_pulse"
    );
    assert!(
        c.elpis_angular_radius_rad.is_finite() && c.elpis_angular_radius_rad > 0.0,
        "{ctx}: elpis_angular_radius_rad"
    );
    assert!(
        c.elpis_phase_0_to_1.is_finite() && (0.0..=1.0).contains(&c.elpis_phase_0_to_1),
        "{ctx}: elpis_phase_0_to_1"
    );
    assert!(
        c.moonlight_weight.is_finite() && (0.0..=1.0).contains(&c.moonlight_weight),
        "{ctx}: moonlight_weight"
    );
    assert!(
        c.moonlight_brightness.is_finite() && c.moonlight_brightness >= 0.0,
        "{ctx}: moonlight_brightness"
    );
    let (eff_dir, eff_col, eff_b) = c.effective_directional_light([1.0, 0.95, 0.88], 4.0);
    assert_unit_vec3(eff_dir, &format!("{ctx}.effective_dir"));
    assert!(
        eff_col.iter().all(|v| v.is_finite() && *v >= 0.0),
        "{ctx}.effective_color={eff_col:?}"
    );
    assert!(eff_b.is_finite() && eff_b >= 0.0, "{ctx}.effective_brightness={eff_b}");
}

fn synthetic_cycle(duration: f32) -> DayNightCycle {
    DayNightCycle {
        duration,
        sun_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe { time: 0.0, rgb: [1.0, 0.95, 0.86] },
                ColorKeyframe { time: 50.0, rgb: [0.95, 0.55, 0.25] },
                ColorKeyframe { time: 100.0, rgb: [0.10, 0.16, 0.36] },
                ColorKeyframe { time: 150.0, rgb: [0.88, 0.68, 0.42] },
            ],
        }),
        sun_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 5.0 },
                FloatKeyframe { time: 50.0, value: 1.8 },
                FloatKeyframe { time: 100.0, value: 0.15 },
                FloatKeyframe { time: 150.0, value: 2.2 },
            ],
        }),
        sky_upper_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe { time: 0.0, rgb: [0.34, 0.58, 0.92] },
                ColorKeyframe { time: 100.0, rgb: [0.08, 0.16, 0.42] },
            ],
        }),
        sky_upper_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 1.2 },
                FloatKeyframe { time: 100.0, value: 0.55 },
            ],
        }),
        sky_lower_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe { time: 0.0, rgb: [0.24, 0.34, 0.48] },
                ColorKeyframe { time: 100.0, rgb: [0.08, 0.14, 0.28] },
            ],
        }),
        sky_lower_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 0.36 },
                FloatKeyframe { time: 100.0, value: 0.22 },
            ],
        }),
        fog_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe { time: 0.0, rgb: [0.58, 0.74, 0.92] },
                ColorKeyframe { time: 100.0, rgb: [0.10, 0.20, 0.42] },
            ],
        }),
        fog_density: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 7e-6 },
                FloatKeyframe { time: 100.0, value: 1.2e-5 },
            ],
        }),
        fog_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 1.0 },
                FloatKeyframe { time: 100.0, value: 0.45 },
            ],
        }),
        fog_start: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 5000.0 },
                FloatKeyframe { time: 100.0, value: 2400.0 },
            ],
        }),
        fog_height: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 100.0 },
                FloatKeyframe { time: 100.0, value: 500.0 },
            ],
        }),
        sky_time_of_day: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 75.0 },
                FloatKeyframe { time: 50.0, value: 90.0 },
                FloatKeyframe { time: 100.0, value: 125.0 },
                FloatKeyframe { time: 150.0, value: 145.0 },
                FloatKeyframe { time: 200.0, value: 175.0 },
            ],
        }),
    }
}

#[test]
fn four_map_preset_routing_and_path_normalization_are_consistent() {
    assert_eq!(PandoraSkyPreset::for_map("Glacial_P"), PandoraSkyPreset::ArcticGlacial);
    assert_eq!(PandoraSkyPreset::for_map("SouthernShelf_P"), PandoraSkyPreset::ArcticGlacial);
    assert_eq!(PandoraSkyPreset::for_map("Ice_P"), PandoraSkyPreset::ArcticGlacial);
    assert_eq!(PandoraSkyPreset::for_map("Sanctuary_P"), PandoraSkyPreset::PandoranHighlands);

    assert_eq!(initial_cycle_fraction_for_map("Glacial_P"), GLACIAL_INITIAL_CYCLE_FRACTION);
    assert_eq!(
        initial_cycle_fraction_for_map("SouthernShelf_P"),
        SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION
    );
    assert_eq!(initial_cycle_fraction_for_map("Ice_P"), ICE_INITIAL_CYCLE_FRACTION);
    assert_eq!(initial_cycle_fraction_for_map("Sanctuary_P"), SANCTUARY_INITIAL_CYCLE_FRACTION);

    for map in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
        assert!(should_apply_initial_on_load(map), "{map} must apply initial day/night on load");
    }
    assert!(!should_apply_initial_on_load("SyntheticOther_P"));

    // Verify ambient_vfx path prefix stripping and case-insensitive `.UPK` handling.
    for glacial in ["Glacial_P", "maps/Glacial_P", r"maps\GLACIAL_P.UPK", "  Glacial_P.upk  "] {
        assert_eq!(AmbientWeatherPreset::for_map(glacial), AmbientWeatherPreset::ArcticBlizzard);
        assert_eq!(AmbientBiomePalette::for_map(glacial), AmbientBiomePalette::glacial_blizzard());
        let drift = WindDriftSnowProfile::for_map(glacial).expect("glacial wind drift");
        assert!((drift.base_speed_uu_per_sec - 250.0).abs() < 1e-4);
    }
    for shelf in ["SouthernShelf_P", "maps/SouthernShelf_P", "maps\\SOUTHERNSHELF_P.UPK"] {
        assert_eq!(AmbientWeatherPreset::for_map(shelf), AmbientWeatherPreset::ArcticBlizzard);
        let drift = WindDriftSnowProfile::for_map(shelf).expect("southern shelf wind drift");
        assert!((drift.base_speed_uu_per_sec - 195.0).abs() < 1e-4);
    }
    for ice in ["Ice_P", "maps/Ice_P", r"dir\ICE_P.UPK"] {
        assert_eq!(AmbientWeatherPreset::for_map(ice), AmbientWeatherPreset::ArcticBlizzard);
        assert_eq!(AmbientBiomePalette::for_map(ice), AmbientBiomePalette::alpine_snowfall());
        let drift = WindDriftSnowProfile::for_map(ice).expect("ice_p wind drift");
        assert!((drift.base_speed_uu_per_sec - 210.0).abs() < 1e-4);
    }
    for sanct in ["Sanctuary_P", "maps/Sanctuary_P", r"dir\SANCTUARY_P.UPK"] {
        assert_eq!(AmbientWeatherPreset::for_map(sanct), AmbientWeatherPreset::SunlitDust);
        assert_eq!(AmbientBiomePalette::for_map(sanct), AmbientBiomePalette::sanctuary_sunlit());
        assert!(WindDriftSnowProfile::for_map(sanct).is_none());
    }
}

#[test]
fn all_presets_are_smooth_continuous_across_24h_and_midnight_wrap() {
    let presets = [
        PandoraSkyPreset::ArcticGlacial,
        PandoraSkyPreset::PandoranHighlands,
        PandoraSkyPreset::Default,
    ];
    let steps = 2400; // 0.01 h spacing
    for preset in presets {
        let mut prev: Option<PandoraLightingSample> = None;
        for i in 0..=steps {
            let h = (i as f32) * (24.0 / steps as f32);
            let s = evaluate_pandora_lighting(preset, h);
            assert_lighting_finite_and_bounded(&s, &format!("{preset:?}@{h}"));

            let c = CelestialSkyState::from_atmosphere(&s, f64::from(h) * 360.0);
            assert_celestial_finite_and_bounded(&c, &format!("{preset:?}@{h}"));

            if let Some(p) = prev {
                assert!(
                    (s.sun_brightness - p.sun_brightness).abs() < 0.05,
                    "{preset:?} sun_brightness jump at {h}h"
                );
                assert!(
                    (s.sky_upper_brightness - p.sky_upper_brightness).abs() < 0.03,
                    "{preset:?} sky_upper_brightness jump at {h}h"
                );
                assert!(
                    (s.aurora_intensity - p.aurora_intensity).abs() < 0.03,
                    "{preset:?} aurora_intensity jump at {h}h"
                );
                assert!(
                    (s.star_visibility - p.star_visibility).abs() < 0.03,
                    "{preset:?} star_visibility jump at {h}h"
                );
                assert!(
                    (s.cloud_brightness - p.cloud_brightness).abs() < 0.03,
                    "{preset:?} cloud_brightness jump at {h}h"
                );
            }
            prev = Some(s);
        }

        // Exact midnight wrap continuity (`23.9999` vs `0.0001` and `0.0` vs `24.0`).
        let s_before = evaluate_pandora_lighting(preset, 23.9999);
        let s_after = evaluate_pandora_lighting(preset, 0.0001);
        let s_zero = evaluate_pandora_lighting(preset, 0.0);
        let s_24 = evaluate_pandora_lighting(preset, 24.0);

        assert!((s_zero.sun_brightness - s_24.sun_brightness).abs() < 1e-6);
        assert!((s_zero.aurora_intensity - s_24.aurora_intensity).abs() < 1e-6);
        assert!((s_zero.star_visibility - s_24.star_visibility).abs() < 1e-6);
        assert!((s_before.sun_brightness - s_after.sun_brightness).abs() < 1e-3);
        assert!((s_before.aurora_intensity - s_after.aurora_intensity).abs() < 1e-3);
        assert!((s_before.sky_upper_brightness - s_after.sky_upper_brightness).abs() < 1e-3);
        assert!((s_before.sun_dir[2] - s_after.sun_dir[2]).abs() < 1e-3);
    }
}

#[test]
fn aurora_is_exact_zero_at_midday_and_fades_smoothly_across_dusk_and_dawn() {
    // Midday aurora must be exact 0.0 across all 4 First-Hour maps so daytime refs stay untouched.
    for map in ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"] {
        for step in 800..=1700 {
            let h = step as f32 * 0.01;
            let s = evaluate_pandora_lighting_for_map(map, h);
            assert_eq!(
                s.aurora_intensity, 0.0,
                "{map} must have exact 0.0 aurora_intensity at daytime hour {h}"
            );
            let sky = CelestialSkyState::from_atmosphere(&s, 12.34);
            assert_eq!(sky.aurora_intensity, 0.0);
            assert_eq!(
                evaluate_glacial_aurora_ribbon(0.7, 0.55, &sky),
                [0.0, 0.0, 0.0]
            );
        }
    }

    // Default preset keeps aurora exact 0.0 across the full 24h cycle.
    for h in 0..24 {
        assert_eq!(
            evaluate_pandora_lighting(PandoraSkyPreset::Default, h as f32).aurora_intensity,
            0.0
        );
    }

    // ArcticGlacial: smooth dusk fade-in (17.0 -> 21.25) and dawn fade-out (0.0 -> 6.5).
    let mut prev_dusk = 0.0f32;
    for step in 1700..=2125 {
        let h = step as f32 * 0.01;
        let a = evaluate_pandora_lighting(PandoraSkyPreset::ArcticGlacial, h).aurora_intensity;
        assert!(a + 1e-6 >= prev_dusk, "aurora dusk fade-in non-monotonic at {h}: {prev_dusk} -> {a}");
        prev_dusk = a;
    }
    assert!(prev_dusk > 0.80, "ArcticGlacial twilight aurora peak expected > 0.80, got {prev_dusk}");

    let mut prev_dawn = evaluate_pandora_lighting(PandoraSkyPreset::ArcticGlacial, 0.0).aurora_intensity;
    assert!(prev_dawn > 0.80);
    for step in 1..=650 {
        let h = step as f32 * 0.01;
        let a = evaluate_pandora_lighting(PandoraSkyPreset::ArcticGlacial, h).aurora_intensity;
        assert!(a <= prev_dawn + 1e-6, "aurora dawn fade-out non-monotonic at {h}: {prev_dawn} -> {a}");
        prev_dawn = a;
    }
    assert_eq!(prev_dawn, 0.0);

    // Cooked p_EnableAurara override: 0.0 suppresses, 1.0 lifts twilight aurora cleanly.
    let glacial_sky = CelestialSkyState::evaluate(PandoraSkyPreset::ArcticGlacial, 21.25, 42.0);
    let mut ext_off = DayNightExtendedSample::default();
    ext_off.enable_aurora = Some(0.0);
    assert_eq!(glacial_sky.with_cooked_extended(&ext_off).aurora_intensity, 0.0);

    let mut ext_on = DayNightExtendedSample::default();
    ext_on.enable_aurora = Some(1.0);
    ext_on.base.sky_time_of_day = Some(64.0);
    let lifted = glacial_sky.with_cooked_extended(&ext_on);
    assert!(lifted.aurora_intensity > 0.85 && lifted.aurora_intensity <= 1.0);

    // Corrupt CelestialSkyState fields into ribbon/star evaluators never produce NaN/Inf.
    let mut corrupt = lifted;
    corrupt.aurora_ribbon_phase = f32::NAN;
    corrupt.aurora_primary_rgb = [f32::INFINITY, f32::NAN, -5.0];
    corrupt.aurora_secondary_rgb = [f32::NEG_INFINITY, f32::INFINITY, f32::NAN];
    corrupt.cloud_coverage = f32::NAN;
    let rgb = evaluate_glacial_aurora_ribbon(0.8, 0.5, &corrupt);
    assert!(rgb.iter().all(|c| c.is_finite() && *c >= 0.0), "corrupt aurora rgb={rgb:?}");
    let stars = evaluate_sky_star_density(0.8, &corrupt);
    assert!(stars.is_finite() && (0.0..=1.0).contains(&stars), "corrupt stars={stars}");
    assert_eq!(evaluate_glacial_aurora_ribbon(f32::NAN, 0.5, &lifted), [0.0, 0.0, 0.0]);
    assert_eq!(evaluate_sky_star_density(f32::INFINITY, &lifted), 0.0);
}

#[test]
fn daynight_cycle_handles_zero_duration_extremes_and_seam_blending() {
    let weird_durations = [0.0, -25.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];
    let weird_times = [
        0.0,
        -0.0,
        -5.0,
        -1.0e9,
        1.0e9,
        f32::MAX,
        f32::MIN,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
    ];
    for dur in weird_durations {
        let cycle = synthetic_cycle(dur);
        let sdur = cycle.sanitized_duration();
        assert!(sdur.is_finite() && sdur > 0.0);

        for t in weird_times {
            let s1 = cycle.sample_at(t);
            let s2 = cycle.sample_smooth_at(t);
            let s3 = cycle.sample_seam_blended_at(t, f32::NAN);
            for s in [s1, s2, s3] {
                assert!(s.time_sec.is_finite() && s.time_sec >= 0.0 && s.time_sec < sdur);
                assert!(s.normalized_time.is_finite() && (0.0..=1.0).contains(&s.normalized_time));
                assert!(s.fog_height.is_none());
                if let Some(b) = s.sun_brightness {
                    assert!(b.is_finite());
                }
                if let Some(tod) = s.sky_time_of_day {
                    assert!(tod.is_finite() && (0.0..SKY_STRIP_TIME_AXIS).contains(&tod));
                }
            }
            let (_, atmo, sky) = cycle.sample_celestial_at(PandoraSkyPreset::ArcticGlacial, t, f64::from(t));
            assert_lighting_finite_and_bounded(&atmo, "weird_time");
            assert_celestial_finite_and_bounded(&sky, "weird_time");
        }
    }

    // Mismatched raw endpoints blend smoothly across `duration -> 0.0` seam.
    let mismatch = synthetic_cycle(200.0);
    let end_s = mismatch.sample_seam_blended_at(200.0 - 1e-3, 0.04);
    let start_s = mismatch.sample_seam_blended_at(1e-3, 0.04);
    assert!(
        (end_s.sun_brightness.unwrap() - start_s.sun_brightness.unwrap()).abs() < 1e-2,
        "seam blend discontinuity across 200->0"
    );

    // Strip-axis and warmth helpers remain finite for extreme/non-finite inputs.
    for x in weird_times {
        let axis = sky_time_of_day_to_strip_axis(x);
        assert!(axis.is_finite() && (0.0..SKY_STRIP_TIME_AXIS).contains(&axis));
        let tw = sky_strip_axis_twilight_factor(x);
        assert!(tw.is_finite() && (0.0..=1.0).contains(&tw));
        let w = sun_elevation_warmth(x);
        assert!(w.is_finite() && (0.0..=1.0).contains(&w));
    }

    // Dominant lightmap ToD helper rejects non-finite denominators/inputs cleanly.
    let (d, s) = compute_dominant_lightmap_tod(
        f32::NAN,
        0.0,
        [f32::INFINITY, -1.0, 0.5],
        f32::MAX,
        [0.2, f32::NAN, 0.4],
        f32::NEG_INFINITY,
    );
    assert!(d.iter().chain(s.iter()).all(|v| v.is_finite() && *v >= 0.0));
}

#[test]
fn four_map_ambient_vfx_signatures_and_lens_splats_are_finite_and_bounded() {
    let weird_t = [0.0, -5.0, 1.5, 42.7, 1.0e8, f32::NAN, f32::INFINITY, f32::NEG_INFINITY];

    // 1. Sanctuary neon signs (all 5).
    for profile in SanctuarySignFlickerProfile::all_sanctuary_signs() {
        for &t in &weird_t {
            let s = profile.evaluate(t);
            assert!(
                s.intensity_scale.is_finite()
                    && s.intensity_scale >= profile.min_intensity_floor - 1e-5
                    && s.intensity_scale <= 1.0 + profile.hum_amplitude + 1e-5
            );
            assert!(s.emissive_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
            assert!(s.hum_phase_01.is_finite() && (0.0..=1.0).contains(&s.hum_phase_01));
        }
    }

    // 2. Southern Shelf coastal plumes (Flynt's ship embers & Liar's Berg chimney smoke).
    for profile in [
        CoastalEmberSmokeProfile::flynts_burning_ship(),
        CoastalEmberSmokeProfile::liars_berg_chimney(),
    ] {
        for &t in &weird_t {
            for &shelter in &[0.0, 0.5, 1.0, -2.0, 2.0, f32::NAN, f32::INFINITY] {
                let s = profile.evaluate(t, shelter);
                assert!(s.active_count <= profile.max_particle_count);
                assert!(s.alpha.is_finite() && (0.0..=0.85).contains(&s.alpha));
                assert!(s.tint_rgb.iter().all(|c| c.is_finite() && *c >= 0.0));
                assert!(s.drift_xy_uu_per_sec.iter().all(|v| v.is_finite()));
                assert!(s.rise_speed_uu_per_sec.is_finite() && s.rise_speed_uu_per_sec > 0.0);
            }
        }
        let indoor = profile.evaluate(3.0, 1.0);
        assert_eq!(indoor.active_count, 0);
        assert_eq!(indoor.alpha, 0.0);
    }

    // 3. Ice_P / Glacial_P / SouthernShelf_P ground drift snow.
    for map in ["Ice_P", "Glacial_P", "SouthernShelf_P"] {
        let profile = WindDriftSnowProfile::for_map(map).expect("arctic drift profile");
        for &t in &weird_t {
            for &shelter in &[0.0, 0.5, 1.0, f32::NAN, f32::INFINITY] {
                let s = profile.evaluate(t, shelter);
                assert!(s.drift_speed_uu_per_sec.is_finite() && s.drift_speed_uu_per_sec >= 0.0);
                assert!(s.drift_velocity_xy_uu_per_sec.iter().all(|v| v.is_finite()));
                assert!(s.sheet_opacity.is_finite() && (0.0..=0.32).contains(&s.sheet_opacity));
            }
        }
        let indoor = profile.evaluate(2.0, 1.0);
        assert_eq!(indoor.drift_speed_uu_per_sec, 0.0);
        assert_eq!(indoor.sheet_opacity, 0.0);
    }

    // 4. Glacial_P blizzard + lens splats vertex packing (including NaN `melt` guard).
    let mut ambient = AmbientVfxState::empty()
        .with_biome_palette(AmbientBiomePalette::glacial_blizzard())
        .with_snowfall_intensity(1.0)
        .with_outdoor_density(1.0);
    ambient.set_screen_splat_viewport_aspect(16.0 / 9.0);
    for step_dt in [0.05, 0.05, 0.1, 0.25, f32::NAN, f32::INFINITY, -1.0, 999.0] {
        ambient.step(step_dt);
    }
    let view = CameraViewFilter::new([0.0, 0.0, 100.0], [1.0, 0.0, 0.0]);
    let (alpha_q, add_q) = ambient.collect_quads_for_view(&view);
    assert!(alpha_q.len() + add_q.len() <= MAX_AMBIENT_QUADS);
    let (ab, aq, db, dq) =
        build_ambient_vfx_vertices([0.0, 0.0, 100.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &ambient)
            .expect("ambient vertex build");
    assert!(aq + dq <= MAX_AMBIENT_QUADS);
    assert_all_f32_finite_bytes(&ab, "ambient alpha");
    assert_all_f32_finite_bytes(&db, "ambient additive");

    let (sb, sq) = build_screen_splat_vertices(&ambient, true);
    assert!(sq <= MAX_SCREEN_SNOW_SPLATS);
    assert_all_f32_finite_bytes(&sb, "screen splats");

    // Direct NaN `melt` guard test on ScreenSnowSplat vertex builder.
    let nan_splats = [ScreenSnowSplat {
        edge: ScreenSplatEdge::Top,
        ndc_pos: [0.5, 0.8],
        half_extent_ndc: [0.1, 0.1],
        viewport_aspect: 16.0 / 9.0,
        roll_rad: 0.3,
        subuv_tile: 7,
        melt: f32::NAN,
        alpha: 0.25,
    }];
    let mut nan_out = Vec::new();
    let nan_count = build_screen_splat_vertices_into(&nan_splats, true, &mut nan_out);
    assert_eq!(nan_count, 1);
    assert_all_f32_finite_bytes(&nan_out, "screen splat nan melt");
}

#[test]
fn combat_vfx_ink_and_lightmap_stay_finite_under_normal_and_extreme_inputs() {
    let mut vfx = VfxState::new();
    assert!(!vfx.spawn_surface_bullet_impact([f32::NAN, 0.0, 0.0], [0.0, 0.0, 1.0], ImpactSurfaceKind::Snow));
    assert!(!vfx.spawn_elemental_impact([0.0, f32::INFINITY, 0.0], [0.0, 0.0, 1.0], VfxElement::Fire));

    for surface in [
        ImpactSurfaceKind::Metal,
        ImpactSurfaceKind::Stone,
        ImpactSurfaceKind::Rock,
        ImpactSurfaceKind::Snow,
        ImpactSurfaceKind::Ice,
        ImpactSurfaceKind::Flesh,
        ImpactSurfaceKind::Armor,
        ImpactSurfaceKind::Shield,
        ImpactSurfaceKind::Wood,
    ] {
        vfx.spawn_surface_bullet_impact([100.0, 20.0, 10.0], [0.0, 0.0, 1.0], surface);
    }
    for elem in [
        VfxElement::Kinetic,
        VfxElement::Fire,
        VfxElement::Shock,
        VfxElement::Corrosive,
        VfxElement::Explosive,
        VfxElement::Slag,
    ] {
        vfx.spawn_elemental_impact([120.0, -10.0, 15.0], [0.0, 1.0, 0.0], elem);
        vfx.spawn_crit_spark([120.0, -10.0, 15.0], [0.0, 0.0, 1.0], elem);
    }
    vfx.spawn_muzzle_flash([10.0, 0.0, 10.0], 1.0);
    vfx.spawn_phaselock_cast_fx([200.0, 0.0, 50.0], 120.0);
    vfx.spawn_shield_break_burst([80.0, 0.0, 20.0], 180.0, Some(VfxElement::Shock));

    for dt in [0.016, 0.032, f32::NAN, f32::INFINITY, -0.5, 500.0] {
        vfx.step_clamped(dt);
    }
    let (vb, _) = build_vfx_vertices([0.0, 0.0, 50.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &vfx).expect("vfx");
    let (cb, _) =
        build_combat_alpha_vfx_vertices([0.0, 0.0, 50.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], &vfx)
            .expect("combat alpha");
    let (db, _) = build_impact_decal_vertices(&vfx);
    assert_all_f32_finite_bytes(&vb, "combat vfx");
    assert_all_f32_finite_bytes(&cb, "combat alpha vfx");
    assert_all_f32_finite_bytes(&db, "impact decals");

    // Ink adversarial guards (`d_c = f32::MAX`, `near_plane = 1e-30`, NaN/Inf).
    for (d_c, near_p, nbrs) in [
        (f32::MAX, 1.0, [1.0e-6; 8]),
        (f32::MAX, 1.0e-30, [0.0; 8]),
        (f32::NAN, 10.0, [0.01; 8]),
        (0.5, f32::INFINITY, [0.1; 8]),
        (0.5, 10.0, [f32::NAN; 8]),
    ] {
        let r = eval_willow_ink_rel_depth_reverse_z(d_c, nbrs[0], near_p);
        assert!(r.is_finite() && r >= 0.0, "rel_depth={r}");
        let conv = eval_willow_ink_pair_convexity(d_c, nbrs[0], nbrs[1], near_p);
        assert!(conv.is_finite() && (0.0..=1.0).contains(&conv), "conv={conv}");
        let e8 = eval_willow_ink_edge_reverse_z_tuned(
            d_c,
            nbrs,
            near_p,
            1.0,
            InkLiveOverrides::default(),
        );
        assert!(e8.is_finite() && (0.0..=1.0).contains(&e8), "e8={e8}");
        let e4 = eval_willow_ink_edge_reverse_z_4tap(d_c, [nbrs[0], nbrs[1], nbrs[2], nbrs[3]], near_p, 1.0);
        assert!(e4.is_finite() && (0.0..=1.0).contains(&e4), "e4={e4}");
    }
    let e_lin = eval_willow_ink_edge(500.0, [f32::NAN, 500.0, 2000.0, 500.0, 2000.0, 500.0, 500.0, 2000.0], 1.0);
    assert!(e_lin.is_finite() && (0.0..=1.0).contains(&e_lin));
    let e_fg = eval_willow_foreground_ink_edge(1.0e-38, [f32::NAN; 8], 1.0);
    assert!(e_fg.is_finite() && (0.0..=1.0).contains(&e_fg));
    let fog_a = eval_willow_ink_fog_attenuation(2000.0, f32::NAN, f32::INFINITY, 2.0, -1.0, 0.0, 0.5);
    assert!(fog_a.is_finite() && (0.0..=1.0).contains(&fog_a));
    let dist_p = InkDistanceProfile::new(f32::NAN, -10.0, f32::INFINITY).sanitized();
    assert!(dist_p.evaluate_ink_distance_weight(f32::NAN).is_finite());
    assert!(apply_willow_ink_rgb([f32::NAN, 1.0, f32::INFINITY], f32::NAN).iter().all(|c| c.is_finite()));
    assert!(apply_willow_ink_pre_fog_hdr_rgb([f32::NAN, 2.0, -1.0], 500.0, [500.0; 8], 1.0).iter().all(|c| c.is_finite()));

    // Lightmap sanitization guards.
    let bad_sdf = SdfShadowParameters {
        light_source_angle: f32::NAN,
        penumbra_size: 0.0,
        shadow_exponent: -2.0,
        p_x: f32::INFINITY,
        p_y: f32::NAN,
    };
    assert!(!bad_sdf.is_finite());
    let vis = bad_sdf.evaluate_sanitized(0.5);
    assert!(vis.is_finite() && (0.0..=1.0).contains(&vis));
    assert_eq!(sanitize_lightmap_scale([f32::NAN, f32::INFINITY, -3.0]), [0.0, 0.0, 0.0]);
    assert_eq!(
        sanitize_lightmap_scale_clamped([9999.0, 0.5, f32::NAN]),
        [MAX_LIGHTMAP_SCALE, 0.5, 0.0]
    );
    assert_eq!(sanitize_lightmap_bias([f32::NAN, f32::NEG_INFINITY, 0.25]), [0.0, 0.0, 0.25]);
    assert!(!is_valid_lightmap_uv_rect([0.0, 1.0], [0.0, 0.0]));
    assert!(sanitize_lightmap_uv_rect([f32::NAN, 1.0], [0.0, 0.0]).is_none());
    assert_eq!(clamp_lightmap_uv([f32::NAN, 2.5]), [0.0, 1.0]);
    assert_eq!(
        transform_and_clamp_lightmap_uv([0.5, 0.5], [f32::MAX, 1.0], [f32::MAX, -2.0]),
        [1.0, 0.0]
    );
    assert_eq!(
        transform_and_clamp_lightmap_uv([f32::NAN, 0.5], [1.0, 1.0], [0.0, 0.0]),
        [0.0, 0.0]
    );
}
