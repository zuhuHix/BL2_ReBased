//! Wave 25 #3 E2E verification suite: Draw Plan, Lightmap Binding & 3D Inventory Backdrop Scene
//! hardening (`draw.rs`, `lightmap.rs`, `inventory_scene.rs`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//!
//! 100% synthetic fixtures only (`AGENTS.md` rule 9). Verifies:
//! - Degenerate / NaN / Inf draw bounds, bounding spheres, scale matrices & normal matrices.
//! - Deterministic `back_to_front` ordering with NaN/Inf origins/eyes.
//! - Strict `SPATIAL_CLUSTER_MAX_SUB_BATCHES` cap enforcement in `split_wide_opaque_batch`.
//! - `DrawBatchBudgetSummary` / `DrawPlan::batch_budget_summary` health & zero-panic anomaly audits.
//! - `lightmap.rs` `#1393` / `#1435` SDF bit-identity plus finite sanitization, scale/bias guards,
//!   and UV rect validation / clamping.
//! - `inventory_scene.rs` `EquipSlotFocus` framing presets, rarity-tinted studio fill light
//!   interpolation across all 8 tiers, unified `InventoryBackdropRig` orbit/zoom smoothing, and
//!   NaN/Inf/zero-dt rejection.
//! - Compile-time `Send + Sync` bounds on all newly added public types.

use std::path::PathBuf;

use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_core::units::Rotator;
use ow_host::draw::{
    BoundingSphere, DrawBatchBudgetSummary, DrawPlan, Instance, SPATIAL_CLUSTER_MAX_SUB_BATCHES,
    back_to_front, back_to_front_into, is_scale_matrix_degenerate, is_valid_aabb, normal_matrix,
    sanitize_normal_matrix, split_wide_opaque_batch, union_aabb_finite,
};
use ow_host::frame::Affine;
use ow_host::inventory_scene::{
    EquipSlotFocus, INSPECT_ORBIT_PITCH_MAX_DEG, INSPECT_ORBIT_PITCH_MIN_DEG,
    INSPECT_ORBIT_ZOOM_DEFAULT, INSPECT_ORBIT_ZOOM_MAX, INSPECT_ORBIT_ZOOM_MIN,
    InspectOrbitController, InspectPresetPose, InspectRarityTier, InventoryBackdropLightRig,
    InventoryBackdropLightState, InventoryBackdropRig, inspect_rarity_rim_lights_all,
};
use ow_host::lightmap::{
    DEFAULT_LIGHT_SOURCE_ANGLE, DEFAULT_SHADOW_EXPONENT, MAX_LIGHTMAP_SCALE, MAX_PENUMBRA_SIZE,
    MIN_PENUMBRA_SIZE, SdfShadowParameters, clamp_lightmap_uv, is_valid_lightmap_uv_rect,
    sanitize_lightmap_bias, sanitize_lightmap_scale, sanitize_lightmap_scale_clamped,
    sanitize_lightmap_uv_rect, transform_and_clamp_lightmap_uv,
};
use ow_host::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, Scene,
    SceneAssets, SceneMesh,
};

fn assert_send_sync<T: Send + Sync>() {}

fn synthetic_quad_mesh(half: f32) -> MeshAsset {
    let mut lod = MeshLod::default();
    lod.vertices = [
        [-half, -half, 0.0],
        [half, -half, 0.0],
        [half, half, 0.0],
        [-half, half, 0.0],
    ]
    .into_iter()
    .enumerate()
    .map(|(i, pos)| {
        let mut v = MeshVertex::default();
        v.position = pos;
        v.normal = [0.0, 0.0, 1.0];
        v.uvs = vec![[i as f32 * 0.25, i as f32 * 0.25]];
        v
    })
    .collect();
    lod.indices = vec![0, 2, 1, 0, 3, 2];
    let mut section = MeshSection::default();
    section.first_index = 0;
    section.face_count = 2;
    section.min_vertex = 0;
    section.max_vertex = 3;
    lod.sections = vec![section];

    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    asset
}

fn synthetic_draw_plan(instance_count: usize, spread_uu: f32) -> DrawPlan {
    let mut scene = Scene::empty("SynthWave25Draw_P", SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        "Synth.Crate".to_string(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(synthetic_quad_mesh(32.0)),
            section_materials: vec![None],
        },
    );
    for idx in 0..instance_count {
        let loc = [
            idx as f32 * spread_uu,
            (idx % 3) as f32 * 512.0,
            0.0,
        ];
        scene.placements.insert(
            ExportKey {
                level: 0,
                export: (idx + 1) as i32,
            },
            Placement {
                path: format!("TheWorld.PersistentLevel.StaticMeshActor_{idx}.StaticMeshComponent0"),
                owner_class: "Engine.StaticMeshActor".to_string(),
                mesh: "Synth.Crate".to_string(),
                pose: Pose::Attached {
                    actor: ActorPose {
                        location: loc,
                        rotation: Rotator::default(),
                        draw_scale: 1.0,
                        draw_scale3d: [1.0, 1.0, 1.0],
                    },
                    component: ComponentPose {
                        translation: [0.0, 0.0, 0.0],
                        rotation: Rotator::default(),
                        scale: 1.0,
                        scale3d: [1.0, 1.0, 1.0],
                    },
                },
                hidden: HiddenFlags {
                    hidden_game: false,
                    owner_hidden: false,
                },
                materials: vec![None],
            },
        );
    }
    DrawPlan::build(&scene)
}

#[test]
fn send_sync_bounds_cover_all_wave25_types() {
    assert_send_sync::<BoundingSphere>();
    assert_send_sync::<DrawBatchBudgetSummary>();
    assert_send_sync::<SdfShadowParameters>();
    assert_send_sync::<EquipSlotFocus>();
    assert_send_sync::<InventoryBackdropLightState>();
    assert_send_sync::<InventoryBackdropLightRig>();
    assert_send_sync::<InventoryBackdropRig>();
    assert_send_sync::<InspectPresetPose>();
    assert_send_sync::<InspectOrbitController>();
}

#[test]
fn draw_bounds_spheres_and_scale_matrices_guard_nan_inf_and_degenerates() {
    // Valid AABB & BoundingSphere.
    let valid = ([-10.0, -20.0, -30.0], [10.0, 20.0, 30.0]);
    assert!(is_valid_aabb(valid));
    let sphere = BoundingSphere::from_aabb(valid).expect("valid sphere");
    assert!(sphere.is_valid());
    assert_eq!(sphere.center, [0.0, 0.0, 0.0]);
    let expected_r = ow_core::num::sqrt_f64(10.0_f64 * 10.0 + 20.0 * 20.0 + 30.0 * 30.0) as f32;
    assert!((sphere.radius - expected_r).abs() < 1e-4);
    assert!(sphere.is_within_distance([100.0, 0.0, 0.0], 100.0));
    assert!(!sphere.is_within_distance([200.0, 0.0, 0.0], 100.0));
    assert!(!sphere.is_within_distance([f32::NAN, 0.0, 0.0], 100.0));
    assert!(!sphere.is_within_distance([0.0, 0.0, 0.0], f32::INFINITY));
    assert!(!sphere.is_within_distance([0.0, 0.0, 0.0], -1.0));
    assert_eq!(sphere.distance_to_point([f32::INFINITY, 0.0, 0.0]), None);

    // Inverted, NaN, Inf, and overflowing AABBs rejected.
    let inverted = ([5.0, 0.0, 0.0], [-5.0, 0.0, 0.0]);
    let nan_aabb = ([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]);
    let inf_aabb = ([0.0, 0.0, 0.0], [f32::INFINITY, 1.0, 1.0]);
    let huge_aabb = ([-f32::MAX, -f32::MAX, 0.0], [f32::MAX, f32::MAX, 0.0]);
    assert!(!is_valid_aabb(inverted));
    assert!(!is_valid_aabb(nan_aabb));
    assert!(!is_valid_aabb(inf_aabb));
    assert_eq!(BoundingSphere::from_aabb(inverted), None);
    assert_eq!(BoundingSphere::from_aabb(nan_aabb), None);
    assert_eq!(BoundingSphere::from_aabb(inf_aabb), None);
    assert_eq!(BoundingSphere::from_aabb(huge_aabb), None);
    assert_eq!(union_aabb_finite(valid, nan_aabb), None);
    assert_eq!(union_aabb_finite(valid, inverted), None);
    assert_eq!(
        union_aabb_finite(valid, ([0.0, 0.0, 0.0], [50.0, 0.0, 0.0])),
        Some(([-10.0, -20.0, -30.0], [50.0, 20.0, 30.0]))
    );

    // Degenerate / non-finite scale & normal matrices.
    let identity_cols = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    assert!(!is_scale_matrix_degenerate(&identity_cols));

    let zero_scale_cols = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    assert!(is_scale_matrix_degenerate(&zero_scale_cols));

    let nan_cols = [
        [f32::NAN, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];
    assert!(is_scale_matrix_degenerate(&nan_cols));

    let flattened = Affine {
        rows: [[1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]],
        translation: [0.0, 0.0, 0.0],
    };
    assert_eq!(normal_matrix(&flattened), [[0.0; 3]; 3]);
    assert_eq!(
        sanitize_normal_matrix(&flattened),
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    );
    let non_finite_affine = Affine {
        rows: [[f64::NAN, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0, 0.0, 0.0],
    };
    assert_eq!(normal_matrix(&non_finite_affine), [[0.0; 3]; 3]);
    assert_eq!(
        sanitize_normal_matrix(&non_finite_affine),
        [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
    );
}

#[test]
fn draw_back_to_front_and_spatial_split_cap_handle_hostile_inputs() {
    // Non-finite origins never hijack the front of back-to-front draw order.
    let items = [
        (0usize, 0u32, [f32::NAN, 0.0, 0.0]),
        (1, 0, [50.0, 0.0, 0.0]),
        (2, 0, [f32::INFINITY, 0.0, 0.0]),
        (3, 0, [200.0, 0.0, 0.0]),
        (4, 0, [10.0, 0.0, 0.0]),
    ];
    let order = back_to_front(&items, [0.0, 0.0, 0.0]);
    assert_eq!(order, vec![(3, 0), (1, 0), (4, 0), (0, 0), (2, 0)]);

    let mut scratch = Vec::new();
    back_to_front_into(&items, [f32::NAN, 0.0, 0.0], &mut scratch);
    assert_eq!(
        scratch.iter().map(|&(_, b, i)| (b, i)).collect::<Vec<_>>(),
        vec![(0, 0), (1, 0), (2, 0), (3, 0), (4, 0)]
    );

    // Extreme world spread (160,000 uu steps across 48 instances) must never exceed the cap.
    let plan = synthetic_draw_plan(48, 160_000.0);
    assert!(plan.stats.drawn == 48);
    let key = plan.batches[0].key;
    let all_instances: Vec<Instance> = plan
        .batches
        .iter()
        .flat_map(|b| b.instances.iter().copied())
        .collect();
    assert_eq!(all_instances.len(), 48);
    let local = ([-32.0, -32.0, 0.0], [32.0, 32.0, 0.0]);
    let full = (
        [-32.0, -32.0, 0.0],
        [47.0 * 160_000.0 + 32.0, 1024.0 + 32.0, 0.0],
    );
    let split = split_wide_opaque_batch(key, all_instances.clone(), local, full);
    assert!(
        split.len() <= SPATIAL_CLUSTER_MAX_SUB_BATCHES,
        "split produced {} sub-batches > cap {}",
        split.len(),
        SPATIAL_CLUSTER_MAX_SUB_BATCHES
    );
    assert_eq!(
        split.iter().map(|b| b.instances.len()).sum::<usize>(),
        48
    );

    // Degenerate/inverted local bounds refuse splitting without panicking.
    let degenerate_split = split_wide_opaque_batch(
        key,
        all_instances,
        ([10.0, 0.0, 0.0], [-10.0, 0.0, 0.0]),
        ([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]),
    );
    assert_eq!(degenerate_split.len(), 1);
    assert_eq!(degenerate_split[0].bounds, None);
}

#[test]
fn draw_batch_budget_summary_reports_health_and_detects_every_anomaly() {
    let healthy = synthetic_draw_plan(4, 256.0);
    let summary = healthy.batch_budget_summary();
    assert!(summary.is_healthy(), "expected healthy summary: {summary:?}");
    assert_eq!(summary.total_instances, 4);
    assert_eq!(summary.total_triangles, 8);
    assert_eq!(summary.opaque_batches, 1);
    assert_eq!(summary.bounded_batches, 1);
    assert_eq!(summary.uncullable_batches, 0);

    // Inject every anomaly class into a mutable synthetic DrawPlan copy.
    let mut bad = healthy.clone();
    bad.batches[0].bounds = Some(([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]));
    bad.batches[0].key.mesh = u32::MAX;
    bad.batches[0].key.material = Some(999);
    bad.batches[0].key.lighting = Some(999);
    bad.batches[0].instances[0].world.cols[0][0] = 0.0;
    bad.batches[0].instances[1].world.cols[3][0] = f32::INFINITY;

    let bad_summary = bad.batch_budget_summary();
    assert!(!bad_summary.is_healthy());
    assert_eq!(bad_summary.non_finite_bound_batches, 1);
    assert_eq!(bad_summary.invalid_sphere_batches, 1);
    assert_eq!(bad_summary.invalid_mesh_ref_batches, 1);
    assert_eq!(bad_summary.invalid_material_ref_batches, 1);
    assert_eq!(bad_summary.invalid_lighting_ref_batches, 1);
    assert_eq!(bad_summary.degenerate_scale_instances, 1); // zero scale on instance 0
    assert_eq!(bad_summary.non_finite_transform_instances, 1); // Inf translation on instance 1

    // Exceeding SPATIAL_CLUSTER_MAX_SUB_BATCHES for one BatchKey flags a cap violation.
    let mut over_cap = healthy.clone();
    let template = over_cap.batches[0].clone();
    over_cap.batches.clear();
    for _ in 0..(SPATIAL_CLUSTER_MAX_SUB_BATCHES + 1) {
        over_cap.batches.push(template.clone());
    }
    let over_summary = over_cap.batch_budget_summary();
    assert!(!over_summary.is_healthy());
    assert_eq!(over_summary.spatial_split_cap_violations, 1);
}

#[test]
fn lightmap_sdf_parity_and_scale_bias_uv_sanitization() {
    // Preserve #1393 / #1435 exact SDF math bit-identically.
    let sdf = SdfShadowParameters::from_directional_light(1.5, 8.0);
    assert!(sdf.is_finite());
    assert_eq!(sdf.sanitized(), sdf);
    assert_eq!(sdf.penumbra_size.to_bits(), 0.5_f32.to_bits());
    assert_eq!(sdf.shadow_exponent.to_bits(), 8.0_f32.to_bits());
    assert_eq!(sdf.p_y.to_bits(), 2.0_f32.to_bits());
    assert_eq!(sdf.p_x.to_bits(), (-0.25_f32).to_bits());
    assert!((sdf.evaluate(0.5) - (1.0 / 256.0)).abs() < 1e-6);
    assert_eq!(sdf.evaluate_sanitized(0.5).to_bits(), sdf.evaluate(0.5).to_bits());
    assert_eq!(
        SdfShadowParameters::from_directional_light(0.0, 2.0).penumbra_size,
        MIN_PENUMBRA_SIZE
    );
    assert_eq!(
        SdfShadowParameters::from_directional_light(10.0, 2.0).penumbra_size,
        MAX_PENUMBRA_SIZE
    );

    // Manually corrupted SDF structs are sanitized safely without producing NaN/Inf.
    let mut poisoned = sdf;
    poisoned.light_source_angle = f32::NAN;
    poisoned.shadow_exponent = -5.0;
    poisoned.penumbra_size = 0.0;
    poisoned.p_x = f32::INFINITY;
    poisoned.p_y = f32::NEG_INFINITY;
    assert!(!poisoned.is_finite());
    let healed = poisoned.sanitized();
    assert!(healed.is_finite());
    assert_eq!(healed.light_source_angle, DEFAULT_LIGHT_SOURCE_ANGLE);
    assert_eq!(healed.shadow_exponent, DEFAULT_SHADOW_EXPONENT);
    let vis = poisoned.evaluate_sanitized(0.5);
    assert!(vis.is_finite() && (0.0..=1.0).contains(&vis));
    assert_eq!(poisoned.evaluate_sanitized(f32::NAN), 1.0);

    // Scale/bias sanitization.
    assert_eq!(
        sanitize_lightmap_scale([4.25, f32::NAN, -1.0]),
        [4.25, 0.0, 0.0]
    );
    assert_eq!(
        sanitize_lightmap_scale([f32::INFINITY, f32::NEG_INFINITY, 0.5]),
        [0.0, 0.0, 0.5]
    );
    assert_eq!(
        sanitize_lightmap_scale_clamped([5000.0, 2.0, f32::NAN]),
        [MAX_LIGHTMAP_SCALE, 2.0, 0.0]
    );
    assert_eq!(
        sanitize_lightmap_bias([f32::NAN, -0.25, f32::INFINITY]),
        [0.0, -0.25, 0.0]
    );

    // UV rect validation & coordinate clamping.
    assert!(is_valid_lightmap_uv_rect([0.5, 0.25], [0.1, 0.2]));
    assert!(!is_valid_lightmap_uv_rect([0.0, 0.25], [0.1, 0.2]));
    assert!(!is_valid_lightmap_uv_rect([0.5, f32::NAN], [0.1, 0.2]));
    assert!(!is_valid_lightmap_uv_rect([0.5, 0.25], [f32::INFINITY, 0.2]));
    assert_eq!(
        sanitize_lightmap_uv_rect([0.5, 0.25], [0.1, 0.2]),
        Some(([0.5, 0.25], [0.1, 0.2]))
    );
    assert_eq!(sanitize_lightmap_uv_rect([0.0, 0.25], [0.1, 0.2]), None);

    assert_eq!(clamp_lightmap_uv([-0.5, 1.5]), [0.0, 1.0]);
    assert_eq!(clamp_lightmap_uv([f32::NAN, f32::INFINITY]), [0.0, 0.0]);
    assert_eq!(
        transform_and_clamp_lightmap_uv([0.5, 0.5], [0.5, 0.5], [0.25, 0.6]),
        [0.5, 0.85]
    );
    assert_eq!(
        transform_and_clamp_lightmap_uv([0.5, 0.5], [f32::NAN, 0.5], [0.0, 0.0]),
        [0.0, 0.0]
    );
    assert_eq!(
        transform_and_clamp_lightmap_uv([2.0, -2.0], [1.0, 1.0], [0.0, 0.0]),
        [1.0, 0.0]
    );
}

#[test]
fn inventory_backdrop_slot_presets_rarity_lights_and_orbit_smoothing() {
    // Verify all 6 EquipSlotFocus presets are distinct, finite, and cycle cleanly.
    let mut seen_labels = std::collections::BTreeSet::new();
    let mut cur = EquipSlotFocus::Weapon;
    for expected in EquipSlotFocus::ALL {
        assert_eq!(cur, expected);
        assert!(seen_labels.insert(cur.label()));
        assert!(cur.target_pose().is_finite());
        assert_eq!(cur.next().prev(), cur);
        assert_eq!(cur.prev().next(), cur);
        cur = cur.next();
    }
    assert_eq!(cur, EquipSlotFocus::Weapon);
    assert_eq!(EquipSlotFocus::from_slot_name("class_mod"), EquipSlotFocus::ClassMod);
    assert_eq!(EquipSlotFocus::from_slot_name("COM"), EquipSlotFocus::ClassMod);
    assert_eq!(EquipSlotFocus::from_slot_name("artifact"), EquipSlotFocus::Relic);
    assert_eq!(EquipSlotFocus::from_slot_name("unknown"), EquipSlotFocus::BackpackOverview);

    // Rarity-tinted studio fill light interpolation across all 8 tiers (including Seraph).
    let all_rims = inspect_rarity_rim_lights_all();
    assert_eq!(all_rims.len(), 8);
    let seraph = InventoryBackdropLightState::from_rarity_name("Seraph");
    let etech = InventoryBackdropLightState::from_rarity_name("E-Tech");
    assert!(seraph.is_finite() && etech.is_finite());
    assert_ne!(seraph.rim_color, etech.rim_color);
    assert_ne!(seraph.fill_color, etech.fill_color);

    let mid = seraph.lerp(&etech, 0.5);
    assert!(mid.is_finite());
    assert_eq!(seraph.lerp(&etech, f32::NAN), seraph);

    let mut light_rig = InventoryBackdropLightRig::new().with_lerp_rate(12.0);
    light_rig.set_target_tier(InspectRarityTier::Legendary);
    assert!(light_rig.is_transitioning());
    // Hostile dt rejected without mutation.
    let before = light_rig;
    assert!(!light_rig.step(0.0));
    assert!(!light_rig.step(-0.1));
    assert!(!light_rig.step(f32::NAN));
    assert!(!light_rig.step(f32::INFINITY));
    assert_eq!(light_rig, before);

    for _ in 0..120 {
        assert!(light_rig.step(1.0 / 60.0));
    }
    assert!(!light_rig.is_transitioning());
    assert_eq!(
        light_rig.current(),
        InventoryBackdropLightState::from_rarity_tier(InspectRarityTier::Legendary)
    );
    let lighting = light_rig
        .current()
        .to_lighting([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    assert!(lighting.sun_direction.iter().all(|v| v.is_finite()));

    // Unified InventoryBackdropRig: shortest-arc yaw wrap (342 -> 24 = +42 deg, not -318 deg).
    let mut rig = InventoryBackdropRig::new()
        .with_focus_lerp_rate(10.0)
        .with_light_lerp_rate(10.0);
    rig.select_slot_immediate(EquipSlotFocus::Shield);
    assert_eq!(rig.current_pose().yaw_deg, 342.0);
    rig.select_slot(EquipSlotFocus::Weapon);
    rig.set_rarity("Pearlescent");
    assert!(rig.is_transitioning());
    assert!(rig.step(0.05));
    let mid_yaw = rig.current_pose().yaw_deg;
    assert!(
        mid_yaw > 342.0 || mid_yaw < 24.0,
        "expected shortest-arc wrap through 0/360 deg, got {mid_yaw}"
    );
    assert!(rig.is_finite());

    // Hostile drag/zoom/dt inputs rejected cleanly without mutating rig state.
    let snap = rig;
    assert!(!rig.apply_orbit_drag(f32::NAN, 0.0, 0.016));
    assert!(!rig.apply_orbit_drag(10.0, f32::INFINITY, 0.016));
    assert!(!rig.apply_orbit_drag(10.0, 0.0, -0.01));
    assert!(!rig.apply_zoom_delta(f32::NAN));
    assert!(!rig.step(0.0));
    assert!(!rig.step(f32::NEG_INFINITY));
    assert_eq!(rig, snap);

    // Valid drag & extreme zoom clamp strictly inside orbit bounds.
    assert!(rig.apply_orbit_drag(120.0, 500.0, 0.016));
    assert!(rig.apply_zoom_delta(99.0));
    for _ in 0..180 {
        assert!(rig.step(1.0 / 60.0));
    }
    let vp = rig.effective_view_params();
    assert!(vp.yaw_deg.is_finite() && (0.0..360.0).contains(&vp.yaw_deg));
    assert!(
        vp.pitch_deg.is_finite()
            && (INSPECT_ORBIT_PITCH_MIN_DEG..=INSPECT_ORBIT_PITCH_MAX_DEG).contains(&vp.pitch_deg)
    );
    assert!(
        vp.zoom.is_finite() && (INSPECT_ORBIT_ZOOM_MIN..=INSPECT_ORBIT_ZOOM_MAX).contains(&vp.zoom)
    );
    assert!(rig.is_finite());
    assert!(!rig.is_transitioning());

    // Reset via BackpackOverview restores resting default zoom cleanly.
    rig.select_slot_immediate(EquipSlotFocus::BackpackOverview);
    assert_eq!(rig.effective_view_params().zoom, INSPECT_ORBIT_ZOOM_DEFAULT);
}
