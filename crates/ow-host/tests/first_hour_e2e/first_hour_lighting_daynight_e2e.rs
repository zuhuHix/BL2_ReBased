//! Synthetic and real-install E2E suite for 4-map first-hour Day/Night cycle, sky atmosphere,
//! dynamic lights, and baked lightmap/shadowmap parity (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
//! `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon Medium). Lane `swarm-w4-lighting-sky`.
//!
//! Synthetic tests use invented values only (`AGENTS.md` Rules 1 & 9). Real-install audit tests
//! are `#[ignore = "requires local BL2 install"]` and read the player's local `CookedPCConsole`
//! without embedding any game payload. Unverified host lighting tunings remain `UNVERIFIED`.

use std::path::PathBuf;

use ow_core::fmt::fmt_f;
use ow_core::num::sqrt_f64;
use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::bsp_draw::{
    BspFogParams, BspLightingUniform, BspLightmapInput, BspShadowmapInput,
    pack_lighting_uniform, pack_lightmap_uniform, pack_material_uniform_full,
};
use ow_host::daynight::{
    CelestialSkyState, ColorCurve, ColorHermiteKeyframe, ColorKeyframe, DayNightCycle,
    DayNightExtendedCurves, DayNightInterpMode, DayNightSample, FloatCurve, FloatHermiteKeyframe,
    FloatKeyframe, MIN_NIGHT_AMBIENT_COLOR_FLOOR, MIN_NIGHT_SKY_LOWER_BRIGHTNESS,
    MIN_NIGHT_SKY_UPPER_BRIGHTNESS, PandoraSkyPreset, SKY_STRIP_TIME_AXIS,
    apply_daynight_extended_sample, apply_daynight_sample, compute_dominant_lightmap_tod,
    eval_color_hermite, eval_float_hermite, evaluate_pandora_lighting,
    sky_time_of_day_to_strip_axis, wrap_hour_24,
};
use ow_host::lighting::{
    DEFAULT_FALLOFF_EXPONENT, DynamicLight, DynamicLightKind, HeightFog, MAX_FALLOFF_EXPONENT,
    MAX_TRANSIENT_LIGHTS, MIN_FALLOFF_EXPONENT, PhaselockLightPhase, SceneLights,
    TransientLightPool, filter_lights_in_frustum_planes, merge_frame_dynamic_lights,
    phaselock_light_intensity_factor, select_dynamic_lights,
};
use ow_host::lightmap::{
    LightMap, MAX_PENUMBRA_SIZE, MIN_PENUMBRA_SIZE, SceneLighting, SdfShadowParameters,
    parse_lods, parse_shadow_map_1d_tail,
};
use ow_host::scene::{Scene, SceneAssets};
use ow_object::heap::ObjectSpace;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::PackageBuilder;

fn resolve_cooked_dir_from_candidate(root: PathBuf) -> Option<PathBuf> {
    if root.join("Glacial_P.upk").is_file() {
        return Some(root);
    }
    let nested = root.join("WillowGame").join("CookedPCConsole");
    if nested.join("Glacial_P.upk").is_file() {
        return Some(nested);
    }
    None
}

fn find_bl2_cooked_dir() -> Option<PathBuf> {
    for var in [
        "OW_COOKED_DIR",
        "BL2_COOKED",
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
    ] {
        if let Some(val) = std::env::var_os(var)
            && let Some(dir) = resolve_cooked_dir_from_candidate(PathBuf::from(val))
        {
            return Some(dir);
        }
    }

    let mut fallbacks: Vec<PathBuf> = vec![
        PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"C:\Program Files\Steam\steamapps\common\Borderlands 2"),
        PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"),
        PathBuf::from(r"F:\SteamLibrary\steamapps\common\Borderlands 2"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        let h = PathBuf::from(home);
        fallbacks.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        fallbacks.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    for root in fallbacks {
        if let Some(dir) = resolve_cooked_dir_from_candidate(root) {
            return Some(dir);
        }
    }
    None
}

fn assert_finite_nonneg_rgb(rgb: [f32; 3], label: &str) {
    assert!(
        rgb.iter().all(|c| c.is_finite() && *c >= 0.0),
        "{label}: expected finite non-negative RGB, got {rgb:?}"
    );
}

fn assert_finite_nonneg(v: f32, label: &str) {
    assert!(
        v.is_finite() && v >= 0.0,
        "{label}: expected finite non-negative f32, got {v}"
    );
}

// =================================================================================================
// 1. Synthetic Day/Night Cycle & Sky Atmosphere Tests
// =================================================================================================

#[test]
fn daynight_cycle_wrap_around_nan_inf_rejection_and_finite_outputs() {
    let cycle = DayNightCycle {
        duration: 200.0,
        sun_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe {
                    time: 0.0,
                    rgb: [1.0, 0.95, 0.85],
                },
                ColorKeyframe {
                    time: 50.0,
                    rgb: [1.0, 0.45, 0.15],
                },
                ColorKeyframe {
                    time: 100.0,
                    rgb: [0.08, 0.14, 0.30],
                },
                ColorKeyframe {
                    time: 150.0,
                    rgb: [0.95, 0.65, 0.40],
                },
                ColorKeyframe {
                    time: 200.0,
                    rgb: [1.0, 0.95, 0.85],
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
                    value: 0.15,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 3.0,
                },
            ],
        }),
        sky_upper_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe {
                    time: 0.0,
                    rgb: [0.45, 0.65, 0.95],
                },
                ColorKeyframe {
                    time: 100.0,
                    rgb: [0.06, 0.10, 0.22],
                },
                ColorKeyframe {
                    time: 200.0,
                    rgb: [0.45, 0.65, 0.95],
                },
            ],
        }),
        sky_upper_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 1.0,
                },
                FloatKeyframe {
                    time: 100.0,
                    value: 0.3,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 1.0,
                },
            ],
        }),
        sky_lower_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe {
                    time: 0.0,
                    rgb: [0.25, 0.28, 0.32],
                },
                ColorKeyframe {
                    time: 200.0,
                    rgb: [0.25, 0.28, 0.32],
                },
            ],
        }),
        sky_lower_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 0.5,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 0.5,
                },
            ],
        }),
        fog_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe {
                    time: 0.0,
                    rgb: [0.60, 0.72, 0.88],
                },
                ColorKeyframe {
                    time: 100.0,
                    rgb: [0.08, 0.12, 0.24],
                },
                ColorKeyframe {
                    time: 200.0,
                    rgb: [0.60, 0.72, 0.88],
                },
            ],
        }),
        fog_density: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 0.00012,
                },
                FloatKeyframe {
                    time: 100.0,
                    value: 0.00025,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 0.00012,
                },
            ],
        }),
        fog_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 1.0,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 1.0,
                },
            ],
        }),
        fog_start: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 1200.0,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 1200.0,
                },
            ],
        }),
        fog_height: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 500.0,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 500.0,
                },
            ],
        }),
        sky_time_of_day: Some(FloatCurve {
            points: vec![
                FloatKeyframe {
                    time: 0.0,
                    value: 75.0,
                },
                FloatKeyframe {
                    time: 100.0,
                    value: 125.0,
                },
                FloatKeyframe {
                    time: 200.0,
                    value: 175.0,
                },
            ],
        }),
    };

    // Exact wrap-around parity: -200, 0, 200, 400, -150 == 50, 250 == 50.
    let s0 = cycle.sample_at(0.0);
    let s200 = cycle.sample_at(200.0);
    let s_neg200 = cycle.sample_at(-200.0);
    assert_eq!(s0.time_sec, 0.0);
    assert_eq!(s200.time_sec, 0.0);
    assert_eq!(s_neg200.time_sec, 0.0);
    assert_eq!(s0.sun_color, s200.sun_color);
    assert_eq!(s0.sun_brightness, s_neg200.sun_brightness);

    let s50 = cycle.sample_at(50.0);
    let s_neg150 = cycle.sample_at(-150.0);
    let s250 = cycle.sample_at(250.0);
    assert!((s50.time_sec - 50.0).abs() < 1e-4);
    assert!((s_neg150.time_sec - 50.0).abs() < 1e-4);
    assert!((s250.time_sec - 50.0).abs() < 1e-4);
    assert_eq!(s50.sun_color, s_neg150.sun_color);
    assert_eq!(s50.sun_color, s250.sun_color);

    // Non-finite time inputs wrap cleanly to 0.0 with finite outputs.
    for bad_t in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let s = cycle.sample_at(bad_t);
        assert_eq!(s.time_sec, 0.0);
        assert_eq!(s.normalized_time, 0.0);
        assert_finite_nonneg_rgb(s.sun_color.unwrap(), "bad_t sun_color");
        assert_finite_nonneg(s.sun_brightness.unwrap(), "bad_t sun_brightness");
        assert_finite_nonneg_rgb(s.fog_color.unwrap(), "bad_t fog_color");
        assert_finite_nonneg(s.fog_density.unwrap(), "bad_t fog_density");
        assert!(
            s.fog_height.is_none(),
            "live-confirmed HeightFog.Height preservation"
        );

        let sm = cycle.sample_smooth_at(bad_t);
        assert_eq!(sm.time_sec, 0.0);
        assert_finite_nonneg_rgb(sm.sun_color.unwrap(), "bad_t smooth sun_color");
    }

    // NaN/Inf rejection in raw curves & sky strip mapping.
    let mut dirty_f = FloatCurve {
        points: vec![
            FloatKeyframe {
                time: f32::NAN,
                value: 1.0,
            },
            FloatKeyframe {
                time: 0.0,
                value: f32::INFINITY,
            },
            FloatKeyframe {
                time: 10.0,
                value: 2.5,
            },
        ],
    };
    assert_eq!(dirty_f.sample(f32::NAN), None);
    assert_eq!(dirty_f.sample(f32::INFINITY), None);
    assert_eq!(dirty_f.sample(5.0), Some(2.5));
    dirty_f.points.pop();
    assert_eq!(dirty_f.sample(0.0), None);

    let dirty_c = ColorCurve {
        points: vec![
            ColorKeyframe {
                time: 0.0,
                rgb: [-0.5, 0.5, 1.0],
            },
            ColorKeyframe {
                time: 10.0,
                rgb: [f32::NAN, 0.5, 1.0],
            },
        ],
    };
    assert_eq!(dirty_c.sample(f32::NAN), None);
    assert_eq!(dirty_c.sample(5.0), Some([0.0, 0.5, 1.0]));

    assert_eq!(sky_time_of_day_to_strip_axis(f32::NAN), 0.0);
    assert_eq!(sky_time_of_day_to_strip_axis(f32::INFINITY), 0.0);
    let strip = sky_time_of_day_to_strip_axis(75.0);
    assert!((0.0..SKY_STRIP_TIME_AXIS).contains(&strip));
    assert!((strip - 192.0).abs() < 1e-3);

    // Hermite curve evaluation rejects non-finite times and clamps negative RGB channels.
    let f_keys = [
        FloatHermiteKeyframe {
            time: 0.0,
            value: 0.0,
            arrive_tangent: 0.0,
            leave_tangent: 1.0,
            mode: DayNightInterpMode::Curve,
        },
        FloatHermiteKeyframe {
            time: 10.0,
            value: 10.0,
            arrive_tangent: 1.0,
            leave_tangent: 0.0,
            mode: DayNightInterpMode::Curve,
        },
    ];
    assert_eq!(eval_float_hermite(&f_keys, f32::NAN), None);
    assert!((eval_float_hermite(&f_keys, 5.0).unwrap() - 5.0).abs() < 1e-4);

    let c_keys = [
        ColorHermiteKeyframe {
            time: 0.0,
            rgb: [0.0, 0.5, 1.0],
            arrive_tangent: [0.0; 3],
            leave_tangent: [-5.0, 0.0, 0.0],
            mode: DayNightInterpMode::Curve,
        },
        ColorHermiteKeyframe {
            time: 1.0,
            rgb: [0.0, 0.5, 1.0],
            arrive_tangent: [5.0, 0.0, 0.0],
            leave_tangent: [0.0; 3],
            mode: DayNightInterpMode::Curve,
        },
    ];
    let c_mid = eval_color_hermite(&c_keys, 0.5).unwrap();
    assert_finite_nonneg_rgb(c_mid, "hermite overshoot clamped non-negative");

    // 24-hour Pandora biome curves & celestial sky stay finite and readable across all presets.
    assert_eq!(wrap_hour_24(f32::NAN), 0.0);
    assert_eq!(wrap_hour_24(24.0), 0.0);
    assert_eq!(
        PandoraSkyPreset::for_map("Glacial_P"),
        PandoraSkyPreset::ArcticGlacial
    );
    assert_eq!(
        PandoraSkyPreset::for_map("SouthernShelf_P"),
        PandoraSkyPreset::ArcticGlacial
    );
    assert_eq!(
        PandoraSkyPreset::for_map("Ice_P"),
        PandoraSkyPreset::ArcticGlacial
    );
    assert_eq!(
        PandoraSkyPreset::for_map("Sanctuary_P"),
        PandoraSkyPreset::PandoranHighlands
    );

    for preset in [
        PandoraSkyPreset::ArcticGlacial,
        PandoraSkyPreset::PandoranHighlands,
        PandoraSkyPreset::Default,
    ] {
        for step in 0..48 {
            let hour = step as f32 * 0.5;
            let atmo = evaluate_pandora_lighting(preset, hour);
            assert_finite_nonneg_rgb(atmo.sun_color, "atmo sun_color");
            assert_finite_nonneg(atmo.sun_brightness, "atmo sun_brightness");
            assert_finite_nonneg_rgb(atmo.sky_upper_color, "atmo sky_upper_color");
            assert!(atmo.sky_upper_brightness >= MIN_NIGHT_SKY_UPPER_BRIGHTNESS);
            assert!(atmo.sky_lower_brightness >= MIN_NIGHT_SKY_LOWER_BRIGHTNESS);
            assert!(
                atmo.sky_upper_color
                    .iter()
                    .all(|&c| c >= MIN_NIGHT_AMBIENT_COLOR_FLOOR)
            );
            assert_finite_nonneg_rgb(atmo.fog_color_tint, "atmo fog_color_tint");
            assert!(atmo.fog_density_scale.is_finite() && atmo.fog_density_scale > 0.0);

            let cel = CelestialSkyState::from_atmosphere(&atmo, 123_456.75);
            assert!(
                cel.cloud_uv_offset_primary
                    .iter()
                    .all(|&u| u.is_finite() && (0.0..1.0).contains(&u))
            );
            assert!(
                cel.cloud_uv_offset_secondary
                    .iter()
                    .all(|&u| u.is_finite() && (0.0..1.0).contains(&u))
            );
            let (dir, col, bright) =
                cel.effective_directional_light(atmo.sun_color, atmo.sun_brightness);
            let dir_len = sqrt_f64(
                f64::from(dir[0]) * f64::from(dir[0])
                    + f64::from(dir[1]) * f64::from(dir[1])
                    + f64::from(dir[2]) * f64::from(dir[2]),
            ) as f32;
            assert!(
                (dir_len - 1.0).abs() < 1e-3,
                "effective directional light must be unit"
            );
            assert_finite_nonneg_rgb(col, "effective directional color");
            assert_finite_nonneg(bright, "effective directional brightness");
        }
    }

    // apply_daynight_sample & apply_daynight_extended_sample preserve Kismet fog and reject NaN/negative.
    let mut lights = SceneLights::default();
    let mut kismet_fog = HeightFog::default();
    kismet_fog.level = "Glacial_P".into();
    kismet_fog.density = 0.0005;
    kismet_fog.kismet_activated = true;
    let mut light_fog = HeightFog::default();
    light_fog.level = "Glacial_Light".into();
    light_fog.density = 0.0002;
    light_fog.start_distance = 500.0;
    lights.height_fogs = vec![kismet_fog, light_fog];
    lights.height_fog = lights.height_fogs.first().cloned();

    let poisoned = DayNightSample {
        time_sec: 10.0,
        normalized_time: 0.05,
        sun_color: Some([f32::NAN, 1.0, 1.0]),
        sun_brightness: Some(-2.0),
        sky_upper_color: Some([-0.2, 0.4, 0.8]),
        sky_upper_brightness: Some(f32::INFINITY),
        sky_lower_color: None,
        sky_lower_brightness: None,
        fog_color: Some([0.2, 0.3, 0.4]),
        fog_density: Some(-0.01),
        fog_brightness: Some(1.5),
        fog_start: Some(800.0),
        fog_height: None,
        sky_time_of_day: Some(64.0),
    };
    apply_daynight_sample(&mut lights, &poisoned);
    assert_eq!(
        lights.height_fogs[0].density, 0.0005,
        "Kismet fog must stay untouched"
    );
    assert_eq!(lights.height_fogs[1].color, [0.2, 0.3, 0.4]);
    assert_eq!(
        lights.height_fogs[1].density, 0.0002,
        "negative fog_density rejected"
    );
    assert_eq!(lights.height_fogs[1].start_distance, 800.0);

    let ext = DayNightExtendedCurves::default();
    let ext_sample = cycle.sample_extended_at(&ext, 40.0);
    apply_daynight_extended_sample(&mut lights, &ext_sample);
    assert!(lights.sky_matinee.is_some());

    let (d_tod, s_tod) = compute_dominant_lightmap_tod(
        f32::NAN,
        0.0,
        [1.0, 0.5, 0.2],
        0.2,
        [1.0, 1.0, 1.0],
        0.2,
    );
    assert_finite_nonneg_rgb(d_tod, "d_tod");
    assert_finite_nonneg_rgb(s_tod, "s_tod");
}

// =================================================================================================
// 2. Synthetic Dynamic Point/Spot Light Attenuation, Sanitization & Culling Tests
// =================================================================================================

#[test]
fn dynamic_point_spot_light_validation_attenuation_bounds_and_culling() {
    // Valid point and spot lights pass validation and sanitize falloff / spot cones cleanly.
    let valid_point = DynamicLight::point(
        "Synth.Hearth",
        [100.0, 200.0, 50.0],
        [1.0, 0.55, 0.2],
        3.5,
        640.0,
    )
    .with_falloff_exponent(100.0);
    assert!(valid_point.is_valid());
    let san_pt = valid_point.sanitized().expect("sanitized point light");
    assert_eq!(san_pt.falloff_exponent, MAX_FALLOFF_EXPONENT);

    let low_falloff = DynamicLight::point(
        "Synth.Glow",
        [0.0, 0.0, 0.0],
        [0.1, 0.6, 1.0],
        2.0,
        512.0,
    )
    .with_falloff_exponent(0.01);
    assert_eq!(low_falloff.sanitized_falloff_exponent(), MIN_FALLOFF_EXPONENT);

    let nan_falloff = DynamicLight::point(
        "Synth.NanFalloff",
        [0.0, 0.0, 0.0],
        [0.1, 0.6, 1.0],
        2.0,
        512.0,
    )
    .with_falloff_exponent(f32::NAN);
    assert!(!nan_falloff.is_valid());
    assert_eq!(
        nan_falloff.sanitized_falloff_exponent(),
        DEFAULT_FALLOFF_EXPONENT
    );

    let unnorm_spot = DynamicLight::spot(
        "Synth.SpotLamp",
        [0.0, 0.0, 300.0],
        [0.0, 0.0, -5.0],
        [1.0, 0.85, 0.6],
        4.0,
        800.0,
        50.0, // inner > outer: sanitized() clamps inner <= outer
        35.0,
    );
    let san_spot = unnorm_spot.sanitized().expect("sanitized spot");
    assert_eq!(san_spot.kind, DynamicLightKind::Spot);
    assert!((san_spot.direction[2] + 1.0).abs() < 1e-5);
    assert!(san_spot.inner_cone_deg <= san_spot.outer_cone_deg);
    assert!(san_spot.is_valid());

    // Invalid lights (NaN position, negative color, zero radius, zero spot direction, bad outer cone) rejected.
    let bad_lights = [
        DynamicLight::point("Bad.NanPos", [f32::NAN, 0.0, 0.0], [1.0; 3], 1.0, 256.0),
        DynamicLight::point("Bad.NegColor", [0.0; 3], [-0.1, 1.0, 1.0], 1.0, 256.0),
        DynamicLight::point("Bad.ZeroRadius", [0.0; 3], [1.0; 3], 1.0, 0.0),
        DynamicLight::point("Bad.NegBright", [0.0; 3], [1.0; 3], -1.0, 256.0),
        DynamicLight::spot("Bad.ZeroDir", [0.0; 3], [0.0; 3], [1.0; 3], 2.0, 400.0, 10.0, 40.0),
        DynamicLight::spot(
            "Bad.WideCone",
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [1.0; 3],
            2.0,
            400.0,
            10.0,
            95.0,
        ),
    ];
    for bad in &bad_lights {
        assert!(!bad.is_valid(), "{} should fail is_valid()", bad.path);
    }
    assert!(bad_lights[0].sanitized().is_none());
    assert!(bad_lights[2].sanitized().is_none());
    assert!(bad_lights[4].sanitized().is_none());

    // Frustum + distance culling keeps in-range lights and culls behind-plane / beyond-range lights.
    // Single active plane x >= 0 (`[1, 0, 0, 0]`), remaining 5 planes non-finite (conservatively ignored).
    let planes: [[f32; 4]; 6] = [
        [1.0, 0.0, 0.0, 0.0],
        [f32::NAN; 4],
        [f32::NAN; 4],
        [f32::NAN; 4],
        [f32::NAN; 4],
        [f32::NAN; 4],
    ];
    let near_in = DynamicLight::point("NearIn", [500.0, 0.0, 0.0], [1.0; 3], 2.0, 300.0);
    let behind_plane = DynamicLight::point("Behind", [-600.0, 0.0, 0.0], [1.0; 3], 2.0, 200.0);
    let too_far = DynamicLight::point("TooFar", [6000.0, 0.0, 0.0], [1.0; 3], 2.0, 300.0);
    let straddling_range = DynamicLight::point("Straddle", [2200.0, 0.0, 0.0], [1.0; 3], 2.0, 400.0);
    let kept = filter_lights_in_frustum_planes(
        &[
            near_in.clone(),
            behind_plane,
            too_far,
            straddling_range.clone(),
        ],
        &planes,
        2000.0,
        [0.0, 0.0, 0.0],
    );
    let kept_paths: Vec<&str> = kept.iter().map(|l| l.path.as_str()).collect();
    assert_eq!(kept_paths, vec!["NearIn", "Straddle"]);

    // Transient combat lights always get priority over static lights when merged under a tight cap.
    let mut pool = TransientLightPool::new();
    assert!(!pool.spawn_muzzle_flash([f32::NAN, 0.0, 0.0], [1.0, 0.7, 0.2], 300.0, 0.1));
    assert!(!pool.spawn_elemental_burst([0.0; 3], [0.0; 3], 300.0, 4.0, 0.2));
    assert!(pool.spawn_muzzle_flash([10.0, 0.0, 0.0], [1.0, 0.75, 0.2], 350.0, 0.15));
    pool.set_phaselock_orb_light_with_phase(
        Some([50.0, 0.0, 120.0]),
        PhaselockLightPhase::Lift,
        0.35,
    );
    assert!((phaselock_light_intensity_factor(PhaselockLightPhase::Lift, 0.35) - 0.5).abs() < 1e-4);
    assert_eq!(
        phaselock_light_intensity_factor(PhaselockLightPhase::Outro, f32::NAN),
        0.0
    );
    for i in 0..(MAX_TRANSIENT_LIGHTS + 8) {
        assert!(pool.spawn_elemental_burst(
            [i as f32 * 10.0, 0.0, 0.0],
            [0.2, 0.9, 0.3],
            250.0,
            3.0,
            0.25
        ));
    }
    assert!(pool.len() <= MAX_TRANSIENT_LIGHTS);
    let transient = pool.active_lights();
    let static_pool = vec![near_in, straddling_range];
    let merged = merge_frame_dynamic_lights(&static_pool, &transient, [0.0; 3], 4);
    assert_eq!(merged.len(), 4);
    assert!(
        merged.iter().all(|l| l.path.starts_with("Transient.")),
        "transient combat lights must take priority over static lights"
    );

    // select_dynamic_lights drops invalid entries and respects max_lights.
    let mut mixed = bad_lights.to_vec();
    mixed.push(san_pt);
    mixed.push(san_spot);
    let selected = select_dynamic_lights(&mixed, 8);
    assert_eq!(selected.len(), 2);
    assert!(selected.iter().all(DynamicLight::is_valid));
}

// =================================================================================================
// 3. Synthetic Lightmap, ShadowMap1D, SDF & BSP Uniform Sanitization Tests
// =================================================================================================

#[test]
fn lightmap_scale_and_bsp_uniform_sanitization_rejects_non_finite_and_negative() {
    // parse_lods rejects NaN scale floats in a Texture lightmap tail.
    let mut tail = Vec::new();
    tail.extend_from_slice(&1i32.to_le_bytes()); // 1 LOD
    tail.extend_from_slice(&0i32.to_le_bytes()); // 0 shadow_maps
    tail.extend_from_slice(&0i32.to_le_bytes()); // 0 shadow_vertex_buffers
    tail.extend_from_slice(&2i32.to_le_bytes()); // type 2 = Texture
    tail.extend_from_slice(&0i32.to_le_bytes()); // 0 GUIDs
    for slot in 0..3 {
        tail.extend_from_slice(&0i32.to_le_bytes()); // texture ref
        let scale = if slot == 0 {
            [f32::NAN, 1.0, 1.0]
        } else {
            [1.0, 1.0, 1.0]
        };
        for f in scale {
            tail.extend_from_slice(&f.to_le_bytes());
        }
    }
    for f in [1.0f32, 1.0, 0.0, 0.0] {
        tail.extend_from_slice(&f.to_le_bytes());
    }
    tail.push(0); // no override colors
    assert!(
        parse_lods(&tail, 0).is_err(),
        "NaN lightmap scale must be refused by parse_lods"
    );

    // parse_shadow_map_1d_tail rejects Inf samples.
    let mut sm1d = Vec::new();
    sm1d.extend_from_slice(&1i32.to_le_bytes());
    sm1d.extend_from_slice(&f32::INFINITY.to_le_bytes());
    for w in [1i32, 2, 3, 4] {
        sm1d.extend_from_slice(&w.to_le_bytes());
    }
    assert!(parse_shadow_map_1d_tail(&sm1d).is_err());

    // SdfShadowParameters sanitizes NaN / negative / extreme inputs into valid clamped bounds.
    let sdf_nan = SdfShadowParameters::from_directional_light(f32::NAN, f32::NEG_INFINITY);
    assert!(sdf_nan.penumbra_size >= MIN_PENUMBRA_SIZE && sdf_nan.penumbra_size <= MAX_PENUMBRA_SIZE);
    assert!(sdf_nan.shadow_exponent.is_finite() && sdf_nan.shadow_exponent > 0.0);
    assert_eq!(sdf_nan.evaluate(f32::NAN), 1.0);
    let sdf_pt = SdfShadowParameters::from_point_light(500.0, 4.0);
    assert_eq!(sdf_pt.penumbra_size, MAX_PENUMBRA_SIZE);

    // LightMap::active_scales & sanitized_active_scales expose slots 0..1 and scrub NaN/Inf/negatives.
    let lm = LightMap::Texture {
        textures: [Some("lm0".into()), Some("lm1".into()), None],
        scales: [[1.0, 1.0, 1.0], [2.5, 2.0, 1.5], [0.0; 3]],
        uv_scale: [0.5, 0.5],
        uv_bias: [0.25, 0.25],
    };
    assert_eq!(lm.active_scales(), [[1.0, 1.0, 1.0], [2.5, 2.0, 1.5]]);
    let dirty_lm = LightMap::Vertex {
        samples: Vec::new(),
        scales: [[f32::NAN, -1.0, 2.0], [f32::INFINITY, 0.5, -0.01], [0.0; 3]],
    };
    assert_eq!(
        dirty_lm.sanitized_active_scales(),
        [[0.0, 0.0, 2.0], [0.0, 0.5, 0.0]]
    );

    // BspLightmapInput / BspShadowmapInput / pack_lighting_uniform / pack_material_uniform_full reject NaN & negative.
    let bad_lm = BspLightmapInput::from_gpu_textures(
        None,
        None,
        [-0.5, 1.0, 1.0],
        [1.0, 1.0, 1.0],
        [1.0, 1.0],
        [0.0, 0.0],
    );
    assert!(bad_lm.validate().is_err());
    assert!(pack_lightmap_uniform(Some(&bad_lm), None, true, false).is_err());

    let nan_uv_lm = BspLightmapInput::from_gpu_textures(
        None,
        None,
        [1.0; 3],
        [1.0; 3],
        [f32::NAN, 1.0],
        [0.0, 0.0],
    );
    assert!(nan_uv_lm.validate().is_err());

    let dummy_tex = {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let class = b.add_import("Core", "Class", 0, "Texture2D");
        let words = |ws: &[u32]| -> Vec<u8> { ws.iter().flat_map(|w| w.to_le_bytes()).collect() };
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname("PF_A8R8G8B8", 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[1]));
        payload.extend(words(&[0, 4, 4, 0]));
        payload.extend_from_slice(&[255, 255, 255, 255]);
        payload.extend(words(&[1, 1]));
        b.add_export(class, "SynthShadowTex", payload);
        let pkg = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
        ow_assets::texture::read_texture(&pkg, 1, 4, &NoArrayTypes, std::path::Path::new("."))
            .unwrap()
    };
    let bad_sm = BspShadowmapInput::from_rgba(dummy_tex, [f32::INFINITY, 1.0], [0.0, 0.0], true);
    assert!(bad_sm.validate().is_err());

    let mut bad_bsp_light = BspLightingUniform::viewer();
    bad_bsp_light.exposure = -1.0;
    assert!(pack_lighting_uniform(&bad_bsp_light).is_err());
    let mut bad_bsp_fog = BspLightingUniform::viewer();
    bad_bsp_fog.fog = BspFogParams::linear([0.5, 0.5, 0.5], 2000.0, 1000.0, 0.5);
    assert!(pack_lighting_uniform(&bad_bsp_fog).is_err());
    assert!(pack_material_uniform_full([1.0, 1.0, 1.0], 1.0, false, 1.5).is_err());
    assert!(pack_material_uniform_full([f32::NAN, 1.0, 1.0], 0.0, false, 1.0).is_err());
}

// =================================================================================================
// 4. Real-Install 4-Map Lighting, Day/Night, Dynamic Light & Lightmap Audit
// =================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn first_hour_four_maps_lighting_daynight_and_lightmap_real_install_audit() {
    let Some(cooked) = find_bl2_cooked_dir() else {
        panic!(
            "BL2 CookedPCConsole not found via OW_COOKED_DIR/BL2_COOKED/OW_BL2_ROOT/OPENWILLOW_BL2/BL2_ROOT or Steam defaults"
        );
    };
    eprintln!("=== 4-MAP FIRST-HOUR LIGHTING & DAY/NIGHT AUDIT ===");
    eprintln!("cooked_dir = {}", cooked.display());

    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let mut total_dynamic_lights = 0usize;
    let mut total_baked_placements = 0usize;
    let mut total_lm_textures = 0usize;

    for map in maps {
        let mut defs = DefStore::open(
            cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .unwrap_or_else(|e| panic!("{map}: DefStore::open failed: {e}"));
        let mut space = ObjectSpace::new();
        let pkg = PackageName::parse(map).unwrap_or_else(|e| panic!("{map}: parse failed: {e}"));
        let scene = Scene::load(&mut defs, &mut space, &SceneAssets::new(cooked.clone()), &pkg)
            .unwrap_or_else(|e| panic!("{map}: Scene::load failed: {e}"));

        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        assert!(
            lights.errors.is_empty(),
            "{map}: SceneLights::read reported errors: {:?}",
            lights.errors
        );

        // 1. Dominant directional sun & sky light.
        let sun = lights
            .sun
            .as_ref()
            .unwrap_or_else(|| panic!("{map}: missing dominant directional sun"));
        assert_finite_nonneg_rgb(sun.color, &format!("{map} sun.color"));
        assert_finite_nonneg(sun.brightness, &format!("{map} sun.brightness"));

        let sky = lights
            .sky
            .as_ref()
            .unwrap_or_else(|| panic!("{map}: missing sky light"));
        assert_finite_nonneg_rgb(sky.color, &format!("{map} sky.color"));
        assert_finite_nonneg(sky.brightness, &format!("{map} sky.brightness"));
        assert_finite_nonneg_rgb(sky.lower_color, &format!("{map} sky.lower_color"));
        assert_finite_nonneg(sky.lower_brightness, &format!("{map} sky.lower_brightness"));

        // 2. Day/Night Matinee cycle across full 24-sample sweep + wrap-around.
        let cycle = lights
            .day_night
            .as_ref()
            .unwrap_or_else(|| panic!("{map}: missing decoded DayNightCycle"));
        let dur = cycle.sanitized_duration();
        assert!(
            dur.is_finite() && dur > 0.0,
            "{map}: invalid cycle duration {dur}"
        );
        let core_tracks = cycle.track_count();
        let ext_tracks = lights
            .day_night_extended
            .as_ref()
            .map_or(0, DayNightExtendedCurves::track_count);
        assert!(
            core_tracks >= 6,
            "{map}: expected >= 6 core day/night tracks, got {core_tracks}"
        );

        let empty_ext = DayNightExtendedCurves::default();
        let ext_ref = lights.day_night_extended.as_ref().unwrap_or(&empty_ext);
        for step in 0..=24 {
            let t = dur * (step as f32 / 24.0);
            let s = cycle.sample_at(t);
            let sm = cycle.sample_smooth_at(t);
            let ext_s = cycle.sample_extended_at(ext_ref, t);
            for (tag, sample) in [("linear", s), ("smooth", sm), ("ext_base", ext_s.base)] {
                if let Some(c) = sample.sun_color {
                    assert_finite_nonneg_rgb(c, &format!("{map} {tag} t={t} sun_color"));
                }
                if let Some(v) = sample.sun_brightness {
                    assert_finite_nonneg(v, &format!("{map} {tag} t={t} sun_brightness"));
                }
                if let Some(c) = sample.sky_upper_color {
                    assert_finite_nonneg_rgb(c, &format!("{map} {tag} t={t} sky_upper_color"));
                }
                if let Some(v) = sample.sky_upper_brightness {
                    assert_finite_nonneg(v, &format!("{map} {tag} t={t} sky_upper_brightness"));
                }
                if let Some(c) = sample.sky_lower_color {
                    assert_finite_nonneg_rgb(c, &format!("{map} {tag} t={t} sky_lower_color"));
                }
                if let Some(v) = sample.sky_lower_brightness {
                    assert_finite_nonneg(v, &format!("{map} {tag} t={t} sky_lower_brightness"));
                }
                if let Some(c) = sample.fog_color {
                    assert_finite_nonneg_rgb(c, &format!("{map} {tag} t={t} fog_color"));
                }
                if let Some(v) = sample.fog_density {
                    assert_finite_nonneg(v, &format!("{map} {tag} t={t} fog_density"));
                }
                if let Some(v) = sample.fog_brightness {
                    assert_finite_nonneg(v, &format!("{map} {tag} t={t} fog_brightness"));
                }
                if let Some(v) = sample.fog_start {
                    assert_finite_nonneg(v, &format!("{map} {tag} t={t} fog_start"));
                }
                if let Some(v) = sample.sky_time_of_day {
                    assert!(
                        v.is_finite() && (0.0..SKY_STRIP_TIME_AXIS).contains(&v),
                        "{map} {tag} t={t}: sky_time_of_day out of range: {v}"
                    );
                }
            }
            if let Some(c) = ext_s.sun_tod_diffuse_color {
                assert_finite_nonneg_rgb(c, &format!("{map} t={t} sun_tod_diffuse_color"));
            }
            if let Some(v) = ext_s.sun_tod_diffuse_brightness {
                assert_finite_nonneg(v, &format!("{map} t={t} sun_tod_diffuse_brightness"));
            }
            if let Some(c) = ext_s.moon_horizon_color_multiplier {
                assert_finite_nonneg_rgb(c, &format!("{map} t={t} moon_horizon_color_multiplier"));
            }
        }

        // 3. Height fog invariants.
        for hf in &lights.height_fogs {
            assert_finite_nonneg_rgb(hf.color, &format!("{map} fog {} color", hf.path));
            assert_finite_nonneg(hf.brightness, &format!("{map} fog {} brightness", hf.path));
            assert!(
                hf.density.is_finite() && hf.density > 0.0,
                "{map} fog {} invalid density {}",
                hf.path,
                hf.density
            );
            assert!(
                hf.start_distance.is_finite()
                    && hf.start_distance >= 0.0
                    && hf.extinction_distance.is_finite()
                    && hf.extinction_distance >= hf.start_distance,
                "{map} fog {} invalid start/extinction: {}..{}",
                hf.path,
                hf.start_distance,
                hf.extinction_distance
            );
        }

        // 4. Dynamic point/spot lights.
        let point_count = lights
            .dynamic_lights
            .iter()
            .filter(|l| l.kind == DynamicLightKind::Point)
            .count();
        let spot_count = lights
            .dynamic_lights
            .iter()
            .filter(|l| l.kind == DynamicLightKind::Spot)
            .count();
        let runtime_count = lights
            .dynamic_lights
            .iter()
            .filter(|l| !l.is_static_baked)
            .count();
        assert!(
            !lights.dynamic_lights.is_empty(),
            "{map}: expected > 0 extracted dynamic point/spot lights"
        );
        for dl in &lights.dynamic_lights {
            assert!(
                dl.is_valid(),
                "{map}: invalid dynamic light {}: {:?}",
                dl.path,
                dl
            );
        }

        // 5. Baked lightmaps, ShadowMap2D & ShadowMap1D.
        let baked = SceneLighting::read(&defs, &scene, sun.light_guid);
        assert_eq!(
            baked.census.refused, 0,
            "{map}: lightmap tail refusals: {:?}",
            baked.errors
        );
        assert_eq!(
            baked.census.shadow_1d_refused, 0,
            "{map}: ShadowMap1D refusals: {:?}",
            baked.errors
        );
        assert_eq!(
            baked.census.uv_set_unread, 0,
            "{map}: unread mesh UV sets: {:?}",
            baked.errors
        );
        assert!(
            baked.census.parsed > 0 && !baked.textures.is_empty(),
            "{map}: expected parsed baked lightmaps & lighting textures"
        );
        for (key, comp) in baked.components.iter() {
            if let Some(lm) = &comp.light_map {
                let scales = lm.active_scales();
                for (slot, sc) in scales.iter().enumerate() {
                    assert_finite_nonneg_rgb(
                        *sc,
                        &format!("{map} placement {key:?} lightmap scale[{slot}]"),
                    );
                }
                if let LightMap::Texture {
                    uv_scale, uv_bias, ..
                } = lm
                {
                    assert!(
                        uv_scale.iter().all(|v| v.is_finite())
                            && uv_bias.iter().all(|v| v.is_finite()),
                        "{map} placement {key:?} non-finite lightmap UV rect"
                    );
                }
            }
            if let Some(sm) = &comp.shadow {
                assert!(
                    sm.uv_scale.iter().all(|v| v.is_finite())
                        && sm.uv_bias.iter().all(|v| v.is_finite()),
                    "{map} placement {key:?} non-finite shadowmap UV rect"
                );
            }
        }
        assert!(
            matches!(lights.lightmaps.decodable, Some(Ok(()))),
            "{map}: first LightMapTexture2D failed to decode: {:?}",
            lights.lightmaps.decodable
        );

        eprintln!(
            "[{map}] levels={} sun_bright={} sun_rgb=[{},{},{}] sky_bright={} \
             daynight_dur={}s core_tracks={} ext_tracks={} fogs={} (active={}) \
             dyn_lights={} (pt={}, spot={}, runtime={}) \
             lm_parsed={} (tex={}, vtx={}, none={}) shadowed={} sm1d={} sun_occ={} lm_tex={}",
            scene.levels.len(),
            fmt_f(f64::from(sun.brightness), 3),
            fmt_f(f64::from(sun.color[0]), 3),
            fmt_f(f64::from(sun.color[1]), 3),
            fmt_f(f64::from(sun.color[2]), 3),
            fmt_f(f64::from(sky.brightness), 3),
            fmt_f(f64::from(dur), 1),
            core_tracks,
            ext_tracks,
            lights.height_fogs.len(),
            lights.active_height_fogs().len(),
            lights.dynamic_lights.len(),
            point_count,
            spot_count,
            runtime_count,
            baked.census.parsed,
            baked.census.texture_light_maps,
            baked.census.vertex_light_maps,
            baked.census.no_light_map,
            baked.census.shadowed,
            baked.census.shadow_1d_decoded,
            baked.census.sun_occluded,
            baked.textures.len(),
        );

        total_dynamic_lights += lights.dynamic_lights.len();
        total_baked_placements += baked.census.parsed;
        total_lm_textures += baked.textures.len();
    }

    eprintln!(
        "=== 4-MAP TOTALS: dynamic_lights={total_dynamic_lights} baked_placements={total_baked_placements} lighting_textures={total_lm_textures} ==="
    );
}
