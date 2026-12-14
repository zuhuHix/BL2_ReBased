//! Synthetic unit tests for `ow_assets::terrain` (AGENTS.md rule 9: invented values only).

use super::*;
use ow_core::num::sqrt_f64;
use ow_package::testkit::{Export, PackageBuilder};

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn vec3_bytes(v: [f32; 3]) -> Vec<u8> {
    f32_bytes(&v)
}

fn rotator_bytes(pitch: i32, yaw: i32, roll: i32) -> Vec<u8> {
    [pitch, yaw, roll]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect()
}

/// Serializes a diagonal UE3 `Matrix` (`XPlane`, `YPlane`, `ZPlane`, `WPlane`, each `W, X, Y, Z`).
fn diag_matrix_bytes(sx: f32, sy: f32, sz: f32) -> Vec<u8> {
    f32_bytes(&[
        0.0, sx, 0.0, 0.0, // XPlane (W, X, Y, Z)
        0.0, 0.0, sy, 0.0, // YPlane
        0.0, 0.0, 0.0, sz, // ZPlane
        1.0, 0.0, 0.0, 0.0, // WPlane
    ])
}

/// Builds a synthetic package holding a `Terrain` actor, optional layers/materials, and optional
/// `WeightedMaterials` / `AlphaMaps` tails.
struct SyntheticTerrainSpec<'a> {
    patches_x: i32,
    patches_y: i32,
    num_vertices: Option<(i32, i32)>,
    tessellation: i32,
    location: [f32; 3],
    rotation: Rotator,
    draw_scale: f32,
    draw_scale3d: [f32; 3],
    heights: &'a [u16],
    info_data: &'a [u8],
    alpha_maps: Option<Vec<Vec<u8>>>,
    weighted_layers: Option<Vec<(usize, Vec<u8>)>>,
    layer_count: usize,
    use_local_to_mapping: bool,
    include_component: bool,
}

fn build_synthetic_package(spec: &SyntheticTerrainSpec<'_>) -> (Package, i32, Option<i32>) {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let cls_comp = b.add_import("Engine", "Class", 0, "TerrainComponent");
    let cls_setup = b.add_import("Engine", "Class", 0, "TerrainLayerSetup");
    let cls_tmat = b.add_import("Engine", "Class", 0, "TerrainMaterial");
    let cls_mic = b.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
    let cls_tex = b.add_import("Engine", "Class", 0, "Texture2D");
    let cls_wm = b.add_import("Engine", "Class", 0, "TerrainWeightMapTexture");

    // Pre-create diffuse textures, MICs, TerrainMaterials, TerrainLayerSetups, and WeightMapTextures.
    let mut setup_refs = Vec::new();
    let mut tmat_refs = Vec::new();
    let mut wm_refs = Vec::new();
    for i in 0..spec.layer_count {
        let tex_ref = b.add_export(cls_tex, &format!("Tex_Layer{i}_Dif"), vec![0u8; 4]);
        let mut param_body = Vec::new();
        param_body.extend(b.name_tag("ParameterName", "p_Diffuse"));
        param_body.extend(b.object_tag("ParameterValue", tex_ref));
        param_body.extend(b.none());

        let mut mic_payload = vec![0u8; ORDINARY_PREFIX];
        mic_payload.extend(b.array_tag("TextureParameterValues", 1, &param_body));
        mic_payload.extend(b.none());
        let mic_ref = b.add_export(cls_mic, &format!("Mat_Layer{i}"), mic_payload);

        let mut tm_payload = vec![0u8; ORDINARY_PREFIX];
        tm_payload.extend(b.object_tag("Material", mic_ref));
        let scale = 2.0 + i as f32;
        tm_payload.extend(b.float_tag("MappingScale", scale));
        tm_payload.extend(b.float_tag("MappingPanU", 0.25 * i as f32));
        tm_payload.extend(b.float_tag("MappingPanV", -0.5 * i as f32));
        tm_payload.extend(b.float_tag("MappingRotation", 15.0 * i as f32));
        if spec.use_local_to_mapping {
            let mat_bytes = diag_matrix_bytes(0.5 + 0.25 * i as f32, 0.5 + 0.25 * i as f32, 1.0);
            tm_payload.extend(b.struct_tag("LocalToMapping", "Matrix", &mat_bytes));
        }
        tm_payload.extend(b.none());
        let tm_ref = b.add_export(cls_tmat, &format!("TM_Layer{i}"), tm_payload);
        tmat_refs.push(tm_ref);

        let mut fm_body = Vec::new();
        fm_body.extend(b.object_tag("Material", tm_ref));
        fm_body.extend(b.none());
        let mut setup_payload = vec![0u8; ORDINARY_PREFIX];
        setup_payload.extend(b.array_tag("Materials", 1, &fm_body));
        setup_payload.extend(b.none());
        let setup_ref = b.add_export(cls_setup, &format!("Setup_Layer{i}"), setup_payload);
        setup_refs.push(setup_ref);

        let wm_ref = b.add_export(cls_wm, &format!("WeightMap_{i}"), vec![0u8; 4]);
        wm_refs.push(wm_ref);
    }

    let terrain_ref = b.add_export(cls_terrain, "Terrain_Test", Vec::new());
    let comp_ref = if spec.include_component {
        let mut exp = Export::new(cls_comp, "TerrainComponent_0", Vec::new());
        exp.outer = terrain_ref;
        Some(b.add_export_with(exp))
    } else {
        None
    };

    // Build Terrain payload.
    let mut payload = vec![0u8; TERRAIN_PREFIX];
    payload.extend(b.int_tag("NumPatchesX", spec.patches_x));
    payload.extend(b.int_tag("NumPatchesY", spec.patches_y));
    if let Some((vx, vy)) = spec.num_vertices {
        payload.extend(b.int_tag("NumVerticesX", vx));
        payload.extend(b.int_tag("NumVerticesY", vy));
    }
    if spec.tessellation != 1 {
        payload.extend(b.int_tag("WeightmapTesselationLevel", spec.tessellation));
    }
    payload.extend(b.struct_tag("Location", "Vector", &vec3_bytes(spec.location)));
    payload.extend(b.struct_tag(
        "Rotation",
        "Rotator",
        &rotator_bytes(spec.rotation.pitch, spec.rotation.yaw, spec.rotation.roll),
    ));
    payload.extend(b.float_tag("DrawScale", spec.draw_scale));
    payload.extend(b.struct_tag("DrawScale3D", "Vector", &vec3_bytes(spec.draw_scale3d)));

    if !setup_refs.is_empty() {
        let mut layers_body = Vec::new();
        for (i, &setup_ref) in setup_refs.iter().enumerate() {
            layers_body.extend(b.str_tag("Name", &format!("Layer_{i}")));
            layers_body.extend(b.object_tag("Setup", setup_ref));
            layers_body.extend(b.int_tag("AlphaMapIndex", i as i32));
            layers_body.extend(b.bool_tag("Hidden", false));
            layers_body.extend(b.none());
        }
        payload.extend(b.array_tag("Layers", setup_refs.len() as i32, &layers_body));
    }
    if let Some(cref) = comp_ref {
        payload.extend(b.array_tag("TerrainComponents", 1, &cref.to_le_bytes()));
    }
    payload.extend(b.none());

    // Native heights + InfoData.
    payload.extend((spec.heights.len() as u32).to_le_bytes());
    for &h in spec.heights {
        payload.extend(h.to_le_bytes());
    }
    payload.extend((spec.info_data.len() as u32).to_le_bytes());
    payload.extend_from_slice(spec.info_data);

    // Optional AlphaMaps.
    if let Some(ref maps) = spec.alpha_maps {
        payload.extend((maps.len() as u32).to_le_bytes());
        for m in maps {
            payload.extend((m.len() as u32).to_le_bytes());
            payload.extend_from_slice(m);
        }
    }

    // Optional cooked WeightedMaterials + WeightedTextureMaps.
    if let Some(ref wlayers) = spec.weighted_layers {
        let gw = (spec.patches_x * spec.tessellation + 1) as i32;
        let gh = (spec.patches_y * spec.tessellation + 1) as i32;
        payload.extend((wlayers.len() as u32).to_le_bytes());
        for (layer_idx, data) in wlayers {
            payload.extend((data.len() as u32).to_le_bytes());
            payload.extend_from_slice(data);
            payload.extend(gw.to_le_bytes());
            payload.extend(gh.to_le_bytes());
            payload.extend(terrain_ref.to_le_bytes());
            payload.extend(tmat_refs[*layer_idx].to_le_bytes());
        }
        payload.extend((wlayers.len() as u32).to_le_bytes());
        for (layer_idx, _) in wlayers {
            payload.extend(wm_refs[*layer_idx].to_le_bytes());
        }
    }

    b.set_payload(terrain_ref, payload);

    // Optional TerrainComponent covering the whole grid.
    if let Some(cref) = comp_ref {
        let px = spec.patches_x as usize;
        let py = spec.patches_y as usize;
        let lw = px + 1;
        let lh = py + 1;

        let mut cp = vec![0u8; COMPONENT_PREFIX];
        cp.extend(b.int_tag("SectionBaseX", 0));
        cp.extend(b.int_tag("SectionBaseY", 0));
        cp.extend(b.int_tag("SectionSizeX", spec.patches_x));
        cp.extend(b.int_tag("SectionSizeY", spec.patches_y));
        cp.extend(b.none());

        // Compute exact padded root bounds matching validate_component_bounds.
        let tform = TerrainActorTransform {
            location: spec.location,
            rotation: spec.rotation,
            draw_scale: spec.draw_scale,
            draw_scale3d: spec.draw_scale3d,
        };
        let affine = tform.affine().unwrap();
        let min_h = *spec.heights.iter().min().unwrap();
        let max_h = *spec.heights.iter().max().unwrap();
        let pad = 1.0 / 64.0;
        let low = [
            -pad,
            -pad,
            (f64::from(min_h) - HEIGHT_MIDPOINT) / HEIGHT_SCALE - pad,
        ];
        let high = [
            px as f64 + pad,
            py as f64 + pad,
            (f64::from(max_h) - HEIGHT_MIDPOINT) / HEIGHT_SCALE + pad,
        ];
        let mut bmin = [f64::INFINITY; 3];
        let mut bmax = [f64::NEG_INFINITY; 3];
        for &xx in &[low[0], high[0]] {
            for &yy in &[low[1], high[1]] {
                for &zz in &[low[2], high[2]] {
                    let p = affine.point([xx, yy, zz]);
                    for k in 0..3 {
                        bmin[k] = bmin[k].min(p[k]);
                        bmax[k] = bmax[k].max(p[k]);
                    }
                }
            }
        }
        // Single leaf node covering [0, 0, px, py].
        cp.extend(1u32.to_le_bytes());
        cp.extend(f32_bytes(&[
            bmin[0] as f32,
            bmin[1] as f32,
            bmin[2] as f32,
            bmax[0] as f32,
            bmax[1] as f32,
            bmax[2] as f32,
        ]));
        cp.push(1u8); // valid
        cp.extend(1u32.to_le_bytes()); // leaf = 1
        cp.extend(0u16.to_le_bytes());
        cp.extend(0u16.to_le_bytes());
        cp.extend((px as u16).to_le_bytes());
        cp.extend((py as u16).to_le_bytes());

        // Record array: size=2, count=0.
        cp.extend(2u32.to_le_bytes());
        cp.extend(0u32.to_le_bytes());
        // 72-byte opaque block ending in (1, comp_ref).
        cp.extend(vec![0u8; OPAQUE_BLOCK_BYTES - 8]);
        cp.extend(1u32.to_le_bytes());
        cp.extend(cref.to_le_bytes());

        // Vertex array: stride=8, count=lw*lh.
        let vcount = lw * lh;
        cp.extend(8u32.to_le_bytes());
        cp.extend((vcount as u32).to_le_bytes());
        for vy in 0..lh {
            for vx in 0..lw {
                let h = spec.heights[vy * lw + vx];
                cp.push(vx as u8);
                cp.push(vy as u8);
                cp.extend(h.to_le_bytes());
                cp.extend(0i16.to_le_bytes());
                cp.extend(0i16.to_le_bytes());
            }
        }
        // Two retained words.
        cp.extend(0u32.to_le_bytes());
        cp.extend(0u32.to_le_bytes());

        // Build hardware index strip emitting 2 triangles per non-hole cell separated by degenerates.
        let mut strip: Vec<u16> = Vec::new();
        for cy in 0..py {
            for cx in 0..px {
                let flag = spec.info_data[cy * lw + cx];
                if flag & INFO_FLAG_HOLE != 0 {
                    continue;
                }
                let a = (cy * lw + cx) as u16;
                let b_v = a + 1;
                let c = a + lw as u16;
                let d = c + 1;
                let quad = if flag & INFO_FLAG_FLIP_DIAGONAL != 0 {
                    // Shared diagonal (b, c): tris (a, b, c) and (b, c, d).
                    [a, b_v, c, d]
                } else {
                    // Shared diagonal (a, d): tris (c, a, d) and (a, d, b).
                    [c, a, d, b_v]
                };
                if let Some(&last) = strip.last() {
                    strip.push(last);
                    strip.push(quad[0]);
                }
                strip.extend_from_slice(&quad);
            }
        }
        cp.extend(2u32.to_le_bytes());
        cp.extend((strip.len() as u32).to_le_bytes());
        for idx in strip {
            cp.extend(idx.to_le_bytes());
        }
        b.set_payload(cref, cp);
    }

    let pkg = Package::from_decoded(Default::default(), "synth_terrain".into(), b.build()).unwrap();
    (pkg, terrain_ref, comp_ref)
}

#[test]
fn decodes_heightmap_transform_holes_normals_and_weighted_materials() {
    // 2x2 patches => 3x3 vertices.
    // Slope along +X: heights at x=0 -> 32768 (z=0), x=1 -> 32896 (z=1), x=2 -> 33024 (z=2).
    let heights = [
        32768, 32896, 33024,
        32768, 32896, 33024,
        32768, 32896, 33024,
    ];
    // Cell (1, 0) is a visibility hole; cell (0, 1) has flipped diagonal.
    let info_data = [
        0, INFO_FLAG_HOLE, 0,
        INFO_FLAG_FLIP_DIAGONAL, 0, 0,
        0, 0, 0,
    ];
    // WeightmapTesselationLevel = 2 -> 5x5 weight grid.
    let mut w0 = vec![0u8; 25];
    let mut w1 = vec![0u8; 25];
    for wy in 0..5 {
        for wx in 0..5 {
            w0[wy * 5 + wx] = 192;
            w1[wy * 5 + wx] = 64;
        }
    }
    let spec = SyntheticTerrainSpec {
        patches_x: 2,
        patches_y: 2,
        num_vertices: Some((3, 3)),
        tessellation: 2,
        location: [1000.0, -500.0, 200.0],
        rotation: Rotator::default(),
        draw_scale: 2.0,
        draw_scale3d: [128.0, 128.0, 64.0], // effective scale = [256, 256, 128]
        heights: &heights,
        info_data: &info_data,
        alpha_maps: None,
        weighted_layers: Some(vec![(0, w0.clone()), (1, w1.clone())]),
        layer_count: 2,
        use_local_to_mapping: true,
        include_component: true,
    };
    let (pkg, terrain_ref, comp_ref) = build_synthetic_package(&spec);

    let decoded = decode_terrain(&pkg, terrain_ref).unwrap();
    assert_eq!((decoded.width, decoded.height), (3, 3));
    assert_eq!((decoded.weight_width, decoded.weight_height), (5, 5));
    assert_eq!(decoded.weightmap_tessellation, 2);
    assert!(decoded.weighted_materials.is_some());
    assert_eq!(decoded.weighted_materials.as_ref().unwrap().entries.len(), 2);

    // Byte equality verification against a larger PF_G8 texture (8x8 with top-left 5x5 matching).
    let mut tex_g8 = vec![99u8; 64];
    for y in 0..5 {
        for x in 0..5 {
            tex_g8[y * 8 + x] = w0[y * 5 + x];
        }
    }
    verify_weightmap_bytes(
        &decoded.weighted_materials.as_ref().unwrap().entries[0],
        8,
        8,
        &tex_g8,
    )
    .unwrap();
    tex_g8[0] ^= 1;
    assert!(matches!(
        verify_weightmap_bytes(
            &decoded.weighted_materials.as_ref().unwrap().entries[0],
            8,
            8,
            &tex_g8,
        ),
        Err(TerrainError::WeightmapVerificationFailed(_))
    ));

    // Validate component bounds, strip geometry, leaf coverage, and end-to-end mesh build.
    let comp = decode_terrain_component(&pkg, comp_ref.unwrap()).unwrap();
    let bounds_err = validate_component_bounds(&decoded, &comp).unwrap();
    assert!(bounds_err < 1e-4, "bounds error {bounds_err}");
    let geom = decode_component_geometry(&pkg, &decoded, &comp).unwrap();
    assert_eq!(geom.cells.len(), 3); // 4 cells minus 1 hole
    assert_eq!(validate_leaf_coverage(&comp, &geom).unwrap(), 1);

    let mesh = decode_terrain_mesh(&pkg, terrain_ref).unwrap();
    assert_eq!(mesh.vertices.len(), 9);
    assert_eq!(mesh.triangle_count, 6); // 3 visible cells * 2 triangles
    assert_eq!(mesh.skipped_hole_cells, 1);
    assert_eq!(mesh.skipped_hole_triangles, 2);
    assert_eq!(mesh.weight_source, WeightSource::WeightedMaterials);
    assert_eq!(mesh.layers.len(), 2);
    assert_eq!(
        mesh.layers[0].diffuse_texture_path.as_deref(),
        Some("Tex_Layer0_Dif")
    );
    assert_eq!(mesh.layers[0].uv.scale, [0.5, 0.5]);
    assert_eq!(mesh.layers[1].uv.scale, [0.75, 0.75]);
    assert_eq!(mesh.layers[1].uv.pan, [0.25, -0.5]);
    assert_eq!(mesh.layers[1].uv.rotation_deg, 15.0);

    // Check vertex (2, 1): local=(2, 1, 2), scale=(256, 256, 128), loc=(1000, -500, 200).
    let v = mesh.vertices[1 * 3 + 2];
    assert_eq!(v.position, [1512.0, -244.0, 456.0]);

    // Check smooth normal on slope dz/dx = 1 in patch units -> world slope = 128/256 = 0.5.
    // Expected world normal = normalize(-0.5, 0, 1) = (-1/sqrt(5), 0, 2/sqrt(5)).
    let inv_sqrt5 = 1.0 / sqrt_f64(5.0);
    assert!((f64::from(v.normal[0]) - (-inv_sqrt5)).abs() < 1e-5);
    assert!(v.normal[1].abs() < 1e-5);
    assert!((f64::from(v.normal[2]) - (2.0 * inv_sqrt5)).abs() < 1e-5);

    // Check normalized layer weights: 192 / (192 + 64) = 0.75, 64 / 256 = 0.25.
    assert!((v.layer_weights[0] - 0.75).abs() < 1e-5);
    assert!((v.layer_weights[1] - 0.25).abs() < 1e-5);
    assert_eq!(v.layer_weights[2], 0.0);
    assert_eq!(v.layer_weights[3], 0.0);
    assert_eq!(v.layer_indices, [0, 1, 0, 0]);

    // Check bounding box matches min/max vertices.
    assert_eq!(mesh.bounds_min, [1000.0, -500.0, 200.0]);
    assert_eq!(mesh.bounds_max, [1512.0, 12.0, 456.0]);
}

#[test]
fn selects_top_four_layers_and_falls_back_to_alpha_maps_or_single_layer() {
    let heights = [32768u16; 4]; // 1x1 patch => 2x2 vertices
    let info_data = [0u8; 4];

    // 5 weighted layers -> top 4 by total weight kept (layer 2 has lowest weight 10 and is dropped).
    let spec = SyntheticTerrainSpec {
        patches_x: 1,
        patches_y: 1,
        num_vertices: None,
        tessellation: 1,
        location: [0.0; 3],
        rotation: Rotator::default(),
        draw_scale: 1.0,
        draw_scale3d: [100.0; 3],
        heights: &heights,
        info_data: &info_data,
        alpha_maps: None,
        weighted_layers: Some(vec![
            (0, vec![100; 4]),
            (1, vec![80; 4]),
            (2, vec![10; 4]),
            (3, vec![60; 4]),
            (4, vec![40; 4]),
        ]),
        layer_count: 5,
        use_local_to_mapping: false,
        include_component: false,
    };
    let (pkg, tref, _) = build_synthetic_package(&spec);
    let mesh = decode_terrain_mesh(&pkg, tref).unwrap();
    assert_eq!(mesh.layers.len(), 4);
    assert_eq!(mesh.dropped_layers, 1);
    let kept_indices: Vec<usize> = mesh.layers.iter().map(|l| l.layer_index).collect();
    assert_eq!(kept_indices, vec![0, 1, 3, 4]);
    // Without LocalToMapping, scale falls back to 1.0 / MappingScale (Layer 0 has MappingScale=2.0 -> 0.5).
    assert!((mesh.layers[0].uv.scale[0] - 0.5).abs() < 1e-6);
    let sum: f32 = mesh.vertices[0].layer_weights.iter().sum();
    assert!((sum - 1.0).abs() < 1e-5);

    // AlphaMaps fallback when WeightedMaterials is absent.
    let alpha_spec = SyntheticTerrainSpec {
        alpha_maps: Some(vec![vec![200; 4], vec![50; 4]]),
        weighted_layers: None,
        layer_count: 2,
        ..spec
    };
    let (pkg_a, tref_a, _) = build_synthetic_package(&alpha_spec);
    let mesh_a = decode_terrain_mesh(&pkg_a, tref_a).unwrap();
    assert_eq!(mesh_a.weight_source, WeightSource::AlphaMaps);
    assert!((mesh_a.vertices[0].layer_weights[0] - 0.8).abs() < 1e-5);
    assert!((mesh_a.vertices[0].layer_weights[1] - 0.2).abs() < 1e-5);

    // SingleLayerFallback when neither tail array exists.
    let plain_spec = SyntheticTerrainSpec {
        alpha_maps: None,
        weighted_layers: None,
        layer_count: 1,
        ..spec
    };
    let (pkg_p, tref_p, _) = build_synthetic_package(&plain_spec);
    let mesh_p = decode_terrain_mesh(&pkg_p, tref_p).unwrap();
    assert_eq!(mesh_p.weight_source, WeightSource::SingleLayerFallback);
    assert_eq!(mesh_p.vertices[0].layer_weights, [1.0, 0.0, 0.0, 0.0]);
}

#[test]
fn rejects_corrupt_truncated_and_oversized_terrain_data() {
    // 1. Wrong class.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_other = b.add_import("Engine", "Class", 0, "StaticMesh");
    let exp = b.add_export(cls_other, "NotATerrain", vec![0u8; 40]);
    let pkg = Package::from_decoded(Default::default(), "bad".into(), b.build()).unwrap();
    assert!(matches!(
        decode_terrain(&pkg, exp),
        Err(TerrainError::WrongClass { .. })
    ));

    // 2. Oversized dimensions (> MAX_SAMPLES).
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_t = b.add_import("Engine", "Class", 0, "Terrain");
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 3000));
    p.extend(b.int_tag("NumPatchesY", 3000));
    p.extend(b.none());
    let exp = b.add_export(cls_t, "Huge", p);
    let pkg = Package::from_decoded(Default::default(), "huge".into(), b.build()).unwrap();
    assert!(matches!(
        decode_terrain(&pkg, exp),
        Err(TerrainError::SampleBudgetExceeded { .. })
    ));

    // 3. Mismatched NumVerticesX vs NumPatchesX + 1.
    let spec_bad_verts = SyntheticTerrainSpec {
        patches_x: 1,
        patches_y: 1,
        num_vertices: Some((99, 2)),
        tessellation: 1,
        location: [0.0; 3],
        rotation: Rotator::default(),
        draw_scale: 1.0,
        draw_scale3d: [1.0; 3],
        heights: &[32768; 4],
        info_data: &[0; 4],
        alpha_maps: None,
        weighted_layers: None,
        layer_count: 0,
        use_local_to_mapping: false,
        include_component: false,
    };
    let (pkg, tref, _) = build_synthetic_package(&spec_bad_verts);
    assert!(matches!(
        decode_terrain(&pkg, tref),
        Err(TerrainError::VertexCountMismatch { axis: "X", .. })
    ));

    // 4. Truncated heights/InfoData payload.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_t = b.add_import("Engine", "Class", 0, "Terrain");
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 2));
    p.extend(b.int_tag("NumPatchesY", 2));
    p.extend(b.none());
    p.extend(9u32.to_le_bytes());
    p.extend([0u8; 4]); // truncated
    let exp = b.add_export(cls_t, "Trunc", p);
    let pkg = Package::from_decoded(Default::default(), "trunc".into(), b.build()).unwrap();
    assert!(matches!(
        decode_terrain(&pkg, exp),
        Err(TerrainError::TruncatedPayload { .. })
    ));

    // 5. Heights count mismatch.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_t = b.add_import("Engine", "Class", 0, "Terrain");
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.none());
    p.extend(99u32.to_le_bytes()); // expected 4
    p.extend([0u8; 16]);
    let exp = b.add_export(cls_t, "BadCount", p);
    let pkg = Package::from_decoded(Default::default(), "badcount".into(), b.build()).unwrap();
    assert!(matches!(
        decode_terrain(&pkg, exp),
        Err(TerrainError::CountMismatch {
            what: "Heights",
            ..
        })
    ));

    // 6. Invalid tessellation level (<= 0).
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_t = b.add_import("Engine", "Class", 0, "Terrain");
    let mut p = vec![0u8; TERRAIN_PREFIX];
    p.extend(b.int_tag("NumPatchesX", 1));
    p.extend(b.int_tag("NumPatchesY", 1));
    p.extend(b.int_tag("WeightmapTesselationLevel", 0));
    p.extend(b.none());
    p.extend(4u32.to_le_bytes());
    p.extend([0u8; 8]);
    p.extend(4u32.to_le_bytes());
    p.extend([0u8; 4]);
    let exp = b.add_export(cls_t, "BadTess", p);
    let pkg = Package::from_decoded(Default::default(), "badtess".into(), b.build()).unwrap();
    assert_eq!(decode_terrain(&pkg, exp), Err(TerrainError::InvalidTessellation(0)));

    // 7. All-hole terrain produces EmptyMesh cleanly.
    let spec_holes = SyntheticTerrainSpec {
        patches_x: 1,
        patches_y: 1,
        num_vertices: None,
        tessellation: 1,
        location: [0.0; 3],
        rotation: Rotator::default(),
        draw_scale: 1.0,
        draw_scale3d: [1.0; 3],
        heights: &[32768; 4],
        info_data: &[INFO_FLAG_HOLE; 4],
        alpha_maps: None,
        weighted_layers: None,
        layer_count: 0,
        use_local_to_mapping: false,
        include_component: false,
    };
    let (pkg, tref, _) = build_synthetic_package(&spec_holes);
    assert_eq!(decode_terrain_mesh(&pkg, tref), Err(TerrainError::EmptyMesh));
}

#[test]
fn validates_rotated_terrain_cross_package_layers_and_component_tiling() {
    // 2x1 patches rotated +90 degrees yaw (16384 rotator units).
    // Local (1, 0, 0) with scale (100, 100, 100) lands at world (0, +100, 0).
    let heights = [32768u16; 6]; // 3x2 vertices
    let info_data = [0u8; 6];
    let spec = SyntheticTerrainSpec {
        patches_x: 2,
        patches_y: 1,
        num_vertices: None,
        tessellation: 1,
        location: [50.0, 25.0, 10.0],
        rotation: Rotator::new(0, 16384, 0),
        draw_scale: 1.0,
        draw_scale3d: [100.0, 100.0, 100.0],
        heights: &heights,
        info_data: &info_data,
        alpha_maps: None,
        weighted_layers: None,
        layer_count: 1,
        use_local_to_mapping: false,
        include_component: true,
    };
    let (pkg, tref, cref) = build_synthetic_package(&spec);
    let decoded = decode_terrain(&pkg, tref).unwrap();
    let comp = decode_terrain_component(&pkg, cref.unwrap()).unwrap();
    assert!(validate_component_bounds(&decoded, &comp).unwrap() < 1e-3);
    let geom = decode_component_geometry(&pkg, &decoded, &comp).unwrap();

    // Tiling check passes on the full component and rejects duplicate (overlapping) or missing sections.
    validate_component_tiling(&decoded, std::slice::from_ref(&geom)).unwrap();
    assert_eq!(
        validate_component_tiling(&decoded, &[geom.clone(), geom.clone()]),
        Err(TerrainError::OverlappingComponents)
    );
    assert!(matches!(
        validate_component_tiling(&decoded, &[]),
        Err(TerrainError::IncompleteComponentTiling {
            covered: 0,
            expected: 2
        })
    ));

    let layers = resolve_terrain_layers(&pkg, &decoded).unwrap();
    let mesh = build_component_mesh(Some(&pkg), &decoded, &layers, &geom, "Comp0".into()).unwrap();
    // Vertex (1, 0) rotated +90 deg yaw: local (1, 0, 0) -> scaled (100, 0, 0) -> world (50, 125, 10).
    let v10 = mesh.vertices[1];
    assert!((v10.position[0] - 50.0).abs() < 1e-4);
    assert!((v10.position[1] - 125.0).abs() < 1e-4);
    assert!((v10.position[2] - 10.0).abs() < 1e-4);
    assert!((v10.normal[2] - 1.0).abs() < 1e-5);
}

#[test]
fn resolves_cross_package_terrain_setup_and_diffuse() {
    // Package A holds the TerrainLayerSetup, TerrainMaterial, MaterialInstanceConstant, and Texture2D.
    let mut a = PackageBuilder::new_empty();
    a.names(["None"]);
    let cls_setup_a = a.add_import("Engine", "Class", 0, "TerrainLayerSetup");
    let cls_tmat_a = a.add_import("Engine", "Class", 0, "TerrainMaterial");
    let cls_mic_a = a.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
    let cls_tex_a = a.add_import("Engine", "Class", 0, "Texture2D");
    let tex_ref = a.add_export(cls_tex_a, "Snow_Dif", vec![0u8; 4]);
    let mut param = Vec::new();
    param.extend(a.name_tag("ParameterName", "p_Diffuse"));
    param.extend(a.object_tag("ParameterValue", tex_ref));
    param.extend(a.none());
    let mut mic_p = vec![0u8; ORDINARY_PREFIX];
    mic_p.extend(a.array_tag("TextureParameterValues", 1, &param));
    mic_p.extend(a.none());
    let mic_ref = a.add_export(cls_mic_a, "Mat_Snow", mic_p);
    let mut tm_p = vec![0u8; ORDINARY_PREFIX];
    tm_p.extend(a.object_tag("Material", mic_ref));
    tm_p.extend(a.float_tag("MappingScale", 4.0));
    tm_p.extend(a.none());
    let tm_ref = a.add_export(cls_tmat_a, "TM_Snow", tm_p);
    let mut fm = Vec::new();
    fm.extend(a.object_tag("Material", tm_ref));
    fm.extend(a.none());
    let mut setup_p = vec![0u8; ORDINARY_PREFIX];
    setup_p.extend(a.array_tag("Materials", 1, &fm));
    setup_p.extend(a.none());
    let setup_ref_a = a.add_export(cls_setup_a, "Setup_Snow", setup_p);
    let pkg_a = Package::from_decoded(Default::default(), "PkgA".into(), a.build()).unwrap();

    // Package B holds the Terrain importing Setup_Snow from PkgA.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain_b = b.add_import("Engine", "Class", 0, "Terrain");
    let pkg_imp = b.add_import("Core", "Package", 0, "PkgA");
    let setup_imp = b.add_import("Engine", "TerrainLayerSetup", pkg_imp, "Setup_Snow");
    let mut layer_body = Vec::new();
    layer_body.extend(b.str_tag("Name", "Snow"));
    layer_body.extend(b.object_tag("Setup", setup_imp));
    layer_body.extend(b.int_tag("AlphaMapIndex", 0));
    layer_body.extend(b.bool_tag("Hidden", false));
    layer_body.extend(b.none());
    let mut tp = vec![0u8; TERRAIN_PREFIX];
    tp.extend(b.int_tag("NumPatchesX", 1));
    tp.extend(b.int_tag("NumPatchesY", 1));
    tp.extend(b.array_tag("Layers", 1, &layer_body));
    tp.extend(b.none());
    tp.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        tp.extend(32768u16.to_le_bytes());
    }
    tp.extend(4u32.to_le_bytes());
    tp.extend([0u8; 4]);
    let tref = b.add_export(cls_terrain_b, "Terrain_B", tp);
    let pkg_b = Package::from_decoded(Default::default(), "PkgB".into(), b.build()).unwrap();

    let decoded = decode_terrain(&pkg_b, tref).unwrap();
    let layers = resolve_terrain_layers_with(&pkg_b, &decoded, |path| {
        if path == "PkgA.Setup_Snow" {
            Some((&pkg_a, setup_ref_a))
        } else {
            None
        }
    })
    .unwrap();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].materials.len(), 1);
    assert_eq!(
        layers[0].materials[0].diffuse_texture_path.as_deref(),
        Some("Snow_Dif")
    );
    assert!((layers[0].materials[0].effective_uv_mapping().scale[0] - 0.25).abs() < 1e-6);
}

#[test]
fn component_vertex_oob_xy_returns_error_and_stub_diffuse_walks_parent() {
    // 1. Out-of-range component vertex (vx=255, vy=255) must return VertexHeightMismatch instead of panicking.
    let heights = [32768u16; 4];
    let info_data = [0u8; 4];
    let spec = SyntheticTerrainSpec {
        patches_x: 1,
        patches_y: 1,
        num_vertices: None,
        tessellation: 1,
        location: [0.0; 3],
        rotation: Rotator::default(),
        draw_scale: 1.0,
        draw_scale3d: [128.0; 3],
        heights: &heights,
        info_data: &info_data,
        alpha_maps: None,
        weighted_layers: None,
        layer_count: 1,
        use_local_to_mapping: false,
        include_component: true,
    };
    let (pkg, tref, cref) = build_synthetic_package(&spec);
    let cref = cref.unwrap();
    let decoded = decode_terrain(&pkg, tref).unwrap();
    let comp = decode_terrain_component(&pkg, cref).unwrap();
    let mut bad_payload = export_payload(&pkg, comp.export_index).unwrap().to_vec();
    // Overwrite vertex 0's (vx, vy) bytes inside the component vertex array with [255, 255].
    let needle = [8u8, 0, 0, 0, 4, 0, 0, 0, 0, 0, 0, 0x80];
    let pos = bad_payload
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("vertex array header present");
    bad_payload[pos + 8] = 255;
    bad_payload[pos + 9] = 255;
    // Patch the 72-byte opaque block self-ref right before the vertex array to export 1.
    bad_payload[pos - 4..pos].copy_from_slice(&1i32.to_le_bytes());
    let mut bad_b = PackageBuilder::new_empty();
    bad_b.names(["None"]);
    let cls_comp_bad = bad_b.add_import("Engine", "Class", 0, "TerrainComponent");
    let cref_bad = bad_b.add_export(cls_comp_bad, "TerrainComponent_Bad", bad_payload);
    let pkg_bad = Package::from_decoded(Default::default(), "bad_comp".into(), bad_b.build()).unwrap();
    let mut comp_bad = comp;
    comp_bad.export_index = cref_bad;
    let err = decode_component_geometry(&pkg_bad, &decoded, &comp_bad).unwrap_err();
    assert!(matches!(err, TerrainError::VertexHeightMismatch { vertex: 0 }));

    // 2. Child MIC with only a stub diffuse walks Parent to discover the real parent diffuse.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let cls_setup = b.add_import("Engine", "Class", 0, "TerrainLayerSetup");
    let cls_tmat = b.add_import("Engine", "Class", 0, "TerrainMaterial");
    let cls_mic = b.add_import("Engine", "Class", 0, "MaterialInstanceConstant");
    let cls_tex = b.add_import("Engine", "Class", 0, "Texture2D");
    let pkg_stub = b.add_import("Core", "Package", 0, "Common_Textures");
    let grp_stub = b.add_import("Core", "Package", pkg_stub, "Stub");
    let stub_tex = b.add_import("Engine", "Texture2D", grp_stub, "Default_Dif");
    let real_tex = b.add_export(cls_tex, "Parent_Real_Dif", vec![0u8; 4]);

    let mut parent_param = Vec::new();
    parent_param.extend(b.name_tag("ParameterName", "p_Diffuse"));
    parent_param.extend(b.object_tag("ParameterValue", real_tex));
    parent_param.extend(b.none());
    let mut parent_mic_p = vec![0u8; ORDINARY_PREFIX];
    parent_mic_p.extend(b.array_tag("TextureParameterValues", 1, &parent_param));
    parent_mic_p.extend(b.none());
    let parent_mic = b.add_export(cls_mic, "Parent_MIC", parent_mic_p);

    let mut child_param = Vec::new();
    child_param.extend(b.name_tag("ParameterName", "p_Diffuse"));
    child_param.extend(b.object_tag("ParameterValue", stub_tex));
    child_param.extend(b.none());
    let mut child_mic_p = vec![0u8; ORDINARY_PREFIX];
    child_mic_p.extend(b.object_tag("Parent", parent_mic));
    child_mic_p.extend(b.array_tag("TextureParameterValues", 1, &child_param));
    child_mic_p.extend(b.none());
    let child_mic = b.add_export(cls_mic, "Child_MIC", child_mic_p);

    let mut tm_p = vec![0u8; ORDINARY_PREFIX];
    tm_p.extend(b.object_tag("Material", child_mic));
    tm_p.extend(b.none());
    let tm_ref = b.add_export(cls_tmat, "TM_ParentWalk", tm_p);
    let mut fm = Vec::new();
    fm.extend(b.object_tag("Material", tm_ref));
    fm.extend(b.none());
    let mut setup_p = vec![0u8; ORDINARY_PREFIX];
    setup_p.extend(b.array_tag("Materials", 1, &fm));
    setup_p.extend(b.none());
    let setup_ref = b.add_export(cls_setup, "Setup_ParentWalk", setup_p);

    let mut layer_body = Vec::new();
    layer_body.extend(b.str_tag("Name", "ParentWalk"));
    layer_body.extend(b.object_tag("Setup", setup_ref));
    layer_body.extend(b.int_tag("AlphaMapIndex", 0));
    layer_body.extend(b.bool_tag("Hidden", false));
    layer_body.extend(b.none());
    let mut tp = vec![0u8; TERRAIN_PREFIX];
    tp.extend(b.int_tag("NumPatchesX", 1));
    tp.extend(b.int_tag("NumPatchesY", 1));
    tp.extend(b.array_tag("Layers", 1, &layer_body));
    tp.extend(b.none());
    tp.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        tp.extend(32768u16.to_le_bytes());
    }
    tp.extend(4u32.to_le_bytes());
    tp.extend([0u8; 4]);
    let tref2 = b.add_export(cls_terrain, "Terrain_ParentWalk", tp);
    let pkg2 = Package::from_decoded(Default::default(), "PkgPW".into(), b.build()).unwrap();
    let dec2 = decode_terrain(&pkg2, tref2).unwrap();
    let layers = resolve_terrain_layers(&pkg2, &dec2).unwrap();
    assert_eq!(
        layers[0].materials[0].diffuse_texture_path.as_deref(),
        Some("Parent_Real_Dif")
    );
}

#[test]
fn omitted_draw_scale3d_defaults_to_ue3_terrain_cdo_256_and_cooked_tail_resolves_diffuse() {
    // AI-assisted (Antigravity / Gemini 4 Neon). Synthetic regression test for:
    // 1. Omitted DrawScale3D defaulting to Engine.Terrain's CDO [256, 256, 256].
    // 2. Cooked Engine.Material with stripped Expressions resolving its _Dif Texture2D
    //    from the untagged cooked_texture_references tail.
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
    let cls_setup = b.add_import("Engine", "Class", 0, "TerrainLayerSetup");
    let cls_tmat = b.add_import("Engine", "Class", 0, "TerrainMaterial");
    let cls_mat = b.add_import("Engine", "Class", 0, "Material");
    let cls_tex = b.add_import("Engine", "Class", 0, "Texture2D");

    let nrm_tex = b.add_export(cls_tex, "SnowGround_Nrm", vec![0u8; 4]);
    let dif_tex = b.add_export(cls_tex, "SnowGround_Dif", vec![0u8; 4]);

    // Base Engine.Material with no Expressions tags, only the 832/46 cooked_texture_references tail:
    // two empty arrays (0, 0), resource int (0), 16-byte GUID, resource int (0), count (2), refs.
    let mut mat_p = vec![0u8; ORDINARY_PREFIX];
    mat_p.extend(b.none());
    mat_p.extend(0i32.to_le_bytes());
    mat_p.extend(0i32.to_le_bytes());
    mat_p.extend(0i32.to_le_bytes());
    mat_p.extend([0u8; 16]);
    mat_p.extend(0i32.to_le_bytes());
    mat_p.extend(2i32.to_le_bytes());
    mat_p.extend(nrm_tex.to_le_bytes());
    mat_p.extend(dif_tex.to_le_bytes());
    let mat_ref = b.add_export(cls_mat, "Mat_SynthSnow", mat_p);

    let mut tm_p = vec![0u8; ORDINARY_PREFIX];
    tm_p.extend(b.object_tag("Material", mat_ref));
    tm_p.extend(b.none());
    let tm_ref = b.add_export(cls_tmat, "TMat_SynthSnow", tm_p);

    let mut fm = Vec::new();
    fm.extend(b.object_tag("Material", tm_ref));
    fm.extend(b.none());
    let mut setup_p = vec![0u8; ORDINARY_PREFIX];
    setup_p.extend(b.array_tag("Materials", 1, &fm));
    setup_p.extend(b.none());
    let setup_ref = b.add_export(cls_setup, "TSetup_SynthSnow", setup_p);

    let mut layer_body = Vec::new();
    layer_body.extend(b.str_tag("Name", "SolidSnow"));
    layer_body.extend(b.object_tag("Setup", setup_ref));
    layer_body.extend(b.int_tag("AlphaMapIndex", 0));
    layer_body.extend(b.bool_tag("Hidden", false));
    layer_body.extend(b.none());

    // Omit DrawScale3D intentionally so Engine.Terrain CDO default [256, 256, 256] applies.
    let mut tp = vec![0u8; TERRAIN_PREFIX];
    tp.extend(b.int_tag("NumPatchesX", 1));
    tp.extend(b.int_tag("NumPatchesY", 1));
    tp.extend(b.struct_tag("Location", "Vector", &vec3_bytes([1000.0, 2000.0, 500.0])));
    tp.extend(b.array_tag("Layers", 1, &layer_body));
    tp.extend(b.none());
    tp.extend(4u32.to_le_bytes());
    for _ in 0..4 {
        tp.extend(32768u16.to_le_bytes());
    }
    tp.extend(4u32.to_le_bytes());
    tp.extend([0u8; 4]);
    let tref = b.add_export(cls_terrain, "Terrain_DefaultScale", tp);

    let pkg = Package::from_decoded(Default::default(), "PkgSnowSynth".into(), b.build()).unwrap();
    let dec = decode_terrain(&pkg, tref).unwrap();
    assert_eq!(dec.transform.draw_scale3d, DEFAULT_DRAW_SCALE3D);
    assert_eq!(dec.transform.effective_scale().unwrap(), [256.0, 256.0, 256.0]);

    let layers = resolve_terrain_layers(&pkg, &dec).unwrap();
    assert_eq!(
        layers[0].materials[0].diffuse_texture_path.as_deref(),
        Some("SnowGround_Dif"),
        "cooked tail must skip _Nrm and pick _Dif Texture2D"
    );

    let mesh = build_terrain_mesh(Some(&pkg), &dec, &layers, None).unwrap();
    assert_eq!(mesh.bounds_min, [1000.0, 2000.0, 500.0]);
    assert_eq!(mesh.bounds_max, [1256.0, 2256.0, 500.0]);
    assert_eq!(
        mesh.layers[0].diffuse_texture_path.as_deref(),
        Some("SnowGround_Dif")
    );
}
