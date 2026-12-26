//! Wave 37 pure-CPU verification for First-Hour 5-map day/night cycle and lighting parity
//! hardening (`Menumap`, `Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini Helium).
//! Zero `wgpu`, zero raw trig outside `ow_core::num`, zero forbidden literals, synthetic fixtures
//! only for CI tests; the 5-map real-install audit is strictly `#[ignore = "requires local BL2 install"]`.

use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_host::daynight::{
    ColorCurve, ColorHermiteKeyframe, ColorKeyframe, DayNightCycle, DayNightExtendedCurves,
    DayNightExtendedSample, DayNightInterpMode, FloatCurve, FloatHermiteKeyframe, FloatKeyframe,
    PandoraSkyPreset, apply_daynight_extended_sample, apply_daynight_sample, audit_cycle,
    evaluate_pandora_lighting, sky_time_of_day_to_strip_axis,
};
use ow_host::lighting::{
    BoundedPostProcessVolume, DynamicLight, HeightFog, LightShaftSettings,
    PostProcessOverrideMask, PostProcessSettings, SceneLights, SkyLight, Sun, SunTodParams,
};
use ow_host::postprocess::BL2_TONEMAPPER_DEFAULT_SCALE;

fn assert_unit_vec3(v: [f32; 3], label: &str) {
    assert!(
        v.iter().all(|c| c.is_finite()),
        "{label}: non-finite component in {v:?}"
    );
    let len_sq = f64::from(v[0]) * f64::from(v[0])
        + f64::from(v[1]) * f64::from(v[1])
        + f64::from(v[2]) * f64::from(v[2]);
    let len = sqrt_f64(len_sq);
    assert!(
        len.is_finite() && (len - 1.0).abs() < 1e-3,
        "{label}: expected unit length, got {len} from {v:?}"
    );
}

fn synthetic_cycle_200s() -> (DayNightCycle, DayNightExtendedCurves) {
    let cycle = DayNightCycle {
        duration: 200.0,
        sun_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe { time: 0.0, rgb: [1.0, 0.94, 0.85] },
                ColorKeyframe { time: 50.0, rgb: [0.95, 0.55, 0.25] },
                ColorKeyframe { time: 100.0, rgb: [0.12, 0.20, 0.44] },
                ColorKeyframe { time: 150.0, rgb: [0.88, 0.70, 0.46] },
            ],
        }),
        sun_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 4.5 },
                FloatKeyframe { time: 50.0, value: 1.8 },
                FloatKeyframe { time: 100.0, value: 0.2 },
                FloatKeyframe { time: 150.0, value: 2.3 },
            ],
        }),
        sky_upper_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe { time: 0.0, rgb: [0.34, 0.58, 0.92] },
                ColorKeyframe { time: 100.0, rgb: [0.08, 0.16, 0.44] },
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
                FloatKeyframe { time: 0.0, value: 0.35 },
                FloatKeyframe { time: 100.0, value: 0.20 },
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
                FloatKeyframe { time: 0.0, value: 1.0e-5 },
                FloatKeyframe { time: 100.0, value: 2.5e-5 },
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
                FloatKeyframe { time: 100.0, value: 2500.0 },
            ],
        }),
        fog_height: None,
        sky_time_of_day: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 75.0 },
                FloatKeyframe { time: 100.0, value: 125.0 },
                FloatKeyframe { time: 200.0, value: 175.0 },
            ],
        }),
    };
    let mut ext = DayNightExtendedCurves::default();
    ext.enable_aurora = Some(FloatCurve {
        points: vec![
            FloatKeyframe { time: 0.0, value: 0.0 },
            FloatKeyframe { time: 50.0, value: 0.4 },
            FloatKeyframe { time: 100.0, value: 1.0 },
            FloatKeyframe { time: 150.0, value: 0.3 },
            FloatKeyframe { time: 200.0, value: 0.0 },
        ],
    });
    ext.exp_fog_inscattering_color = Some(ColorCurve {
        points: vec![
            ColorKeyframe { time: 0.0, rgb: [0.85, 0.90, 1.0] },
            ColorKeyframe { time: 100.0, rgb: [0.16, 0.28, 0.56] },
        ],
    });
    ext.exp_fog_max_opacity = Some(FloatCurve {
        points: vec![
            FloatKeyframe { time: 0.0, value: 0.45 },
            FloatKeyframe { time: 100.0, value: 0.85 },
        ],
    });
    ext.exp_fog_density = Some(FloatCurve {
        points: vec![
            FloatKeyframe { time: 0.0, value: 0.008 },
            FloatKeyframe { time: 100.0, value: 0.015 },
        ],
    });
    ext.exp_fog_start_distance = Some(FloatCurve {
        points: vec![
            FloatKeyframe { time: 0.0, value: 1200.0 },
            FloatKeyframe { time: 100.0, value: 600.0 },
        ],
    });
    ext.exp_fog_height_falloff = Some(FloatCurve {
        points: vec![
            FloatKeyframe { time: 0.0, value: 0.15 },
            FloatKeyframe { time: 100.0, value: 0.25 },
        ],
    });
    (cycle, ext)
}

#[test]
fn wrap_seam_continuity_and_aurora_day_suppression() {
    let (cycle, ext) = synthetic_cycle_200s();
    let audit = audit_cycle(&cycle, Some(&ext), PandoraSkyPreset::ArcticGlacial);
    assert!(audit.all_invariants_ok, "audit failed: {audit:?}");
    assert!(audit.edge_inputs_finite);
    assert_eq!(audit.duration_sec, 200.0);
    assert_eq!(audit.samples.len(), 6);

    // Smooth periodic sampling across the 200.0s -> 0.0s wrap seam stays tightly continuous.
    let s_before = cycle.sample_smooth_at(199.95);
    let s_after = cycle.sample_smooth_at(0.05);
    assert!((s_before.sun_brightness.unwrap_or(-1.0) - s_after.sun_brightness.unwrap_or(-2.0)).abs() < 0.05);
    assert!((s_before.sky_upper_brightness.unwrap_or(-1.0) - s_after.sky_upper_brightness.unwrap_or(-2.0)).abs() < 0.05);
    assert!((s_before.fog_start.unwrap_or(-1.0) - s_after.fog_start.unwrap_or(-2.0)).abs() < 10.0);
    let seam_sun_a = s_before.sun_color.unwrap_or([0.0; 3]);
    let seam_sun_b = s_after.sun_color.unwrap_or([9.0; 3]);
    for c in 0..3 {
        assert!((seam_sun_a[c] - seam_sun_b[c]).abs() < 0.05);
    }

    // Seam-blended evaluator also matches across the wrap boundary.
    let b_before = cycle.sample_seam_blended_at(199.95, 0.04);
    let b_after = cycle.sample_seam_blended_at(0.05, 0.04);
    assert!((b_before.sun_brightness.unwrap_or(-1.0) - b_after.sun_brightness.unwrap_or(-2.0)).abs() < 0.05);

    // Aurora cleanly zeroes during daytime and rises smoothly at night.
    let (_, _, cel_day) =
        cycle.sample_celestial_extended_at(&ext, PandoraSkyPreset::ArcticGlacial, 0.0, 0.0);
    let (_, _, cel_night) =
        cycle.sample_celestial_extended_at(&ext, PandoraSkyPreset::ArcticGlacial, 100.0, 100.0);
    assert_eq!(cel_day.aurora_intensity, 0.0);
    assert!(cel_night.aurora_intensity > 0.5);

    // Without an explicit enable_aurora curve, daytime strip axis (~192) still zeroes aurora.
    let (_, _, cel_no_track_day) = cycle.sample_celestial_extended_at(
        &DayNightExtendedCurves::default(),
        PandoraSkyPreset::ArcticGlacial,
        0.0,
        0.0,
    );
    assert_eq!(cel_no_track_day.aurora_intensity, 0.0);
    let tod_axis = sky_time_of_day_to_strip_axis(75.0);
    assert!((tod_axis - 192.0).abs() < 1e-3);
}

#[test]
fn degenerate_empty_single_key_and_non_monotonic_curves_stay_finite() {
    // Empty cycle with NaN duration.
    let empty_cycle = DayNightCycle {
        duration: f32::NAN,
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
    let empty_audit = audit_cycle(&empty_cycle, None, PandoraSkyPreset::Default);
    assert!(empty_audit.all_invariants_ok, "empty audit: {empty_audit:?}");
    assert!(empty_audit.duration_sec >= 1.0 && empty_audit.duration_sec.is_finite());

    // Single-key, negative-value, constant-time, non-monotonic, and NaN/Inf Hermite curves.
    let single_float = FloatCurve {
        points: vec![FloatKeyframe { time: 42.0, value: -5.0 }],
    };
    let non_mono_color = ColorCurve::from_hermite_keys(&[
        ColorHermiteKeyframe {
            time: 10.0,
            rgb: [0.8, 0.4, 0.2],
            arrive_tangent: [f32::NAN, 1e38, -1e38],
            leave_tangent: [f32::INFINITY, 2.0, -5.0],
            mode: DayNightInterpMode::Curve,
        },
        ColorHermiteKeyframe {
            time: 10.0,
            rgb: [-0.5, 0.9, 1.2],
            arrive_tangent: [0.0; 3],
            leave_tangent: [0.0; 3],
            mode: DayNightInterpMode::Constant,
        },
        ColorHermiteKeyframe {
            time: 2.0,
            rgb: [f32::NAN, 1.0, 0.5],
            arrive_tangent: [0.0; 3],
            leave_tangent: [0.0; 3],
            mode: DayNightInterpMode::Linear,
        },
        ColorHermiteKeyframe {
            time: 5.0,
            rgb: [0.3, 0.6, 0.9],
            arrive_tangent: [0.0; 3],
            leave_tangent: [0.0; 3],
            mode: DayNightInterpMode::Linear,
        },
    ]);
    let overshoot_brightness = FloatCurve::from_hermite_keys(&[
        FloatHermiteKeyframe {
            time: 0.0,
            value: 0.1,
            arrive_tangent: 0.0,
            leave_tangent: -20.0,
            mode: DayNightInterpMode::Curve,
        },
        FloatHermiteKeyframe {
            time: 10.0,
            value: 0.1,
            arrive_tangent: 20.0,
            leave_tangent: 0.0,
            mode: DayNightInterpMode::Curve,
        },
    ]);

    let deg_cycle = DayNightCycle {
        duration: -10.0,
        sun_color: Some(non_mono_color),
        sun_brightness: Some(overshoot_brightness),
        sky_upper_color: Some(ColorCurve {
            points: vec![ColorKeyframe { time: 0.0, rgb: [0.2, 0.3, 0.4] }],
        }),
        sky_upper_brightness: Some(single_float.clone()),
        sky_lower_color: None,
        sky_lower_brightness: Some(FloatCurve { points: vec![] }),
        fog_color: None,
        fog_density: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 5.0, value: f32::INFINITY },
                FloatKeyframe { time: 5.0, value: 1.0e-5 },
                FloatKeyframe { time: 1.0, value: -1.0e-4 },
            ],
        }),
        fog_brightness: Some(single_float),
        fog_start: Some(FloatCurve {
            points: vec![FloatKeyframe { time: 0.0, value: -500.0 }],
        }),
        fog_height: None,
        sky_time_of_day: Some(FloatCurve {
            points: vec![FloatKeyframe { time: 0.0, value: f32::NAN }],
        }),
    };

    let deg_audit = audit_cycle(&deg_cycle, None, PandoraSkyPreset::PandoranHighlands);
    assert!(deg_audit.all_invariants_ok, "degenerate audit: {deg_audit:?}");

    for t in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -9999.0, 0.0, 5.0, 1e12] {
        let s = deg_cycle.sample_at(t);
        assert!(s.sun_brightness.is_none_or(|v| v.is_finite() && v >= 0.0));
        assert!(s.sky_upper_brightness.is_none_or(|v| v.is_finite() && v >= 0.0));
        assert!(s.fog_density.is_none_or(|v| v.is_finite() && v >= 0.0));
        assert!(s.fog_brightness.is_none_or(|v| v.is_finite() && v >= 0.0));
        assert!(s.fog_start.is_none_or(|v| v.is_finite() && v >= 0.0));
        assert!(s.sun_color.is_none_or(|c| c.iter().all(|x| x.is_finite() && *x >= 0.0)));
    }
}

#[test]
fn lighting_fog_sun_skylight_and_tonemapper_1_1_fallback_invariants() {
    let mut lights = SceneLights::default();
    let mut sun = Sun::default();
    sun.path = "Synth.Sun_0".to_string();
    sun.level = "Synth_Light".to_string();
    sun.rotation = Rotator { pitch: -6000, yaw: 12000, roll: 0 };
    sun.color = [1.0, 0.92, 0.80];
    sun.brightness = 3.5;
    lights.sun = Some(sun);

    let mut sky = SkyLight::default();
    sky.path = "Synth.Sky_0".to_string();
    sky.level = "Synth_Light".to_string();
    sky.color = [0.35, 0.55, 0.90];
    sky.brightness = 1.1;
    sky.lower_color = [0.18, 0.22, 0.30];
    sky.lower_brightness = 0.3;
    lights.sky = Some(sky);

    lights.dynamic_lights.push(DynamicLight::point(
        "Synth.Point_0",
        [100.0, 200.0, 50.0],
        [1.0, 0.6, 0.2],
        2.0,
        512.0,
    ));

    let mut exp_fog = HeightFog::default();
    exp_fog.path = "Synth.ExpFog_0".to_string();
    exp_fog.level = "Synth_Light".to_string();
    exp_fog.height = 500.0;
    exp_fog.color = [0.5, 0.65, 0.85];
    exp_fog.brightness = 1.0;
    exp_fog.density = 0.01;
    exp_fog.start_distance = 800.0;
    exp_fog.extinction_distance = 50_000.0;
    exp_fog.is_exponential = true;
    exp_fog.height_falloff = Some(0.2);
    exp_fog.max_opacity = Some(0.75);
    lights.height_fogs.push(exp_fog);

    let mut shafts = LightShaftSettings::default();
    shafts.enabled = true;
    shafts.bloom_scale = f32::NAN;
    lights.light_shafts = Some(shafts);

    // Unset `tonemapper_scale = 0.0` in WorldInfo preserves cooked Startup.upk 1.1 fallback.
    let mut wi = PostProcessSettings::default();
    wi.source = "Synth:WorldInfo_0".to_string();
    wi.tonemapper_scale = 0.0;
    wi.bloom_scale = 0.8;
    wi.has_explicit_settings = true;
    lights.world_info_post_process = Some(wi);

    // Partial bounded volume blend (placed away from origin so `audit_summary` at [0,0,0] stays
    // outside) transitions cleanly from 1.1 fallback toward 1.5.
    let mut vol_settings = PostProcessSettings::default();
    vol_settings.source = "Synth:PPV_0".to_string();
    vol_settings.b_unbound = false;
    vol_settings.tonemapper_scale = 1.5;
    let mut mask = PostProcessOverrideMask::ue3_defaults();
    mask.tonemapper_scale = true;
    let bvol = BoundedPostProcessVolume::new(
        vol_settings,
        [1000.0, -100.0, -100.0],
        [1200.0, 100.0, 100.0],
        100.0,
    )
    .with_override_mask(mask);
    lights.bounded_post_process_volumes.push(bvol);

    let outside = lights.audit_summary();
    assert!(outside.all_invariants_ok, "outside summary: {outside:?}");
    assert!(outside.sun_unit_dir_ok && outside.sun_finite_nonneg_ok);
    assert!(outside.sky_finite_nonneg_ok);
    assert!(outside.fogs_finite_and_bounded);
    assert!(outside.pp_finite_and_bounded);
    assert!(
        (outside.effective_tonemapper_scale - BL2_TONEMAPPER_DEFAULT_SCALE).abs() < 1e-5,
        "outside tm={}",
        outside.effective_tonemapper_scale
    );
    assert!(!outside.light_shafts_active); // NaN bloom_scale scrubbed to 0.0

    let mid = lights.post_process_for_camera([1250.0, 0.0, 0.0]);
    let expected_mid = 0.5 * (BL2_TONEMAPPER_DEFAULT_SCALE + 1.5);
    assert!((mid.tonemapper_scale - expected_mid).abs() < 1e-4, "mid={}", mid.tonemapper_scale);

    // Apply extended DayNight sample with non-finite/out-of-range fields and verify guards hold.
    let (cycle, ext) = synthetic_cycle_200s();
    let mut sample: DayNightExtendedSample = cycle.sample_extended_at(&ext, 100.0);
    sample.exp_fog_max_opacity = Some(9.5);
    sample.exp_fog_height_falloff = Some(-3.0);
    sample.base.sun_color = Some([f32::NAN, 0.5, 0.5]);
    apply_daynight_sample(&mut lights, &sample.base);
    apply_daynight_extended_sample(&mut lights, &sample);

    let after = lights.audit_summary();
    assert!(after.all_invariants_ok, "after summary: {after:?}");
    assert_eq!(lights.height_fogs[0].max_opacity, Some(1.0));
    assert!(lights.sun.as_ref().is_some_and(|s| s.color.iter().all(|c| c.is_finite())));

    // SunTodParams SDF shadow guards against NaN/Inf/zero divisors.
    let bad_tod = SunTodParams {
        dominant_lightmass_brightness: 0.0,
        tod_diffuse_color: [f32::NAN, 1.0, 1.0],
        tod_diffuse_brightness: -2.0,
        tod_specular_color: [1.0, f32::INFINITY, 1.0],
        tod_specular_brightness: f32::NAN,
        light_source_angle: f32::NAN,
        shadow_exponent: -1.0,
    };
    let params = bad_tod.sdf_shadow_params();
    assert!(params.iter().all(|p| p.is_finite()));
    let (d_tod, s_tod) = bad_tod.dominant_lightmap_tod(f32::INFINITY);
    assert!(d_tod.iter().all(|v| v.is_finite() && *v >= 0.0));
    assert!(s_tod.iter().all(|v| v.is_finite() && *v >= 0.0));

    // Pandora 24h evaluation across all presets yields finite unit sun vectors.
    for preset in [
        PandoraSkyPreset::ArcticGlacial,
        PandoraSkyPreset::PandoranHighlands,
        PandoraSkyPreset::Default,
    ] {
        for h in [0.0_f32, 5.5, 12.0, 18.5, 23.95] {
            let p = evaluate_pandora_lighting(preset, h);
            assert_unit_vec3(p.sun_dir, "pandora.sun_dir");
            assert!(p.fog_density_scale.is_finite() && p.fog_density_scale > 0.0);
        }
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_5map_daynight_and_lighting_audit() -> Result<(), String> {
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::scene::{Scene, SceneAssets};
    use std::path::PathBuf;

    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install =
        ow_host::find_install(&root).map_err(|e| format!("BL2 install not found: {e}"))?;
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .map_err(|e| format!("DefStore::open: {e}"))?;
    let mut space = ow_object::heap::ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());

    let maps = ["Menumap", "Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    for map_name in maps {
        let pkg_name = PackageName::parse(map_name).map_err(|e| e.to_string())?;
        let scene = Scene::load(&mut defs, &mut space, &assets, &pkg_name)
            .map_err(|e| format!("{map_name}: Scene::load: {e}"))?;
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let l_sum = lights.audit_summary();
        assert!(l_sum.all_invariants_ok, "{map_name}: lighting audit failed: {l_sum:?}");

        let cycle_info = lights.day_night.as_ref().map(|cycle| {
            let preset = PandoraSkyPreset::for_map(map_name);
            let dn_sum = audit_cycle(cycle, lights.day_night_extended.as_ref(), preset);
            assert!(dn_sum.all_invariants_ok, "{map_name}: daynight audit failed: {dn_sum:?}");
            dn_sum
        });

        match cycle_info {
            Some(dn) => {
                println!(
                    "[w37-audit] {map_name}: dur={}s core={} ext={} aurora={} tod={} sun={} sky={} dyn={}/{} fog={}(act={},exp={}) tm={} bloom={} errs={} OK",
                    dn.duration_sec,
                    dn.core_tracks,
                    dn.extended_tracks,
                    dn.has_enable_aurora,
                    dn.has_sky_time_of_day,
                    l_sum.has_sun,
                    l_sum.has_sky,
                    l_sum.valid_dynamic_light_count,
                    l_sum.dynamic_light_count,
                    l_sum.height_fog_count,
                    l_sum.active_height_fog_count,
                    l_sum.exponential_fog_count,
                    l_sum.effective_tonemapper_scale,
                    l_sum.effective_bloom_scale,
                    l_sum.error_count,
                );
            }
            None => {
                println!(
                    "[w37-audit] {map_name}: cycle=NONE sun={} sky={} dyn={}/{} fog={}(act={},exp={}) tm={} bloom={} errs={} OK",
                    l_sum.has_sun,
                    l_sum.has_sky,
                    l_sum.valid_dynamic_light_count,
                    l_sum.dynamic_light_count,
                    l_sum.height_fog_count,
                    l_sum.active_height_fog_count,
                    l_sum.exponential_fog_count,
                    l_sum.effective_tonemapper_scale,
                    l_sum.effective_bloom_scale,
                    l_sum.error_count,
                );
            }
        }
    }
    Ok(())
}
