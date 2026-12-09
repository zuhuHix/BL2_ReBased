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
    assert!(s.summary().contains("Tex.Lut"));

    // Selection prefers highest-priority unbound PostProcessVolume over bounded volumes and WorldInfo,
    // while inheriting WorldInfo's LUT when the winning volume has none.
    let wi = PostProcessSettings {
        source: "Test:WorldInfo_0".into(),
        b_unbound: true,
        priority: 0.0,
        bloom_scale: 0.5,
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

    // With only bounded volumes, WorldInfo default wins.
    let fallback = select_global_post_process(Some(wi), &[bounded_high]).unwrap();
    assert_eq!(fallback.source, "Test:WorldInfo_0");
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
