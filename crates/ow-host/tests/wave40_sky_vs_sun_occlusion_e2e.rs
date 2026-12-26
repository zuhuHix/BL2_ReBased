//! Wave 40 (`w40-sky-occ-sep`) pure-CPU synthetic CI tests + real-install audit for
//! separating `SkyLight` occlusion from sun-only `ShadowMode::Occluded` (`Sanctuary_P` `ref_05`
//! shadow-crush root cause #2).
//!
//! Covers:
//! 1. `classify_sun_and_sky_occlusion` & `SceneLighting` helpers:
//!    - `IrrelevantLights` with sun GUID only -> `sun_occluded = true, sky_occluded = false`
//!      (retaining outdoor `SkyLight` hemisphere radiance).
//!    - `IrrelevantLights` with both sun & `SkyLight` GUIDs -> `sun_occluded = true, sky_occluded = true`.
//!    - `IrrelevantLights` with `SkyLight` GUID only -> `sun_occluded = false, sky_occluded = true`.
//!    - Safe default `sky_occluded = false` when `SkyLight` is absent/unlisted or zero GUID.
//!    - Sun `ShadowMap2D` / `ShadowMap1D` override clears `sun_occluded` without clearing `sky_occluded`.
//! 2. `GLOBALS_BYTES == 480` B, BasePass `4.0` vs additive `16.0` HDR headroom, and `HeightFog`
//!    sun-directional phase scattering (`#1503`) WGSL invariants.
//! 3. `evaluate_lightmapped_sky_hemi` parity & NaN/Inf/negative resilience (`UNVERIFIED`
//!    host-side sky-vs-sun separation).
//! 4. `#[ignore = "requires local BL2 install"]` audit on `Glacial_P` & `Sanctuary_P` reporting
//!    extracted `SkyLightComponent` `LightGuid`s and `sun_occluded` vs `sky_occluded` counts.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). 100% synthetic CI fixtures (`AGENTS.md` Rule 9).

use ow_host::lightmap::{
    ComponentOcclusion, SceneLighting, classify_sun_and_sky_occlusion, irrelevant_lights_of,
};
use ow_host::render::{
    BASEPASS_HDR_CEILING, SCENE_HDR_SAFETY_CEILING, SHADOW_MODE_SKY_ONLY_OCCLUDED,
    SHADOW_MODE_SUN_AND_SKY_OCCLUDED, SHADOW_MODE_SUN_ONLY_OCCLUDED,
    evaluate_lightmapped_sky_hemi, globals_uniform_bytes, height_fog_uniform_bytes_len,
    height_fog_wgsl_source, scene_wgsl_source,
};
use ow_host::scene::ExportKey;
use ow_package::props::{PropEntry, PropValue};

fn synthetic_guid_entry(guid: [i32; 4]) -> PropValue {
    PropValue::Struct {
        ty: "Guid".to_string(),
        fields: vec![
            PropEntry::new("A", 0, PropValue::Int(guid[0]), None),
            PropEntry::new("B", 0, PropValue::Int(guid[1]), None),
            PropEntry::new("C", 0, PropValue::Int(guid[2]), None),
            PropEntry::new("D", 0, PropValue::Int(guid[3]), None),
        ],
        start: 0,
    }
}

#[test]
fn irrelevant_lights_sun_only_vs_sun_and_sky_classification() {
    let sun_guid = [0x1111_2222, 0x3333_4444, 0x5555_6666, 0x7777_0001];
    let sky_guid = [0x1234_5678, 0x2345_6789, 0x3456_789A, 0x4567_0002];
    let other_guid = [0x0A0B_0C0D, 0x0E0F_1011, 0x1213_1415, 0x1617_1819];

    // 1. Sun GUID ONLY in IrrelevantLights (typical outdoor Sanctuary_P shaded plaza wall/alley):
    //    sun_occluded = true, sky_occluded = false (retains outdoor SkyLight!).
    let entries_sun_only = vec![PropEntry::new(
        "IrrelevantLights",
        0,
        PropValue::Array(vec![
            synthetic_guid_entry(other_guid),
            synthetic_guid_entry(sun_guid),
        ]),
        None,
    )];
    let parsed_sun_only = irrelevant_lights_of(&entries_sun_only);
    let occ_sun_only =
        classify_sun_and_sky_occlusion(&parsed_sun_only, Some(sun_guid), &[sky_guid], false, false);
    assert_eq!(
        occ_sun_only,
        ComponentOcclusion {
            sun_occluded: true,
            sky_occluded: false,
        }
    );
    assert!(occ_sun_only.is_sun_only_occluded());

    // 2. BOTH sun & SkyLight GUIDs in IrrelevantLights (explicitly sky-occluded enclosed room):
    //    sun_occluded = true, sky_occluded = true.
    let entries_both = vec![PropEntry::new(
        "IrrelevantLights",
        0,
        PropValue::Array(vec![
            synthetic_guid_entry(sun_guid),
            synthetic_guid_entry(sky_guid),
        ]),
        None,
    )];
    let parsed_both = irrelevant_lights_of(&entries_both);
    let occ_both =
        classify_sun_and_sky_occlusion(&parsed_both, Some(sun_guid), &[sky_guid], false, false);
    assert_eq!(
        occ_both,
        ComponentOcclusion {
            sun_occluded: true,
            sky_occluded: true,
        }
    );
    assert!(!occ_both.is_sun_only_occluded());

    // 3. SkyLight GUID ONLY in IrrelevantLights: sun_occluded = false, sky_occluded = true.
    let occ_sky_only =
        classify_sun_and_sky_occlusion(&[sky_guid], Some(sun_guid), &[sky_guid], false, false);
    assert_eq!(
        occ_sky_only,
        ComponentOcclusion {
            sun_occluded: false,
            sky_occluded: true,
        }
    );

    // 4. Overriding sun ShadowMap2D or ShadowMap1D clears sun_occluded without clearing sky_occluded.
    let occ_sm2d =
        classify_sun_and_sky_occlusion(&parsed_both, Some(sun_guid), &[sky_guid], true, false);
    assert!(!occ_sm2d.sun_occluded);
    assert!(occ_sm2d.sky_occluded);

    let occ_sm1d =
        classify_sun_and_sky_occlusion(&parsed_both, Some(sun_guid), &[sky_guid], false, true);
    assert!(!occ_sm1d.sun_occluded);
    assert!(occ_sm1d.sky_occluded);

    // 5. Safe defaults: empty sky_guids, missing sun_guid, or zero GUIDs never falsely occlude.
    let occ_no_sky =
        classify_sun_and_sky_occlusion(&parsed_sun_only, Some(sun_guid), &[], false, false);
    assert!(occ_no_sky.sun_occluded);
    assert!(!occ_no_sky.sky_occluded);

    let occ_zero =
        classify_sun_and_sky_occlusion(&[[0; 4]], Some([0; 4]), &[[0; 4]], false, false);
    assert!(!occ_zero.sun_occluded);
    assert!(!occ_zero.sky_occluded);
}

#[test]
fn scene_lighting_occlusion_helpers_track_sun_and_sky_independently() {
    let mut lighting = SceneLighting::default();
    let k_sun_only = ExportKey { level: 0, export: 10 };
    let k_both = ExportKey { level: 0, export: 11 };
    let k_sky_only = ExportKey { level: 0, export: 12 };
    let k_open = ExportKey { level: 0, export: 13 };

    let sky_guid = [101, 202, 303, 404];
    lighting.sky_light_guid = Some(sky_guid);
    lighting.sky_light_guids.push(sky_guid);
    lighting.sun_occluded.insert(k_sun_only);
    lighting.sun_occluded.insert(k_both);
    lighting.sky_occluded.insert(k_both);
    lighting.sky_occluded.insert(k_sky_only);

    assert_eq!(lighting.sky_light_guid(), Some(sky_guid));
    assert_eq!(lighting.sky_light_guids(), &[sky_guid]);

    assert!(lighting.is_sun_occluded(&k_sun_only));
    assert!(!lighting.is_sky_occluded(&k_sun_only));
    assert!(lighting.is_sun_only_occluded(&k_sun_only));

    assert!(lighting.is_sun_occluded(&k_both));
    assert!(lighting.is_sky_occluded(&k_both));
    assert!(!lighting.is_sun_only_occluded(&k_both));

    assert!(!lighting.is_sun_occluded(&k_sky_only));
    assert!(lighting.is_sky_occluded(&k_sky_only));
    assert!(!lighting.is_sun_only_occluded(&k_sky_only));

    assert_eq!(
        lighting.occlusion_for(&k_open),
        ComponentOcclusion {
            sun_occluded: false,
            sky_occluded: false,
        }
    );
}

#[test]
fn layout_and_wgsl_shader_invariants_preserve_480b_hdr_fog_and_decoupled_sky() {
    assert_eq!(globals_uniform_bytes(), 480);
    assert_eq!(height_fog_uniform_bytes_len(), 208);
    assert_eq!(BASEPASS_HDR_CEILING, 4.0);
    assert_eq!(SCENE_HDR_SAFETY_CEILING, 16.0);
    assert_eq!(SHADOW_MODE_SUN_ONLY_OCCLUDED, 3.0);
    assert_eq!(SHADOW_MODE_SUN_AND_SKY_OCCLUDED, 5.0);
    assert_eq!(SHADOW_MODE_SKY_ONLY_OCCLUDED, 6.0);

    let scene_wgsl = scene_wgsl_source();
    let fog_wgsl = height_fog_wgsl_source();

    // Separated sun_occluded vs sky_occluded in SHADER.
    assert!(
        scene_wgsl.contains("let sun_occluded = in.l3.w > 2.5 && in.l3.w < 3.5;"),
        "SHADER must preserve sun-only (3.0) sun_occluded predicate"
    );
    assert!(
        scene_wgsl.contains("let direct_sun_occluded = sun_occluded || sun_and_sky_occluded;"),
        "SHADER must combine sun-only (3.0) and sun+sky (5.0) for direct sun occlusion"
    );
    assert!(
        scene_wgsl.contains("let sky_occluded = in.l3.w > 4.5 && in.l3.w < 6.5;"),
        "SHADER must decode explicit sky_occluded modes (5.0 and 6.0) separately from sun-only (3.0)"
    );
    assert!(
        scene_wgsl.contains("let sky_hemi_lm = select(\n            (w_up * raw_sky_up + w_down * raw_sky_lo) * (1.0 - indoor_sky_atten),\n            vec3<f32>(0.0),\n            sky_occluded,\n        );"),
        "SHADER must gate lightmapped sky_hemi_lm on sky_occluded rather than sun-only sun_occluded"
    );
    assert!(
        scene_wgsl.contains("if (in.l3.w > 3.5 && in.l3.w < 4.5)"),
        "ShadowMode::Vertex branch must be bounded (< 4.5) so 5.0/6.0 do not alias ShadowMap1D"
    );
    // Preserve Wave 33 contracts: BasePass 4.0 vs 16.0 HDR, LightMode::None sky_keep, HeightFog sun phase.
    assert!(scene_wgsl.contains("const BASEPASS_HDR_CEILING: f32 = 4.0;"));
    assert!(scene_wgsl.contains("const SCENE_HDR_SAFETY_CEILING: f32 = 16.0;"));
    assert!(scene_wgsl.contains("let sky_keep = select(1.0 - indoor_sky_atten, 0.0, sun_occluded);"));
    assert!(fog_wgsl.contains("const HEIGHT_FOG_HDR_SAFETY_CEILING: f32 = 16.0;"));
    assert!(fog_wgsl.contains("fn apply_fog_sun_inscatter("));
    assert!(fog_wgsl.contains("fog_u.sun_info"));
}

#[test]
fn lightmapped_sky_hemi_preserves_outdoor_sky_on_sun_only_occlusion_and_guards_nan_inf() {
    let sky_up = [0.20_f32, 0.35, 0.65];
    let sky_lo = [0.10_f32, 0.12, 0.14];

    // Outdoor shaded wall (sun_occluded = true, sky_occluded = false) receives the EXACT same
    // quadratic SkyLight hemisphere as an unoccluded outdoor wall.
    let open = evaluate_lightmapped_sky_hemi(0.0, sky_up, sky_lo, 0.0, false, false);
    let sun_only = evaluate_lightmapped_sky_hemi(0.0, sky_up, sky_lo, 0.0, true, false);
    assert_eq!(open, sun_only);
    // At normal_z = 0.0: w_up = 0.25, w_down = 0.25.
    assert!((sun_only[0] - (0.25 * 0.20 + 0.25 * 0.10)).abs() < 1e-6);
    assert!((sun_only[1] - (0.25 * 0.35 + 0.25 * 0.12)).abs() < 1e-6);
    assert!((sun_only[2] - (0.25 * 0.65 + 0.25 * 0.14)).abs() < 1e-6);

    // Explicitly sky-occluded mesh suppresses SkyLight to zero.
    let sky_occ = evaluate_lightmapped_sky_hemi(1.0, sky_up, sky_lo, 0.0, true, true);
    assert_eq!(sky_occ, [0.0; 3]);

    // Indoor sky attenuation scales smoothly in [0, 1].
    let atten_half = evaluate_lightmapped_sky_hemi(1.0, sky_up, sky_lo, 0.5, true, false);
    assert!((atten_half[0] - 0.10).abs() < 1e-6);
    assert!((atten_half[1] - 0.175).abs() < 1e-6);
    assert!((atten_half[2] - 0.325).abs() < 1e-6);

    // NaN / Inf / negative resilience: zero NaN, zero Inf, zero negatives.
    let bad_cases = [
        (f32::NAN, [f32::NAN, -1.0, f32::INFINITY], [f32::NEG_INFINITY, 0.5, f32::NAN], f32::NAN),
        (f32::INFINITY, [1.0e9, 2.0, -5.0], [0.0, f32::INFINITY, 0.2], f32::INFINITY),
        (f32::NEG_INFINITY, [0.5, 0.5, 0.5], [0.5, 0.5, 0.5], -3.0),
    ];
    for (nz, up, lo, atten) in bad_cases {
        for (sun_occ, sky_occ_flag) in [(false, false), (true, false), (true, true)] {
            let out = evaluate_lightmapped_sky_hemi(nz, up, lo, atten, sun_occ, sky_occ_flag);
            for c in out {
                assert!(c.is_finite() && c >= 0.0, "non-finite or negative output: {out:?}");
            }
        }
    }
}

#[test]
#[ignore = "requires local BL2 install"]
fn w40_real_install_glacial_and_sanctuary_sky_vs_sun_occlusion_audit() {
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_host::lighting::SceneLights;
    use ow_host::scene::{Scene, SceneAssets};
    use ow_object::heap::ObjectSpace;
    use std::path::PathBuf;

    let root = std::env::var_os("OW_BL2_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = match ow_host::find_install(&root) {
        Ok(i) => i,
        Err(e) => panic!("BL2 install not found at {}: {e}", root.display()),
    };

    for map in ["Glacial_P", "Sanctuary_P"] {
        let mut defs = DefStore::open(
            install.cooked.clone(),
            IdentityPolicy::FirstInScanOrder,
            ow_core::ParityMode::Off,
        )
        .unwrap_or_else(|e| panic!("DefStore open failed for {map}: {e}"));
        let mut space = ObjectSpace::new();
        let pkg = ow_core::PackageName::parse(map)
            .unwrap_or_else(|e| panic!("PackageName parse failed for {map}: {e}"));
        let scene = Scene::load(
            &mut defs,
            &mut space,
            &SceneAssets::new(install.cooked.clone()),
            &pkg,
        )
        .unwrap_or_else(|e| panic!("Scene::load failed for {map}: {e}"));
        let lights = SceneLights::read(&mut defs, &mut space, &scene);
        let sun_guid = lights.sun.as_ref().and_then(|s| s.light_guid);
        let baked = SceneLighting::read(&defs, &scene, sun_guid);

        assert!(
            baked.census.parsed > 0,
            "{map}: expected parsed static mesh placements"
        );
        assert_eq!(
            baked.sun_occluded.len(),
            baked.census.sun_occluded,
            "{map}: sun_occluded set len must match census"
        );
        assert_eq!(
            baked.sky_occluded.len(),
            baked.census.sky_occluded,
            "{map}: sky_occluded set len must match census"
        );
        assert!(
            baked.census.sun_only_occluded <= baked.census.sun_occluded,
            "{map}: sun_only_occluded cannot exceed sun_occluded"
        );

        eprintln!(
            "W40 SKY-VS-SUN AUDIT {map}: placements={} parsed={} sun_guid={sun_guid:?} primary_sky_guid={:?} all_sky_guids={} sun_occluded={} sky_occluded={} sun_only_occluded={}",
            baked.census.placements,
            baked.census.parsed,
            baked.sky_light_guid(),
            baked.sky_light_guids().len(),
            baked.census.sun_occluded,
            baked.census.sky_occluded,
            baked.census.sun_only_occluded,
        );
    }
}
