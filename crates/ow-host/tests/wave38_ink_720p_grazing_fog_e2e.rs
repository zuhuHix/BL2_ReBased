//! Wave 38 cel-shading ink outline parity synthetic CPU tests:
//! - Proportional `<1080p` tap stride scaling (`720p -> 1`, `1080p -> 2`, `1440p -> 3`, `4K -> 4`,
//!   plus zero/huge width clamp safety; `UNVERIFIED` vs live BL2 720p `TexelOffset`).
//! - `normal_weight == 0.0` bit-identity preservation on exact BL2 `WillowOutline` paths.
//! - Grazing-slope anti-blob suppression vs crisp 90-degree architectural crease preservation when
//!   `normal_weight > 0.0` (both 8-tap and 4-tap cardinal cross paths).
//! - Height-aware classic slab + exponential `HeightFog` transmittance dissolve (`SouthernShelf_P`/
//!   `Ice_P` high cliff tops vs valley blizzard) and backward-compatible `None` fallback.
//! - `NaN` / `Inf` / subnormal `near_plane` and non-finite input safety.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use ow_host::ink::{
    BL2_INK_HELPERS_WGSL, HeightFogInkParams, WILLOW_INK_DARKEN_CUTOFF,
    WILLOW_INK_MAX_TEXEL_OFFSET, WILLOW_INK_MIN_TEXEL_OFFSET, eval_willow_ink_edge_reverse_z,
    eval_willow_ink_edge_reverse_z_4tap, eval_willow_ink_edge_reverse_z_4tap_with_normal_weight,
    eval_willow_ink_edge_reverse_z_with_normal_weight, eval_willow_ink_factor_exact,
    eval_willow_ink_fog_attenuation, eval_willow_ink_grazing_gate,
    eval_willow_ink_height_fog_attenuation, eval_willow_ink_height_fog_ray_factor,
    eval_willow_ink_pair_convexity, eval_willow_ink_rel_depth_reverse_z, willow_ink_tap_stride,
};

#[test]
fn wave38_proportional_tap_stride_scales_below_1080p_and_clamps_extremes() {
    assert_eq!(WILLOW_INK_MIN_TEXEL_OFFSET, 1);
    assert_eq!(WILLOW_INK_MAX_TEXEL_OFFSET, 16);

    // Proportional scaling across standard target resolutions (`720p -> 1`, `1080p -> 2`,
    // `1440p -> 3`, `4K -> 4`).
    assert_eq!(willow_ink_tap_stride(1280, 720), (1, 1));
    assert_eq!(willow_ink_tap_stride(1920, 1080), (2, 2));
    assert_eq!(willow_ink_tap_stride(2560, 1440), (3, 3));
    assert_eq!(willow_ink_tap_stride(3840, 2160), (4, 4));

    // Ultrawide / asymmetric aspect ratios scale X and Y independently; `.5` ties round-to-even
    // matching WGSL `round()` (`2.0 * 2400 / 1920 = 2.5 -> 2`, `2.0 * 1350 / 1080 = 2.5 -> 2`).
    assert_eq!(willow_ink_tap_stride(2560, 1080), (3, 2));
    assert_eq!(willow_ink_tap_stride(1280, 1080), (1, 2));
    assert_eq!(willow_ink_tap_stride(2400, 1350), (2, 2));

    // Zero, tiny, and huge dimensions clamp cleanly to `[1, 16]` with zero overflow.
    assert_eq!(willow_ink_tap_stride(0, 0), (1, 1));
    assert_eq!(willow_ink_tap_stride(1, 1), (1, 1));
    assert_eq!(willow_ink_tap_stride(640, 360), (1, 1));
    assert_eq!(willow_ink_tap_stride(16_384, 8_640), (16, 16));
    assert_eq!(willow_ink_tap_stride(u32::MAX, u32::MAX), (16, 16));

    // WGSL mirror uses identical proportional `[1, 16]` clamp.
    assert!(BL2_INK_HELPERS_WGSL.contains("clamp(i32(round(2.0 * (width / 1920.0))), 1, 16)"));
    assert!(BL2_INK_HELPERS_WGSL.contains("clamp(i32(round(2.0 * (height / 1080.0))), 1, 16)"));
}

#[test]
fn wave38_normal_weight_zero_is_bit_identical_for_exact_willow_outline() {
    let near = 10.0f32;
    let to_d = |z: f32| near / z;

    let cases_8tap: &[(f32, [f32; 8])] = &[
        // Crisp vertical silhouette against sky
        (
            to_d(300.0),
            [
                to_d(300.0),
                to_d(300.0),
                0.0,
                to_d(300.0),
                0.0,
                to_d(300.0),
                to_d(300.0),
                0.0,
            ],
        ),
        // Midground step edge
        (
            to_d(400.0),
            [
                to_d(400.0),
                to_d(400.0),
                to_d(430.0),
                to_d(400.0),
                to_d(430.0),
                to_d(400.0),
                to_d(400.0),
                to_d(430.0),
            ],
        ),
        // Affine grazing snow slope (non-zero raw Sobel gradient)
        (
            0.030,
            [0.034, 0.030, 0.026, 0.034, 0.026, 0.034, 0.030, 0.026],
        ),
        // Flat surface (fast reject)
        (to_d(500.0), [to_d(500.0); 8]),
        // Sky center
        (0.0, [to_d(200.0); 8]),
    ];

    for &(dc, neighbors) in cases_8tap {
        let base = eval_willow_ink_edge_reverse_z(dc, neighbors, near, 1.0);
        let with_zero =
            eval_willow_ink_edge_reverse_z_with_normal_weight(dc, neighbors, near, 1.0, 0.0);
        assert_eq!(
            with_zero.to_bits(),
            base.to_bits(),
            "normal_weight == 0.0 must be bit-identical on 8-tap path"
        );

        let cardinal = [neighbors[1], neighbors[3], neighbors[4], neighbors[6]];
        let base4 = eval_willow_ink_edge_reverse_z_4tap(dc, cardinal, near, 1.0);
        let with_zero4 =
            eval_willow_ink_edge_reverse_z_4tap_with_normal_weight(dc, cardinal, near, 1.0, 0.0);
        assert_eq!(
            with_zero4.to_bits(),
            base4.to_bits(),
            "normal_weight == 0.0 must be bit-identical on 4-tap path"
        );
    }

    // Exact linear-HDR factor (`compute_bl2_ink_factor_exact` CPU mirror) honors 244/255 cutoff
    // and WGSL `compute_bl2_ink_factor_exact` invokes `compute_bl2_ink_alpha` with normal_weight 0.0.
    let zc = 400.0f32;
    let zr = 430.0f32;
    let exact_edge = eval_willow_ink_edge_reverse_z_with_normal_weight(
        to_d(zc),
        [
            to_d(zc),
            to_d(zc),
            to_d(zr),
            to_d(zc),
            to_d(zr),
            to_d(zc),
            to_d(zc),
            to_d(zr),
        ],
        near,
        1.0,
        0.0,
    );
    let expected_factor = {
        let f = (1.0 - exact_edge).clamp(0.0, 1.0);
        if f > WILLOW_INK_DARKEN_CUTOFF { 1.0 } else { f }
    };
    let actual_factor = eval_willow_ink_factor_exact(zc, [zc, zc, zr, zc, zr, zc, zc, zr], 1.0);
    assert_eq!(actual_factor.to_bits(), expected_factor.to_bits());
    assert!(BL2_INK_HELPERS_WGSL.contains("fn compute_bl2_ink_factor_exact("));
}

#[test]
fn wave38_grazing_gate_suppresses_shallow_snow_slopes_while_preserving_90deg_creases() {
    let near = 10.0f32;
    // 1. Shallow affine reverse-Z snow slope (`d(x) = d_c - slope * dx`):
    //    `d_l = d_c + delta`, `d_r = d_c - delta` -> exact 0.0 planar convexity.
    let d_c = 0.030f32;
    let delta = 0.004f32;
    let d_l = d_c + delta;
    let d_r = d_c - delta;
    let grazing_8 = [d_l, d_c, d_r, d_l, d_r, d_l, d_c, d_r];
    let grazing_4 = [d_c, d_l, d_r, d_c];

    let curv_grazing = eval_willow_ink_pair_convexity(d_c, d_l, d_r, near);
    assert!(
        curv_grazing <= 1e-5,
        "flat affine snow slope must have ~0 convexity, got {curv_grazing}"
    );
    assert_eq!(eval_willow_ink_grazing_gate(curv_grazing, 1.0), 0.0);

    // Ungated exact path (`normal_weight == 0.0`) sees the slope gradient, while `normal_weight = 1.0`
    // suppresses smudgy dark blobs to exact 0.0 on BOTH 8-tap and 4-tap!
    let raw_8 = eval_willow_ink_edge_reverse_z_with_normal_weight(d_c, grazing_8, near, 1.0, 0.0);
    let gated_8 = eval_willow_ink_edge_reverse_z_with_normal_weight(d_c, grazing_8, near, 1.0, 1.0);
    assert!(raw_8 > 0.10, "ungated grazing slope should have non-zero Sobel, got {raw_8}");
    assert_eq!(gated_8, 0.0, "normal_weight=1.0 must suppress 8-tap grazing snow blob");

    let raw_4 = eval_willow_ink_edge_reverse_z_4tap_with_normal_weight(d_c, grazing_4, near, 1.0, 0.0);
    let gated_4 = eval_willow_ink_edge_reverse_z_4tap_with_normal_weight(d_c, grazing_4, near, 1.0, 1.0);
    assert!(raw_4 > 0.10, "ungated 4-tap grazing slope should have non-zero Sobel, got {raw_4}");
    assert_eq!(gated_4, 0.0, "normal_weight=1.0 must suppress 4-tap grazing snow blob");

    // 2. Crisp 90-degree architectural corner / ledge (`d_l == d_c`, sharp drop `d_r = d_c * 0.80`):
    //    convexity == 1.0 -> grazing_gate == 1.0 -> full crisp cel ink preserved!
    let d_drop = d_c * 0.80;
    let crease_8 = [d_c, d_c, d_drop, d_c, d_drop, d_c, d_c, d_drop];
    let crease_4 = [d_c, d_c, d_drop, d_c];

    let curv_crease = eval_willow_ink_pair_convexity(d_c, d_c, d_drop, near);
    assert!(
        (curv_crease - 1.0).abs() < 1e-4,
        "90-degree corner/ledge must have convexity ~1.0, got {curv_crease}"
    );
    assert_eq!(eval_willow_ink_grazing_gate(curv_crease, 1.0), 1.0);

    let crease_edge_8 =
        eval_willow_ink_edge_reverse_z_with_normal_weight(d_c, crease_8, near, 1.0, 1.0);
    let crease_edge_4 =
        eval_willow_ink_edge_reverse_z_4tap_with_normal_weight(d_c, crease_4, near, 1.0, 1.0);
    assert!(
        crease_edge_8 > 0.99,
        "8-tap 90-degree crease must stay crisp at normal_weight=1.0, got {crease_edge_8}"
    );
    assert!(
        crease_edge_4 > 0.99,
        "4-tap 90-degree crease must stay crisp at normal_weight=1.0, got {crease_edge_4}"
    );

    assert!(BL2_INK_HELPERS_WGSL.contains("fn compute_bl2_ink_alpha_grazing("));
    assert!(BL2_INK_HELPERS_WGSL.contains("fn compute_bl2_ink_alpha_4tap_grazing("));
}

#[test]
fn wave38_height_aware_fog_dissolve_preserves_high_cliffs_and_falls_back_cleanly() {
    let z_dist = 3_500.0f32;
    let density = 0.0005f32;
    let fog_start = 550.0f32;
    let max_op = 0.92f32;

    // 1. Omitted height fog (`None`) is bit-identical to legacy flat distance fog attenuation.
    let legacy = eval_willow_ink_fog_attenuation(z_dist, density, fog_start, max_op, 0.0, 0.0, 0.0);
    let fallback = eval_willow_ink_height_fog_attenuation(
        z_dist, density, fog_start, max_op, 0.0, 0.0, 0.0, None,
    );
    assert_eq!(fallback.to_bits(), legacy.to_bits());
    assert!(legacy < 0.25, "dense valley fog at 3500 uu must strongly dissolve ink, got {legacy}");

    // 2. Classic slab mode (`height_falloff = 0.0`, ceiling `H_max = 500 uu`):
    //    - High cliff top above valley fog (`camera_z = 1200`, `pixel_z = 1800`) keeps exact 1.0 ink.
    //    - Deep valley blizzard (`camera_z = 100`, `pixel_z = 200`) matches full flat fog dissolve.
    //    - Ray crossing `H_max` (`camera_z = 100`, `pixel_z = 1700`) is strictly intermediate.
    let slab_cliff = eval_willow_ink_height_fog_attenuation(
        z_dist,
        density,
        fog_start,
        max_op,
        0.0,
        0.0,
        0.0,
        Some(HeightFogInkParams {
            camera_z_uu: 1_200.0,
            pixel_z_uu: 1_800.0,
            fog_height_uu: 500.0,
            height_falloff: 0.0,
        }),
    );
    let slab_valley = eval_willow_ink_height_fog_attenuation(
        z_dist,
        density,
        fog_start,
        max_op,
        0.0,
        0.0,
        0.0,
        Some(HeightFogInkParams {
            camera_z_uu: 100.0,
            pixel_z_uu: 200.0,
            fog_height_uu: 500.0,
            height_falloff: 0.0,
        }),
    );
    let slab_crossing = eval_willow_ink_height_fog_attenuation(
        z_dist,
        density,
        fog_start,
        max_op,
        0.0,
        0.0,
        0.0,
        Some(HeightFogInkParams {
            camera_z_uu: 100.0,
            pixel_z_uu: 1_700.0,
            fog_height_uu: 500.0,
            height_falloff: 0.0,
        }),
    );
    assert_eq!(slab_cliff, 1.0, "high cliff above slab ceiling must retain 100% crisp cel ink");
    assert_eq!(slab_valley.to_bits(), legacy.to_bits());
    assert!(
        slab_crossing > slab_valley && slab_crossing < slab_cliff,
        "crossing slab ceiling must be intermediate: valley={slab_valley}, cross={slab_crossing}, cliff={slab_cliff}"
    );

    // 3. Exponential `HeightFog` mode (`height_falloff = 0.005`, `H_max = 500 uu`):
    //    High cliff top (`1800..2200 uu`) stays nearly unattenuated (`> 0.98`) while valley
    //    blizzard (`100..100 uu`) dissolves smoothly and attenuation increases monotonically with height.
    let exp_valley = eval_willow_ink_height_fog_attenuation(
        z_dist,
        density,
        fog_start,
        max_op,
        0.0,
        0.0,
        0.0,
        Some(HeightFogInkParams {
            camera_z_uu: 100.0,
            pixel_z_uu: 100.0,
            fog_height_uu: 500.0,
            height_falloff: 0.005,
        }),
    );
    let exp_mid_ridge = eval_willow_ink_height_fog_attenuation(
        z_dist,
        density,
        fog_start,
        max_op,
        0.0,
        0.0,
        0.0,
        Some(HeightFogInkParams {
            camera_z_uu: 700.0,
            pixel_z_uu: 900.0,
            fog_height_uu: 500.0,
            height_falloff: 0.005,
        }),
    );
    let exp_high_cliff = eval_willow_ink_height_fog_attenuation(
        z_dist,
        density,
        fog_start,
        max_op,
        0.0,
        0.0,
        0.0,
        Some(HeightFogInkParams {
            camera_z_uu: 1_800.0,
            pixel_z_uu: 2_200.0,
            fog_height_uu: 500.0,
            height_falloff: 0.005,
        }),
    );
    assert!(exp_valley < 0.25, "deep valley blizzard must dissolve ink, got {exp_valley}");
    assert!(
        exp_mid_ridge > exp_valley && exp_high_cliff > exp_mid_ridge,
        "height fog ink retention must rise with elevation: {exp_valley} < {exp_mid_ridge} < {exp_high_cliff}"
    );
    assert!(
        exp_high_cliff > 0.98,
        "high cliff top above exponential valley fog must stay crisp, got {exp_high_cliff}"
    );

    // WGSL mirror exposes both height-fog helpers.
    assert!(BL2_INK_HELPERS_WGSL.contains("fn ink_height_fog_ray_factor("));
    assert!(BL2_INK_HELPERS_WGSL.contains("fn ink_height_aware_fog_atten("));
}

#[test]
fn wave38_nan_inf_and_subnormal_near_plane_are_strictly_safe() {
    let bad_nears = [
        0.0f32,
        -10.0,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MIN_POSITIVE * 0.5,
        1.0e-40,
        1.0e-5,
        65_000.0,
        100_000.0,
    ];
    let n8 = [0.03f32, 0.03, 0.0, 0.03, 0.0, 0.03, 0.03, 0.0];
    let n4 = [0.03f32, 0.03, 0.0, 0.03];

    for near in bad_nears {
        assert_eq!(eval_willow_ink_rel_depth_reverse_z(0.03, 0.0, near), 0.0);
        assert_eq!(eval_willow_ink_pair_convexity(0.03, 0.03, 0.0, near), 0.0);
        assert_eq!(
            eval_willow_ink_edge_reverse_z_with_normal_weight(0.03, n8, near, 1.0, 1.0),
            0.0
        );
        assert_eq!(
            eval_willow_ink_edge_reverse_z_4tap_with_normal_weight(0.03, n4, near, 1.0, 1.0),
            0.0
        );
    }

    // Non-finite inputs to height-fog ray factor and attenuation stay finite and bounded in `[0, 1]`.
    for &(cz, pz, hmax, k) in &[
        (f32::NAN, 100.0, 500.0, 0.005),
        (100.0, f32::INFINITY, 500.0, 0.005),
        (100.0, 200.0, f32::NEG_INFINITY, 0.005),
        (100.0, 200.0, 500.0, f32::NAN),
        (100.0, 200.0, 500.0, -1.0),
    ] {
        let rf = eval_willow_ink_height_fog_ray_factor(cz, pz, hmax, k);
        assert!(rf.is_finite() && (0.0..=1.0).contains(&rf), "bad ray factor: {rf}");
        let atten = eval_willow_ink_height_fog_attenuation(
            2_500.0,
            0.0005,
            550.0,
            0.9,
            0.0,
            0.0,
            0.0,
            Some(HeightFogInkParams {
                camera_z_uu: cz,
                pixel_z_uu: pz,
                fog_height_uu: hmax,
                height_falloff: k,
            }),
        );
        assert!(atten.is_finite() && (0.0..=1.0).contains(&atten), "bad atten: {atten}");
    }

    assert_eq!(
        eval_willow_ink_height_fog_attenuation(
            f32::NAN,
            0.001,
            550.0,
            0.9,
            0.0,
            0.0,
            0.0,
            Some(HeightFogInkParams {
                camera_z_uu: 100.0,
                pixel_z_uu: 100.0,
                fog_height_uu: 500.0,
                height_falloff: 0.005,
            }),
        ),
        0.0
    );
}
