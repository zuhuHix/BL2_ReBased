//! Wave 40 — Pure-CPU Synthetic CI Tests for Lightmapped BSP `SkyLight` Hemisphere Parity
//! (`crates/ow-host/src/bsp_draw.rs`):
//!   1. WGSL shader invariants: lightmapped BSP (`if (has_lm)`) adds `sky_hemi_lm` onto
//!      `l_diff_lm` (matching `render/shaders.rs` and BL2 `*SkyLight`), while preserving BasePass
//!      `4.0` vs additive `16.0` HDR headroom, Pass-0 directional shadows, `skip_inline_fog`, and
//!      16-byte aligned uniform layout sizes.
//!   2. `Sanctuary_P` non-blue fog (`map_hdr_blue_fog == 0.0`): outdoor lightmapped BSP adds full
//!      quadratic `SkyLight` hemisphere radiance across upward, vertical, and downward normals.
//!   3. Outdoor `surface_sm_occluded` shadowed plaza BSP keeps outdoor `SkyLight` (both lightmapped
//!      and unlightmapped), while genuinely enclosed indoor (`sun_occluded == true`) BSP suppresses
//!      outdoor `SkyLight` bleed (preserving `Glacial_P` blue-fog dark-corner floor).
//!   4. NaN / Inf / negative input resilience across `eval_bsp_sky_hemisphere`,
//!      `eval_bsp_indirect_radiance`, and uniform packers.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Pure-CPU synthetic fixtures only (ZERO `wgpu`,
//! ZERO raw trig, ZERO N6 float formatters; `AGENTS.md` Rules 7 & 9). Live `Borderlands2.exe`
//! parity remains `UNVERIFIED`.

use ow_host::bsp_draw::{
    BSP_VERTEX_BYTES, BspFogParams, BspIndirectLightingInput, BspLightingUniform,
    CAMERA_UNIFORM_BYTES, LIGHTING_UNIFORM_BYTES, LIGHTMAP_UNIFORM_BYTES, MATERIAL_UNIFORM_BYTES,
    SHADOW_UNIFORM_BYTES, bsp_shadow_wgsl_source, bsp_wgsl_source, eval_bsp_indirect_radiance,
    eval_bsp_sky_hemisphere, pack_lighting_uniform, pack_material_uniform_full,
};

fn approx_eq(a: f32, b: f32, eps: f32) -> bool {
    (a - b).abs() <= eps
}

fn approx_eq3(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
    approx_eq(a[0], b[0], eps) && approx_eq(a[1], b[1], eps) && approx_eq(a[2], b[2], eps)
}

#[test]
fn wave40_bsp_wgsl_shader_includes_sky_hemi_lm_and_preserves_invariants() {
    // 16-byte aligned uniform sizes & vertex stride remain intact.
    assert_eq!(BSP_VERTEX_BYTES, 44);
    assert_eq!(CAMERA_UNIFORM_BYTES, 80);
    assert_eq!(LIGHTING_UNIFORM_BYTES, 176);
    assert_eq!(SHADOW_UNIFORM_BYTES, 80);
    assert_eq!(MATERIAL_UNIFORM_BYTES, 32);
    assert_eq!(LIGHTMAP_UNIFORM_BYTES, 64);
    assert_eq!(CAMERA_UNIFORM_BYTES % 16, 0);
    assert_eq!(LIGHTING_UNIFORM_BYTES % 16, 0);
    assert_eq!(SHADOW_UNIFORM_BYTES % 16, 0);
    assert_eq!(MATERIAL_UNIFORM_BYTES % 16, 0);
    assert_eq!(LIGHTMAP_UNIFORM_BYTES % 16, 0);

    let wgsl = bsp_wgsl_source();
    assert!(wgsl.contains("let indoor_sky_scale = select(1.0, 0.0, sun_occluded);"));
    assert!(wgsl.contains("let sky_hemi_lm = sky_term * indoor_sky_scale;"));
    assert!(wgsl.contains("let l_diff_lm = (c0_lin + c1_eff) * lm_normal_weight;"));
    assert!(wgsl.contains("indirect = l_diff_lm + sky_hemi_lm;"));

    // Legacy bug (lightmapped BSP omitting sky_hemi_lm) must be gone.
    assert!(!wgsl.contains("indirect = (c0_lin + c1_eff) * lm_normal_weight;"));

    // Preserve BasePass 4.0 vs additive 16.0 HDR headroom, Pass-0 shadows, and skip_inline_fog.
    assert!(wgsl.contains(
        "let base_pass = clamp(albedo_rgb * base_pass_light, vec3<f32>(0.0), vec3<f32>(4.0));"
    ));
    assert!(wgsl.contains(
        "let lit_rgb = clamp(base_pass + albedo_rgb * additive_light + spec_out, vec3<f32>(0.0), vec3<f32>(16.0));"
    ));
    assert!(wgsl.contains("let skip_inline_fog = lighting.fog2_extra.w > 0.5;"));
    assert!(wgsl.contains("fn sample_bsp_directional_shadow("));

    let shadow_wgsl = bsp_shadow_wgsl_source();
    assert!(shadow_wgsl.contains("fn vs_shadow_bsp("));
    assert!(shadow_wgsl.contains("light_view_proj: mat4x4<f32>"));
}

#[test]
fn wave40_lightmapped_bsp_adds_skylight_hemisphere_on_sanctuary_non_blue_fog() {
    // Sanctuary-style neutral fog -> map_hdr_blue_fog == 0.0, twilight_weight == 0.0.
    let sky_upper = [0.36, 0.44, 0.56];
    let sky_lower = [0.20, 0.18, 0.16];
    let sanctuary_fog = [0.22, 0.24, 0.28];

    // Check quadratic hemisphere weights at zenith (+1), horizon (0), and nadir (-1).
    let hemi_up = eval_bsp_sky_hemisphere(1.0, sky_upper, sky_lower);
    let hemi_wall = eval_bsp_sky_hemisphere(0.0, sky_upper, sky_lower);
    let hemi_down = eval_bsp_sky_hemisphere(-1.0, sky_upper, sky_lower);
    assert!(approx_eq3(hemi_up, sky_upper, 1e-6));
    assert!(approx_eq3(
        hemi_wall,
        [
            0.25 * sky_upper[0] + 0.25 * sky_lower[0],
            0.25 * sky_upper[1] + 0.25 * sky_lower[1],
            0.25 * sky_upper[2] + 0.25 * sky_lower[2],
        ],
        1e-6
    ));
    assert!(approx_eq3(hemi_down, sky_lower, 1e-6));

    // Outdoor lightmapped BSP wall with normal-map cavity (lm_normal_weight = 0.75):
    // indirect = (c0 + c1) * lm_normal_weight + sky_term (full weight 1.0 for sky_hemi_lm).
    let input = BspIndirectLightingInput {
        shaded_n_z: 0.0,
        lm_normal_weight: 0.75,
        sky_upper,
        sky_lower,
        has_lm: true,
        c0_lin: [0.08, 0.07, 0.06],
        c1_lin: [0.04, 0.03, 0.02],
        sun_occluded: false,
        surface_sm_occluded: false,
        vertex_ao: 1.0,
        ao_strength: 1.0,
        twilight_weight: 0.0,
        fog_color: sanctuary_fog,
    };
    let out = eval_bsp_indirect_radiance(&input);
    let expected = [
        (0.08 + 0.04) * 0.75 + hemi_wall[0],
        (0.07 + 0.03) * 0.75 + hemi_wall[1],
        (0.06 + 0.02) * 0.75 + hemi_wall[2],
    ];
    assert!(
        approx_eq3(out, expected, 1e-6),
        "expected outdoor lightmapped BSP to include sky_term: got {out:?} vs {expected:?}"
    );
}

#[test]
fn wave40_outdoor_shadowed_plaza_bsp_keeps_skylight_while_indoor_stays_protected() {
    let sky_upper = [0.28, 0.42, 0.68];
    let sky_lower = [0.16, 0.15, 0.14];
    let sanctuary_fog = [0.20, 0.22, 0.26]; // map_hdr_blue_fog == 0.0
    let hemi_wall = eval_bsp_sky_hemisphere(0.0, sky_upper, sky_lower);

    // 1. Outdoor shadowed plaza lightmapped BSP (sun_occluded = false, surface_sm_occluded = true):
    //    Dark c0 only ([0.02, 0.02, 0.02]) + zero c1 MUST still receive full outdoor SkyLight!
    let plaza_shadowed_lm = BspIndirectLightingInput {
        shaded_n_z: 0.0,
        lm_normal_weight: 1.0,
        sky_upper,
        sky_lower,
        has_lm: true,
        c0_lin: [0.02, 0.02, 0.02],
        c1_lin: [0.0, 0.0, 0.0],
        sun_occluded: false,
        surface_sm_occluded: true,
        vertex_ao: 1.0,
        ao_strength: 1.0,
        twilight_weight: 0.0,
        fog_color: sanctuary_fog,
    };
    let out_plaza_lm = eval_bsp_indirect_radiance(&plaza_shadowed_lm);
    let expected_plaza_lm = [
        0.02 + hemi_wall[0],
        0.02 + hemi_wall[1],
        0.02 + hemi_wall[2],
    ];
    assert!(
        approx_eq3(out_plaza_lm, expected_plaza_lm, 1e-6),
        "outdoor shadowed plaza lightmapped BSP must keep SkyLight: got {out_plaza_lm:?}"
    );
    assert!(
        out_plaza_lm[2] > 0.20,
        "outdoor shadowed plaza BSP must lift shadows well above crushed 0.02 floor: got {out_plaza_lm:?}"
    );

    // 2. Outdoor shadowed unlightmapped BSP (has_lm = false, sun_occluded = false,
    //    surface_sm_occluded = true) ALSO keeps outdoor SkyLight modulated by AO.
    let plaza_shadowed_unlm = BspIndirectLightingInput {
        has_lm: false,
        vertex_ao: 0.80,
        ao_strength: 1.0,
        ..plaza_shadowed_lm
    };
    let out_plaza_unlm = eval_bsp_indirect_radiance(&plaza_shadowed_unlm);
    let expected_plaza_unlm = [
        hemi_wall[0] * 0.80,
        hemi_wall[1] * 0.80,
        hemi_wall[2] * 0.80,
    ];
    assert!(
        approx_eq3(out_plaza_unlm, expected_plaza_unlm, 1e-6),
        "outdoor shadowed unlightmapped BSP must keep SkyLight * AO: got {out_plaza_unlm:?}"
    );

    // 3. Enclosed indoor lightmapped BSP (sun_occluded = true) suppresses outdoor blue SkyLight
    //    so warm indoor lightmaps remain warm with zero outdoor sky contamination.
    let indoor_lm = BspIndirectLightingInput {
        shaded_n_z: 0.0,
        lm_normal_weight: 1.0,
        sky_upper: [0.15, 0.45, 1.80],
        sky_lower: [0.10, 0.30, 1.20],
        has_lm: true,
        c0_lin: [0.47, 0.30, 0.12],
        c1_lin: [0.0, 0.0, 0.0],
        sun_occluded: true,
        surface_sm_occluded: true,
        vertex_ao: 1.0,
        ao_strength: 1.0,
        twilight_weight: 0.0,
        fog_color: sanctuary_fog,
    };
    let out_indoor_lm = eval_bsp_indirect_radiance(&indoor_lm);
    assert!(
        approx_eq3(out_indoor_lm, [0.47, 0.30, 0.12], 1e-6),
        "enclosed indoor lightmapped BSP must suppress outdoor SkyLight bleed: got {out_indoor_lm:?}"
    );

    // 4. Enclosed indoor unlightmapped BSP (has_lm = false, sun_occluded = true) zeroes SkyLight.
    let indoor_unlm = BspIndirectLightingInput {
        has_lm: false,
        ..indoor_lm
    };
    assert_eq!(eval_bsp_indirect_radiance(&indoor_unlm), [0.0, 0.0, 0.0]);

    // 5. Glacial_P twilight indoor lightmapped BSP (map_hdr_blue_fog == 1.0) with black c0/c1
    //    preserves the bounded dark-corner fill_floor (<= 0.055) while suppressing raw blue sky.
    let glacial_indoor = BspIndirectLightingInput {
        c0_lin: [0.0, 0.0, 0.0],
        c1_lin: [0.0, 0.0, 0.0],
        twilight_weight: 0.90,
        fog_color: [0.10, 0.25, 1.80],
        ..indoor_lm
    };
    let out_glacial_in = eval_bsp_indirect_radiance(&glacial_indoor);
    assert!(
        out_glacial_in[0] > 0.01 && out_glacial_in[2] <= 0.055 + 1e-6,
        "Glacial twilight indoor dark corner must retain bounded fill_floor: got {out_glacial_in:?}"
    );
}

#[test]
fn wave40_bsp_skylight_nan_inf_and_negative_resilience() {
    let poison_hemi = eval_bsp_sky_hemisphere(
        f32::NAN,
        [f32::INFINITY, -3.0, f32::NAN],
        [f32::NEG_INFINITY, f32::NAN, -1.0],
    );
    for c in poison_hemi {
        assert!(c.is_finite() && c >= 0.0, "non-finite or negative sky_term: {poison_hemi:?}");
    }

    for has_lm in [false, true] {
        for sun_occluded in [false, true] {
            let poisoned = BspIndirectLightingInput {
                shaded_n_z: f32::NAN,
                lm_normal_weight: f32::INFINITY,
                sky_upper: [f32::NAN, f32::INFINITY, -2.0],
                sky_lower: [-1.0, f32::NEG_INFINITY, f32::NAN],
                has_lm,
                c0_lin: [f32::NAN, -0.5, f32::INFINITY],
                c1_lin: [f32::NEG_INFINITY, f32::NAN, -0.2],
                sun_occluded,
                surface_sm_occluded: true,
                vertex_ao: f32::NAN,
                ao_strength: f32::INFINITY,
                twilight_weight: f32::NAN,
                fog_color: [f32::NAN, f32::INFINITY, f32::NEG_INFINITY],
            };
            let out = eval_bsp_indirect_radiance(&poisoned);
            for c in out {
                assert!(
                    c.is_finite() && c >= 0.0,
                    "eval_bsp_indirect_radiance must stay finite and >= 0 under NaN/Inf: {out:?}"
                );
            }
        }
    }

    // Uniform packers reject non-finite lighting/material inputs cleanly.
    let mut bad_light = BspLightingUniform::viewer();
    bad_light.sky_upper = [f32::NAN, 0.2, 0.3];
    bad_light.fog = BspFogParams::disabled();
    assert!(pack_lighting_uniform(&bad_light).is_err());

    let mut inf_light = BspLightingUniform::viewer();
    inf_light.sky_lower = [0.1, f32::INFINITY, 0.2];
    assert!(pack_lighting_uniform(&inf_light).is_err());

    assert!(pack_material_uniform_full([f32::NAN, 1.0, 1.0], 1.0, false, 1.0).is_err());
    assert!(pack_material_uniform_full([1.0, 1.0, 1.0], f32::INFINITY, false, 1.0).is_err());
}
