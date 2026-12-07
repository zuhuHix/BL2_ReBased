//! Synthetic unit tests for `ow_assets::bsp` (AGENTS.md rule 9: invented values only).

use super::*;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

fn f32s(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn i32s(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn bulk(stride: u32, rows: &[Vec<u8>]) -> Vec<u8> {
    let mut out = u32s(&[stride, rows.len() as u32]);
    for r in rows {
        assert_eq!(r.len(), stride as usize);
        out.extend_from_slice(r);
    }
    out
}

fn plain_array(rows: &[Vec<u8>]) -> Vec<u8> {
    let mut out = u32s(&[rows.len() as u32]);
    for r in rows {
        out.extend_from_slice(r);
    }
    out
}

fn pack_node(
    plane: [f32; 4],
    first_vert: i32,
    surface: i32,
    comp_ordinal: u16,
    comp_node: u16,
    vert_count: u8,
) -> Vec<u8> {
    let mut out = f32s(&plane);
    let comp_packed = (u32::from(comp_ordinal) | (u32::from(comp_node) << 16)) as i32;
    let count_packed = (u32::from(vert_count) << 16) as i32;
    out.extend_from_slice(&i32s(&[
        first_vert,
        surface,
        0,
        comp_packed,
        0,
        -1,
        -1,
        -1,
        -1,
        count_packed,
        -1,
        -1,
    ]));
    assert_eq!(out.len(), 64);
    out
}

#[allow(clippy::too_many_arguments)]
fn pack_surface(
    material: i32,
    poly_flags: u32,
    base_pt: i32,
    normal_vec: i32,
    u_vec: i32,
    v_vec: i32,
    plane: [f32; 4],
) -> Vec<u8> {
    let mut out = i32s(&[
        material,
        poly_flags as i32,
        base_pt,
        normal_vec,
        u_vec,
        v_vec,
        0,
        0,
    ]);
    out.extend_from_slice(&f32s(&plane));
    out.extend_from_slice(&i32s(&[0, 0, 0]));
    assert_eq!(out.len(), 60);
    out
}

fn pack_vert(point_idx: i32) -> Vec<u8> {
    let mut out = i32s(&[point_idx, -1]);
    out.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 0.0]));
    assert_eq!(out.len(), 24);
    out
}

/// Builds the canonical 1-quad synthetic fixture mirroring `tests/bsp_test.py`:
/// 4 points on Z=0 (`(0,0,0)..(0,400,0)`), normal `+Z`, texture U `+X`, texture V `-Y`, base point 1 `(400,0,0)`.
fn single_quad_native(model_idx: i32, material_ref: i32, poly_flags: u32) -> (Vec<u8>, Vec<u8>) {
    let points = [
        [0.0f32, 0.0, 0.0],
        [400.0, 0.0, 0.0],
        [400.0, 400.0, 0.0],
        [0.0, 400.0, 0.0],
    ];
    let plane = [0.0f32, 0.0, 1.0, 0.0];
    let mut model = vec![0u8; 28];
    model.extend_from_slice(&bulk(
        12,
        &[
            f32s(&[0.0, 0.0, 1.0]),
            f32s(&[1.0, 0.0, 0.0]),
            f32s(&[0.0, -1.0, 0.0]),
        ],
    ));
    let pt_rows: Vec<Vec<u8>> = points.iter().map(|p| f32s(p)).collect();
    model.extend_from_slice(&bulk(12, &pt_rows));
    model.extend_from_slice(&bulk(64, &[pack_node(plane, 0, 0, 0, 0, 4)]));
    model.extend_from_slice(&i32s(&[model_idx]));
    model.extend_from_slice(&plain_array(&[pack_surface(
        material_ref,
        poly_flags,
        1,
        0,
        1,
        2,
        plane,
    )]));
    let vert_rows: Vec<Vec<u8>> = (0..4).map(pack_vert).collect();
    model.extend_from_slice(&bulk(24, &vert_rows));

    let mut comp = Vec::new();
    comp.extend_from_slice(&i32s(&[model_idx]));
    comp.extend_from_slice(&u32s(&[1, 1])); // version=1, elements=1
    comp.extend_from_slice(&u32s(&[0])); // lighting kind=0
    comp.extend_from_slice(&i32s(&[model_idx + 1, material_ref])); // self=comp_idx, material
    comp.extend_from_slice(&u32s(&[1])); // 1 node id
    comp.extend_from_slice(&0u16.to_le_bytes());
    comp.extend_from_slice(&u32s(&[0, 0])); // auxiliary=0, identities=0
    comp.extend_from_slice(&0u16.to_le_bytes()); // ordinal=0
    comp.extend_from_slice(&u32s(&[1])); // component node count=1
    comp.extend_from_slice(&0u16.to_le_bytes());
    (model, comp)
}

/// Builds a synthetic `Package` containing `TheWorld.PersistentLevel`, one `Engine.Model`
/// (export 3), one `Engine.ModelComponent` (export 4), and one imported material (import -6).
fn synthetic_package(root_class: &str, model_native: Vec<u8>, comp_native: Vec<u8>) -> (Package, i32, i32) {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let engine = b.add_import("Core", "Package", 0, "Engine");
    let level_cls = b.add_import("Core", "Class", engine, root_class);
    let model_cls = b.add_import("Core", "Class", engine, "Model");
    let comp_cls = b.add_import("Core", "Class", engine, "ModelComponent");
    let world_cls = b.add_import("Core", "Class", engine, "World");
    let mat_cls = b.add_import("Core", "Class", engine, "MaterialInstanceConstant");
    let mat_imp = b.add_import("Engine", "MaterialInstanceConstant", mat_cls, "Mati_SynthWall");
    let _ = mat_imp;

    let world = b.add_export(world_cls, "TheWorld", Vec::new());
    let level = b.add_export(level_cls, "PersistentLevel", Vec::new());
    b.set_outer(level, world);

    let mut model_payload = words(&[0]); // 4-byte prefix
    model_payload.extend_from_slice(&b.none());
    model_payload.extend_from_slice(&model_native);
    let model_exp = b.add_export(model_cls, "Model_0", model_payload);
    b.set_outer(model_exp, level);

    let mut comp_payload = words(&[0, 0]); // 8-byte component prefix
    comp_payload.extend_from_slice(&b.none());
    comp_payload.extend_from_slice(&comp_native);
    let comp_exp = b.add_export(comp_cls, "ModelComponent_0", comp_payload);
    b.set_outer(comp_exp, level);

    let pkg = Package::from_decoded(Default::default(), "SynthBsp".into(), b.build()).unwrap();
    (pkg, model_exp, comp_exp)
}

#[test]
fn decodes_root_model_component_and_validates_coverage() {
    // Export 3 is Model, export 4 is ModelComponent, import -7 is Mati_SynthWall.
    let (model_native, comp_native) = single_quad_native(3, -7, 0);
    let (pkg, model_exp, comp_exp) = synthetic_package("Level", model_native, comp_native);
    assert_eq!((model_exp, comp_exp), (3, 4));

    let model = decode_model(&pkg, model_exp, MODEL_PROPERTY_OFFSET, &NoArrayTypes).unwrap();
    assert_eq!(model.polygons.len(), 1);
    assert_eq!(model.num_shared_sides, None);
    assert_eq!(model.remainder_bytes, 0);
    let poly = &model.polygons[0];
    assert_eq!(poly.triangles, vec![[0, 1, 2], [0, 2, 3]]);
    assert_eq!(poly.base, [400.0, 0.0, 0.0]);
    assert_eq!(poly.texture_u, [1.0, 0.0, 0.0]);
    assert_eq!(poly.texture_v, [0.0, -1.0, 0.0]);
    assert_eq!(
        poly.material_path.as_deref(),
        Some("Engine.MaterialInstanceConstant.Mati_SynthWall")
    );

    let comp = decode_model_component(
        &pkg,
        comp_exp,
        MODEL_COMPONENT_PROPERTY_OFFSET,
        &NoArrayTypes,
        &model,
    )
    .unwrap();
    assert_eq!(comp.ordinal, 0);
    assert_eq!(comp.nodes, vec![0]);
    assert_eq!(comp.elements.len(), 1);
    validate_coverage(&model, &[comp]).unwrap();
}

#[test]
fn rejects_non_persistent_level_owner() {
    let (model_native, comp_native) = single_quad_native(3, 0, 0);
    let (pkg, model_exp, _) = synthetic_package("BlockingVolume", model_native, comp_native);
    let err = decode_model(&pkg, model_exp, MODEL_PROPERTY_OFFSET, &NoArrayTypes).unwrap_err();
    assert_eq!(
        err,
        BspError::NotPersistentLevelRoot {
            expected_class: "Engine.Model"
        }
    );
}

#[test]
fn rejects_every_truncation_without_panicking() {
    let (model_native, comp_native) = single_quad_native(2, 7, 0);
    let model = decode_model_native(
        &model_native,
        2,
        "Model_0".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat_A".into())),
    )
    .unwrap();

    for end in 0..model_native.len() {
        let res = decode_model_native(
            &model_native[..end],
            2,
            "Model_0".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(Some("Mat_A".into())),
        );
        assert!(res.is_err(), "model truncation at {end} should fail");
    }

    for end in 0..comp_native.len() {
        let res = decode_component_native(&comp_native[..end], 3, "Comp_0".into(), &model);
        assert!(res.is_err(), "component truncation at {end} should fail");
    }
}

#[test]
fn rejects_corrupt_prefix_stride_count_and_indices() {
    let (base_model, _) = single_quad_native(2, 7, 0);

    // Non-zero byte in root prefix.
    let mut bad_prefix = base_model.clone();
    bad_prefix[0] = 1;
    assert_eq!(
        decode_model_native(
            &bad_prefix,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::UnsupportedPrefix)
    );
    // Non-finite float in FiniteBounds prefix.
    let mut nan_prefix = base_model.clone();
    nan_prefix[0..4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert_eq!(
        decode_model_native(
            &nan_prefix,
            2,
            "M".into(),
            ModelPrefixPolicy::FiniteBounds,
            &mut |_| Ok(None),
        ),
        Err(BspError::NonFiniteGeometry)
    );

    // Bad bulk array stride on Vectors (offset 28).
    let mut bad_stride = base_model.clone();
    bad_stride[28..32].copy_from_slice(&16u32.to_le_bytes());
    assert_eq!(
        decode_model_native(
            &bad_stride,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::UnsupportedArrayStride {
            expected: 12,
            actual: 16
        })
    );

    // Huge array count (offset 32).
    let mut bad_count = base_model.clone();
    bad_count[32..36].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(
        decode_model_native(
            &bad_count,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::InvalidArrayCount { count: u32::MAX })
    );

    // Bad self reference.
    assert_eq!(
        decode_model_native(
            &base_model,
            99,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::SelfReferenceMismatch {
            expected: 99,
            actual: 2
        })
    );

    // Out-of-range point reference in Verts (last 4*24 = 96 bytes hold the 4 vertex records).
    let mut bad_pt = base_model.clone();
    let vert0_off = bad_pt.len() - 96;
    bad_pt[vert0_off..vert0_off + 4].copy_from_slice(&99i32.to_le_bytes());
    assert_eq!(
        decode_model_native(
            &bad_pt,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::InvalidPointReference { node: 0, point: 99 })
    );

    // Out-of-range surface texture references (base, U, V) and normal index.
    let surf_bytes = pack_surface(7, 0, 1, 0, 1, 2, [0.0, 0.0, 1.0, 0.0]);
    let surf_off = base_model
        .windows(surf_bytes.len())
        .position(|w| w == surf_bytes.as_slice())
        .unwrap();
    for (slot, limit) in [(2usize, 4i32), (4, 3), (5, 3)] {
        for bad_val in [-1, limit, limit + 1] {
            let mut mutated = base_model.clone();
            mutated[surf_off + slot * 4..surf_off + slot * 4 + 4]
                .copy_from_slice(&bad_val.to_le_bytes());
            assert_eq!(
                decode_model_native(
                    &mutated,
                    2,
                    "M".into(),
                    ModelPrefixPolicy::RequireZero,
                    &mut |_| Ok(None),
                ),
                Err(BspError::InvalidTextureAxisReference { surface: 0 }),
                "slot {slot} val {bad_val}"
            );
        }
    }
    let mut bad_normal_idx = base_model.clone();
    bad_normal_idx[surf_off + 12..surf_off + 16].copy_from_slice(&9i32.to_le_bytes());
    assert_eq!(
        decode_model_native(
            &bad_normal_idx,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::InvalidNormalIndex {
            surface: 0,
            index: 9
        })
    );
}

#[test]
fn polygon_validation_accepts_collinear_and_rejects_bad_polygons() {
    let plane = [0.0f32, 0.0, 1.0, 0.0];
    let with_collinear = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [2.0, 2.0, 0.0],
        [0.0, 2.0, 0.0],
    ];
    let tris = polygon_triangles(0, &with_collinear, plane).unwrap();
    assert_eq!(tris.len(), 2);

    let mut reversed = with_collinear.to_vec();
    reversed.reverse();
    assert_eq!(
        polygon_triangles(0, &reversed, plane),
        Err(BspError::NonConvexOrReversedPolygon { node: 0 })
    );

    let concave = [
        [0.0, 0.0, 0.0],
        [2.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [2.0, 2.0, 0.0],
        [0.0, 2.0, 0.0],
    ];
    assert_eq!(
        polygon_triangles(0, &concave, plane),
        Err(BspError::NonConvexOrReversedPolygon { node: 0 })
    );

    let off_plane = [[0.0, 0.0, 0.0], [2.0, 0.0, 1.0], [2.0, 2.0, 0.0]];
    assert_eq!(
        polygon_triangles(0, &off_plane, plane),
        Err(BspError::PointOffPlane { node: 0 })
    );

    let duplicate = [[0.0, 0.0, 0.0]; 3];
    assert_eq!(
        polygon_triangles(0, &duplicate, plane),
        Err(BspError::DegeneratePolygon { node: 0 })
    );

    let non_finite = [[0.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]];
    assert_eq!(
        polygon_triangles(0, &non_finite, plane),
        Err(BspError::NonFiniteGeometry)
    );

    let non_unit = [0.0f32, 0.0, 2.0, 0.0];
    assert_eq!(
        polygon_triangles(0, &with_collinear, non_unit),
        Err(BspError::NonUnitPlane { node: 0 })
    );
}

#[test]
fn uv_projection_matches_prepare_bsp_policies_and_winding_convention() {
    let (model_native, _) = single_quad_native(2, 7, 0);
    let model = decode_model_native(
        &model_native,
        2,
        "Model_0".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat.Wall".into())),
    )
    .unwrap();

    // Flip orientation reproduces `tests/bsp_test.py` exact OBJ vt values.
    let flip_128 = BspBatchOptions {
        uv_policy: BspUvPolicy::SurfaceAxes,
        texel_scale: 128.0,
        v_orientation: BspVOrientation::Flip,
        ..BspBatchOptions::default()
    };
    let batches_flip = build_surface_batches(&model, &flip_128).unwrap();
    assert_eq!(batches_flip.len(), 1);
    assert_eq!(batches_flip[0].vertices[0].uv, [-3.125, 1.0]);
    assert_eq!(batches_flip[0].vertices[2].uv, [0.0, 4.125]);

    // Same orientation (default for direct wgpu top-down textures).
    let same_128 = BspBatchOptions::default();
    let batches_same = build_surface_batches(&model, &same_128).unwrap();
    assert_eq!(batches_same[0].vertices[0].uv, [-3.125, 0.0]);
    assert_eq!(batches_same[0].vertices[2].uv, [0.0, -3.125]);

    // Custom texel scale 400.0 + Flip.
    let flip_400 = BspBatchOptions {
        texel_scale: 400.0,
        v_orientation: BspVOrientation::Flip,
        ..BspBatchOptions::default()
    };
    let batches_400 = build_surface_batches(&model, &flip_400).unwrap();
    assert_eq!(batches_400[0].vertices[0].uv, [-1.0, 1.0]);
    assert_eq!(batches_400[0].vertices[2].uv, [0.0, 2.0]);

    // Planar 128 cm + Flip.
    let planar_flip = BspBatchOptions {
        uv_policy: BspUvPolicy::Planar128,
        v_orientation: BspVOrientation::Flip,
        ..BspBatchOptions::default()
    };
    let batches_planar = build_surface_batches(&model, &planar_flip).unwrap();
    assert_eq!(batches_planar[0].vertices[2].uv, [3.125, -2.125]);

    // Invalid texel scale rejected.
    for bad_scale in [0.0, -16.0, f32::NAN, f32::INFINITY] {
        let opts = BspBatchOptions {
            texel_scale: bad_scale,
            ..BspBatchOptions::default()
        };
        assert_eq!(
            build_surface_batches(&model, &opts),
            Err(BspError::InvalidTexelScale)
        );
    }

    // Winding check: with reverse_winding_for_ue3_front_face=true (default), cross product opposes stored normal.
    let b = &batches_same[0];
    assert_eq!(b.indices, vec![0, 2, 1, 0, 3, 2]);
    for tri in b.indices.chunks_exact(3) {
        let p0 = to_f64_3(b.vertices[tri[0] as usize].position);
        let p1 = to_f64_3(b.vertices[tri[1] as usize].position);
        let p2 = to_f64_3(b.vertices[tri[2] as usize].position);
        let n = to_f64_3(b.vertices[tri[0] as usize].normal);
        let face_dot = dot3(cross3(sub3(p1, p0), sub3(p2, p0)), n);
        assert!(
            face_dot < 0.0,
            "UE3 front-face index order must oppose outward normal for FrontFace::Ccw"
        );
    }

    // With reverse_winding_for_ue3_front_face=false, cross product agrees with stored normal.
    let native_order = BspBatchOptions {
        reverse_winding_for_ue3_front_face: false,
        ..BspBatchOptions::default()
    };
    let b_native = &build_surface_batches(&model, &native_order).unwrap()[0];
    assert_eq!(b_native.indices, vec![0, 1, 2, 0, 2, 3]);
}

#[test]
fn filters_non_renderable_poly_flags_and_groups_by_material() {
    let points = [
        [0.0f32, 0.0, 0.0],
        [100.0, 0.0, 0.0],
        [100.0, 100.0, 0.0],
        [0.0, 100.0, 0.0],
    ];
    let plane = [0.0f32, 0.0, 1.0, 0.0];
    let mut raw = vec![0u8; 28];
    raw.extend_from_slice(&bulk(
        12,
        &[
            f32s(&[0.0, 0.0, 1.0]),
            f32s(&[1.0, 0.0, 0.0]),
            f32s(&[0.0, 1.0, 0.0]),
        ],
    ));
    let pt_rows: Vec<Vec<u8>> = points.iter().map(|p| f32s(p)).collect();
    raw.extend_from_slice(&bulk(12, &pt_rows));

    // 7 surfaces covering renderable, observed 3584 flag, PF_INVISIBLE, PF_PORTAL, PF_FAKE_BACKDROP, PF_TWO_SIDED, and None.
    let surf_specs: [(i32, u32); 7] = [
        (10, 0),
        (10, 3584),
        (20, PF_INVISIBLE),
        (20, PF_PORTAL),
        (20, PF_FAKE_BACKDROP),
        (30, PF_TWO_SIDED),
        (0, 0),
    ];
    let nodes: Vec<Vec<u8>> = (0..surf_specs.len())
        .map(|i| pack_node(plane, 0, i as i32, 0, i as u16, 4))
        .collect();
    raw.extend_from_slice(&bulk(64, &nodes));
    raw.extend_from_slice(&i32s(&[5]));
    let surfaces: Vec<Vec<u8>> = surf_specs
        .iter()
        .map(|&(mat, flags)| pack_surface(mat, flags, 0, 0, 1, 2, plane))
        .collect();
    raw.extend_from_slice(&plain_array(&surfaces));
    let verts: Vec<Vec<u8>> = (0..4).map(pack_vert).collect();
    raw.extend_from_slice(&bulk(24, &verts));
    // Optional trailing NumSharedSides word.
    raw.extend_from_slice(&i32s(&[4]));

    let model = decode_model_native(
        &raw,
        5,
        "Model_Multi".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |mat_ref| {
            Ok(match mat_ref {
                0 => None,
                10 => Some("Mat.Concrete".into()),
                20 => Some("Mat.Hidden".into()),
                30 => Some("Mat.Grate".into()),
                _ => None,
            })
        },
    )
    .unwrap();
    assert_eq!(model.num_shared_sides, Some(4));
    assert_eq!(model.remainder_bytes, 4);

    let (batches, stats) = build_surface_batches_with_stats(&model, &BspBatchOptions::default()).unwrap();
    assert_eq!(stats.total_polygons, 7);
    assert_eq!(stats.rendered_polygons, 4);
    assert_eq!(stats.skipped_poly_flags, 3);
    assert_eq!(stats.triangles, 8);
    assert_eq!(stats.batches, 3);

    assert_eq!(batches[0].material_path.as_deref(), Some("Mat.Concrete"));
    assert!(!batches[0].two_sided);
    assert_eq!(batches[0].node_indices, vec![0, 1]);
    assert_eq!(batches[0].indices.len(), 12);

    assert_eq!(batches[1].material_path.as_deref(), Some("Mat.Grate"));
    assert!(batches[1].two_sided);
    assert_eq!(batches[1].node_indices, vec![5]);

    assert_eq!(batches[2].material_path, None);
    assert!(!batches[2].two_sided);
    assert_eq!(batches[2].node_indices, vec![6]);

    // Disabling PolyFlags filtering keeps all 7 polygons.
    let keep_all = BspBatchOptions {
        skip_poly_flags: 0,
        ..BspBatchOptions::default()
    };
    let (_, all_stats) = build_surface_batches_with_stats(&model, &keep_all).unwrap();
    assert_eq!(all_stats.rendered_polygons, 7);
    assert_eq!(all_stats.skipped_poly_flags, 0);
}

#[test]
fn component_checks_lighting_block_rejections_and_coverage() {
    let (model_native, comp_native) = single_quad_native(2, 7, 0);
    let model = decode_model_native(
        &model_native,
        2,
        "Model_0".into(),
        ModelPrefixPolicy::RequireZero,
        &mut |_| Ok(Some("Mat_A".into())),
    )
    .unwrap();

    // Valid kind=2 lighting block (1 identity GUID + 64-byte opaque lighting block).
    let mut comp_kind2 = Vec::new();
    comp_kind2.extend_from_slice(&i32s(&[2]));
    comp_kind2.extend_from_slice(&u32s(&[1, 1]));
    comp_kind2.extend_from_slice(&u32s(&[2, 1])); // kind=2, 1 identity
    comp_kind2.extend_from_slice(&[0xAAu8; 16]);
    comp_kind2.extend_from_slice(&[0x55u8; 64]);
    comp_kind2.extend_from_slice(&i32s(&[3, 7]));
    comp_kind2.extend_from_slice(&u32s(&[1]));
    comp_kind2.extend_from_slice(&0u16.to_le_bytes());
    comp_kind2.extend_from_slice(&u32s(&[0, 0]));
    comp_kind2.extend_from_slice(&0u16.to_le_bytes());
    comp_kind2.extend_from_slice(&u32s(&[1]));
    comp_kind2.extend_from_slice(&0u16.to_le_bytes());
    let decoded = decode_component_native(&comp_kind2, 3, "Comp_0".into(), &model).unwrap();
    assert_eq!(decoded.elements[0].lighting_kind, 2);
    validate_coverage(&model, &[decoded.clone()]).unwrap();

    // Coverage rejects empty list or duplicate component.
    assert_eq!(validate_coverage(&model, &[]), Err(BspError::CoverageMismatch));
    assert_eq!(
        validate_coverage(&model, &[decoded.clone(), decoded]),
        Err(BspError::CoverageMismatch)
    );

    // Unsupported lighting block kind=1 rejected.
    let mut bad_kind = comp_native.clone();
    bad_kind[12..16].copy_from_slice(&1u32.to_le_bytes());
    assert_eq!(
        decode_component_native(&bad_kind, 3, "Comp_0".into(), &model),
        Err(BspError::UnsupportedLightingBlock { kind: 1 })
    );

    // Trailing byte rejected.
    let mut trailing = comp_native.clone();
    trailing.push(0x42);
    assert_eq!(
        decode_component_native(&trailing, 3, "Comp_0".into(), &model),
        Err(BspError::ComponentTrailingBytes { remaining: 1 })
    );

    // Bad material in element rejected.
    let mut bad_mat = comp_native.clone();
    bad_mat[20..24].copy_from_slice(&99i32.to_le_bytes());
    assert_eq!(
        decode_component_native(&bad_mat, 3, "Comp_0".into(), &model),
        Err(BspError::InvalidElementMembership)
    );
}

#[test]
fn rejects_plane_and_normal_disagreements_and_bad_node_ranges() {
    let (base_model, _) = single_quad_native(2, 7, 0);

    // Surface plane W offset disagrees with polygon points.
    let surf_bytes = pack_surface(7, 0, 1, 0, 1, 2, [0.0, 0.0, 1.0, 0.0]);
    let surf_off = base_model
        .windows(surf_bytes.len())
        .position(|w| w == surf_bytes.as_slice())
        .unwrap();
    let mut bad_plane = base_model.clone();
    bad_plane[surf_off + 44..surf_off + 48].copy_from_slice(&5.0f32.to_le_bytes());
    assert_eq!(
        decode_model_native(
            &bad_plane,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::PlaneDisagreement { node: 0 })
    );

    // Surface normal vector disagrees with surface plane normal.
    let mut bad_norm = base_model.clone();
    bad_norm[surf_off + 12..surf_off + 16].copy_from_slice(&1i32.to_le_bytes()); // points to +X instead of +Z
    assert_eq!(
        decode_model_native(
            &bad_norm,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::NormalDisagreement { surface: 0 })
    );

    // Node referencing an out-of-range surface index.
    let node_bytes = pack_node([0.0, 0.0, 1.0, 0.0], 0, 0, 0, 0, 4);
    let node_off = base_model
        .windows(node_bytes.len())
        .position(|w| w == node_bytes.as_slice())
        .unwrap();
    let mut bad_surf_idx = base_model.clone();
    bad_surf_idx[node_off + 20..node_off + 24].copy_from_slice(&5i32.to_le_bytes());
    assert_eq!(
        decode_model_native(
            &bad_surf_idx,
            2,
            "M".into(),
            ModelPrefixPolicy::RequireZero,
            &mut |_| Ok(None),
        ),
        Err(BspError::InvalidPolygonRange { node: 0 })
    );
}
