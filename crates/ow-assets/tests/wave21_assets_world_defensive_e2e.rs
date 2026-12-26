//! Wave 21 #3: zero-panic defensive hardening tests for `ow-assets` world/UI decoders
//! (`bsp.rs`, `collision.rs`, `navmesh.rs`, `swf_movie.rs`, `tactical_map.rs`) plus an
//! `#[ignore = "requires local BL2 install"]` 5-map audit.
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). No game-derived payloads.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ow_assets::bsp::{
    self, BspBatchOptions, BspError, BspModel, MODEL_COMPONENT_PROPERTY_OFFSET,
    MODEL_PROPERTY_OFFSET, ModelPrefixPolicy,
};
use ow_assets::collision::{self, CollisionError, transform_brush};
use ow_assets::movement::collide::Brush;
use ow_assets::navmesh::{self, NavMeshError, PLACED_ACTOR_PREFIX};
use ow_assets::placement::Affine;
use ow_assets::swf_movie::{
    self, ConvertOptions, convert_gfx_to_swf, defer_library_imports, extract_exported_fonts,
    list_swf_import_urls, zlib_compress_stored, zlib_decompress,
};
use ow_assets::tactical_map::{
    TacticalMapError, extract_tactical_map_bundle, extract_tactical_map_volume_metadata,
    parse_fog_blobs, parse_place_object_name,
};
use ow_core::install;
use ow_package::package::Package;
use ow_package::props::NoArrayTypes;
use ow_package::testkit::{PackageBuilder, words};

const AUDIT_MAPS: [&str; 5] = [
    "Glacial_P",
    "SouthernShelf_P",
    "Ice_P",
    "Sanctuary_P",
    "Frost_P",
];

fn resolve_bl2_root() -> Option<PathBuf> {
    for var in ["BL2_ROOT", "OPENWILLOW_BL2", "OW_BL2_ROOT"] {
        if let Some(val) = std::env::var_os(var) {
            let p = PathBuf::from(val);
            if p.is_dir() {
                return Some(p);
            }
        }
    }
    None
}

fn resolve_cooked_dir(root: &Path) -> Option<PathBuf> {
    if let Ok(Some(wg)) = install::resolve_child(root, "WillowGame")
        && let Ok(Some(cooked)) = install::resolve_child(&wg, "CookedPCConsole")
        && cooked.is_dir()
    {
        return Some(cooked);
    }
    let direct = root.join("WillowGame").join("CookedPCConsole");
    if direct.is_dir() {
        return Some(direct);
    }
    if root.is_dir()
        && root
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
    {
        return Some(root.to_path_buf());
    }
    None
}

fn make_fws(body: &[u8]) -> Vec<u8> {
    let total_len = (8 + body.len()) as u32;
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(b"FWS");
    out.push(10);
    out.extend_from_slice(&total_len.to_le_bytes());
    out.extend_from_slice(body);
    out
}

fn make_minimal_swf_header() -> Vec<u8> {
    // 1-byte RECT (nbits = 0), frame_rate = 0x0100, frame_count = 1
    vec![0x00, 0x00, 0x01, 0x00, 0x01]
}

fn make_empty_bsp_model(export_index: i32) -> BspModel {
    let mut native = vec![0u8; 28]; // zero root prefix
    // Vectors bulk array (stride 12, count 0)
    native.extend_from_slice(&12u32.to_le_bytes());
    native.extend_from_slice(&0u32.to_le_bytes());
    // Points bulk array (stride 12, count 0)
    native.extend_from_slice(&12u32.to_le_bytes());
    native.extend_from_slice(&0u32.to_le_bytes());
    // Nodes bulk array (stride 64, count 0)
    native.extend_from_slice(&64u32.to_le_bytes());
    native.extend_from_slice(&0u32.to_le_bytes());
    // Self reference
    native.extend_from_slice(&export_index.to_le_bytes());
    // Surfaces plain array (count 0)
    native.extend_from_slice(&0u32.to_le_bytes());
    // Verts bulk array (stride 24, count 0)
    native.extend_from_slice(&24u32.to_le_bytes());
    native.extend_from_slice(&0u32.to_le_bytes());
    let mut noop_mat = |_: i32| Ok(None);
    bsp::decode_model_native(
        &native,
        export_index,
        "empty".into(),
        ModelPrefixPolicy::RequireZero,
        &mut noop_mat,
    )
    .expect("empty synthetic BSP model decodes")
}

// ------------------------------------------------------------------------------------------------ BSP defensive tests

#[test]
fn bsp_decoders_reject_truncated_bogus_and_nan_inputs_without_panic() {
    let mut noop_mat = |_: i32| Ok(None);

    // Empty and short slices
    assert!(bsp::decode_model_native(&[], 1, "m".into(), ModelPrefixPolicy::RequireZero, &mut noop_mat).is_err());
    assert!(bsp::decode_model_native(&[0u8; 27], 1, "m".into(), ModelPrefixPolicy::RequireZero, &mut noop_mat).is_err());

    // Prefix with non-zero bytes under RequireZero, and NaN under FiniteBounds
    let mut nan_prefix = Vec::new();
    for _ in 0..7 {
        nan_prefix.extend_from_slice(&f32::NAN.to_le_bytes());
    }
    assert_eq!(
        bsp::decode_model_native(&nan_prefix, 1, "m".into(), ModelPrefixPolicy::RequireZero, &mut noop_mat),
        Err(BspError::UnsupportedPrefix)
    );
    assert_eq!(
        bsp::decode_model_native(&nan_prefix, 1, "m".into(), ModelPrefixPolicy::FiniteBounds, &mut noop_mat),
        Err(BspError::NonFiniteGeometry)
    );

    // u32::MAX array count after zero prefix
    let mut bogus_count = vec![0u8; 28];
    bogus_count.extend_from_slice(&12u32.to_le_bytes()); // vector stride
    bogus_count.extend_from_slice(&u32::MAX.to_le_bytes()); // bogus count
    assert!(matches!(
        bsp::decode_model_native(&bogus_count, 1, "m".into(), ModelPrefixPolicy::RequireZero, &mut noop_mat),
        Err(BspError::InvalidArrayCount { .. })
    ));

    // polygon_triangles NaN / Inf / degenerate
    assert_eq!(
        bsp::polygon_triangles(0, &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]], [0.0, 0.0, 1.0, 0.0]),
        Err(BspError::DegeneratePolygon { node: 0 })
    );
    assert_eq!(
        bsp::polygon_triangles(
            1,
            &[[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [0.0, 0.0, 1.0, 0.0]
        ),
        Err(BspError::NonFiniteGeometry)
    );
    assert_eq!(
        bsp::polygon_triangles(
            2,
            &[[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [0.0, 0.0, f32::INFINITY, 0.0]
        ),
        Err(BspError::NonFiniteGeometry)
    );
    assert_eq!(
        bsp::polygon_triangles(
            3,
            &[[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            [0.0, 0.0, 1.0, 0.0]
        ),
        Err(BspError::DegeneratePolygon { node: 3 })
    );

    // Component native: empty, u32::MAX element count
    let empty_model = make_empty_bsp_model(1);
    assert!(bsp::decode_component_native(&[], 2, "c".into(), &empty_model).is_err());

    let mut comp_bogus = Vec::new();
    comp_bogus.extend_from_slice(&1i32.to_le_bytes()); // model ref
    comp_bogus.extend_from_slice(&1u32.to_le_bytes()); // version
    comp_bogus.extend_from_slice(&u32::MAX.to_le_bytes()); // bogus element count
    assert!(matches!(
        bsp::decode_component_native(&comp_bogus, 2, "c".into(), &empty_model),
        Err(BspError::InvalidElementCount { .. })
    ));

    // Surface batch builder rejects NaN / zero / negative texel_scale
    for bad_scale in [0.0, -16.0, f32::NAN, f32::INFINITY] {
        let mut opts = BspBatchOptions::default();
        opts.texel_scale = bad_scale;
        assert_eq!(
            bsp::build_surface_batches(&empty_model, &opts),
            Err(BspError::InvalidTexelScale)
        );
    }
}

// ------------------------------------------------------------------------------------------------ Collision defensive tests

fn encode_plane(x: f32, y: f32, z: f32, w: f32) -> Vec<u8> {
    // UE3 FPlane layout is [W, X, Y, Z].
    let mut out = Vec::with_capacity(16);
    for v in [w, x, y, z] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn encode_matrix(rows: [[f32; 4]; 4]) -> Vec<u8> {
    let mut out = Vec::with_capacity(64);
    for row in rows {
        out.extend(encode_plane(row[0], row[1], row[2], row[3]));
    }
    out
}

fn encode_box(min: [f32; 3], max: [f32; 3], is_valid: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(25);
    for v in min {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for v in max {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out.push(is_valid);
    out
}

fn make_body_setup_package(agg_inner: &[u8]) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Engine", "Class", 0, "RB_BodySetup");
    let mut payload = words(&[0]);
    payload.extend(b.struct_tag("AggGeom", "KAggregateGeom", agg_inner));
    payload.extend(b.none());
    b.add_export(cls, "BodySetupProbe", payload);
    Package::from_decoded(Default::default(), "body_probe".into(), b.build())
        .expect("synthetic body setup package builds")
}

#[test]
fn collision_decoders_reject_non_finite_overflow_and_bogus_shapes_without_panic() {
    // Huge box dimensions that overflow corners to infinity
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Engine", "Class", 0, "RB_BodySetup");
    let tm = encode_matrix([
        [1e10, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    let mut box_elem = Vec::new();
    box_elem.extend(b.float_tag("X", f32::MAX));
    box_elem.extend(b.float_tag("Y", f32::MAX));
    box_elem.extend(b.float_tag("Z", f32::MAX));
    box_elem.extend(b.struct_tag("TM", "Matrix", &tm));
    box_elem.extend(b.none());
    let mut boxes_arr = words(&[1]);
    boxes_arr.extend(box_elem);
    let mut agg = Vec::new();
    agg.extend(b.tag("BoxElems", "ArrayProperty", &boxes_arr));
    agg.extend(b.none());
    let mut payload = words(&[0]);
    payload.extend(b.struct_tag("AggGeom", "KAggregateGeom", &agg));
    payload.extend(b.none());
    b.add_export(cls, "HugeBoxBody", payload);
    let pkg_box = Package::from_decoded(Default::default(), "huge_box".into(), b.build())
        .expect("synthetic huge box package");
    let huge_box_res = collision::read_body_setup_all_shapes(&pkg_box, 1)
        .expect("f64 promotion keeps f32::MAX * 1e10 box corners finite");
    assert!(huge_box_res.hulls[0].vertices.iter().flatten().all(|v| v.is_finite()));

    // Sphere with huge finite TM overflowing orthonormal dot product to Inf
    let mut b2 = PackageBuilder::new_empty();
    b2.names(["None"]);
    let cls2 = b2.add_import("Engine", "Class", 0, "RB_BodySetup");
    let tm2 = encode_matrix([
        [f32::MAX, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ]);
    let mut sph_elem = Vec::new();
    sph_elem.extend(b2.float_tag("Radius", 10.0));
    sph_elem.extend(b2.struct_tag("TM", "Matrix", &tm2));
    sph_elem.extend(b2.none());
    let mut sph_arr = words(&[1]);
    sph_arr.extend(sph_elem);
    let mut agg2 = Vec::new();
    agg2.extend(b2.tag("SphereElems", "ArrayProperty", &sph_arr));
    agg2.extend(b2.none());
    let mut payload2 = words(&[0]);
    payload2.extend(b2.struct_tag("AggGeom", "KAggregateGeom", &agg2));
    payload2.extend(b2.none());
    b2.add_export(cls2, "HugeSphereBody", payload2);
    let pkg_sph = Package::from_decoded(Default::default(), "huge_sphere".into(), b2.build())
        .expect("synthetic huge sphere package");
    assert_eq!(
        collision::read_body_setup_all_shapes(&pkg_sph, 1),
        Err(CollisionError::NonRigidTransform)
    );

    // Wrong class & empty aggregate
    let pkg_empty = make_body_setup_package(&[]);
    assert!(collision::read_body_setup_all_shapes(&pkg_empty, 1).is_err());

    // transform_brush rejects NaN / singular transforms
    let brush = Brush {
        planes: vec![],
        lo: [-1.0, -1.0, -1.0],
        hi: [1.0, 1.0, 1.0],
        source: 0,
    };
    let singular = Affine {
        rows: [[0.0; 3]; 3],
        translation: [0.0; 3],
    };
    let nan_tf = Affine {
        rows: [[f64::NAN, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        translation: [0.0; 3],
    };
    assert!(transform_brush(&brush, &singular).is_none());
    assert!(transform_brush(&brush, &nan_tf).is_none());
}

// ------------------------------------------------------------------------------------------------ NavMesh defensive tests

fn make_navmesh_package(tail: &[u8]) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Engine", "Class", 0, "GBXNavMesh");
    let mut payload = vec![0u8; PLACED_ACTOR_PREFIX];
    payload.extend(b.none());
    payload.extend_from_slice(tail);
    b.add_export(cls, "NavMeshProbe", payload);
    Package::from_decoded(Default::default(), "navmesh_probe".into(), b.build())
        .expect("synthetic navmesh package builds")
}

#[test]
fn navmesh_reader_rejects_truncated_bogus_count_and_non_finite_tail() {
    let p_empty = make_navmesh_package(&[]);
    assert!(navmesh::read_navmesh(&p_empty, 1).is_err());

    let p_neg = make_navmesh_package(&(-5i32).to_le_bytes());
    assert_eq!(navmesh::read_navmesh(&p_neg, 1), Err(NavMeshError::BadCount("vertices", -5)));

    let p_huge = make_navmesh_package(&i32::MAX.to_le_bytes());
    assert_eq!(navmesh::read_navmesh(&p_huge, 1), Err(NavMeshError::BadCount("vertices", i32::MAX)));

    let mut nan_vert = Vec::new();
    nan_vert.extend_from_slice(&1i32.to_le_bytes());
    nan_vert.extend_from_slice(&f32::NAN.to_le_bytes());
    nan_vert.extend_from_slice(&0.0f32.to_le_bytes());
    nan_vert.extend_from_slice(&0.0f32.to_le_bytes());
    let p_nan = make_navmesh_package(&nan_vert);
    assert_eq!(navmesh::read_navmesh(&p_nan, 1), Err(NavMeshError::NonFinite("vertex")));

    let mut special_tail = Vec::new();
    special_tail.extend_from_slice(&0i32.to_le_bytes()); // nv
    special_tail.extend_from_slice(&0i32.to_le_bytes()); // np
    special_tail.extend_from_slice(&1i32.to_le_bytes()); // nd
    special_tail.extend_from_slice(&0i32.to_le_bytes()); // nc
    special_tail.extend_from_slice(&3i32.to_le_bytes()); // special moves = 3
    special_tail.extend_from_slice(&[0xFFu8; 12]); // 6 u16 obstacles
    let p_special = make_navmesh_package(&special_tail);
    assert_eq!(navmesh::read_navmesh(&p_special, 1), Err(NavMeshError::SpecialMovesNotRead(3)));
}

// ------------------------------------------------------------------------------------------------ SWF defensive tests

#[test]
fn swf_movie_decoders_reject_malformed_zlib_tags_and_compacted_fonts_without_panic() {
    let opts = ConvertOptions {
        textures: &BTreeMap::new(),
        localization: None,
        font_libraries: None,
    };

    assert!(zlib_decompress(&[], 1024).is_err());
    assert!(zlib_decompress(&[0x78, 0x9C, 0x00], 1024).is_err());
    assert!(zlib_decompress(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00], 1024).is_err());
    let mut bad_adler = zlib_compress_stored(b"hello world");
    let last = bad_adler.len() - 1;
    bad_adler[last] ^= 0xFF;
    assert!(zlib_decompress(&bad_adler, 1024).is_err());

    for bad in [&[][..], b"BAD\x0A\x10\x00\x00\x00", b"FWS\x0A\xFF\xFF\xFF\xFF"] {
        assert!(convert_gfx_to_swf(bad, &opts).is_err());
        assert!(defer_library_imports(bad).is_err());
        assert!(list_swf_import_urls(bad).is_err());
        assert!(extract_exported_fonts(bad).is_err());
    }

    let mut body = make_minimal_swf_header();
    let long_hdr = (1005u16 << 6) | 0x3F;
    body.extend_from_slice(&long_hdr.to_le_bytes());
    body.extend_from_slice(&u32::MAX.to_le_bytes());
    let fws_huge_tag = make_fws(&body);
    assert!(convert_gfx_to_swf(&fws_huge_tag, &opts).is_err());
    assert!(defer_library_imports(&fws_huge_tag).is_err());
    assert!(list_swf_import_urls(&fws_huge_tag).is_err());

    let mut font_body = Vec::new();
    font_body.extend_from_slice(&1u16.to_le_bytes()); // font_id
    font_body.extend_from_slice(b"TestFont\0");
    font_body.extend_from_slice(&0u16.to_le_bytes()); // flags
    font_body.extend_from_slice(&256u16.to_le_bytes()); // nominal
    font_body.extend_from_slice(&200u16.to_le_bytes()); // ascent
    font_body.extend_from_slice(&50u16.to_le_bytes()); // descent
    font_body.extend_from_slice(&0i16.to_le_bytes()); // leading
    font_body.extend_from_slice(&u32::MAX.to_le_bytes()); // bogus glyph count
    font_body.extend_from_slice(&0u32.to_le_bytes()); // glyph_data_size

    let mut swf_font_body = make_minimal_swf_header();
    let tag_hdr = (1005u16 << 6) | 0x3F;
    swf_font_body.extend_from_slice(&tag_hdr.to_le_bytes());
    swf_font_body.extend_from_slice(&(font_body.len() as u32).to_le_bytes());
    swf_font_body.extend_from_slice(&font_body);
    swf_font_body.extend_from_slice(&0u16.to_le_bytes()); // END
    let fws_bad_font = make_fws(&swf_font_body);
    assert!(convert_gfx_to_swf(&fws_bad_font, &opts).is_err());
}

// ------------------------------------------------------------------------------------------------ TacticalMap defensive tests

#[test]
fn tactical_map_decoders_reject_malformed_swf_and_inverted_elem_box_without_panic() {
    assert!(parse_fog_blobs(&[]).is_err());
    assert!(parse_fog_blobs(b"XYZ\x0A\x20\x00\x00\x00").is_err());
    assert!(parse_fog_blobs(b"FWS\x0A\x04\x00\x00\x00").is_err());
    assert!(parse_fog_blobs(b"FWS\x0A\xFF\xFF\xFF\xFF").is_err());

    let mut trunc_hdr = make_minimal_swf_header();
    trunc_hdr.push(0x40);
    assert!(parse_fog_blobs(&make_fws(&trunc_hdr)).is_err());

    let mut huge_len = make_minimal_swf_header();
    huge_len.extend_from_slice(&((26u16 << 6) | 0x3F).to_le_bytes());
    huge_len.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(parse_fog_blobs(&make_fws(&huge_len)).is_err());

    assert!(parse_place_object_name(&[], 26).is_none());
    assert!(parse_place_object_name(&[0xFF], 26).is_none());
    assert!(parse_place_object_name(&[0xFF, 0xFF, 0x00, 0x00], 70).is_none());
    assert!(parse_place_object_name(&[0x24, 0x00, 0x00, 0xFF], 26).is_none());

    // Synthetic WillowTacticalMapVolume with inverted ElemBox (Min > Max)
    let mut b = PackageBuilder::new_empty();
    b.names([
        "None",
        "X",
        "Y",
        "Z",
        "Min",
        "Max",
        "ElemBox",
        "ConvexElems",
        "BrushAggGeom",
        "BrushComponent",
    ]);
    let vol_cls = b.add_import("WillowGame", "Class", 0, "WillowTacticalMapVolume");
    let brush_cls = b.add_import("Engine", "Class", 0, "BrushComponent");

    let elem_box = encode_box([500.0, 500.0, 0.0], [100.0, 100.0, 100.0], 1);

    let mut elem = Vec::new();
    elem.extend(b.struct_tag("ElemBox", "Box", &elem_box));
    elem.extend(b.none());

    let mut elems_val = words(&[1]);
    elems_val.extend(elem);
    let mut agg = Vec::new();
    agg.extend(b.tag("ConvexElems", "ArrayProperty", &elems_val));
    agg.extend(b.none());

    let mut brush_payload = words(&[0]);
    brush_payload.extend(b.struct_tag("BrushAggGeom", "KAggregateGeom", &agg));
    brush_payload.extend(b.none());
    let brush_idx = b.add_export(brush_cls, "BrushComponent0", brush_payload);

    let mut vol_payload = words(&[0]);
    vol_payload.extend(b.object_tag("BrushComponent", brush_idx));
    vol_payload.extend(b.none());
    let vol_idx = b.add_export(vol_cls, "TacticalMapVol0", vol_payload);

    let pkg = Package::from_decoded(Default::default(), "tacmap_probe".into(), b.build())
        .expect("synthetic tactical map package builds");
    let vol_path = pkg.path_of(vol_idx).expect("volume path");
    assert!(matches!(
        extract_tactical_map_volume_metadata(&pkg, &vol_path),
        Err(TacticalMapError::VolumeMissingBrush { .. })
    ));
}

// ------------------------------------------------------------------------------------------------ 5-map real-install audit

#[test]
#[ignore = "requires local BL2 install"]
fn audit_5_maps_remaining_ow_assets_decoders() {
    let root = resolve_bl2_root().expect("BL2_ROOT / OPENWILLOW_BL2 must point to Borderlands 2 install");
    let cooked = resolve_cooked_dir(&root).expect("CookedPCConsole directory not found");

    let mut total_bsp_ok = 0usize;
    let mut total_bsp_err = 0usize;
    let mut total_comp_ok = 0usize;
    let mut total_comp_err = 0usize;
    let mut total_body_ok = 0usize;
    let mut total_body_err = 0usize;
    let mut total_nav_ok = 0usize;
    let mut total_nav_err = 0usize;
    let mut total_swf_ok = 0usize;
    let mut total_swf_err = 0usize;
    let mut total_tac_ok = 0usize;
    let mut total_tac_err = 0usize;

    for map_name in AUDIT_MAPS {
        let map_path = install::resolve_child(&cooked, &format!("{map_name}.upk"))
            .expect("resolve_child")
            .unwrap_or_else(|| panic!("missing {map_name}.upk in {}", cooked.display()));
        let raw = std::fs::read(&map_path).unwrap_or_else(|e| panic!("read {map_name}: {e}"));
        let pkg = Package::from_bytes(map_path, map_name.to_string(), &raw)
            .unwrap_or_else(|e| panic!("parse {map_name}: {e}"));

        let mut bsp_ok = 0usize;
        let mut bsp_err = 0usize;
        let mut comp_ok = 0usize;
        let mut comp_err = 0usize;
        let mut body_ok = 0usize;
        let mut body_err = 0usize;
        let mut nav_ok = 0usize;
        let mut nav_err = 0usize;
        let mut swf_ok = 0usize;
        let mut swf_err = 0usize;
        let mut root_model: Option<BspModel> = None;

        for raw_idx in 1..=pkg.exports.len() {
            let idx = raw_idx as i32;
            let Ok(obj) = pkg.object(idx) else { continue };
            if obj.class == 0 {
                continue;
            }
            let Ok(cls_obj) = pkg.object(obj.class) else { continue };
            match cls_obj.name.as_str() {
                "Model" => {
                    if bsp::require_persistent_level_root(&pkg, idx, "Engine.Model").is_ok() {
                        match bsp::decode_model(&pkg, idx, MODEL_PROPERTY_OFFSET, &NoArrayTypes) {
                            Ok(m) => {
                                bsp_ok += 1;
                                root_model = Some(m);
                            }
                            Err(_) => bsp_err += 1,
                        }
                    }
                }
                "ModelComponent" => {
                    if let Some(ref m) = root_model
                        && bsp::require_persistent_level_root(&pkg, idx, "Engine.ModelComponent").is_ok()
                    {
                        match bsp::decode_model_component(
                            &pkg,
                            idx,
                            MODEL_COMPONENT_PROPERTY_OFFSET,
                            &NoArrayTypes,
                            m,
                        ) {
                            Ok(_) => comp_ok += 1,
                            Err(_) => comp_err += 1,
                        }
                    }
                }
                "RB_BodySetup" => match collision::read_body_setup_all_shapes(&pkg, idx) {
                    Ok(_) => body_ok += 1,
                    Err(_) => body_err += 1,
                },
                "GBXNavMesh" => match navmesh::read_navmesh(&pkg, idx) {
                    Ok(_) => nav_ok += 1,
                    Err(_) => nav_err += 1,
                },
                "SwfMovie" => match swf_movie::extract_swf_movie(&pkg, idx) {
                    Ok(m) => {
                        let _ = list_swf_import_urls(&m.raw_data);
                        let _ = extract_exported_fonts(&m.raw_data);
                        let _ = parse_fog_blobs(&m.raw_data);
                        swf_ok += 1;
                    }
                    Err(_) => swf_err += 1,
                },
                _ => {}
            }
        }

        let tac_status = match extract_tactical_map_bundle(&cooked, map_name) {
            Ok(bundle) => {
                total_tac_ok += 1;
                format!(
                    "ok (blobs={}, landmarks={}, assets={})",
                    bundle.fog_blobs.len(),
                    bundle.landmarks.len(),
                    bundle.virtual_assets.len()
                )
            }
            Err(e) => {
                total_tac_err += 1;
                format!("err ({e})")
            }
        };

        println!(
            "[{map_name}] bsp={bsp_ok}/{bsp_err} comp={comp_ok}/{comp_err} body={body_ok}/{body_err} nav={nav_ok}/{nav_err} swf={swf_ok}/{swf_err} tac={tac_status}"
        );

        total_bsp_ok += bsp_ok;
        total_bsp_err += bsp_err;
        total_comp_ok += comp_ok;
        total_comp_err += comp_err;
        total_body_ok += body_ok;
        total_body_err += body_err;
        total_nav_ok += nav_ok;
        total_nav_err += nav_err;
        total_swf_ok += swf_ok;
        total_swf_err += swf_err;
    }

    println!(
        "TOTAL 5-MAP AUDIT: bsp={total_bsp_ok}/{total_bsp_err} comp={total_comp_ok}/{total_comp_err} body={total_body_ok}/{total_body_err} nav={total_nav_ok}/{total_nav_err} swf={total_swf_ok}/{total_swf_err} tac={total_tac_ok}/{total_tac_err}"
    );
    assert!(total_bsp_ok > 0, "expected at least one decoded BSP model");
    assert!(total_body_ok > 0, "expected at least one decoded RB_BodySetup");
    assert!(total_nav_ok > 0, "expected at least one decoded GBXNavMesh");
    assert!(total_tac_ok > 0, "expected at least one decoded tactical map bundle");
}
