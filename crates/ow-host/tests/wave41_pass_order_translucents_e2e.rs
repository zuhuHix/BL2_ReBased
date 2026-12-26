//! Wave 41 pure-CPU synthetic CI tests for pass-order separation and translucent over-inking fix:
//! 1. `Modulate` decals (wall grime/graffiti) always partition strictly BEFORE `Translucent` and
//!    `Additive` sheets (`BorealisMesh` aurora, glass, fogsheets) regardless of camera distance.
//! 2. Exact back-to-front distance ordering and deterministic `(batch_idx, instance_idx)`
//!    tie-breaking are preserved within each blended sub-pass (including `NaN`/`±Inf` distance guards).
//! 3. `post_fog_edge_apply` schedules strictly AFTER `fullscreen_height_fog` + `Modulate` decals
//!    and strictly BEFORE `Translucent`/`Additive` sheets and `post_ink_translucent`, while honoring
//!    every `DebugPassMode` (`Final`, `NoOutline`, `NoPost`, `NoDShadowNoFogNoPost`),
//!    `ink_outlines_enabled`, and finite `world_ink_strength` gate.
//!
//! AI-assisted (Antigravity / Gemini). Synthetic pure-CPU fixtures only (zero `wgpu` devices in
//! default CI). All host pass-ordering rules remain **UNVERIFIED** against running `Borderlands2.exe`.

use ow_host::draw::back_to_front_into;
use ow_host::material::Blend;
use ow_host::render::{
    BlendedSubPass, DebugPassMode, ScenePostOpaquePass, ScenePostOpaquePassInputs,
    blended_sub_pass_for_blend, compare_blended_draw_order,
    partition_blended_draws_modulate_first, plan_post_opaque_passes,
};

#[test]
fn blend_mode_maps_modulate_before_translucent_and_additive() {
    assert_eq!(
        blended_sub_pass_for_blend(Blend::Modulate),
        Some(BlendedSubPass::ModulateDecals)
    );
    assert_eq!(
        blended_sub_pass_for_blend(Blend::Translucent),
        Some(BlendedSubPass::TranslucentAndAdditive)
    );
    assert_eq!(
        blended_sub_pass_for_blend(Blend::Additive),
        Some(BlendedSubPass::TranslucentAndAdditive)
    );
    assert_eq!(blended_sub_pass_for_blend(Blend::Opaque), None);
    assert_eq!(blended_sub_pass_for_blend(Blend::Masked), None);
    assert!(BlendedSubPass::ModulateDecals < BlendedSubPass::TranslucentAndAdditive);
}

#[test]
fn partition_modulate_first_places_near_modulate_before_far_translucent_and_preserves_order() {
    // Batch 0 = Translucent (far glass / fogsheet)
    // Batch 1 = Modulate (near wall grime decal)
    // Batch 2 = Additive (very far BorealisMesh aurora ribbon)
    // Batch 3 = Modulate (mid-distance graffiti decal)
    // Batch 4 = Translucent (near window glass)
    let is_modulate = |batch_idx: usize| matches!(batch_idx, 1 | 3);

    let eye = [0.0_f32, 0.0, 0.0];
    let raw = vec![
        (0usize, 0u32, [500.0_f32, 0.0, 0.0]),   // Translucent at d=500
        (1usize, 0u32, [50.0_f32, 0.0, 0.0]),    // Modulate at d=50 (very close!)
        (2usize, 0u32, [9000.0_f32, 0.0, 0.0]),  // Additive aurora at d=9000
        (3usize, 1u32, [300.0_f32, 0.0, 0.0]),   // Modulate at d=300
        (4usize, 0u32, [120.0_f32, 0.0, 0.0]),   // Translucent at d=120
        (3usize, 0u32, [300.0_f32, 0.0, 0.0]),   // Modulate at d=300 (tie with instance 1)
    ];

    let mut sorted = Vec::new();
    back_to_front_into(&raw, eye, &mut sorted);

    let modulate_count = partition_blended_draws_modulate_first(&mut sorted, is_modulate);
    assert_eq!(modulate_count, 3);
    assert_eq!(sorted.len(), 6);

    let modulate_keys: Vec<(usize, u32)> = sorted[..modulate_count]
        .iter()
        .map(|&(_, b, k)| (b, k))
        .collect();
    let translucent_keys: Vec<(usize, u32)> = sorted[modulate_count..]
        .iter()
        .map(|&(_, b, k)| (b, k))
        .collect();

    // Modulate sub-pass preserves back-to-front (d=300 before d=50) and ascending instance tie-break (0 before 1).
    assert_eq!(modulate_keys, vec![(3, 0), (3, 1), (1, 0)]);
    // Translucent/Additive sub-pass preserves back-to-front (d=9000 -> d=500 -> d=120).
    assert_eq!(translucent_keys, vec![(2, 0), (0, 0), (4, 0)]);
}

#[test]
fn partition_modulate_first_handles_empty_all_modulate_and_all_translucent_slices() {
    let mut empty: Vec<(f64, usize, u32)> = Vec::new();
    assert_eq!(partition_blended_draws_modulate_first(&mut empty, |_| true), 0);

    let mut all_mod = vec![(900.0, 2, 0), (400.0, 1, 0), (100.0, 0, 0)];
    let expected_all_mod = all_mod.clone();
    assert_eq!(
        partition_blended_draws_modulate_first(&mut all_mod, |_| true),
        3
    );
    assert_eq!(all_mod, expected_all_mod);

    let mut all_trans = vec![(900.0, 2, 0), (400.0, 1, 0), (100.0, 0, 0)];
    let expected_all_trans = all_trans.clone();
    assert_eq!(
        partition_blended_draws_modulate_first(&mut all_trans, |_| false),
        0
    );
    assert_eq!(all_trans, expected_all_trans);

    // Already partitioned: zero reordering, exact split index.
    let mut pre_split = vec![(500.0, 1, 0), (100.0, 1, 1), (900.0, 0, 0), (200.0, 0, 1)];
    let expected_pre = pre_split.clone();
    assert_eq!(
        partition_blended_draws_modulate_first(&mut pre_split, |b| b == 1),
        2
    );
    assert_eq!(pre_split, expected_pre);
}

#[test]
fn compare_blended_draw_order_is_total_deterministic_and_nan_safe() {
    let mut items = vec![
        (BlendedSubPass::TranslucentAndAdditive, 10_000.0, 0usize, 0u32),
        (BlendedSubPass::ModulateDecals, 4.0, 5, 2),
        (BlendedSubPass::ModulateDecals, 4.0, 5, 0),
        (BlendedSubPass::ModulateDecals, f64::NAN, 1, 0),
        (BlendedSubPass::ModulateDecals, 4.0, 2, 1),
        (BlendedSubPass::TranslucentAndAdditive, f64::INFINITY, 3, 0),
        (BlendedSubPass::TranslucentAndAdditive, 250.0, 4, 1),
        (BlendedSubPass::TranslucentAndAdditive, 250.0, 4, 0),
    ];
    items.sort_by(|&a, &b| compare_blended_draw_order(a, b));

    let ordered_ids: Vec<(BlendedSubPass, usize, u32)> =
        items.iter().map(|&(sp, _, b, k)| (sp, b, k)).collect();
    assert_eq!(
        ordered_ids,
        vec![
            (BlendedSubPass::ModulateDecals, 2, 1),
            (BlendedSubPass::ModulateDecals, 5, 0),
            (BlendedSubPass::ModulateDecals, 5, 2),
            (BlendedSubPass::ModulateDecals, 1, 0),
            (BlendedSubPass::TranslucentAndAdditive, 0, 0),
            (BlendedSubPass::TranslucentAndAdditive, 4, 0),
            (BlendedSubPass::TranslucentAndAdditive, 4, 1),
            (BlendedSubPass::TranslucentAndAdditive, 3, 0),
        ]
    );
}

#[test]
fn post_opaque_pass_plan_runs_edge_apply_after_fog_and_modulate_and_before_translucents() {
    let full = plan_post_opaque_passes(ScenePostOpaquePassInputs {
        debug_pass_mode: DebugPassMode::Final,
        ink_outlines_enabled: true,
        world_ink_strength: 0.85,
        has_active_fog: true,
        has_inv_view_proj: true,
        has_scene_copy_bindings: true,
        modulate_draw_count: 4,
        translucent_additive_draw_count: 7,
        has_post_ink_translucent_hook: true,
    });
    assert_eq!(
        full,
        vec![
            ScenePostOpaquePass::FullscreenHeightFog,
            ScenePostOpaquePass::SceneColorDepthCopy,
            ScenePostOpaquePass::BlendedModulateDecals,
            ScenePostOpaquePass::PostFogWorldEdgeApply,
            ScenePostOpaquePass::BlendedTranslucentAndAdditive,
            ScenePostOpaquePass::PostInkTranslucentHook,
        ]
    );

    // Zero empty passes opened when modulate or translucent counts are 0.
    let no_blended = plan_post_opaque_passes(ScenePostOpaquePassInputs {
        debug_pass_mode: DebugPassMode::Final,
        ink_outlines_enabled: true,
        world_ink_strength: 1.0,
        has_active_fog: true,
        has_inv_view_proj: true,
        has_scene_copy_bindings: true,
        modulate_draw_count: 0,
        translucent_additive_draw_count: 0,
        has_post_ink_translucent_hook: false,
    });
    assert_eq!(
        no_blended,
        vec![
            ScenePostOpaquePass::FullscreenHeightFog,
            ScenePostOpaquePass::PostFogWorldEdgeApply,
        ]
    );
}

#[test]
fn post_opaque_pass_plan_honors_debug_stages_and_ink_gates() {
    let base = ScenePostOpaquePassInputs {
        debug_pass_mode: DebugPassMode::Final,
        ink_outlines_enabled: true,
        world_ink_strength: 0.85,
        has_active_fog: true,
        has_inv_view_proj: true,
        has_scene_copy_bindings: false,
        modulate_draw_count: 2,
        translucent_additive_draw_count: 3,
        has_post_ink_translucent_hook: true,
    };

    // --stage nooutline: skips PostFogWorldEdgeApply, keeps fog + Modulate + Translucent + hook.
    let no_outline = plan_post_opaque_passes(ScenePostOpaquePassInputs {
        debug_pass_mode: DebugPassMode::NoOutline,
        ..base
    });
    assert_eq!(
        no_outline,
        vec![
            ScenePostOpaquePass::FullscreenHeightFog,
            ScenePostOpaquePass::BlendedModulateDecals,
            ScenePostOpaquePass::BlendedTranslucentAndAdditive,
            ScenePostOpaquePass::PostInkTranslucentHook,
        ]
    );

    // --stage nopost: skips PostFogWorldEdgeApply, keeps fog + both blended sub-passes.
    let no_post = plan_post_opaque_passes(ScenePostOpaquePassInputs {
        debug_pass_mode: DebugPassMode::NoPost,
        ..base
    });
    assert_eq!(no_post, no_outline);

    // NoDShadowNoFogNoPost: skips both fog and world ink, preserves Modulate-before-Translucent.
    let raw = plan_post_opaque_passes(ScenePostOpaquePassInputs {
        debug_pass_mode: DebugPassMode::NoDShadowNoFogNoPost,
        ..base
    });
    assert_eq!(
        raw,
        vec![
            ScenePostOpaquePass::BlendedModulateDecals,
            ScenePostOpaquePass::BlendedTranslucentAndAdditive,
            ScenePostOpaquePass::PostInkTranslucentHook,
        ]
    );

    // ink_outlines_enabled == false or non-positive/non-finite ink strength skips EdgeApply.
    for (enabled, strength) in [
        (false, 0.85_f32),
        (true, 0.0_f32),
        (true, -0.5_f32),
        (true, f32::NAN),
        (true, f32::INFINITY),
    ] {
        let passes = plan_post_opaque_passes(ScenePostOpaquePassInputs {
            ink_outlines_enabled: enabled,
            world_ink_strength: strength,
            ..base
        });
        assert!(
            !passes.contains(&ScenePostOpaquePass::PostFogWorldEdgeApply),
            "expected PostFogWorldEdgeApply disabled for enabled={enabled}, strength={strength:?}"
        );
    }
}
