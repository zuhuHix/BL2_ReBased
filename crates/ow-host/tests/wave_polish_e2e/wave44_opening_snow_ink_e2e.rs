//! Wave 44 Opening Fix #4 (`Glacial_P` Opening Visuals) pure-CPU synthetic CI tests:
//! - `Part_Snow_Screen` camera-lens snow splats stay strictly in the outer viewport rim
//!   (`SCREEN_SPLAT_CENTER_KEEPOUT_NDC == 0.78`), compact (`half_extent_ndc <= 0.05`), subtle
//!   (`alpha <= 0.14`), and bounded (`<= 3` active splats), with all 4 rotated corners outside
//!   the keepout box across 4:3, 16:9, and 21:9 aspect ratios (**UNVERIFIED** host calibration).
//! - World falling blizzard snowflakes stay compact windblown flecks (`half_size <= 3.40 uu`)
//!   with enlarged near-camera exclusion/fade (`120..220 uu`, `DEFAULT_WEATHER_NEAR_FADE_START_UU
//!   == 120.0`) so close flakes never bloat into giant blurry 6-pointed lens asterisks.
//! - Comic-ink atmospheric far-horizon dissolve preserves 100% crisp foreground BL2 ink at
//!   `<= 850 uu` (Claptrap, shovel, nearby corpses, Maya's hands), dissolves smoothly and
//!   monotonically across `850..3200 uu`, reaches exact `0.0` far-horizon ink by `3200 uu`,
//!   applies strong `0.88` sky-edge softening on distant wreck ribs, and suppresses shallow
//!   midground snow-horizon stripes via the tightened `0.28..0.58` grazing convexity gate.
//!
//! Zero `wgpu` dependency and zero game-derived payloads (AGENTS.md rule 9).
//! AI-assisted (Antigravity / Gemini 4 Neon).

use ow_host::ambient_vfx::{
    AmbientQuadShape, AmbientVfxState, AmbientWeatherMode, DEFAULT_WEATHER_NEAR_FADE_START_UU,
    DEFAULT_WEATHER_SOFT_PARTICLE_RANGE_UU, SCREEN_SPLAT_CENTER_KEEPOUT_NDC,
    SNOWFLAKE_FADE_IN_DIST, SNOWFLAKE_MIN_DIST, SNOW_NEAR_KEEPOUT_XY, ScreenSnowSplat,
    ScreenSplatEdge, recommended_weather_soft_particle_params,
};
use ow_host::ink::{
    BL2_INK_HELPERS_WGSL, DEFAULT_INK_FAR_FADE_END_UU, DEFAULT_INK_NEAR_FADE_START_UU,
    InkDistanceProfile, WILLOW_INK_DIST_FADE_END_UU, WILLOW_INK_DIST_FADE_START_UU,
    WILLOW_INK_GRAZING_CURV_HI, WILLOW_INK_GRAZING_CURV_LO, WILLOW_INK_SKY_EDGE_FADE_WEIGHT,
    eval_willow_ink_distance_atten, eval_willow_ink_distance_atten_range,
    eval_willow_ink_grazing_gate, evaluate_ink_distance_weight,
};
use ow_host::render::EDGE_APPLY_SHADER;
use ow_host::vfx::{VFX_VERTEX_BYTES, build_screen_splat_vertices_into};

fn read_f32_le(bytes: &[u8], off: usize) -> f32 {
    f32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

#[test]
fn wave44_screen_snow_splats_stay_outer_rim_compact_subtle_and_bounded() {
    assert_eq!(SCREEN_SPLAT_CENTER_KEEPOUT_NDC, 0.78);

    let mut bytes = Vec::new();
    for &aspect in &[4.0_f32 / 3.0, 16.0 / 9.0, 21.0 / 9.0] {
        let mut amb = AmbientVfxState::arctic_blizzard(1.0);
        amb.set_outdoor_density(1.0);
        amb.set_screen_splat_viewport_aspect(aspect);

        let mut total_seen = 0usize;
        for _ in 0..120 {
            amb.step(0.15);
            let active = amb.active_screen_splat_count();
            assert!(
                active <= 3,
                "outer-rim frost speck count must stay bounded <= 3, got {active} (aspect={aspect})"
            );
            let splats = amb.collect_screen_snow_splats();
            assert!(splats.len() <= 3);

            let quad_count = build_screen_splat_vertices_into(&splats, true, &mut bytes);
            assert_eq!(quad_count, splats.len());
            assert_eq!(bytes.len(), quad_count * 4 * VFX_VERTEX_BYTES);

            for (idx, s) in splats.iter().enumerate() {
                total_seen += 1;
                assert!(
                    s.ndc_pos[0].abs() >= SCREEN_SPLAT_CENTER_KEEPOUT_NDC
                        || s.ndc_pos[1].abs() >= SCREEN_SPLAT_CENTER_KEEPOUT_NDC,
                    "splat center {:?} breached 0.78 keepout (aspect={aspect})",
                    s.ndc_pos
                );
                assert!(
                    s.half_extent_ndc[0] <= 0.05 && s.half_extent_ndc[1] <= 0.05,
                    "splat half_extent_ndc {:?} exceeded compact 0.05 ceiling",
                    s.half_extent_ndc
                );
                assert!(
                    s.alpha > 0.005 && s.alpha <= 0.14,
                    "splat alpha {} exceeded subtle 0.14 frost ceiling",
                    s.alpha
                );

                // Every rotated quad corner must remain strictly outside 0.78 NDC and vertex alpha <= 0.14.
                let base = idx * 4 * VFX_VERTEX_BYTES;
                for c in 0..4 {
                    let off = base + c * VFX_VERTEX_BYTES;
                    let x = read_f32_le(&bytes, off);
                    let y = read_f32_le(&bytes, off + 4);
                    let a = read_f32_le(&bytes, off + 32);
                    assert!(
                        x.abs() > SCREEN_SPLAT_CENTER_KEEPOUT_NDC
                            || y.abs() > SCREEN_SPLAT_CENTER_KEEPOUT_NDC,
                        "aspect={aspect} edge={:?} corner {c} ({x}, {y}) breached 0.78 keepout",
                        s.edge
                    );
                    assert!(
                        a <= 0.14 + 1e-6,
                        "packed vertex alpha {a} exceeded 0.14 ceiling"
                    );
                }
            }
        }
        assert!(
            total_seen >= 40,
            "expected sustained subtle rim splats over 18s blizzard (got {total_seen} for aspect={aspect})"
        );
    }

    // Even an artificially oversized alpha input is clamped cleanly to <= 0.14 by vertex packing.
    let synthetic_loud = [ScreenSnowSplat {
        edge: ScreenSplatEdge::Top,
        ndc_pos: [0.0, 0.90],
        half_extent_ndc: [0.032, 0.034],
        viewport_aspect: 16.0 / 9.0,
        roll_rad: 0.4,
        subuv_tile: 3,
        melt: 0.1,
        alpha: 0.95,
    }];
    let packed = build_screen_splat_vertices_into(&synthetic_loud, true, &mut bytes);
    assert_eq!(packed, 1);
    let clamped_alpha = read_f32_le(&bytes, 32);
    assert!(
        (clamped_alpha - 0.14).abs() < 1e-6,
        "vertex builder must enforce 0.14 alpha ceiling, got {clamped_alpha}"
    );
}

#[test]
fn wave44_world_snowflakes_stay_compact_flecks_and_fade_cleanly_near_camera() {
    assert_eq!(SNOW_NEAR_KEEPOUT_XY, 70.0);
    assert_eq!(SNOWFLAKE_MIN_DIST, 70.0);
    assert_eq!(DEFAULT_WEATHER_NEAR_FADE_START_UU, 120.0);
    assert_eq!(SNOWFLAKE_FADE_IN_DIST, 220.0);
    assert_eq!(
        recommended_weather_soft_particle_params(AmbientWeatherMode::SnowBlizzard, 1.0),
        (
            DEFAULT_WEATHER_SOFT_PARTICLE_RANGE_UU,
            DEFAULT_WEATHER_NEAR_FADE_START_UU
        )
    );

    let mut blizzard = AmbientVfxState::arctic_blizzard(1.0);
    let cam = [120.0_f32, -80.0, 65.0];
    let mut flake_count = 0usize;
    let min_near_dist_sq = 120.0_f64 * 120.0_f64;

    for _ in 0..20 {
        blizzard.step(0.10);
        let (alpha, add) = blizzard.collect_quads(cam);
        assert!(add.is_empty());
        for q in &alpha {
            if q.shape == AmbientQuadShape::Snowflake {
                flake_count += 1;
                assert!(
                    (1.15..=3.40).contains(&q.half_size),
                    "world snowflake half_size {} must stay compact (1.15..=3.40 uu)",
                    q.half_size
                );
                assert!(
                    q.dist_sq > min_near_dist_sq,
                    "world snowflake dist_sq {} breached 120 uu near-lens clearance",
                    q.dist_sq
                );
                assert!(
                    q.color[0] < 1.0 && q.color[1] < 1.0 && q.color[2] < 1.0,
                    "world snowflake linear RGB {:?} must remain sub-1.0",
                    q.color
                );
            }
        }
    }
    assert!(
        flake_count >= 100,
        "expected abundant compact windblown snowflakes, saw {flake_count}"
    );
}

#[test]
fn wave44_ink_keeps_full_foreground_below_850uu_and_dissolves_horizon_by_3200uu() {
    assert_eq!(WILLOW_INK_DIST_FADE_START_UU, 850.0);
    assert_eq!(WILLOW_INK_DIST_FADE_END_UU, 3_200.0);
    assert_eq!(DEFAULT_INK_NEAR_FADE_START_UU, 850.0);
    assert_eq!(DEFAULT_INK_FAR_FADE_END_UU, 3_200.0);
    assert_eq!(WILLOW_INK_SKY_EDGE_FADE_WEIGHT, 0.88);

    // 1. Close foreground actors/props (hands, shovel, Claptrap, nearby corpses <= 850 uu) keep exact 1.0 ink.
    for z in [25.0_f32, 180.0, 420.0, 700.0, 850.0] {
        assert_eq!(
            eval_willow_ink_distance_atten(z),
            1.0,
            "foreground z={z} uu must preserve 100% crisp BL2 ink"
        );
        assert_eq!(
            evaluate_ink_distance_weight(z),
            1.0,
            "InkDistanceProfile at foreground z={z} uu must preserve exact 1.0"
        );
    }

    // 2. Midground transition across 850..3200 uu decays smoothly and strictly monotonically.
    let samples = [1_000.0_f32, 1_400.0, 1_900.0, 2_400.0, 2_900.0];
    let mut prev_atten = 1.0_f32;
    let mut prev_profile = 1.0_f32;
    for z in samples {
        let a = eval_willow_ink_distance_atten(z);
        let p = evaluate_ink_distance_weight(z);
        assert!(
            a > 0.0 && a < prev_atten,
            "eval_willow_ink_distance_atten must decay strictly at z={z}: a={a} prev={prev_atten}"
        );
        assert!(
            p > 0.0 && p < prev_profile,
            "evaluate_ink_distance_weight must decay strictly at z={z}: p={p} prev={prev_profile}"
        );
        prev_atten = a;
        prev_profile = p;
    }

    // 3. Distant horizon ridges & fogged train wreckage (>= 3200 uu) dissolve completely to exact 0.0.
    for z in [3_200.0_f32, 4_000.0, 8_000.0, 20_000.0, 65_000.0] {
        assert_eq!(
            eval_willow_ink_distance_atten(z),
            0.0,
            "far-horizon z={z} uu must dissolve completely to 0.0"
        );
        assert_eq!(
            evaluate_ink_distance_weight(z),
            0.0,
            "InkDistanceProfile at far-horizon z={z} uu must dissolve completely to 0.0"
        );
    }
}

#[test]
fn wave44_ink_sky_edge_fade_and_grazing_gate_soften_distant_ribs_and_snow_stripes() {
    // 1. Sky-edge dissolve at <= 850 uu stays exact 1.0 (foreground silhouettes stay sharp).
    assert_eq!(
        eval_willow_ink_distance_atten_range(
            850.0,
            WILLOW_INK_DIST_FADE_START_UU,
            WILLOW_INK_DIST_FADE_END_UU,
            true
        ),
        1.0
    );

    // 2. At midpoint z = 2025 uu (t = 0.5), sky-bordering distant train ribs soften by
    //    (1.0 - 0.88 * 0.5) = 0.56 relative to interior seams!
    let z_mid = 0.5 * (WILLOW_INK_DIST_FADE_START_UU + WILLOW_INK_DIST_FADE_END_UU);
    let interior = eval_willow_ink_distance_atten_range(
        z_mid,
        WILLOW_INK_DIST_FADE_START_UU,
        WILLOW_INK_DIST_FADE_END_UU,
        false,
    );
    let sky_edge = eval_willow_ink_distance_atten_range(
        z_mid,
        WILLOW_INK_DIST_FADE_START_UU,
        WILLOW_INK_DIST_FADE_END_UU,
        true,
    );
    assert!(interior > 0.0 && sky_edge > 0.0);
    let ratio = sky_edge / interior;
    let expected_ratio = 1.0 - 0.5 * WILLOW_INK_SKY_EDGE_FADE_WEIGHT;
    assert!(
        (ratio - expected_ratio).abs() < 1e-4,
        "sky-edge ratio at midpoint must match 1 - 0.5*0.88 ({expected_ratio}), got {ratio}"
    );
    assert_eq!(
        eval_willow_ink_distance_atten_range(
            WILLOW_INK_DIST_FADE_END_UU,
            WILLOW_INK_DIST_FADE_START_UU,
            WILLOW_INK_DIST_FADE_END_UU,
            true
        ),
        0.0
    );

    // 3. Tightened grazing convexity gate (0.28..0.58) suppresses both flat grazing snow slopes
    //    (curv=0.0) and shallow rolling midground snow creases (curv=0.24) while preserving 90-deg
    //    corners and sharp silhouettes (curv=1.0).
    assert_eq!(WILLOW_INK_GRAZING_CURV_LO, 0.28);
    assert_eq!(WILLOW_INK_GRAZING_CURV_HI, 0.58);
    assert_eq!(eval_willow_ink_grazing_gate(0.0, 1.0), 0.0);
    assert_eq!(eval_willow_ink_grazing_gate(0.24, 1.0), 0.0);
    let mid_curv = eval_willow_ink_grazing_gate(0.43, 1.0);
    assert!(
        (mid_curv - 0.5).abs() < 0.02,
        "midpoint of 0.28..0.58 grazing gate should be ~0.5, got {mid_curv}"
    );
    assert_eq!(eval_willow_ink_grazing_gate(1.0, 1.0), 1.0);
}

#[test]
fn wave44_ink_wgsl_constants_and_non_finite_guards_stay_coherent() {
    // Both `BL2_INK_HELPERS_WGSL` and live `EDGE_APPLY_SHADER` mirror exact Wave 44 calibrated
    // 850..3200 uu far-horizon dissolve, 0.88 sky-edge weight, and 0.28..0.58 grazing gate.
    assert!(BL2_INK_HELPERS_WGSL.contains("ink_far_distance_atten_range(d_c, near_plane, 850.0, 3200.0, false)"));
    assert!(BL2_INK_HELPERS_WGSL.contains("let sky_mul = 1.0 - 0.88 * t;"));
    assert!(BL2_INK_HELPERS_WGSL.contains("clamp(0.28 * normal_threshold_scale, 0.0, 0.88)"));

    assert!(EDGE_APPLY_SHADER.contains("fn edge_pair_convexity("));
    assert!(EDGE_APPLY_SHADER.contains("fn edge_grazing_gate("));
    assert!(EDGE_APPLY_SHADER.contains("return smoothstep(0.28, 0.58, curv);"));
    assert!(EDGE_APPLY_SHADER.contains("fn edge_far_distance_atten("));
    assert!(EDGE_APPLY_SHADER.contains("if (z_c <= 850.0)"));
    assert!(EDGE_APPLY_SHADER.contains("if (z_c >= 3200.0)"));
    assert!(EDGE_APPLY_SHADER.contains("let sky_mul = 1.0 - 0.88 * t;"));
    // Verified against `ORACLE-LIVE-3` (`ref_01..05_final.png`): real BL2's
    // `FEdgeDetectionPostProcessBlendPixelShader` applies `smoothstep(0.10, 1.00, g)` without a
    // `3200 uu` hard cutoff or grazing gate; optional `fog_keep` remains available for callers.
    assert!(EDGE_APPLY_SHADER.contains("smoothstep(edge_lo, 1.00, g) * fog_keep"));
    assert!(!EDGE_APPLY_SHADER.contains("pow("), "EDGE_APPLY_SHADER must avoid unguarded pow()");
    assert!(!EDGE_APPLY_SHADER.contains("normalize("), "EDGE_APPLY_SHADER must avoid bare normalize()");

    // Non-finite inputs never produce NaN or exceed [0.0, 1.0].
    let profile = InkDistanceProfile::default();
    assert_eq!(profile.near_fade_start_uu, 850.0);
    assert_eq!(profile.far_fade_end_uu, 3_200.0);
    assert_eq!(profile.far_floor, 0.0);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -50.0] {
        let a = eval_willow_ink_distance_atten(bad);
        let p = profile.evaluate_ink_distance_weight(bad);
        let e = profile.attenuate_edge(0.8, bad);
        assert!(a.is_finite() && (0.0..=1.0).contains(&a), "atten({bad:?})={a:?}");
        assert!(p.is_finite() && (0.0..=1.0).contains(&p), "profile({bad:?})={p:?}");
        assert!(e.is_finite() && (0.0..=1.0).contains(&e), "edge({bad:?})={e:?}");
    }
    assert_eq!(profile.attenuate_edge(f32::NAN, 300.0), 0.0);
    assert_eq!(profile.attenuate_edge(1.0, 300.0), 1.0);
    assert_eq!(profile.attenuate_edge(1.0, 3_200.0), 0.0);
}
