//! Wave 39 pure-CPU verification for cooked `ExponentialHeightFogComponent`
//! `OppositeLightColor`, `OppositeLightBrightness`, and `LightTerminatorAngle`
//! extraction and sun-vs-opposite horizon fog blending on `HeightFog`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//! Zero `wgpu`, zero raw trig outside `ow_core::num`, zero N6 float formatters,
//! zero forbidden literals, synthetic fixtures only for CI tests; the 5-map
//! real-install audit is strictly `#[ignore = "requires local BL2 install"]`.

use ow_core::{PackageName, ParityMode};
use ow_defs::DefStore;
use ow_defs::identity::IdentityPolicy;
use ow_host::lighting::{HeightFog, SceneLights};
use ow_host::scene::{Scene, SceneAssets, SceneLevel};
use ow_object::heap::ObjectSpace;
use ow_object::prefix::PropertyPrefix;
use ow_package::testkit::{PackageBuilder, container};

fn linear_color_bytes(r: f32, g: f32, b: f32, a: f32) -> [u8; 16] {
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&r.to_le_bytes());
    out[4..8].copy_from_slice(&g.to_le_bytes());
    out[8..12].copy_from_slice(&b.to_le_bytes());
    out[12..16].copy_from_slice(&a.to_le_bytes());
    out
}

fn decode_single_exp_fog_package(tag_stem: &str, comp_payload: Vec<u8>) -> SceneLights {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_exp_actor = b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFog");
    let cls_exp_comp =
        b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFogComponent");

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    let mut actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    actor_pay.extend(b.bool_tag("bEnabled", true));
    actor_pay.extend(b.none());
    let exp_actor = b.add_export(cls_exp_actor, "ExponentialHeightFog_0", actor_pay);
    b.set_outer(exp_actor, pers);

    let exp_comp = b.add_export(cls_exp_comp, "ExponentialHeightFogComponent_0", comp_payload);
    b.set_outer(exp_comp, exp_actor);

    let bytes = container(&b.build(), 0x20000);
    let pkg_file = format!("{tag_stem}.upk");
    let dir = std::env::temp_dir().join(format!(
        "ow_w39_opp_fog_{}_{}",
        tag_stem,
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    let files: Vec<(&str, &[u8])> = vec![(pkg_file.as_str(), &bytes)];
    let mut defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap_or_else(|e| panic!("DefStore::from_synthetic failed: {e}"));
    let pkg_name = PackageName::parse(tag_stem)
        .unwrap_or_else(|e| panic!("PackageName::parse failed: {e}"));
    let pkg_id = defs
        .code_mut()
        .1
        .load(&pkg_name)
        .unwrap_or_else(|e| panic!("package load failed: {e}"));
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty(tag_stem, SceneAssets::new(&dir));
    scene.levels.push(SceneLevel {
        name: tag_stem.to_string(),
        package: pkg_id,
    });
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);
    lights
}

#[test]
fn exp_fog_decodes_both_inscattering_and_opposite_light_properties() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let mut comp_pay = vec![0u8; PropertyPrefix::Component.bytes()];
    comp_pay.extend(b.bool_tag("bEnabled", true));
    comp_pay.extend(b.float_tag("FogDensity", 0.012));
    comp_pay.extend(b.float_tag("FogHeight", 1200.0));
    comp_pay.extend(b.float_tag("FogHeightFalloff", 0.25));
    comp_pay.extend(b.float_tag("FogMaxOpacity", 0.85));
    comp_pay.extend(b.float_tag("StartDistance", 400.0));
    // Warm sunward inscattering colour (LinearColor)
    comp_pay.extend(b.struct_tag(
        "LightInscatteringColor",
        "LinearColor",
        &linear_color_bytes(0.95, 0.72, 0.38, 1.0),
    ));
    comp_pay.extend(b.float_tag("LightInscatteringBrightness", 1.5));
    // Cold anti-sun opposite colour (LinearColor) + brightness + terminator angle
    comp_pay.extend(b.struct_tag(
        "OppositeLightColor",
        "LinearColor",
        &linear_color_bytes(0.18, 0.34, 0.76, 1.0),
    ));
    comp_pay.extend(b.float_tag("OppositeLightBrightness", 0.75));
    comp_pay.extend(b.float_tag("LightTerminatorAngle", 60.0));
    comp_pay.extend(b.none());

    // Build full package using the same name table for component payload.
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_exp_actor = b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFog");
    let cls_exp_comp =
        b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFogComponent");

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    let mut actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    actor_pay.extend(b.bool_tag("bEnabled", true));
    actor_pay.extend(b.none());
    let exp_actor = b.add_export(cls_exp_actor, "ExponentialHeightFog_0", actor_pay);
    b.set_outer(exp_actor, pers);

    let exp_comp = b.add_export(cls_exp_comp, "ExponentialHeightFogComponent_0", comp_pay);
    b.set_outer(exp_comp, exp_actor);

    let bytes = container(&b.build(), 0x20000);
    let dir = std::env::temp_dir().join(format!("ow_w39_both_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: Vec<(&str, &[u8])> = vec![("SynthW39Both_P.upk", &bytes)];
    let mut defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap_or_else(|e| panic!("DefStore::from_synthetic failed: {e}"));
    let pkg_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("SynthW39Both_P").unwrap_or_else(|e| panic!("{e}")))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("SynthW39Both_P", SceneAssets::new(&dir));
    scene.levels.push(SceneLevel {
        name: "SynthW39Both_P".into(),
        package: pkg_id,
    });
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);

    let audit = lights.audit_summary();
    assert!(audit.all_invariants_ok, "audit failed: {audit:?}");
    let active = lights.active_height_fogs();
    assert_eq!(active.len(), 1, "expected 1 active exp fog: {active:?}");
    let hf = &active[0];
    assert!(hf.is_exponential);
    assert!((hf.color[0] - 0.95).abs() < 1e-5);
    assert!((hf.color[1] - 0.72).abs() < 1e-5);
    assert!((hf.color[2] - 0.38).abs() < 1e-5);
    assert!((hf.brightness - 1.5).abs() < 1e-5);

    let opp = hf
        .opposite_color
        .unwrap_or_else(|| panic!("OppositeLightColor was dropped!"));
    assert!((opp[0] - 0.18).abs() < 1e-5);
    assert!((opp[1] - 0.34).abs() < 1e-5);
    assert!((opp[2] - 0.76).abs() < 1e-5);
    assert_eq!(hf.opposite_brightness, Some(0.75));
    assert_eq!(hf.light_terminator_angle, Some(60.0));

    // Resolved opposite fog colour scales by opposite_brightness / brightness = 0.75 / 1.5 = 0.5.
    let resolved = hf.resolved_opposite_fog_color();
    assert!((resolved[0] - 0.09).abs() < 1e-5);
    assert!((resolved[1] - 0.17).abs() < 1e-5);
    assert!((resolved[2] - 0.38).abs() < 1e-5);
}

#[test]
fn exp_fog_decodes_opposite_only_without_inscattering() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_exp_actor = b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFog");
    let cls_exp_comp =
        b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFogComponent");

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    let mut actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    actor_pay.extend(b.bool_tag("bEnabled", true));
    actor_pay.extend(b.none());
    let exp_actor = b.add_export(cls_exp_actor, "ExponentialHeightFog_0", actor_pay);
    b.set_outer(exp_actor, pers);

    let mut comp_pay = vec![0u8; PropertyPrefix::Component.bytes()];
    comp_pay.extend(b.float_tag("FogDensity", 0.01));
    // FColor (B, G, R, A) = (255, 128, 64, 255) -> linear RGB
    comp_pay.extend(b.struct_tag("OppositeLightColor", "Color", &[255, 128, 64, 255]));
    comp_pay.extend(b.float_tag("OppositeLightBrightness", 0.6));
    comp_pay.extend(b.float_tag("LightTerminatorAngle", 90.0));
    comp_pay.extend(b.none());
    let exp_comp = b.add_export(cls_exp_comp, "ExponentialHeightFogComponent_0", comp_pay);
    b.set_outer(exp_comp, exp_actor);

    let bytes = container(&b.build(), 0x20000);
    let dir = std::env::temp_dir().join(format!("ow_w39_opponly_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: Vec<(&str, &[u8])> = vec![("SynthW39OppOnly_P.upk", &bytes)];
    let mut defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let pkg_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("SynthW39OppOnly_P").unwrap_or_else(|e| panic!("{e}")))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("SynthW39OppOnly_P", SceneAssets::new(&dir));
    scene.levels.push(SceneLevel {
        name: "SynthW39OppOnly_P".into(),
        package: pkg_id,
    });
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);

    let active = lights.active_height_fogs();
    assert_eq!(active.len(), 1);
    let hf = &active[0];
    assert_eq!(hf.opposite_color, Some(hf.color));
    assert_eq!(hf.opposite_brightness, Some(0.6));
    assert!((hf.brightness - 0.6).abs() < 1e-5);
    assert_eq!(hf.light_terminator_angle, Some(90.0));
    // Blue channel dominates red channel (B=255 vs R=64).
    assert!(hf.color[2] > hf.color[0]);
}

#[test]
fn sun_vs_opposite_blend_monotonic_and_terminator_angle_shifts_split() {
    let mut hf = HeightFog::default();
    hf.color = [1.0, 0.70, 0.30]; // warm sunward
    hf.brightness = 1.0;
    hf.opposite_color = Some([0.15, 0.35, 0.85]); // cold anti-sun
    hf.opposite_brightness = Some(1.0);
    hf.light_terminator_angle = Some(90.0); // cos(90 deg) == 0.0

    // Extremes hit exact sunward and anti-sun colours.
    let at_sun = hf.sun_vs_opposite_blend(1.0);
    let at_opp = hf.sun_vs_opposite_blend(-1.0);
    let at_mid = hf.sun_vs_opposite_blend(0.0);
    for c in 0..3 {
        assert!((at_sun[c] - hf.color[c]).abs() < 1e-5);
        assert!((at_opp[c] - hf.resolved_opposite_fog_color()[c]).abs() < 1e-5);
        let expected_mid = 0.5 * (hf.color[c] + hf.resolved_opposite_fog_color()[c]);
        assert!((at_mid[c] - expected_mid).abs() < 1e-4);
    }

    // Monotonicity across cos_sun_angle in [-1.0, 1.0]: red rises, blue falls toward sun.
    let mut prev = hf.sun_vs_opposite_blend(-1.0);
    for step in -20..=20 {
        let cos_a = (step as f32) / 20.0;
        let cur = hf.sun_vs_opposite_blend(cos_a);
        assert!(cur.iter().all(|v| v.is_finite() && *v >= 0.0));
        assert!(cur[0] + 1e-6 >= prev[0], "R not monotonic at cos={cos_a}");
        assert!(cur[2] <= prev[2] + 1e-6, "B not monotonic at cos={cos_a}");
        prev = cur;
    }

    // Terminator angle shifts the split at cos_sun_angle = 0.0 (90 degrees from sun):
    // - angle = 30 deg -> cos_term ~ 0.866 -> at cos=0.0 we are deep in anti-sun side.
    // - angle = 150 deg -> cos_term ~ -0.866 -> at cos=0.0 we are deep in sunward side.
    let mut hf_narrow = hf.clone();
    hf_narrow.light_terminator_angle = Some(30.0);
    let narrow_at_90 = hf_narrow.sun_vs_opposite_blend(0.0);
    assert!((narrow_at_90[2] - 0.85).abs() < 1e-5);

    let mut hf_wide = hf.clone();
    hf_wide.light_terminator_angle = Some(150.0);
    let wide_at_90 = hf_wide.sun_vs_opposite_blend(0.0);
    assert!((wide_at_90[0] - 1.0).abs() < 1e-5);
}

#[test]
fn absent_opposite_color_falls_back_seamlessly_to_primary_color() {
    let mut hf = HeightFog::default();
    hf.color = [0.62, 0.74, 0.88];
    hf.brightness = 1.25;
    hf.opposite_color = None;
    hf.opposite_brightness = None;
    hf.light_terminator_angle = None;

    assert_eq!(hf.resolved_opposite_fog_color(), hf.color);
    for cos_a in [-1.0_f32, -0.5, 0.0, 0.5, 1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        assert_eq!(hf.sun_vs_opposite_blend(cos_a), hf.color);
    }
}

#[test]
fn nan_inf_and_negative_resilience_in_decode_and_blend() {
    // 1. Package decode with NaN/Inf/negative optional fields still decodes cleanly.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let pkg_engine = b.add_import("Core", "Package", 0, "Engine");
    let cls_world = b.add_import("Core", "Class", pkg_engine, "World");
    let cls_level = b.add_import("Core", "Class", pkg_engine, "Level");
    let cls_exp_actor = b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFog");
    let cls_exp_comp =
        b.add_import("Core", "Class", pkg_engine, "ExponentialHeightFogComponent");

    let world = b.add_export(cls_world, "TheWorld", vec![0u8; 8]);
    let pers = b.add_export(cls_level, "PersistentLevel", vec![0u8; 8]);
    b.set_outer(pers, world);

    let mut actor_pay = vec![0u8; PropertyPrefix::PlacedActor.bytes()];
    actor_pay.extend(b.bool_tag("bEnabled", true));
    actor_pay.extend(b.none());
    let exp_actor = b.add_export(cls_exp_actor, "ExponentialHeightFog_0", actor_pay);
    b.set_outer(exp_actor, pers);

    let mut comp_pay = vec![0u8; PropertyPrefix::Component.bytes()];
    comp_pay.extend(b.float_tag("FogDensity", 0.01));
    comp_pay.extend(b.struct_tag(
        "LightInscatteringColor",
        "LinearColor",
        &linear_color_bytes(0.8, 0.6, 0.4, 1.0),
    ));
    comp_pay.extend(b.struct_tag(
        "OppositeLightColor",
        "LinearColor",
        &linear_color_bytes(-0.5, 0.4, 0.9, 1.0),
    ));
    comp_pay.extend(b.float_tag("OppositeLightBrightness", -3.0));
    comp_pay.extend(b.float_tag("LightTerminatorAngle", 250.0));
    comp_pay.extend(b.none());
    let exp_comp = b.add_export(cls_exp_comp, "ExponentialHeightFogComponent_0", comp_pay);
    b.set_outer(exp_comp, exp_actor);

    let bytes = container(&b.build(), 0x20000);
    let dir = std::env::temp_dir().join(format!("ow_w39_nan_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let files: Vec<(&str, &[u8])> = vec![("SynthW39Resil_P.upk", &bytes)];
    let mut defs = DefStore::from_synthetic(
        &dir,
        &files,
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let pkg_id = defs
        .code_mut()
        .1
        .load(&PackageName::parse("SynthW39Resil_P").unwrap_or_else(|e| panic!("{e}")))
        .unwrap_or_else(|e| panic!("{e}"));
    let mut space = ObjectSpace::new();
    let mut scene = Scene::empty("SynthW39Resil_P", SceneAssets::new(&dir));
    scene.levels.push(SceneLevel {
        name: "SynthW39Resil_P".into(),
        package: pkg_id,
    });
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let _ = std::fs::remove_dir_all(&dir);

    let active = lights.active_height_fogs();
    assert_eq!(active.len(), 1);
    let hf = &active[0];
    // Negative component in OppositeLightColor rejected -> None; negative brightness rejected -> None.
    assert_eq!(hf.opposite_color, None);
    assert_eq!(hf.opposite_brightness, None);
    // Out-of-range angle 250.0 clamped cleanly to 180.0.
    assert_eq!(hf.light_terminator_angle, Some(180.0));
    assert!(lights.audit_summary().all_invariants_ok);

    // 2. Helper methods scrub NaN/Inf/negative inputs cleanly without panicking.
    let mut bad = HeightFog::default();
    bad.color = [f32::NAN, -1.0, f32::INFINITY];
    bad.brightness = f32::NAN;
    bad.opposite_color = Some([f32::NEG_INFINITY, 0.5, f32::NAN]);
    bad.opposite_brightness = Some(f32::INFINITY);
    bad.light_terminator_angle = Some(f32::NAN);

    let res = bad.resolved_opposite_fog_color();
    assert!(res.iter().all(|v| v.is_finite() && *v >= 0.0), "bad resolved: {res:?}");
    for cos_a in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -2.0, 0.0, 2.0] {
        let blended = bad.sun_vs_opposite_blend(cos_a);
        assert!(
            blended.iter().all(|v| v.is_finite() && *v >= 0.0),
            "bad blend at {cos_a}: {blended:?}"
        );
    }

    // 3. Minimal empty ExponentialHeightFogComponent payload stays resilient.
    let empty_lights =
        decode_single_exp_fog_package("SynthW39Empty_P", vec![0u8; PropertyPrefix::Component.bytes()]);
    assert!(empty_lights.audit_summary().all_invariants_ok);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_5map_opposite_fog_color_audit() -> Result<(), String> {
    use ow_package::props::{self, NoArrayTypes, PropValue};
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
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());

    let maps = [
        "Menumap",
        "Glacial_P",
        "SouthernShelf_P",
        "Ice_P",
        "Sanctuary_P",
    ];
    for map_name in maps {
        let pkg_name = PackageName::parse(map_name).map_err(|e| e.to_string())?;
        let scene = Scene::load(&mut defs, &mut space, &assets, &pkg_name)
            .map_err(|e| format!("{map_name}: Scene::load: {e}"))?;
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let audit = lights.audit_summary();
        assert!(audit.all_invariants_ok, "{map_name}: audit failed: {audit:?}");

        let mut decoded_exp = 0usize;
        let mut decoded_with_opp_color = 0usize;
        let mut decoded_with_opp_bright = 0usize;
        let mut decoded_with_term_angle = 0usize;
        for hf in &lights.height_fogs {
            if hf.is_exponential {
                decoded_exp += 1;
            }
            if hf.opposite_color.is_some() {
                decoded_with_opp_color += 1;
            }
            if hf.opposite_brightness.is_some() {
                decoded_with_opp_bright += 1;
            }
            if hf.light_terminator_angle.is_some() {
                decoded_with_term_angle += 1;
            }
            println!(
                "[w39-fog] {map_name} decoded level={} path={} exp={} kismet={} color={:?} bright={} opp_color={:?} opp_bright={:?} term_deg={:?}",
                hf.level,
                hf.path,
                hf.is_exponential,
                hf.kismet_activated,
                hf.color,
                hf.brightness,
                hf.opposite_color,
                hf.opposite_brightness,
                hf.light_terminator_angle,
            );
        }

        // Also inspect raw ExponentialHeightFogComponent exports (enabled or disabled) across all
        // streamed levels so disabled cooked fog actors are still visible in the census.
        let mut raw_exp_count = 0usize;
        let mut raw_opp_color_count = 0usize;
        let mut raw_opp_bright_count = 0usize;
        let mut raw_term_angle_count = 0usize;
        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            for idx in 1..=i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX) {
                let Ok(entry) = pkg.object(idx) else {
                    continue;
                };
                if entry.class == 0 {
                    continue;
                }
                let class_name = pkg.path_of(entry.class).unwrap_or_default();
                if class_name != "Engine.ExponentialHeightFogComponent" {
                    continue;
                }
                raw_exp_count += 1;
                let path = pkg.path_of(idx).unwrap_or_default();
                let mut enabled = true;
                let mut has_insc = false;
                let mut has_opp_col = false;
                let mut opp_bright: Option<f32> = None;
                let mut term_angle: Option<f32> = None;
                if let Ok(tagged) =
                    props::read_tagged(pkg, idx, PropertyPrefix::Component.bytes(), &NoArrayTypes)
                {
                    for e in &tagged.entries {
                        match (e.name.as_str(), &e.value) {
                            ("bEnabled", PropValue::Bool(b)) => enabled = *b,
                            ("LightInscatteringColor", _) => has_insc = true,
                            ("OppositeLightColor", _) => has_opp_col = true,
                            ("OppositeLightBrightness", PropValue::Float(f)) => {
                                opp_bright = Some(*f);
                            }
                            ("LightTerminatorAngle", PropValue::Float(f)) => {
                                term_angle = Some(*f);
                            }
                            _ => {}
                        }
                    }
                }
                if has_opp_col {
                    raw_opp_color_count += 1;
                }
                if opp_bright.is_some() {
                    raw_opp_bright_count += 1;
                }
                if term_angle.is_some() {
                    raw_term_angle_count += 1;
                }
                println!(
                    "[w39-raw-exp] {map_name} level={} path={} enabled={} has_insc={} has_opp_col={} opp_bright={:?} term_deg={:?}",
                    level.name, path, enabled, has_insc, has_opp_col, opp_bright, term_angle,
                );
            }
        }
        println!(
            "[w39-summary] {map_name}: decoded_fogs={} (exp={}, opp_col={}, opp_br={}, term={}) raw_exp={} (opp_col={}, opp_br={}, term={})",
            lights.height_fogs.len(),
            decoded_exp,
            decoded_with_opp_color,
            decoded_with_opp_bright,
            decoded_with_term_angle,
            raw_exp_count,
            raw_opp_color_count,
            raw_opp_bright_count,
            raw_term_angle_count,
        );
    }
    Ok(())
}
