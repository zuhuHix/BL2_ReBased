//! Wave 22 Visual Breakthrough #2 E2E tests:
//! - `Sanctuary_P` initial `Sanctuary_Light` Day/Night Matinee anchor on load across all 5
//!   First-Hour maps (`Menumap`, `Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//! - Deterministic daytime Matinee evaluation & 200 s wrap continuity.
//! - Per-map cooked `LightmassSettings` `ShadowExponent` / `DistanceFieldParameters` parity
//!   and NaN/Inf/zero-div hardening (`SunTodParams`).
//! - Optional `#[ignore = "requires local BL2 install"]` verification against cooked BL2 packages.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::path::PathBuf;

use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::daynight::{
    ColorCurve, ColorKeyframe, DEFAULT_DAYTIME_CYCLE_FRACTION, DayNightCycle, FloatCurve,
    FloatKeyframe, GLACIAL_INITIAL_CYCLE_FRACTION, ICE_INITIAL_CYCLE_FRACTION,
    MENUMAP_INITIAL_CYCLE_FRACTION, PandoraSkyPreset, SANCTUARY_INITIAL_CYCLE_FRACTION,
    SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION, initial_cycle_fraction_for_map, is_sanctuary_map,
    should_apply_initial_on_load,
};
use ow_host::lighting::{
    DEFAULT_SDF_LIGHT_SOURCE_ANGLE, DEFAULT_SDF_SHADOW_EXPONENT, LINEAR_SHADOWMAP_SDF_PARAMS,
    MAX_SDF_PENUMBRA_SIZE, MAX_SDF_SHADOW_EXPONENT, MAX_SDF_TRANSITION_SCALE,
    MIN_SDF_PENUMBRA_SIZE, MIN_SDF_SHADOW_EXPONENT, MIN_SDF_TRANSITION_SCALE, SceneLights,
    SunTodParams,
};
use ow_host::lightmap::{SceneLighting, SdfShadowParameters};
use ow_host::scene::{Scene, SceneAssets, SceneLevel};
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::testkit::{PackageBuilder, container};

// =================================================================================================
// Synthetic UE3 package builders (AGENTS.md Rule 9: synthetic invented fixtures only)
// =================================================================================================

fn build_obj_array_bytes(indices: &[i32]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(indices.len() * 4);
    for &idx in indices {
        raw.extend_from_slice(&idx.to_le_bytes());
    }
    raw
}

fn build_float_curve_payload(
    b: &mut PackageBuilder,
    prop_tag: &str,
    prop_val: &str,
    pts: &[(f32, f32)],
) -> Vec<u8> {
    let mut pts_raw = Vec::new();
    for &(t, v) in pts {
        pts_raw.extend(b.float_tag("InVal", t));
        pts_raw.extend(b.float_tag("OutVal", v));
        pts_raw.extend(b.none());
    }
    let mut curve_inner = Vec::new();
    curve_inner.extend(b.array_tag("Points", pts.len() as i32, &pts_raw));
    curve_inner.extend(b.none());

    let mut payload = vec![0u8; PropertyPrefix::Ordinary.bytes()];
    payload.extend(b.name_tag(prop_tag, prop_val));
    payload.extend(b.struct_tag("FloatTrack", "InterpCurveFloat", &curve_inner));
    payload.extend(b.none());
    payload
}

fn build_color_curve_payload(
    b: &mut PackageBuilder,
    prop_val: &str,
    pts: &[(f32, [f32; 3])],
) -> Vec<u8> {
    let mut pts_raw = Vec::new();
    for &(t, rgb) in pts {
        let mut vec_bytes = Vec::with_capacity(12);
        for c in rgb {
            vec_bytes.extend_from_slice(&c.to_le_bytes());
        }
        pts_raw.extend(b.float_tag("InVal", t));
        pts_raw.extend(b.struct_tag("OutVal", "Vector", &vec_bytes));
        pts_raw.extend(b.none());
    }
    let mut curve_inner = Vec::new();
    curve_inner.extend(b.array_tag("Points", pts.len() as i32, &pts_raw));
    curve_inner.extend(b.none());

    let mut payload = vec![0u8; PropertyPrefix::Ordinary.bytes()];
    payload.extend(b.name_tag("PropertyName", prop_val));
    payload.extend(b.struct_tag("VectorTrack", "InterpCurveVector", &curve_inner));
    payload.extend(b.none());
    payload
}

fn make_interp_group(
    b: &mut PackageBuilder,
    cls_group: i32,
    group_name: &str,
    export_name: &str,
    tracks: &[i32],
) -> i32 {
    let mut p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
    p.extend(b.name_tag("GroupName", group_name));
    p.extend(b.array_tag(
        "InterpTracks",
        tracks.len() as i32,
        &build_obj_array_bytes(tracks),
    ));
    p.extend(b.none());
    b.add_export(cls_group, export_name, p)
}

#[derive(Clone, Copy)]
struct SyntheticSunSpec {
    brightness: f32,
    color_bgra: [u8; 4],
    light_source_angle: Option<f32>,
    shadow_exponent: Option<f32>,
    penumbra_fallback: Option<f32>,
}

fn build_synthetic_light_level(
    sun: SyntheticSunSpec,
    with_matinee: bool,
) -> Vec<u8> {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_ddl = b.add_import("Core", "Class", pkg_engine, "DominantDirectionalLight");
    let cls_ddlc = b.add_import(
        "Core",
        "Class",
        pkg_engine,
        "DominantDirectionalLightComponent",
    );
    let cls_sky = b.add_import("Core", "Class", pkg_engine, "SkyLightComponent");
    let cls_hf_actor = b.add_import("Core", "Class", pkg_engine, "HeightFog");
    let cls_hf_comp = b.add_import("Core", "Class", pkg_engine, "HeightFogComponent");
    let cls_data = b.add_import("Core", "Class", pkg_engine, "InterpData");
    let cls_group = b.add_import("Core", "Class", pkg_engine, "InterpGroup");
    let cls_color = b.add_import("Core", "Class", pkg_engine, "InterpTrackColorProp");
    let cls_float = b.add_import("Core", "Class", pkg_engine, "InterpTrackFloatProp");
    let cls_fmat = b.add_import(
        "Core",
        "Class",
        pkg_engine,
        "InterpTrackFloatMaterialParam",
    );

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    // Placed DominantDirectionalLight actor + component anchored at LightmassSettings.
    let mut sun_actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    let mut rot_bytes = Vec::with_capacity(12);
    rot_bytes.extend_from_slice(&(-9000i32).to_le_bytes());
    rot_bytes.extend_from_slice(&4096i32.to_le_bytes());
    rot_bytes.extend_from_slice(&0i32.to_le_bytes());
    sun_actor_pay.extend(b.struct_tag("Rotation", "Rotator", &rot_bytes));
    sun_actor_pay.extend(b.none());
    let sun_actor = b.add_export(cls_ddl, "DominantDirectionalLight_1", sun_actor_pay);
    b.set_outer(sun_actor, pers);

    let mut lm_inner = Vec::new();
    lm_inner.extend(b.float_tag("IndirectLightingScale", 5.0));
    if let Some(angle) = sun.light_source_angle {
        lm_inner.extend(b.float_tag("LightSourceAngle", angle));
    }
    if let Some(exp) = sun.shadow_exponent {
        lm_inner.extend(b.float_tag("ShadowExponent", exp));
    }
    if let Some(pen) = sun.penumbra_fallback {
        lm_inner.extend(b.float_tag("DistanceFieldPenumbraSize", pen));
    }
    lm_inner.extend(b.none());

    let mut sun_comp_pay = vec![0u8; 16];
    sun_comp_pay.extend(b.struct_tag(
        "LightmassSettings",
        "LightmassDirectionalLightSettings",
        &lm_inner,
    ));
    sun_comp_pay.extend(b.float_tag("Brightness", sun.brightness));
    sun_comp_pay.extend(b.struct_tag("LightColor", "Color", &sun.color_bgra));
    sun_comp_pay.extend(b.none());
    let sun_comp = b.add_export(cls_ddlc, "DominantDirectionalLightComponent_2", sun_comp_pay);
    b.set_outer(sun_comp, sun_actor);

    // SkyLightComponent with intentionally dimmer static default so Matinee load override is observable.
    let mut sky_pay = vec![0u8; PropertyPrefix::Component.bytes()];
    sky_pay.extend(b.float_tag("Brightness", 0.25));
    sky_pay.extend(b.struct_tag("LightColor", "Color", &[120, 80, 60, 255]));
    sky_pay.extend(b.float_tag("LowerBrightness", 0.05));
    sky_pay.extend(b.struct_tag("LowerColor", "Color", &[90, 90, 90, 255]));
    sky_pay.extend(b.none());
    let sky_comp = b.add_export(cls_sky, "SkyLightComponent_0", sky_pay);
    b.set_outer(sky_comp, pers);

    // HeightFog actor + component with intentionally different static defaults.
    let mut hf_actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    hf_actor_pay.extend(b.bool_tag("bEnabled", true));
    hf_actor_pay.extend(b.none());
    let hf_actor = b.add_export(cls_hf_actor, "HeightFog_0", hf_actor_pay);
    b.set_outer(hf_actor, pers);

    let mut hf_pay = vec![0u8; PropertyPrefix::Component.bytes()];
    hf_pay.extend(b.float_tag("Height", 1500.0));
    hf_pay.extend(b.float_tag("Density", 2.0e-5));
    hf_pay.extend(b.float_tag("StartDistance", 9000.0));
    hf_pay.extend(b.float_tag("LightBrightness", 0.2));
    hf_pay.extend(b.struct_tag("LightColor", "Color", &[128, 128, 128, 255]));
    hf_pay.extend(b.none());
    let hf_comp = b.add_export(cls_hf_comp, "HeightFogComponent_0", hf_pay);
    b.set_outer(hf_comp, hf_actor);

    if with_matinee {
        // 200 s daytime-anchored Matinee (synthetic midday values at t=0.0, dusk at t=50.0, midday return at t=200.0).
        let p_sun_c = build_color_curve_payload(
            &mut b,
            "LightColor",
            &[
                (0.0, [1.0, 0.96, 0.83]),
                (50.0, [0.10, 0.30, 0.78]),
                (200.0, [1.0, 0.96, 0.83]),
            ],
        );
        let t_sun_c = b.add_export(cls_color, "TrkSunColor", p_sun_c);
        let p_sun_b = build_float_curve_payload(
            &mut b,
            "PropertyName",
            "Brightness",
            &[(0.0, 7.0), (50.0, 4.5), (200.0, 7.0)],
        );
        let t_sun_b = b.add_export(cls_float, "TrkSunBright", p_sun_b);
        let g_sun = make_interp_group(&mut b, cls_group, "DirectionalLight", "GrpDir", &[t_sun_c, t_sun_b]);

        let p_sky_c = build_color_curve_payload(
            &mut b,
            "LightColor",
            &[
                (0.0, [0.10, 0.25, 0.56]),
                (50.0, [0.02, 0.12, 0.48]),
                (200.0, [0.10, 0.25, 0.56]),
            ],
        );
        let t_sky_c = b.add_export(cls_color, "TrkSkyColor", p_sky_c);
        let p_sky_b = build_float_curve_payload(
            &mut b,
            "PropertyName",
            "Brightness",
            &[(0.0, 1.0), (50.0, 0.6), (200.0, 1.0)],
        );
        let t_sky_b = b.add_export(cls_float, "TrkSkyBright", p_sky_b);
        let g_sky = make_interp_group(&mut b, cls_group, "SkyLight", "GrpSky", &[t_sky_c, t_sky_b]);

        let p_fog_d = build_float_curve_payload(
            &mut b,
            "PropertyName",
            "Density",
            &[(0.0, 7.0e-6), (50.0, 1.2e-5), (200.0, 7.0e-6)],
        );
        let t_fog_d = b.add_export(cls_float, "TrkFogDensity", p_fog_d);
        let p_fog_s = build_float_curve_payload(
            &mut b,
            "PropertyName",
            "StartDistance",
            &[(0.0, 5000.0), (50.0, 4100.0), (200.0, 5000.0)],
        );
        let t_fog_s = b.add_export(cls_float, "TrkFogStart", p_fog_s);
        let p_fog_b = build_float_curve_payload(
            &mut b,
            "PropertyName",
            "LightBrightness",
            &[(0.0, 0.5), (50.0, 0.9), (200.0, 0.5)],
        );
        let t_fog_b = b.add_export(cls_float, "TrkFogBright", p_fog_b);
        let g_fog = make_interp_group(
            &mut b,
            cls_group,
            "Fog",
            "GrpFog",
            &[t_fog_d, t_fog_s, t_fog_b],
        );

        let p_tod = build_float_curve_payload(
            &mut b,
            "ParamName",
            "Time_of_Day",
            &[(0.0, 192.0), (100.0, 115.0), (200.0, 192.0)],
        );
        let t_tod = b.add_export(cls_fmat, "TrkSkyTod", p_tod);
        let g_sky_col = make_interp_group(&mut b, cls_group, "SkyColor", "GrpSkyColor", &[t_tod]);

        let groups = [g_sun, g_sky, g_fog, g_sky_col];
        let mut data_p = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        data_p.extend(b.float_tag("InterpLength", 200.0));
        data_p.extend(b.array_tag(
            "InterpGroups",
            groups.len() as i32,
            &build_obj_array_bytes(&groups),
        ));
        data_p.extend(b.none());
        let data = b.add_export(cls_data, "InterpData_2", data_p);
        b.set_outer(data, pers);
    }

    container(&b.build(), 0x20000)
}

// =================================================================================================
// 1. All 5 First-Hour maps `should_apply_initial_on_load` + token safety
// =================================================================================================

#[test]
fn all_five_first_hour_maps_apply_initial_daynight_on_load_with_token_safety() {
    let first_hour_expected: &[(&str, f32)] = &[
        ("Menumap", MENUMAP_INITIAL_CYCLE_FRACTION),
        ("menumap.upk", MENUMAP_INITIAL_CYCLE_FRACTION),
        ("Glacial_P", GLACIAL_INITIAL_CYCLE_FRACTION),
        ("GlacialIntro_P", GLACIAL_INITIAL_CYCLE_FRACTION),
        ("SouthernShelf_P", SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION),
        ("Southern_Shelf.upk", SOUTHERN_SHELF_INITIAL_CYCLE_FRACTION),
        ("Ice_P", ICE_INITIAL_CYCLE_FRACTION),
        ("ice_p.upk", ICE_INITIAL_CYCLE_FRACTION),
        ("Sanctuary_P", SANCTUARY_INITIAL_CYCLE_FRACTION),
        ("sanctuary_p", SANCTUARY_INITIAL_CYCLE_FRACTION),
        ("SANCTUARY_P.UPK", SANCTUARY_INITIAL_CYCLE_FRACTION),
        ("Sanctuary", SANCTUARY_INITIAL_CYCLE_FRACTION),
        ("  Sanctuary_P.upk  ", SANCTUARY_INITIAL_CYCLE_FRACTION),
    ];

    for &(map, expected_frac) in first_hour_expected {
        assert!(
            should_apply_initial_on_load(map),
            "First-Hour map {map:?} must return should_apply_initial_on_load == true"
        );
        assert!(
            (initial_cycle_fraction_for_map(map) - expected_frac).abs() < 1e-6,
            "unexpected initial_cycle_fraction_for_map({map:?})"
        );
    }

    // Sanctuary token safety & sky preset classification.
    for sanctuary_alias in [
        "Sanctuary_P",
        "sanctuary_p",
        "SANCTUARY_P.UPK",
        "Sanctuary",
        "  sanctuary.upk ",
    ] {
        assert!(is_sanctuary_map(sanctuary_alias));
        assert_eq!(
            PandoraSkyPreset::for_map(sanctuary_alias),
            PandoraSkyPreset::PandoranHighlands
        );
    }

    // Non-First-Hour maps and Sanctuary/Ice look-alike variants stay excluded from initial apply.
    for excluded in [
        "SanctuaryAir_P",
        "SanctuaryHole_P",
        "Cove_P_Sanctuary",
        "IceEast_P",
        "IceCanyon_P",
        "Cove_P_Ice",
        "Cove_P",
        "Grass_P",
        "Dam_P",
        "",
        "   ",
    ] {
        assert!(
            !is_sanctuary_map(excluded),
            "expected is_sanctuary_map({excluded:?}) == false"
        );
        assert!(
            !should_apply_initial_on_load(excluded),
            "expected should_apply_initial_on_load({excluded:?}) == false"
        );
        assert_eq!(
            initial_cycle_fraction_for_map(excluded),
            DEFAULT_DAYTIME_CYCLE_FRACTION
        );
    }
}

// =================================================================================================
// 2. Deterministic daytime Matinee evaluation, Sanctuary_P load auto-apply & wrap continuity
// =================================================================================================

#[test]
fn sanctuary_p_synthetic_scene_applies_initial_matinee_anchor_and_wraps_continuously() {
    let light_bytes = build_synthetic_light_level(
        SyntheticSunSpec {
            brightness: 1.5, // Intentionally different from Matinee t=0.0 (7.0)
            color_bgra: [100, 100, 100, 255],
            light_source_angle: None,
            shadow_exponent: None, // Omitted -> UE3 CDO default 2.0 (Sanctuary)
            penumbra_fallback: None,
        },
        true,
    );

    let dir = std::env::temp_dir().join(format!(
        "ow_w22_sanctuary_matinee_{}",
        std::process::id()
    ));
    let files: Vec<(&str, &[u8])> = vec![("Sanctuary_Light.upk", &light_bytes)];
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
        .load(&PackageName::parse("Sanctuary_Light").expect("pkg name"))
        .expect("load Sanctuary_Light");
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("Sanctuary_P", SceneAssets::new(&dir));
    scene.levels.push(SceneLevel {
        name: "Sanctuary_Light".into(),
        package: pkg_id,
    });

    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        lights.day_night_applied,
        "Sanctuary_P must auto-apply initial Sanctuary_Light Matinee sample on load"
    );
    let sun = lights.sun.as_ref().expect("decoded Sun");
    let sky = lights.sky.as_ref().expect("decoded SkyLight");
    let fog = lights.height_fogs.first().expect("decoded HeightFog");
    assert!((sun.brightness - 7.0).abs() < 1e-4, "sun.brightness={}", sun.brightness);
    assert!((sun.color[0] - 1.0).abs() < 1e-4 && (sun.color[2] - 0.83).abs() < 1e-4);
    assert!((sky.brightness - 1.0).abs() < 1e-4, "sky.brightness={}", sky.brightness);
    assert!((fog.density - 7.0e-6).abs() < 1e-9, "fog.density={}", fog.density);
    assert!(
        (fog.start_distance - 5000.0).abs() < 1e-3,
        "fog.start_distance={}",
        fog.start_distance
    );
    assert!((fog.brightness - 0.5).abs() < 1e-4, "fog.brightness={}", fog.brightness);
    assert!(
        (lights.sun_tod.shadow_exponent - 2.0).abs() < 1e-5,
        "Sanctuary omitted ShadowExponent must default to 2.0"
    );

    // Verify deterministic periodic wrap & seam-blend continuity on the 200 s cycle.
    let cycle = lights.day_night.as_ref().expect("DayNightCycle");
    assert_eq!(cycle.initial_time_for_map("Sanctuary_P"), 0.0);
    let s0 = cycle.sample_at(0.0);
    let s200 = cycle.sample_at(200.0);
    let s400 = cycle.sample_at(400.0);
    let s_neg = cycle.sample_at(-200.0);
    assert_eq!(s0.sun_brightness, s200.sun_brightness);
    assert_eq!(s0.sun_brightness, s400.sun_brightness);
    assert_eq!(s0.sun_brightness, s_neg.sun_brightness);
    assert_eq!(s0.sun_color, s200.sun_color);

    // Non-finite time inputs stay finite and deterministic.
    for bad_t in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let s = cycle.sample_at(bad_t);
        assert!(s.sun_brightness.is_some_and(f32::is_finite));
        assert!(s.sky_upper_brightness.is_some_and(f32::is_finite));
        assert!(s.fog_density.is_some_and(f32::is_finite));
    }

    // Seam-blended wrap continuity even when a curve has mismatched endpoints (e.g. 7.0 -> 6.0).
    let mismatched = DayNightCycle {
        duration: 200.0,
        sun_color: Some(ColorCurve {
            points: vec![
                ColorKeyframe { time: 0.0, rgb: [1.0, 0.96, 0.83] },
                ColorKeyframe { time: 199.9, rgb: [1.0, 1.0, 1.0] },
            ],
        }),
        sun_brightness: Some(FloatCurve {
            points: vec![
                FloatKeyframe { time: 0.0, value: 7.0 },
                FloatKeyframe { time: 199.9, value: 6.0 },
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
    let before_seam = mismatched.sample_seam_blended_at(199.99, 0.04);
    let after_seam = mismatched.sample_seam_blended_at(0.01, 0.04);
    let b_before = before_seam.sun_brightness.expect("before seam brightness");
    let b_after = after_seam.sun_brightness.expect("after seam brightness");
    assert!(
        (b_before - b_after).abs() < 0.05,
        "seam-blended brightness must be continuous across 200->0 boundary: before={b_before} after={b_after}"
    );
}

// =================================================================================================
// 3. Per-map cooked `ShadowExponent` / `DistanceFieldParameters` parity & float safety guards
// =================================================================================================

#[test]
fn per_map_cooked_shadow_exponent_and_sdf_params_parity_and_nan_guards() {
    let glacial_bytes = build_synthetic_light_level(
        SyntheticSunSpec {
            brightness: 3.0,
            color_bgra: [255, 255, 255, 255],
            light_source_angle: None,
            shadow_exponent: Some(8.0),
            penumbra_fallback: None,
        },
        false,
    );
    let sanctuary_bytes = build_synthetic_light_level(
        SyntheticSunSpec {
            brightness: 7.0,
            color_bgra: [234, 251, 255, 255],
            light_source_angle: None,
            shadow_exponent: None, // CDO default 2.0
            penumbra_fallback: None,
        },
        false,
    );
    let sharp_bytes = build_synthetic_light_level(
        SyntheticSunSpec {
            brightness: 4.0,
            color_bgra: [255, 255, 255, 255],
            light_source_angle: Some(0.0), // Valid sharp directional sun
            shadow_exponent: Some(4.0),
            penumbra_fallback: None,
        },
        false,
    );
    let penumbra_fb_bytes = build_synthetic_light_level(
        SyntheticSunSpec {
            brightness: 4.0,
            color_bgra: [255, 255, 255, 255],
            light_source_angle: None,
            shadow_exponent: Some(3.0),
            penumbra_fallback: Some(0.5),
        },
        false,
    );
    let persistent_placeholder_bytes = build_synthetic_light_level(
        SyntheticSunSpec {
            brightness: 0.5,
            color_bgra: [200, 200, 200, 255],
            light_source_angle: Some(2.0),
            shadow_exponent: Some(1.5),
            penumbra_fallback: None,
        },
        false,
    );

    let dir = std::env::temp_dir().join(format!("ow_w22_sdf_parity_{}", std::process::id()));
    let files: Vec<(&str, &[u8])> = vec![
        ("SynthGlacial_Light.upk", &glacial_bytes),
        ("SynthSanctuary_Light.upk", &sanctuary_bytes),
        ("SynthSharp_Light.upk", &sharp_bytes),
        ("SynthPenumbra_Light.upk", &penumbra_fb_bytes),
        ("SynthPersistent_P.upk", &persistent_placeholder_bytes),
    ];
    let mut defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("synthetic DefStore");

    let load_one = |defs: &mut DefStore, map_name: &str, level_pkgs: &[&str]| -> SceneLights {
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty(map_name, SceneAssets::new(&dir));
        for &lvl in level_pkgs {
            let pkg_id = defs
                .code_mut()
                .1
                .load(&PackageName::parse(lvl).expect("pkg"))
                .expect("load pkg");
            scene.levels.push(SceneLevel {
                name: lvl.into(),
                package: pkg_id,
            });
        }
        SceneLights::read(defs, &mut space, &scene)
    };

    // 1. Glacial/Shelf style (cooked ShadowExponent = 8.0) vs Sanctuary style (omitted -> 2.0).
    let g_lights = load_one(&mut defs, "SynthGlacial_P", &["SynthGlacial_Light"]);
    let s_lights = load_one(&mut defs, "SynthSanctuary_P", &["SynthSanctuary_Light"]);
    assert!((g_lights.sun_tod.shadow_exponent - 8.0).abs() < 1e-5);
    assert!((s_lights.sun_tod.shadow_exponent - 2.0).abs() < 1e-5);

    let g_sdf = g_lights.sun_tod.sdf_shadow_params();
    let s_sdf = s_lights.sun_tod.sdf_shadow_params();
    assert!((g_sdf[0] - (-1.0 / 3.0)).abs() < 1e-5 && (g_sdf[1] - 3.0).abs() < 1e-5 && (g_sdf[2] - 8.0).abs() < 1e-5);
    assert!((s_sdf[0] - (-1.0 / 3.0)).abs() < 1e-5 && (s_sdf[1] - 3.0).abs() < 1e-5 && (s_sdf[2] - 2.0).abs() < 1e-5);

    // Matches lightmap::SdfShadowParameters::from_directional_light directly.
    assert_eq!(
        g_lights.sun_tod.to_sdf_shadow_parameters(),
        SdfShadowParameters::from_directional_light(1.0, 8.0)
    );
    assert_eq!(
        s_lights.sun_tod.to_sdf_shadow_parameters(),
        SdfShadowParameters::from_directional_light(1.0, 2.0)
    );

    // At d = 0.5, remapped = (0.5 - 1/3) * 3 = 0.5 -> 0.5^8 (1/256) vs 0.5^2 (0.25).
    assert!((g_lights.sun_tod.evaluate_sdf_shadow(0.5) - (1.0 / 256.0)).abs() < 1e-5);
    assert!((s_lights.sun_tod.evaluate_sdf_shadow(0.5) - 0.25).abs() < 1e-5);
    assert_eq!(
        g_lights.sun_tod.sdf_shadow_params_for_mode(true),
        LINEAR_SHADOWMAP_SDF_PARAMS
    );
    assert_eq!(g_lights.sun_tod.sdf_shadow_params_for_mode(false), g_sdf);

    // 2. Sharp directional sun (LightSourceAngle = 0.0) clamps cleanly to MIN_SDF_PENUMBRA_SIZE -> p_y = 100.0.
    let sharp = load_one(&mut defs, "SynthSharp_P", &["SynthSharp_Light"]);
    assert_eq!(sharp.sun_tod.sanitized_light_source_angle(), 0.0);
    assert_eq!(sharp.sun_tod.penumbra_size(), MIN_SDF_PENUMBRA_SIZE);
    let sharp_sdf = sharp.sun_tod.sdf_shadow_params();
    assert!((sharp_sdf[1] - MAX_SDF_TRANSITION_SCALE).abs() < 1e-5);
    assert!((sharp_sdf[0] - (-0.495)).abs() < 1e-5);
    assert!((sharp_sdf[2] - 4.0).abs() < 1e-5);

    // 3. Optional DistanceFieldPenumbraSize fallback when LightSourceAngle is omitted.
    let pen = load_one(&mut defs, "SynthPenumbra_P", &["SynthPenumbra_Light"]);
    assert!((pen.sun_tod.penumbra_size() - 0.5).abs() < 1e-5);
    let pen_sdf = pen.sun_tod.sdf_shadow_params();
    assert!((pen_sdf[0] - (-0.25)).abs() < 1e-5 && (pen_sdf[1] - 2.0).abs() < 1e-5 && (pen_sdf[2] - 3.0).abs() < 1e-5);

    // 4. Multi-level sun preference: streaming *_Light level outranks persistent placeholder.
    let multi = load_one(
        &mut defs,
        "SynthPersistent_P",
        &["SynthPersistent_P", "SynthGlacial_Light"],
    );
    assert_eq!(multi.suns, 2);
    assert_eq!(multi.sun.as_ref().expect("sun").level, "SynthGlacial_Light");
    assert!((multi.sun_tod.shadow_exponent - 8.0).abs() < 1e-5);

    let _ = std::fs::remove_dir_all(&dir);

    // 5. Exhaustive NaN / Inf / negative / zero / extreme float safety guards.
    let hostile_cases = [
        SunTodParams {
            dominant_lightmass_brightness: f32::NAN,
            tod_diffuse_color: [f32::NAN, f32::INFINITY, -2.0],
            tod_diffuse_brightness: f32::NEG_INFINITY,
            tod_specular_color: [f32::NEG_INFINITY, 0.5, f32::NAN],
            tod_specular_brightness: -1.0,
            light_source_angle: f32::NAN,
            shadow_exponent: f32::NAN,
        },
        SunTodParams {
            dominant_lightmass_brightness: 0.0,
            tod_diffuse_color: [-1.0, 0.0, 1.0],
            tod_diffuse_brightness: f32::NAN,
            tod_specular_color: [1.0, 1.0, 1.0],
            tod_specular_brightness: f32::INFINITY,
            light_source_angle: -5.0,
            shadow_exponent: 0.0,
        },
        SunTodParams {
            light_source_angle: f32::INFINITY,
            shadow_exponent: f32::INFINITY,
            ..Default::default()
        },
        SunTodParams {
            light_source_angle: f32::MAX,
            shadow_exponent: 1000.0,
            ..Default::default()
        },
        SunTodParams {
            light_source_angle: f32::MIN_POSITIVE,
            shadow_exponent: f32::MIN_POSITIVE,
            ..Default::default()
        },
    ];

    for case in hostile_cases {
        let san = case.sanitized();
        assert!(san.dominant_lightmass_brightness.is_finite() && san.dominant_lightmass_brightness > 0.0);
        assert!(san.tod_diffuse_color.iter().all(|c| c.is_finite() && *c >= 0.0));
        assert!(san.tod_specular_color.iter().all(|c| c.is_finite() && *c >= 0.0));
        assert!(san.tod_diffuse_brightness.is_finite() && san.tod_diffuse_brightness >= 0.0);
        assert!(san.tod_specular_brightness.is_finite() && san.tod_specular_brightness >= 0.0);

        let penumbra = case.penumbra_size();
        assert!(
            penumbra.is_finite()
                && penumbra >= MIN_SDF_PENUMBRA_SIZE
                && penumbra <= MAX_SDF_PENUMBRA_SIZE
        );
        let [px, py, pz] = case.sdf_shadow_params();
        assert!(px.is_finite() && (-0.5..=0.0).contains(&px), "px={px}");
        assert!(
            py.is_finite() && (MIN_SDF_TRANSITION_SCALE..=MAX_SDF_TRANSITION_SCALE).contains(&py),
            "py={py}"
        );
        assert!(
            pz.is_finite() && (MIN_SDF_SHADOW_EXPONENT..=MAX_SDF_SHADOW_EXPONENT).contains(&pz),
            "pz={pz}"
        );
        for d in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.5, 1.0, 2.0] {
            let v = case.evaluate_sdf_shadow(d);
            assert!(v.is_finite() && (0.0..=1.0).contains(&v), "eval({d})={v}");
        }
    }

    // Defaults stay anchored to UE3 CDO values.
    let def = SunTodParams::default();
    assert_eq!(def.light_source_angle, DEFAULT_SDF_LIGHT_SOURCE_ANGLE);
    assert_eq!(def.shadow_exponent, DEFAULT_SDF_SHADOW_EXPONENT);
}

// =================================================================================================
// 4. Optional Real-Install Verification (requires local BL2 install; ignored by default)
// =================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn installed_sanctuary_matinee_anchor_and_five_map_sdf_shadow_exponent_parity() {
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = ow_host::find_install(&root).expect("BL2 install");

    let expected_maps: &[(&str, f32)] = &[
        ("Menumap", 8.0),
        ("Glacial_P", 8.0),
        ("SouthernShelf_P", 8.0),
        ("Ice_P", 8.0),
        ("Sanctuary_P", 2.0),
    ];

    for &(map, expected_exp) in expected_maps {
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("DefStore");
        let mut space = ObjectSpace::new();
        let assets = SceneAssets::new(install.cooked.clone());
        let name = PackageName::parse(map).expect("map package");
        let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("Scene::load");
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let guid = lights.sun.as_ref().and_then(|s| s.light_guid);
        let baked = SceneLighting::read(&defs, &scene, guid);

        assert!(
            lights.day_night_applied,
            "{map}: all 5 First-Hour maps must auto-apply Day/Night Matinee on load"
        );
        assert!(
            (lights.sun_tod.shadow_exponent - expected_exp).abs() < 1e-4,
            "{map}: expected cooked ShadowExponent={expected_exp}, got {}",
            lights.sun_tod.shadow_exponent
        );
        let host_sdf = lights.sun_tod.sdf_shadow_params();
        let baked_sdf = baked.sun_sdf_params();
        assert!(
            (host_sdf[0] - baked_sdf.p_x).abs() < 1e-4
                && (host_sdf[1] - baked_sdf.p_y).abs() < 1e-4
                && (host_sdf[2] - baked_sdf.shadow_exponent).abs() < 1e-4,
            "{map}: lighting.rs SDF {host_sdf:?} must match lightmap.rs SDF {baked_sdf:?}"
        );

        if map == "Sanctuary_P" {
            let sun = lights.sun.as_ref().expect("Sanctuary sun");
            let sky = lights.sky.as_ref().expect("Sanctuary sky");
            let fog = lights.height_fogs.first().expect("Sanctuary fog");
            let cycle = lights.day_night.as_ref().expect("Sanctuary DayNightCycle");

            assert!((cycle.duration - 200.0).abs() < 1e-3);
            assert_eq!(cycle.track_count(), 12);
            assert!((sun.brightness - 7.0).abs() < 1e-3, "sun.brightness={}", sun.brightness);
            assert!((sky.brightness - 1.0).abs() < 1e-3, "sky.brightness={}", sky.brightness);
            assert!((fog.density - 7.0e-6).abs() < 1e-8, "fog.density={}", fog.density);
            assert!(
                (fog.start_distance - 5000.0).abs() < 1.0,
                "fog.start_distance={}",
                fog.start_distance
            );

            // Live ref_05 telemetry near t ~ 1.41 s after map start:
            // Sun ~ 6.86..6.90, SkyLight ~ 1.02..1.03, HeightFog density ~ 8.1..8.5e-6, start ~ 4880..4920 uu.
            let ref05 = cycle.sample_at(1.41);
            let sb = ref05.sun_brightness.expect("ref05 sun_brightness");
            let skb = ref05.sky_upper_brightness.expect("ref05 sky_upper_brightness");
            let fd = ref05.fog_density.expect("ref05 fog_density");
            let fs = ref05.fog_start.expect("ref05 fog_start");
            assert!((6.80..=6.95).contains(&sb), "ref05 sun_b={sb}");
            assert!((1.01..=1.04).contains(&skb), "ref05 sky_ub={skb}");
            assert!((7.8e-6..=8.6e-6).contains(&fd), "ref05 fog_d={fd}");
            assert!((4870.0..=4930.0).contains(&fs), "ref05 fog_s={fs}");
        }
    }
}
