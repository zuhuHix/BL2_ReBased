//! Owner: lane H8-MATERIALS. Tests of the light reads on invented values (AGENTS.md rule 9).

use super::*;
use ow_package::testkit::PackageBuilder;

/// A package with one export: `junk` bytes, then the tags `LightmassSettings` (an int, standing in for the struct),
/// `Brightness` 7 and `LightColor` (R 255, G 128, B 0), then `None`.
fn light_package(junk: &[u8]) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "DominantDirectionalLightComponent");
    let mut payload = junk.to_vec();
    payload.extend(b.int_tag(DIRECTIONAL_ANCHOR, 1));
    payload.extend(b.float_tag("Brightness", 7.0));
    payload.extend(b.struct_tag("LightColor", "Color", &[0, 128, 255, 255]));
    payload.extend(b.none());
    b.add_export(class, "Probe", payload);
    Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap()
}

#[test]
fn the_anchored_stream_is_the_one_that_parses_to_the_end() {
    // The light data in front holds the anchor's name once more: that start must not parse to the end.
    let anchor_name = {
        let pkg = light_package(&[0u8; 4]);
        let index = pkg
            .names
            .iter()
            .position(|n| n == DIRECTIONAL_ANCHOR)
            .unwrap();
        i32::try_from(index).unwrap()
    };
    let mut junk = vec![0x11u8; 6];
    junk.extend(anchor_name.to_le_bytes());
    junk.extend(0i32.to_le_bytes());
    junk.extend([0x22u8; 9]);
    let pkg = light_package(&junk);
    let (at, entries) =
        anchored_tags(&pkg, 1, DIRECTIONAL_ANCHOR, &["Brightness", "LightColor"]).unwrap();
    assert_eq!(at, junk.len());
    assert_eq!(entries.len(), 3);
    assert_eq!(
        entries
            .iter()
            .find_map(|e| match (e.name.as_str(), &e.value) {
                ("LightColor", PropValue::Struct { fields, .. }) => color_fields(fields),
                _ => None,
            }),
        Some([255, 128, 0])
    );
    // A required tag the stream lacks: no start qualifies.
    assert!(anchored_tags(&pkg, 1, DIRECTIONAL_ANCHOR, &["Radius"]).is_err());
}

#[test]
fn colours_are_linear_and_the_sun_shines_along_its_forward_axis() {
    assert_eq!(linear_color([255, 0, 255]), [1.0, 0.0, 1.0]);
    let mid = linear_color([128, 128, 128])[0];
    assert!((mid - 0.2195).abs() < 1e-3, "{mid}");
    let sun = Sun {
        path: "TheWorld.PersistentLevel.DominantDirectionalLight_0".into(),
        level: "Test_P".into(),
        rotation: Rotator::new(-16384, 0, 0),
        color: [1.0; 3],
        brightness: 2.0,
        tags_at: 0,
        light_guid: None,
    };
    // Pitched straight down: the light shines down, so the sun is straight up.
    let t = sun.toward();
    assert!(t[2] > 0.999 && t[0].abs() < 1e-6, "{t:?}");
}

#[test]
fn dynamic_light_validation_and_deterministic_selection() {
    // Rejects non-finite, non-positive radius/brightness, and invalid spot cones/directions.
    assert!(DynamicLight::point("P.Ok", [0.0, 0.0, 0.0], [1.0, 0.8, 0.5], 2.0, 400.0).is_valid());
    assert!(!DynamicLight::point("P.Nan", [f32::NAN, 0.0, 0.0], [1.0; 3], 1.0, 400.0).is_valid());
    assert!(!DynamicLight::point("P.ZeroR", [0.0; 3], [1.0; 3], 1.0, 0.0).is_valid());
    assert!(!DynamicLight::point("P.ZeroB", [0.0; 3], [1.0; 3], 0.0, 400.0).is_valid());
    assert!(DynamicLight::spot("S.Ok", [0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], 2.0, 500.0, 15.0, 40.0).is_valid());
    assert!(!DynamicLight::spot("S.ZeroDir", [0.0; 3], [0.0; 3], [1.0; 3], 2.0, 500.0, 15.0, 40.0).is_valid());
    assert!(!DynamicLight::spot("S.BadCone", [0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], 2.0, 500.0, 45.0, 30.0).is_valid());
    assert!(!DynamicLight::spot("S.WideCone", [0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], 2.0, 500.0, 0.0, 90.0).is_valid());

    // Small pool (<= max_lights): retains even small-radius valid lights, ordered deterministically by score then path.
    let small = vec![
        DynamicLight::point("L.B", [0.0; 3], [1.0; 3], 1.0, 80.0),
        DynamicLight::point("L.A", [0.0; 3], [1.0; 3], 1.0, 80.0),
        DynamicLight::point("L.Top", [10.0, 0.0, 0.0], [1.0; 3], 3.0, 100.0),
        DynamicLight::point("L.Invalid", [0.0; 3], [1.0; 3], -1.0, 100.0),
    ];
    let picked = select_dynamic_lights(&small, MAX_DYNAMIC_LIGHTS);
    let paths: Vec<&str> = picked.iter().map(|l| l.path.as_str()).collect();
    assert_eq!(paths, vec!["L.Top", "L.A", "L.B"]);

    // Oversized pool (> max_lights): applies spatial cell quota (2 per 1500 uu cell) and cap deterministically.
    let mut big = Vec::new();
    // 5 lights in the same cell (0,0,0): only top 2 survive the per-cell quota.
    for i in 0..5 {
        big.push(DynamicLight::point(
            format!("Cell0.L{i}"),
            [10.0 * i as f32, 0.0, 0.0],
            [1.0; 3],
            1.0 + i as f32,
            500.0,
        ));
    }
    // 2 lights in another cell (3000, 0, 0) plus one below threshold (radius 64 < 128).
    big.push(DynamicLight::point("Cell2.High", [3100.0, 0.0, 0.0], [1.0; 3], 10.0, 500.0));
    big.push(DynamicLight::point("Cell2.Low", [3100.0, 0.0, 0.0], [1.0; 3], 2.0, 500.0));
    big.push(DynamicLight::point("Cell3.Tiny", [6000.0, 0.0, 0.0], [1.0; 3], 50.0, 64.0));

    let capped = select_dynamic_lights(&big, 4);
    let cap_paths: Vec<&str> = capped.iter().map(|l| l.path.as_str()).collect();
    assert_eq!(cap_paths, vec!["Cell2.High", "Cell0.L4", "Cell0.L3", "Cell2.Low"]);
    // Permutation invariance: reversed input yields identical ordering.
    big.reverse();
    let capped_rev = select_dynamic_lights(&big, 4);
    assert_eq!(capped, capped_rev);
}

#[test]
fn post_process_settings_sanitizes_and_selects_highest_priority_unbound_volume() {
    let bad = PostProcessSettings {
        source: "Test:WorldInfo_0".into(),
        b_unbound: true,
        priority: f32::NAN,
        enable_bloom: true,
        bloom_scale: -3.0,
        bloom_threshold: f32::INFINITY,
        bloom_tint: [f32::NAN, 99.0, -1.0],
        tonemapper_scale: f32::NEG_INFINITY,
        desaturation: 2.5,
        shadows: [-2.0, f32::NAN, 3.0],
        mid_tones: [0.0, 1.0, 99.0],
        high_lights: [f32::NAN, 0.1, 10.0],
        colorize: [0.1, f32::NAN, 5.0],
        rim_shader_color: Some([f32::NAN, 0.5, 1.0]),
        has_explicit_settings: true,
        color_grading_lut: Some("Tex.Lut".into()),
        color_grading_lut_holder: None,
    };
    let s = bad.sanitized();
    assert_eq!(s.priority, 0.0);
    assert_eq!(s.bloom_scale, 0.0);
    assert_eq!(s.bloom_threshold, 1.0);
    assert_eq!(s.bloom_tint, [1.0, 4.0, 0.0]);
    assert_eq!(s.tonemapper_scale, 1.0);
    assert_eq!(s.desaturation, 1.0);
    assert_eq!(s.shadows, [-0.5, 0.0, 0.5]);
    assert_eq!(s.mid_tones, [0.25, 1.0, 4.0]);
    assert_eq!(s.high_lights, [1.0, 0.25, 4.0]);
    assert_eq!(s.colorize, [0.5, 1.0, 1.5]);
    assert_eq!(s.rim_shader_color, None);
    assert!(s.has_explicit_settings);
    assert!(s.summary().contains("Tex.Lut"));

    // Selection prefers highest-priority unbound PostProcessVolume over bounded volumes and WorldInfo,
    // while inheriting WorldInfo's LUT when the winning volume has none.
    let wi = PostProcessSettings {
        source: "Test:WorldInfo_0".into(),
        b_unbound: true,
        priority: 0.0,
        bloom_scale: 0.5,
        has_explicit_settings: true,
        color_grading_lut: Some("Tex.WorldLut".into()),
        ..Default::default()
    };
    let bounded_high = PostProcessSettings {
        source: "Test:PostProcessVolume_Local".into(),
        b_unbound: false,
        priority: 100.0,
        bloom_scale: 3.0,
        ..Default::default()
    };
    let unbound_low = PostProcessSettings {
        source: "Test:PostProcessVolume_UnboundLow".into(),
        b_unbound: true,
        priority: 1.0,
        bloom_scale: 0.8,
        ..Default::default()
    };
    let unbound_high = PostProcessSettings {
        source: "Test:PostProcessVolume_UnboundHigh".into(),
        b_unbound: true,
        priority: 5.0,
        bloom_scale: 1.25,
        color_grading_lut: None,
        ..Default::default()
    };
    let picked = select_global_post_process(
        Some(wi.clone()),
        &[bounded_high.clone(), unbound_low, unbound_high],
    )
    .unwrap();
    assert_eq!(picked.source, "Test:PostProcessVolume_UnboundHigh");
    assert_eq!(picked.bloom_scale, 1.25);
    assert_eq!(picked.color_grading_lut.as_deref(), Some("Tex.WorldLut"));

    // With only bounded volumes, WorldInfo default wins when it has explicit settings.
    let fallback = select_global_post_process(Some(wi), &[bounded_high]).unwrap();
    assert_eq!(fallback.source, "Test:WorldInfo_0");
}

#[test]
fn select_global_post_process_prefers_highest_priority_and_tiebreaks_to_light_level_when_world_info_empty() {
    // Empty WorldInfo (as in Glacial_P / SouthernShelf_P / Ice_P): among explicit PostProcessVolumes,
    // highest finite `priority` wins (matching UE3 PostProcessVolume.Priority semantics, confirmed
    // live on Glacial_P where priority 1.0 persistent volume overrides priority 0.0 *_Light volume),
    // with `*_Light` breaking equal-priority ties.
    let empty_wi = PostProcessSettings {
        source: "SynthSnow_P:TheWorld.PersistentLevel.WorldInfo_0".into(),
        b_unbound: true,
        priority: 0.0,
        has_explicit_settings: false,
        color_grading_lut: Some("Tex.InheritedLut".into()),
        ..Default::default()
    };
    let non_light_prio0 = PostProcessSettings {
        source: "SynthSnow_P:TheWorld.PersistentLevel.PostProcessVolume_Base".into(),
        b_unbound: false,
        priority: 0.0,
        mid_tones: [0.9, 0.9, 0.9],
        has_explicit_settings: true,
        ..Default::default()
    };
    let persistent_prio1 = PostProcessSettings {
        source: "SynthSnow_P:TheWorld.PersistentLevel.PostProcessVolume_0".into(),
        b_unbound: false,
        priority: 1.0,
        desaturation: 0.0,
        mid_tones: [1.0, 1.0, 0.8],
        bloom_scale: 0.4,
        has_explicit_settings: true,
        ..Default::default()
    };
    let light_prio0 = PostProcessSettings {
        source: "SynthSnow_Light:TheWorld.PersistentLevel.PostProcessVolume_0".into(),
        b_unbound: false,
        priority: 0.0,
        mid_tones: [1.0, 0.8, 0.6],
        high_lights: [1.05, 1.05, 1.0],
        desaturation: 0.05,
        bloom_scale: 0.5,
        colorize: [0.95, 1.0, 1.08],
        rim_shader_color: Some([0.47, 0.586, 0.828]),
        has_explicit_settings: true,
        ..Default::default()
    };
    let nan_prio = PostProcessSettings {
        source: "SynthSnow_Light:TheWorld.PersistentLevel.PostProcessVolume_Nan".into(),
        b_unbound: false,
        priority: f32::NAN,
        has_explicit_settings: true,
        ..Default::default()
    };

    // 1. Higher priority (1.0) persistent volume beats priority 0.0 *_Light volume and NaN volume,
    //    and inherits WorldInfo's LUT.
    let picked_high = select_global_post_process(
        Some(empty_wi.clone()),
        &[light_prio0.clone(), nan_prio.clone(), persistent_prio1.clone()],
    )
    .expect("should pick priority 1.0 persistent volume");
    assert_eq!(picked_high.source, persistent_prio1.source);
    assert_eq!(picked_high.priority, 1.0);
    assert_eq!(picked_high.desaturation, 0.0);
    assert_eq!(picked_high.mid_tones, [1.0, 1.0, 0.8]);
    assert_eq!(picked_high.color_grading_lut.as_deref(), Some("Tex.InheritedLut"));

    // 2. Equal priority (0.0 vs 0.0): `*_Light` sublevel volume wins the tie-breaker.
    let picked_tie = select_global_post_process(
        Some(empty_wi.clone()),
        &[non_light_prio0.clone(), light_prio0.clone(), nan_prio],
    )
    .expect("should tie-break equal priority in favor of *_Light volume");
    assert_eq!(picked_tie.source, light_prio0.source);
    assert_eq!(picked_tie.mid_tones, [1.0, 0.8, 0.6]);
    assert_eq!(picked_tie.colorize, [0.95, 1.0, 1.08]);
    assert_eq!(picked_tie.rim_shader_color, Some([0.47, 0.586, 0.828]));
    assert_eq!(picked_tie.color_grading_lut.as_deref(), Some("Tex.InheritedLut"));

    // 3. Explicit settings always beat empty volumes regardless of priority.
    let empty_high_prio = PostProcessSettings {
        source: "SynthSnow_P:TheWorld.PersistentLevel.PostProcessVolume_Empty".into(),
        b_unbound: false,
        priority: 99.0,
        has_explicit_settings: false,
        ..Default::default()
    };
    let picked_explicit = select_global_post_process(
        Some(empty_wi),
        &[empty_high_prio, non_light_prio0.clone()],
    )
    .expect("explicit volume must beat empty higher-priority volume");
    assert_eq!(picked_explicit.source, non_light_prio0.source);

    // 4. Explicit WorldInfo (like Sanctuary_P:WorldInfo_2) still wins over bounded volumes.
    let explicit_wi = PostProcessSettings {
        source: "SynthTown_P:TheWorld.PersistentLevel.WorldInfo_2".into(),
        b_unbound: true,
        priority: 0.0,
        has_explicit_settings: true,
        shadows: [0.025, 0.025, 0.025],
        ..Default::default()
    };
    let picked_town =
        select_global_post_process(Some(explicit_wi.clone()), &[persistent_prio1, light_prio0]).unwrap();
    assert_eq!(picked_town.source, explicit_wi.source);
    assert_eq!(picked_town.shadows, [0.025, 0.025, 0.025]);
}

#[test]
fn decodes_exponential_height_fog_skips_disabled_and_parses_colorize_and_rim() {
    use crate::scene::{Scene, SceneAssets, SceneLevel};
    use ow_core::{PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{PackageBuilder, container};

    fn linear_color_bytes(r: f32, g: f32, b: f32, a: f32) -> [u8; 16] {
        let mut out = [0u8; 16];
        out[0..4].copy_from_slice(&r.to_le_bytes());
        out[4..8].copy_from_slice(&g.to_le_bytes());
        out[8..12].copy_from_slice(&b.to_le_bytes());
        out[12..16].copy_from_slice(&a.to_le_bytes());
        out
    }

    fn vec3_bytes(x: f32, y: f32, z: f32) -> [u8; 12] {
        let mut out = [0u8; 12];
        out[0..4].copy_from_slice(&x.to_le_bytes());
        out[4..8].copy_from_slice(&y.to_le_bytes());
        out[8..12].copy_from_slice(&z.to_le_bytes());
        out
    }

    // Helper to build a synthetic package with ExponentialHeightFogComponent, optional HeightFogComponent,
    // empty WorldInfo, and bounded PostProcessVolume carrying Scene_Colorize and RimShader_Color.
    let build_pkg = |exp_enabled: bool, include_height_fog: bool, use_opposite_color: bool| -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_exp_fog = b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFogComponent");
        let cls_hf = b.add_import("Core", "Class", pkg_engine, "HeightFogComponent");
        let cls_wi = b.add_import("Core", "Class", pkg_engine, "WorldInfo");
        let cls_ppv = b.add_import("Core", "Class", pkg_engine, "PostProcessVolume");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        // 1. ExponentialHeightFogComponent (either enabled or disabled)
        let mut exp_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        exp_pay.extend(b.bool_tag("bEnabled", exp_enabled));
        exp_pay.extend(b.float_tag("FogDensity", 0.012));
        exp_pay.extend(b.float_tag("FogHeight", 1_450.0));
        exp_pay.extend(b.float_tag("FogHeightFalloff", 0.25));
        exp_pay.extend(b.float_tag("FogMaxOpacity", 0.78));
        exp_pay.extend(b.float_tag("StartDistance", 320.0));
        if use_opposite_color {
            exp_pay.extend(b.struct_tag(
                "OppositeLightColor",
                "LinearColor",
                &linear_color_bytes(0.22, 0.34, 0.52, 1.0),
            ));
        } else {
            exp_pay.extend(b.struct_tag(
                "LightInscatteringColor",
                "LinearColor",
                &linear_color_bytes(0.40, 0.62, 0.88, 1.0),
            ));
        }
        exp_pay.extend(b.none());
        let exp_fog = b.add_export(cls_exp_fog, "ExponentialHeightFogComponent_0", exp_pay);
        b.set_outer(exp_fog, pers);

        // 2. Optional enabled HeightFogComponent
        if include_height_fog {
            let mut hf_pay = vec![0u8; PropertyPrefix::Component.bytes()];
            hf_pay.extend(b.bool_tag("bEnabled", true));
            hf_pay.extend(b.float_tag("Height", 9_836.0));
            hf_pay.extend(b.float_tag("Density", 2e-5));
            hf_pay.extend(b.float_tag("LightBrightness", 2.0));
            hf_pay.extend(b.float_tag("StartDistance", 4_000.0));
            // FColor bytes are B, G, R, A.
            hf_pay.extend(b.struct_tag("LightColor", "Color", &[251, 200, 166, 255]));
            hf_pay.extend(b.none());
            let hf = b.add_export(cls_hf, "HeightFogComponent_0", hf_pay);
            b.set_outer(hf, pers);
        }

        // 3. Empty WorldInfo_0 (empty DefaultPostProcessSettings -> has_explicit_settings == false)
        let mut wi_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        let empty_struct = b.none();
        wi_pay.extend(b.struct_tag("DefaultPostProcessSettings", "PostProcessSettings", &empty_struct));
        wi_pay.extend(b.none());
        let wi = b.add_export(cls_wi, "WorldInfo_0", wi_pay);
        b.set_outer(wi, pers);

        // 4. Bounded PostProcessVolume_0 with Scene_MidTones, Scene_Colorize, and RimShader_Color
        let mut pp_inner = Vec::new();
        pp_inner.extend(b.float_tag("Bloom_Scale", 0.5));
        pp_inner.extend(b.float_tag("Scene_Desaturation", 0.05));
        pp_inner.extend(b.struct_tag("Scene_MidTones", "Vector", &vec3_bytes(1.0, 0.8, 0.6)));
        pp_inner.extend(b.struct_tag("Scene_Colorize", "Vector", &vec3_bytes(0.92, 1.0, 1.12)));
        pp_inner.extend(b.struct_tag(
            "RimShader_Color",
            "LinearColor",
            &linear_color_bytes(0.47, 0.586, 0.828, 1.0),
        ));
        pp_inner.extend(b.none());

        let mut ppv_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
        ppv_pay.extend(b.bool_tag("bEnabled", true));
        ppv_pay.extend(b.float_tag("Priority", 0.0));
        ppv_pay.extend(b.struct_tag("Settings", "PostProcessSettings", &pp_inner));
        ppv_pay.extend(b.none());
        let ppv = b.add_export(cls_ppv, "PostProcessVolume_0", ppv_pay);
        b.set_outer(ppv, pers);

        container(&b.build(), 0x20000)
    };

    let run_case = |tag: &str, level_name: &str, bytes: &[u8]| -> SceneLights {
        let dir = std::env::temp_dir().join(format!(
            "ow_parity_a_fog_pp_{tag}_{}",
            std::process::id()
        ));
        let fname = format!("{level_name}.upk");
        let files: Vec<(&str, &[u8])> = vec![(&fname, bytes)];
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
            .load(&PackageName::parse(level_name).unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty(level_name, SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: level_name.into(),
            package: pkg_id,
        });
        let extracted = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);
        extracted
    };

    // Case A: Enabled ExponentialHeightFogComponent using LightInscatteringColor.
    let case_a = run_case("exp_on", "SynthCavern_Light", &build_pkg(true, false, false));
    assert!(case_a.errors.is_empty(), "{:?}", case_a.errors);
    let fog_a = case_a.height_fog.expect("enabled ExponentialHeightFogComponent");
    assert!(fog_a.is_exponential);
    assert!((fog_a.density - 0.012).abs() < 1e-6);
    assert!((fog_a.height - 1_450.0).abs() < 1e-4);
    assert_eq!(fog_a.height_falloff, Some(0.25));
    assert_eq!(fog_a.max_opacity, Some(0.78));
    assert_eq!(fog_a.start_distance, 320.0);
    assert!((fog_a.color[0] - 0.40).abs() < 1e-5 && (fog_a.color[2] - 0.88).abs() < 1e-5);

    // PostProcessVolume selected over empty WorldInfo_0, with Scene_Colorize & RimShader_Color decoded.
    let pp_a = case_a.post_process.expect("selected post process");
    assert!(pp_a.source.contains("PostProcessVolume_0"), "{}", pp_a.source);
    assert!(pp_a.has_explicit_settings);
    assert_eq!(pp_a.mid_tones, [1.0, 0.8, 0.6]);
    assert_eq!(pp_a.colorize, [0.92, 1.0, 1.12]);
    assert_eq!(pp_a.rim_shader_color, Some([0.47, 0.586, 0.828]));

    // Case B: Enabled ExponentialHeightFogComponent falling back to OppositeLightColor.
    let case_b = run_case("exp_opp", "SynthFridge_Light", &build_pkg(true, false, true));
    let fog_b = case_b.height_fog.expect("OppositeLightColor fallback");
    assert!(fog_b.is_exponential);
    assert!((fog_b.color[0] - 0.22).abs() < 1e-5 && (fog_b.color[2] - 0.52).abs() < 1e-5);

    // Case C: Disabled ExponentialHeightFogComponent skipped so enabled HeightFogComponent wins
    // (mirrors Glacial_Light / SouthernShelf_Light / Ice_Light).
    let case_c = run_case("exp_off_hf_on", "SynthGlacial_Light", &build_pkg(false, true, false));
    let fog_c = case_c.height_fog.expect("enabled HeightFogComponent");
    assert!(!fog_c.is_exponential);
    assert_eq!(fog_c.height_falloff, None);
    assert_eq!(fog_c.max_opacity, None);
    assert!((fog_c.density - 2e-5).abs() < 1e-8);
    assert_eq!(fog_c.brightness, 2.0);
    assert_eq!(fog_c.start_distance, 4_000.0);
}

#[test]
fn collects_multi_layer_height_fogs_kismet_toggled_persistent_fog_and_sky_light_toggleable() {
    use crate::scene::{Scene, SceneAssets, SceneLevel};
    use ow_core::{PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
    use ow_package::testkit::{PackageBuilder, container};

    // Persistent level: disabled HeightFog_0.HeightFogComponent_0 (Density = 0.0003, Start = 0)
    // + Kismet SeqAct_Toggle + SeqVar_Object pointing to HeightFog_0
    // + SkyLightToggleable_0.SkyLightComponent_0.
    let build_persistent = |include_kismet_toggle: bool, include_fog_ref: bool| -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_hf_actor = b.add_import("Core", "Class", pkg_engine, "HeightFog");
        let cls_hf_comp = b.add_import("Core", "Class", pkg_engine, "HeightFogComponent");
        let cls_sky_actor = b.add_import("Core", "Class", pkg_engine, "SkyLightToggleable");
        let cls_sky_comp = b.add_import("Core", "Class", pkg_engine, "SkyLightComponent");
        let cls_toggle = b.add_import("Core", "Class", pkg_engine, "SeqAct_Toggle");
        let cls_seq_var = b.add_import("Core", "Class", pkg_engine, "SeqVar_Object");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        let hf_actor = b.add_export(cls_hf_actor, "HeightFog_0", vec![0u8; 8]);
        b.set_outer(hf_actor, pers);

        let mut hf_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        hf_pay.extend(b.bool_tag("bEnabled", false));
        hf_pay.extend(b.float_tag("Height", 1_500.0));
        hf_pay.extend(b.float_tag("Density", 0.000_3));
        hf_pay.extend(b.float_tag("LightBrightness", 1.0));
        hf_pay.extend(b.float_tag("StartDistance", 0.0));
        // FColor bytes are B, G, R, A.
        hf_pay.extend(b.struct_tag("LightColor", "Color", &[250, 150, 90, 255]));
        hf_pay.extend(b.none());
        let hf_comp = b.add_export(cls_hf_comp, "HeightFogComponent_0", hf_pay);
        b.set_outer(hf_comp, hf_actor);

        let sky_actor = b.add_export(cls_sky_actor, "SkyLightToggleable_0", vec![0u8; 8]);
        b.set_outer(sky_actor, pers);
        let mut sky_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        sky_pay.extend(b.float_tag("Brightness", 0.85));
        sky_pay.extend(b.struct_tag("LightColor", "Color", &[240, 210, 180, 255]));
        sky_pay.extend(b.float_tag("LowerBrightness", 0.12));
        sky_pay.extend(b.struct_tag("LowerColor", "Color", &[220, 160, 100, 255]));
        sky_pay.extend(b.none());
        let sky_comp = b.add_export(cls_sky_comp, "SkyLightComponent_0", sky_pay);
        b.set_outer(sky_comp, sky_actor);

        if include_kismet_toggle {
            let mut tog_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            tog_pay.extend(b.none());
            let tog = b.add_export(cls_toggle, "SeqAct_Toggle_0", tog_pay);
            b.set_outer(tog, pers);
        }
        if include_fog_ref {
            let mut var_pay = vec![0u8; PropertyPrefix::Ordinary.bytes()];
            var_pay.extend(b.object_tag("ObjValue", hf_actor));
            var_pay.extend(b.none());
            let var = b.add_export(cls_seq_var, "SeqVar_Object_0", var_pay);
            b.set_outer(var, pers);
        }

        container(&b.build(), 0x20000)
    };

    // Streaming lighting sublevel with an enabled high/far HeightFogComponent.
    let build_light_sublevel = || -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
        let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
        let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
        let cls_hf_comp = b.add_import("Core", "Class", pkg_engine, "HeightFogComponent");

        let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
        let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
        b.set_outer(pers, world);

        let mut hf_pay = vec![0u8; PropertyPrefix::Component.bytes()];
        hf_pay.extend(b.bool_tag("bEnabled", true));
        hf_pay.extend(b.float_tag("Height", 2_800.0));
        hf_pay.extend(b.float_tag("Density", 2e-5));
        hf_pay.extend(b.float_tag("LightBrightness", 2.0));
        hf_pay.extend(b.float_tag("StartDistance", 4_000.0));
        hf_pay.extend(b.struct_tag("LightColor", "Color", &[251, 200, 166, 255]));
        hf_pay.extend(b.none());
        let hf_comp = b.add_export(cls_hf_comp, "HeightFogComponent_0", hf_pay);
        b.set_outer(hf_comp, pers);

        container(&b.build(), 0x20000)
    };

    let run = |tag: &str, with_toggle: bool, with_fog_ref: bool| -> SceneLights {
        let dir = std::env::temp_dir().join(format!("ow_multifog_{tag}_{}", std::process::id()));
        let p_bytes = build_persistent(with_toggle, with_fog_ref);
        let l_bytes = build_light_sublevel();
        let files: Vec<(&str, &[u8])> = vec![
            ("SynthSnow_P.upk", &p_bytes),
            ("SynthSnow_Light.upk", &l_bytes),
        ];
        let mut defs = DefStore::from_synthetic(
            &dir,
            &files,
            IdentityPolicy::FirstInScanOrder,
            ParityMode::Off,
        )
        .expect("synthetic DefStore");
        let p_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthSnow_P").unwrap())
            .unwrap();
        let l_id = defs
            .code_mut()
            .1
            .load(&PackageName::parse("SynthSnow_Light").unwrap())
            .unwrap();
        let mut space = ObjectSpace::new();
        let mut scene = Scene::empty("SynthSnow_P", SceneAssets::new(&dir));
        scene.levels.push(SceneLevel {
            name: "SynthSnow_P".into(),
            package: p_id,
        });
        scene.levels.push(SceneLevel {
            name: "SynthSnow_Light".into(),
            package: l_id,
        });
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let _ = std::fs::remove_dir_all(&dir);
        lights
    };

    // With Kismet toggle + explicit HeightFog reference: BOTH layers are collected.
    let dual = run("with_toggle", true, true);
    assert!(dual.errors.is_empty(), "{:?}", dual.errors);
    assert_eq!(dual.height_fogs.len(), 2);
    assert!(dual.height_fogs[0].kismet_activated);
    assert_eq!(dual.height_fogs[0].level, "SynthSnow_P");
    assert_eq!(dual.height_fogs[0].start_distance, 0.0);
    assert!((dual.height_fogs[0].density - 0.000_3).abs() < 1e-7);
    assert!(!dual.height_fogs[1].kismet_activated);
    assert_eq!(dual.height_fogs[1].level, "SynthSnow_Light");
    assert_eq!(dual.height_fogs[1].start_distance, 4_000.0);
    assert_eq!(dual.height_fog.as_ref(), Some(&dual.height_fogs[0]));

    // SkyLightToggleable decoded cleanly from the persistent level.
    let sky = dual.sky.expect("SkyLightToggleable component decoded");
    assert!(sky.path.contains("SkyLightToggleable_0"), "{}", sky.path);
    assert!((sky.brightness - 0.85).abs() < 1e-5);
    assert!((sky.lower_brightness - 0.12).abs() < 1e-5);
    assert!(sky.lower_color[2] > sky.lower_color[0], "{:?}", sky.lower_color);

    // Unrelated SeqAct_Toggle WITHOUT a HeightFog target ref: disabled persistent HeightFog stays excluded!
    let unrelated = run("unrelated_toggle", true, false);
    assert_eq!(unrelated.height_fogs.len(), 1);
    assert_eq!(unrelated.height_fogs[0].level, "SynthSnow_Light");
    assert!(!unrelated.height_fogs[0].kismet_activated);

    // Without Kismet toggle: disabled persistent HeightFog stays excluded; only enabled sublevel fog survives.
    let single = run("no_toggle", false, false);
    assert_eq!(single.height_fogs.len(), 1);
    assert_eq!(single.height_fogs[0].level, "SynthSnow_Light");
    assert!(!single.height_fogs[0].kismet_activated);
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT)"]
fn sanctuary_decodes_post_process_and_height_fog_height() {
    use ow_core::{PackageName, ParityMode};
    use ow_defs::identity::IdentityPolicy;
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
    let assets = crate::scene::SceneAssets::new(install.cooked.clone());
    let name = PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("scene");
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let pp = lights.post_process.as_ref().expect("Sanctuary post_process");
    println!("ACTIVE PP: {}", pp.summary());
    println!("ACTIVE PP FULL: {pp:?}");
    println!("ALL VOLUMES ({}):", lights.post_process_volumes.len());
    for v in &lights.post_process_volumes {
        println!("  {}", v.summary());
    }
    if let Some(hf) = &lights.height_fog {
        println!("HEIGHT FOG: height={} density={} start={} ext={}", hf.height, hf.density, hf.start_distance, hf.extinction_distance);
    }
    let lut = decode_color_grading_lut(&defs, &scene, pp);
    match &lut {
        Ok(Some(tex)) => {
            let (w, h) = tex.mips.first().map_or((0, 0), |m| (m.width, m.height));
            println!("LUT DECODED: {w}x{h} mips={}", tex.mips.len());
        }
        Ok(None) => println!("LUT DECODED: none"),
        Err(e) => println!("LUT ERROR: {e}"),
    }
    assert!(pp.bloom_scale.is_finite());
    assert!(pp.bloom_threshold.is_finite());
    assert!(pp.tonemapper_scale.is_finite());
    assert!(lights.height_fog.as_ref().is_some_and(|hf| hf.height.is_finite()));
}
