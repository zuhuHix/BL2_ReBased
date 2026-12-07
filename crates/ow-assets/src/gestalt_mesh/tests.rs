//! Synthetic unit tests for native Gestalt weapon decoding and assembly (AGENTS.md rule 9; invented values only).

use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::testkit::{PackageBuilder, words};

use super::*;
use crate::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};

fn vec3_bytes(v: [f32; 3]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn rotator_bytes(pitch: i32, yaw: i32, roll: i32) -> Vec<u8> {
    [pitch, yaw, roll].iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Builds a pure synthetic `NativeSkeletalMesh` with 3 fragments' worth of geometry across 2 materials:
/// - Fragment "ToyBody"   (material 0): vertices 0..4, 2 triangles (indices 0..6)
/// - Fragment "ToyBarrelA" (material 1): vertices 4..7, 1 triangle  (indices 6..9)
/// - Fragment "ToyBarrelB" (material 1): vertices 7..10, 1 triangle (indices 9..12)
/// - Fragment "ToyGrip"   (material 0): vertices 10..13, 1 triangle (indices 12..15)
fn synthetic_base_mesh() -> NativeSkeletalMesh {
    let bones = vec![
        Bone::new("ToyRoot", None, BoneTransform::IDENTITY),
        Bone::new("ToyBarrelBone", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 0.0])),
    ];
    let mut vertices = Vec::new();
    let mut normals = Vec::new();
    for i in 0..13usize {
        let bone = if (4..10).contains(&i) { 1 } else { 0 };
        vertices.push(SkinVertex::new(
            [i as f32, (i % 3) as f32, 0.0],
            [i as f32 * 0.1, 0.5],
            i,
            vec![Influence::new(bone, 1.0)],
        ));
        normals.push([0.0, 0.0, 1.0]);
    }
    let indices = vec![
        // ToyBody (indices 0..6, mat 0)
        0, 1, 2, 0, 2, 3,
        // ToyBarrelA (indices 6..9, mat 1)
        4, 5, 6,
        // ToyBarrelB (indices 9..12, mat 1)
        7, 8, 9,
        // ToyGrip (indices 12..15, mat 0)
        10, 11, 12,
    ];
    let sections = vec![
        SkinSection::new(0, 0, 2),
        SkinSection::new(1, 6, 2),
        SkinSection::new(0, 12, 1),
    ];
    let material_paths = vec![
        "ToyPkg.Materials.ToyReceiverMat".to_string(),
        "ToyPkg.Materials.ToyBarrelMat".to_string(),
    ];
    let sockets = vec![
        SkeletalSocket::new(
            "ToyBody_EjectPort",
            "ToyRoot",
            [1.0, 2.0, 3.0],
            Rotator::new(0, 16384, 0),
            [1.0, 1.0, 1.0],
        ),
        SkeletalSocket::new(
            "ToyBarrelA_Muzzle",
            "ToyBarrelBone",
            [25.0, 0.0, 1.5],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        ),
        SkeletalSocket::new(
            "ToyBarrelB_Muzzle",
            "ToyBarrelBone",
            [40.0, 0.0, 1.5],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        ),
        SkeletalSocket::new(
            "ToyBarrelA_FrontSight",
            "ToyBarrelBone",
            [18.0, 0.0, 4.0],
            Rotator::default(),
            [1.0, 1.0, 1.0],
        ),
    ];
    let mesh = SkeletalMesh::new(bones, vertices, indices, sections, material_paths.clone());
    NativeSkeletalMesh::new(mesh, normals, material_paths, sockets, [0.0; 3], [50.0; 3])
}

fn synthetic_gestalt_def() -> DecodedGestaltDef {
    DecodedGestaltDef::new(
        1,
        Some("ToyPkg.Weapons.ToyPistol_GestaltMesh".into()),
        vec![
            GestaltPartInfo::new("ToyBody", 0, 0, 2),
            GestaltPartInfo::new("ToyBarrelA", 1, 6, 1),
            GestaltPartInfo::new("ToyBarrelB", 1, 9, 1),
            GestaltPartInfo::new("ToyGrip", 0, 12, 1),
        ],
        vec![
            GestaltPartBounds::new("ToyBody", GestaltBounds::new([0.0, 0.0, 0.0], [5.0, 2.0, 3.0], 6.0)),
            GestaltPartBounds::new("ToyBarrelA", GestaltBounds::new([15.0, 0.0, 0.0], [10.0, 1.0, 1.0], 10.5)),
        ],
        vec![
            GestaltSocketMapping::new("ToyBody", "EjectPort", "ToyBody_EjectPort"),
            GestaltSocketMapping::new("ToyBarrelA", "Muzzle", "ToyBarrelA_Muzzle"),
            GestaltSocketMapping::new("ToyBarrelA", "FrontSight", "ToyBarrelA_FrontSight"),
            GestaltSocketMapping::new("ToyBarrelB", "Muzzle", "ToyBarrelB_Muzzle"),
        ],
    )
}

#[test]
fn filter_gestalt_mesh_selects_fragments_compacts_vertices_and_maps_sockets() {
    let base = synthetic_base_mesh();
    let def = synthetic_gestalt_def();

    // Select ToyBody + ToyBarrelA + ToyGrip (omitting ToyBarrelB: vertices 7..10 must be stripped!).
    let assembled = filter_gestalt_mesh(&base, &def, &["ToyBody", "ToyBarrelA", "ToyGrip"]).unwrap();

    assert_eq!(assembled.kept_fragments, vec!["ToyBody", "ToyBarrelA", "ToyGrip"]);
    assert!(assembled.missing_fragments.is_empty());
    assert_eq!(assembled.triangle_count, 4); // 2 (ToyBody) + 1 (ToyGrip) + 1 (ToyBarrelA)
    assert_eq!(assembled.vertex_count, 10); // 4 + 3 + 3 (dropped 3 vertices of ToyBarrelB!)
    assert_eq!(assembled.mesh.vertices.len(), 10);
    assert_eq!(assembled.normals.len(), 10);
    assert_eq!(assembled.mesh.point_count, 10);
    assert_eq!(assembled.mesh.indices.len(), 12);

    // Every compacted vertex's `point` matches its new compacted index.
    for (i, v) in assembled.mesh.vertices.iter().enumerate() {
        assert_eq!(v.point, i);
    }

    // Material sections grouped by material_index, preserving material_paths.
    assert_eq!(assembled.material_paths, base.material_paths);
    assert_eq!(assembled.mesh.sections.len(), 2);
    assert_eq!(assembled.mesh.sections[0], SkinSection::new(0, 0, 3)); // ToyBody (2) + ToyGrip (1)
    assert_eq!(assembled.mesh.sections[1], SkinSection::new(1, 9, 1)); // ToyBarrelA (1)

    // Verify remapped indices point to exact original positions for each triangle.
    let tri_positions = |tri_idx: usize| -> [[f32; 3]; 3] {
        let i0 = assembled.mesh.indices[tri_idx * 3] as usize;
        let i1 = assembled.mesh.indices[tri_idx * 3 + 1] as usize;
        let i2 = assembled.mesh.indices[tri_idx * 3 + 2] as usize;
        [
            assembled.mesh.vertices[i0].position,
            assembled.mesh.vertices[i1].position,
            assembled.mesh.vertices[i2].position,
        ]
    };
    // Material 0: ToyBody tris 0..2, ToyGrip tri 2.
    assert_eq!(tri_positions(0), [[0.0, 0.0, 0.0], [1.0, 1.0, 0.0], [2.0, 2.0, 0.0]]);
    assert_eq!(tri_positions(1), [[0.0, 0.0, 0.0], [2.0, 2.0, 0.0], [3.0, 0.0, 0.0]]);
    assert_eq!(tri_positions(2), [[10.0, 1.0, 0.0], [11.0, 2.0, 0.0], [12.0, 0.0, 0.0]]);
    // Material 1: ToyBarrelA tri 3 (no ToyBarrelB vertices present!).
    assert_eq!(tri_positions(3), [[4.0, 1.0, 0.0], [5.0, 2.0, 0.0], [6.0, 0.0, 0.0]]);

    // Mapped sockets: EjectPort, Muzzle, FrontSight (ToyBarrelB_Muzzle excluded!).
    assert!(assembled.missing_sockets.is_empty());
    assert_eq!(assembled.sockets.len(), 3);
    let muzzle = assembled.socket("Muzzle").unwrap();
    assert_eq!(muzzle.fragment_name, "ToyBarrelA");
    assert_eq!(muzzle.mangled_name, "ToyBarrelA_Muzzle");
    assert_eq!(muzzle.socket.socket_name, "Muzzle");
    assert_eq!(muzzle.socket.bone_name, "ToyBarrelBone");
    assert_eq!(muzzle.socket.relative_location, [25.0, 0.0, 1.5]);

    let eject = assembled.socket("ejectport").unwrap();
    assert_eq!(eject.fragment_name, "ToyBody");
    assert_eq!(eject.socket.relative_rotation, Rotator::new(0, 16384, 0));

    let sight = assembled.socket("FrontSight").unwrap();
    assert_eq!(sight.socket.relative_location, [18.0, 0.0, 4.0]);

    // Reference-pose bounds unioned across ToyBody (x in [-5..5]) and ToyBarrelA (x in [5..25]) -> x in [-5..25].
    let bounds = assembled.reference_pose_bounds.unwrap();
    assert!((bounds.origin[0] - 10.0).abs() < 1e-5, "{bounds:?}");
    assert!((bounds.box_extent[0] - 15.0).abs() < 1e-5, "{bounds:?}");
    assert!(bounds.sphere_radius > 0.0 && bounds.sphere_radius.is_finite());
}

#[test]
fn filter_gestalt_mesh_reports_missing_fragments_and_missing_sockets() {
    let base = synthetic_base_mesh();
    let mut def = synthetic_gestalt_def();
    def.socket_mappings
        .push(GestaltSocketMapping::new("ToyGrip", "GripCharm", "ToyGrip_AbsentSocket"));

    let assembled = filter_gestalt_mesh(
        &base,
        &def,
        &["ToyGrip", "ToyUnknownPart", "ToyUnknownPart", "ToyMissingScope"],
    )
    .unwrap();

    assert_eq!(assembled.kept_fragments, vec!["ToyGrip"]);
    assert_eq!(assembled.missing_fragments, vec!["ToyUnknownPart", "ToyMissingScope"]);
    assert_eq!(assembled.triangle_count, 1);
    assert_eq!(assembled.vertex_count, 3);
    assert_eq!(assembled.missing_sockets.len(), 1);
    assert_eq!(assembled.missing_sockets[0].mangled_socket_name, "ToyGrip_AbsentSocket");
}

#[test]
fn filter_gestalt_mesh_refuses_empty_list_and_all_missing_fragments() {
    let base = synthetic_base_mesh();
    let def = synthetic_gestalt_def();

    assert_eq!(
        filter_gestalt_mesh(&base, &def, &[]),
        Err(GestaltMeshError::EmptyFragmentList)
    );
    assert_eq!(
        filter_gestalt_mesh(&base, &def, &["NoSuchFragment"]),
        Err(GestaltMeshError::NoMatchingFragments {
            missing: vec!["NoSuchFragment".to_string()]
        })
    );
}

#[test]
fn filter_gestalt_mesh_rejects_out_of_range_and_overflowing_spans() {
    let base = synthetic_base_mesh();

    // FirstIndex + 3 * NumPrimitives past LOD 0 index buffer (15 indices).
    let mut oob = synthetic_gestalt_def();
    oob.parts[1] = GestaltPartInfo::new("ToyBarrelA", 1, 13, 1); // 13 + 3 = 16 > 15
    assert_eq!(
        filter_gestalt_mesh(&base, &oob, &["ToyBarrelA"]),
        Err(GestaltMeshError::IndexRangeOutOfBounds {
            fragment: "ToyBarrelA".into(),
            first_index: 13,
            num_primitives: 1,
            index_buffer_len: 15,
        })
    );

    // Arithmetic overflow in NumPrimitives * 3.
    let mut overflow = synthetic_gestalt_def();
    overflow.parts[1] = GestaltPartInfo::new("ToyBarrelA", 1, 0, usize::MAX);
    assert!(matches!(
        filter_gestalt_mesh(&base, &overflow, &["ToyBarrelA"]),
        Err(GestaltMeshError::IndexRangeOverflow { .. })
    ));

    // MaterialIndex out of bounds against base.material_paths (len 2).
    let mut bad_mat = synthetic_gestalt_def();
    bad_mat.parts[1].material_index = 2;
    assert_eq!(
        filter_gestalt_mesh(&base, &bad_mat, &["ToyBarrelA"]),
        Err(GestaltMeshError::MaterialIndexOutOfBounds {
            fragment: "ToyBarrelA".into(),
            material_index: 2,
            material_count: 2,
        })
    );

    // Out-of-bounds vertex index inside base mesh's index buffer.
    let mut bad_base = synthetic_base_mesh();
    bad_base.mesh.indices[6] = 999;
    assert_eq!(
        filter_gestalt_mesh(&bad_base, &synthetic_gestalt_def(), &["ToyBarrelA"]),
        Err(GestaltMeshError::VertexIndexOutOfBounds {
            fragment: "ToyBarrelA".into(),
            vertex_index: 999,
            vertex_count: 13,
        })
    );
}

/// Builds a complete synthetic `.upk` containing:
/// - `SkeletalMeshSocket` exports (`ToyBarrel_Muzzle`, `ToyBody_EjectPort`)
/// - Shared `SkeletalMesh` export (6 vertices across 2 triangles / 2 materials, referencing both sockets)
/// - `GestaltSkeletalMeshDefinition` export referencing the `SkeletalMesh`, with `GestaltInfos[0].Parts`
///   (testing omitted zero-valued `MaterialIndex`/`FirstIndex` on part 0!), `GestaltPartBounds`, and
///   `GestaltSocketMappings`.
fn synthetic_gestalt_package() -> (Package, i32) {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let skel_cls = b.add_import("Core", "Class", 0, "SkeletalMesh");
    let sock_cls = b.add_import("Core", "Class", 0, "SkeletalMeshSocket");
    let gestalt_cls = b.add_import("Core", "Class", 0, "GestaltSkeletalMeshDefinition");
    let mat_pkg = b.add_import("Core", "Package", 0, "ToyWeapMats");
    let mat0 = b.add_import("Engine", "MaterialInstanceConstant", mat_pkg, "ToyBodyMat");
    let mat1 = b.add_import("Engine", "MaterialInstanceConstant", mat_pkg, "ToyBarrelMat");

    // Socket 1: ToyBarrel_Muzzle
    let mut s1 = words(&[0]);
    s1.extend(b.name_tag("SocketName", "ToyBarrel_Muzzle"));
    s1.extend(b.name_tag("BoneName", "ToyBarrel"));
    let loc1 = vec3_bytes([22.0, 0.0, 2.5]);
    s1.extend(b.struct_tag("RelativeLocation", "Vector", &loc1));
    s1.extend(b.none());
    let sock1 = b.add_export(sock_cls, "SkeletalMeshSocket_0", s1);

    // Socket 2: ToyBody_EjectPort
    let mut s2 = words(&[0]);
    s2.extend(b.name_tag("SocketName", "ToyBody_EjectPort"));
    s2.extend(b.name_tag("BoneName", "ToyRoot"));
    let loc2 = vec3_bytes([3.0, 1.5, 4.0]);
    let rot2 = rotator_bytes(0, 16384, 0);
    s2.extend(b.struct_tag("RelativeLocation", "Vector", &loc2));
    s2.extend(b.struct_tag("RelativeRotation", "Rotator", &rot2));
    s2.extend(b.none());
    let sock2 = b.add_export(sock_cls, "SkeletalMeshSocket_1", s2);

    // Shared SkeletalMesh: 2 materials, 2 bones, 1 LOD, 2 sections (mat 0: indices 0..3; mat 1: indices 3..6).
    let mut mesh_payload = words(&[0]);
    let none = b.none();
    mesh_payload.extend(b.array_tag("LODInfo", 1, &none));
    let mut sock_arr = Vec::new();
    sock_arr.extend(sock1.to_le_bytes());
    sock_arr.extend(sock2.to_le_bytes());
    mesh_payload.extend(b.array_tag("Sockets", 2, &sock_arr));
    mesh_payload.extend(b.none());

    for f in [0.0f32, 0.0, 0.0, 40.0, 40.0, 40.0, 70.0] {
        mesh_payload.extend(f.to_le_bytes());
    }
    mesh_payload.extend(words(&[2]));
    mesh_payload.extend(mat0.to_le_bytes());
    mesh_payload.extend(mat1.to_le_bytes());
    mesh_payload.extend(vec![0u8; 24]);

    let bones = [("ToyRoot", 1i32, 0i32, [0.0f32, 0.0, 0.0]), ("ToyBarrel", 0, 0, [10.0, 0.0, 1.0])];
    mesh_payload.extend(words(&[2]));
    let mut bone_names = Vec::new();
    for (name, kids, parent, pos) in bones {
        let n = b.name(name);
        bone_names.push(n);
        mesh_payload.extend(n.to_le_bytes());
        mesh_payload.extend(0i32.to_le_bytes());
        mesh_payload.extend(words(&[0]));
        for v in [0.0f32, 0.0, 0.0, 1.0, pos[0], pos[1], pos[2]] {
            mesh_payload.extend(v.to_le_bytes());
        }
        mesh_payload.extend(kids.to_le_bytes());
        mesh_payload.extend(parent.to_le_bytes());
        mesh_payload.extend(words(&[u32::MAX]));
    }
    mesh_payload.extend(2i32.to_le_bytes()); // depth
    mesh_payload.extend(1i32.to_le_bytes()); // lod_count

    let mesh_ref = b.next_export();
    // Reserve name table entries that the GestaltDef will add later so probe offset is exact? Even simpler:
    // put GestaltDef payload's names in advance or build GestaltDef BEFORE probing? No, GestaltDef references
    // mesh_ref, so we can pre-register all names first!
    b.names([
        "GestaltSkeletalMesh",
        "GestaltInfos",
        "Parts",
        "SkeletalMeshFragmentName",
        "MaterialIndex",
        "FirstIndex",
        "NumPrimitives",
        "GestaltPartBounds",
        "ReferencePoseBounds",
        "BoxSphereBounds",
        "Origin",
        "BoxExtent",
        "SphereRadius",
        "GestaltSocketMappings",
        "OriginalSocketName",
        "MangledSocketName",
        "ToyBody",
        "ToyBarrel",
        "ToyUnusedBarrel",
        "Muzzle",
        "EjectPort",
        "ToyPistolGestalt",
        "ToyPistolGestaltDef",
        "ObjectProperty",
        "ArrayProperty",
        "IntProperty",
        "FloatProperty",
        "NameProperty",
        "StructProperty",
        "Vector",
    ]);

    // Build GestaltDef payload first (knowing mesh_ref = b.next_export()) so probe has identical export table size!
    let mut def_payload = words(&[0]);
    def_payload.extend(b.object_tag("GestaltSkeletalMesh", mesh_ref));

    // Part 0: ToyBody -> omits MaterialIndex (0) and FirstIndex (0) like UE3 cooking does!
    let mut p0 = Vec::new();
    p0.extend(b.name_tag("SkeletalMeshFragmentName", "ToyBody"));
    p0.extend(b.int_tag("NumPrimitives", 1));
    p0.extend(b.none());

    // Part 1: ToyBarrel -> MaterialIndex 1, FirstIndex 3, NumPrimitives 1.
    let mut p1 = Vec::new();
    p1.extend(b.name_tag("SkeletalMeshFragmentName", "ToyBarrel"));
    p1.extend(b.int_tag("MaterialIndex", 1));
    p1.extend(b.int_tag("FirstIndex", 3));
    p1.extend(b.int_tag("NumPrimitives", 1));
    p1.extend(b.none());

    // Part 2: ToyUnusedBarrel -> MaterialIndex 1, FirstIndex 6, NumPrimitives 1.
    let mut p2 = Vec::new();
    p2.extend(b.name_tag("SkeletalMeshFragmentName", "ToyUnusedBarrel"));
    p2.extend(b.int_tag("MaterialIndex", 1));
    p2.extend(b.int_tag("FirstIndex", 6));
    p2.extend(b.int_tag("NumPrimitives", 1));
    p2.extend(b.none());

    let mut parts_body = Vec::new();
    parts_body.extend(p0);
    parts_body.extend(p1);
    parts_body.extend(p2);

    let mut info0 = Vec::new();
    info0.extend(b.array_tag("Parts", 3, &parts_body));
    info0.extend(b.none());
    def_payload.extend(b.array_tag("GestaltInfos", 1, &info0));

    // GestaltPartBounds for ToyBarrel
    let mut box_body = Vec::new();
    let o_bytes = vec3_bytes([15.0, 0.0, 2.0]);
    let e_bytes = vec3_bytes([8.0, 1.5, 1.5]);
    box_body.extend(b.struct_tag("Origin", "Vector", &o_bytes));
    box_body.extend(b.struct_tag("BoxExtent", "Vector", &e_bytes));
    box_body.extend(b.float_tag("SphereRadius", 8.5));
    box_body.extend(b.none());
    let mut pb0 = Vec::new();
    pb0.extend(b.name_tag("SkeletalMeshFragmentName", "ToyBarrel"));
    pb0.extend(b.struct_tag("ReferencePoseBounds", "BoxSphereBounds", &box_body));
    pb0.extend(b.none());
    def_payload.extend(b.array_tag("GestaltPartBounds", 1, &pb0));

    // GestaltSocketMappings: ToyBarrel/Muzzle -> ToyBarrel_Muzzle, ToyBody/EjectPort -> ToyBody_EjectPort
    let mut sm0 = Vec::new();
    sm0.extend(b.name_tag("SkeletalMeshFragmentName", "ToyBarrel"));
    sm0.extend(b.name_tag("OriginalSocketName", "Muzzle"));
    sm0.extend(b.name_tag("MangledSocketName", "ToyBarrel_Muzzle"));
    sm0.extend(b.none());
    let mut sm1 = Vec::new();
    sm1.extend(b.name_tag("SkeletalMeshFragmentName", "ToyBody"));
    sm1.extend(b.name_tag("OriginalSocketName", "EjectPort"));
    sm1.extend(b.name_tag("MangledSocketName", "ToyBody_EjectPort"));
    sm1.extend(b.none());
    let mut sm_body = Vec::new();
    sm_body.extend(sm0);
    sm_body.extend(sm1);
    def_payload.extend(b.array_tag("GestaltSocketMappings", 2, &sm_body));
    def_payload.extend(b.none());

    // Probe where mesh_payload lands once BOTH mesh and def exports exist in the export table.
    let base = {
        let mut probe = b.clone();
        probe.add_export(skel_cls, "ToyPistolGestalt", mesh_payload.clone());
        probe.add_export(gestalt_cls, "ToyPistolGestaltDef", def_payload.clone());
        let pkg = Package::from_decoded(Default::default(), "probe".into(), probe.build()).unwrap();
        pkg.object(mesh_ref).unwrap().offset as usize
    };
    let lod_at = base + mesh_payload.len();

    // LOD 0: 2 sections (sec 0: mat 0, first 0, 1 tri; sec 1: mat 1, first 3, 2 tris), 1 chunk of 9 verts.
    let mut lod = words(&[2]);
    // Sec 0: mat 0, chunk 0, first 0, 1 tri
    lod.extend(0u16.to_le_bytes());
    lod.extend(0u16.to_le_bytes());
    lod.extend(words(&[0, 1]));
    lod.push(0);
    // Sec 1: mat 1, chunk 0, first 3, 2 tris
    lod.extend(1u16.to_le_bytes());
    lod.extend(0u16.to_le_bytes());
    lod.extend(words(&[3, 2]));
    lod.push(0);
    // Index buffer: 9 u16 indices (0..9)
    lod.extend(words(&[1]));
    lod.push(2);
    lod.extend(words(&[2, 9]));
    for i in 0u16..9 {
        lod.extend(i.to_le_bytes());
    }
    // Active bones
    lod.extend(words(&[2]));
    lod.extend(0u16.to_le_bytes());
    lod.extend(1u16.to_le_bytes());
    // 1 chunk covering all 9 vertices, bone_map = [0, 1]
    lod.extend(words(&[1, 0, 0, 0, 2]));
    lod.extend(0u16.to_le_bytes());
    lod.extend(1u16.to_le_bytes());
    lod.extend(words(&[9, 0, 1]));
    // Unidentified word, vertex count 9, required bones [0, 1]
    lod.extend(words(&[0, 9, 2]));
    lod.extend([0u8, 1]);
    // Empty bulk block
    lod.extend(words(&[0, 0, 0]));
    let here = (lod_at + lod.len() + 4) as u32;
    lod.extend(words(&[here]));
    // Vertex buffer: 1 UV set, stride 32, 9 vertices
    lod.extend(words(&[1, 1, 0, 1]));
    for f in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
        lod.extend(f.to_le_bytes());
    }
    lod.extend(words(&[32, 9]));
    for vi in 0..9usize {
        lod.extend([255u8, 128, 128, 128, 128, 128, 255, 255]);
        let bone = if vi < 3 { 0u8 } else { 1u8 };
        lod.extend([bone, 0, 0, 0]);
        lod.extend([255u8, 0, 0, 0]);
        for c in [vi as f32, 0.0f32, 0.0f32] {
            lod.extend(c.to_le_bytes());
        }
        lod.extend(0x3C00u16.to_le_bytes());
        lod.extend(0x0000u16.to_le_bytes());
    }
    lod.extend(0i32.to_le_bytes());
    mesh_payload.extend(lod);

    // Bone-name map + trailer
    mesh_payload.extend(words(&[2]));
    for (i, &n) in bone_names.iter().enumerate() {
        mesh_payload.extend(n.to_le_bytes());
        mesh_payload.extend(0i32.to_le_bytes());
        mesh_payload.extend((i as i32).to_le_bytes());
    }
    mesh_payload.extend(words(&[0, 0, 0, 2, 0, 0, 4]));
    for _ in 0..4 {
        mesh_payload.extend(1.0f32.to_le_bytes());
    }

    let got_mesh = b.add_export(skel_cls, "ToyPistolGestalt", mesh_payload);
    assert_eq!(got_mesh, mesh_ref);
    let def_ref = b.add_export(gestalt_cls, "ToyPistolGestaltDef", def_payload);
    let pkg = Package::from_decoded(Default::default(), "gestalt_e2e".into(), b.build()).unwrap();
    assert_eq!(pkg.object(mesh_ref).unwrap().offset as usize, base);
    (pkg, def_ref)
}

#[test]
fn assemble_gestalt_weapon_end_to_end_from_package() {
    let (pkg, def_ref) = synthetic_gestalt_package();

    // Decode metadata alone first.
    let def = decode_gestalt_def(&pkg, def_ref).unwrap();
    assert_eq!(def.parts.len(), 3);
    // Part 0 omitted MaterialIndex and FirstIndex -> defaulted to 0.
    assert_eq!(def.parts[0], GestaltPartInfo::new("ToyBody", 0, 0, 1));
    assert_eq!(def.parts[1], GestaltPartInfo::new("ToyBarrel", 1, 3, 1));
    assert_eq!(def.part_bounds.len(), 1);
    assert_eq!(def.socket_mappings.len(), 2);

    // End-to-end assembly keeping ToyBody + ToyBarrel (dropping ToyUnusedBarrel).
    let weapon = assemble_gestalt_weapon(&pkg, def_ref, &["ToyBody", "ToyBarrel"]).unwrap();
    assert_eq!(weapon.kept_fragments, vec!["ToyBody", "ToyBarrel"]);
    assert!(weapon.missing_fragments.is_empty());
    assert_eq!(weapon.triangle_count, 2);
    assert_eq!(weapon.vertex_count, 6); // 9 base vertices -> 6 compacted vertices!
    assert_eq!(weapon.mesh.sections.len(), 2);
    assert_eq!(weapon.mesh.sections[0], SkinSection::new(0, 0, 1));
    assert_eq!(weapon.mesh.sections[1], SkinSection::new(1, 3, 1));
    assert_eq!(
        weapon.material_paths,
        vec![
            "ToyWeapMats.ToyBodyMat".to_string(),
            "ToyWeapMats.ToyBarrelMat".to_string(),
        ]
    );

    // Muzzle & EjectPort resolved end-to-end from SkeletalMeshSocket exports via GestaltSocketMappings!
    let muzzle = weapon.socket("Muzzle").unwrap();
    assert_eq!(muzzle.socket.bone_name, "ToyBarrel");
    assert_eq!(muzzle.socket.relative_location, [22.0, 0.0, 2.5]);
    assert_eq!(muzzle.socket.relative_rotation, Rotator::default());
    assert_eq!(muzzle.socket.relative_scale, [1.0, 1.0, 1.0]);

    let eject = weapon.socket("EjectPort").unwrap();
    assert_eq!(eject.socket.bone_name, "ToyRoot");
    assert_eq!(eject.socket.relative_location, [3.0, 1.5, 4.0]);
    assert_eq!(eject.socket.relative_rotation, Rotator::new(0, 16384, 0));

    let bounds = weapon.reference_pose_bounds.unwrap();
    assert_eq!(bounds.origin, [15.0, 0.0, 2.0]);
    assert_eq!(bounds.box_extent, [8.0, 1.5, 1.5]);
    assert_eq!(bounds.sphere_radius, 8.5);
}

#[test]
fn assemble_gestalt_weapon_refuses_external_mesh_import_and_empty_fragments() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let gestalt_cls = b.add_import("Core", "Class", 0, "GestaltSkeletalMeshDefinition");
    let ext_pkg = b.add_import("Core", "Package", 0, "ExternalWeapPkg");
    let ext_mesh = b.add_import("Engine", "SkeletalMesh", ext_pkg, "ExternalGestaltMesh");

    let mut p0 = Vec::new();
    p0.extend(b.name_tag("SkeletalMeshFragmentName", "ToyPart"));
    p0.extend(b.int_tag("NumPrimitives", 1));
    p0.extend(b.none());
    let mut info0 = Vec::new();
    info0.extend(b.array_tag("Parts", 1, &p0));
    info0.extend(b.none());

    let mut def_payload = words(&[0]);
    def_payload.extend(b.object_tag("GestaltSkeletalMesh", ext_mesh));
    def_payload.extend(b.array_tag("GestaltInfos", 1, &info0));
    def_payload.extend(b.none());
    let def_ref = b.add_export(gestalt_cls, "ExternalGestaltDef", def_payload);
    let pkg = Package::from_decoded(Default::default(), "ext_def".into(), b.build()).unwrap();

    assert_eq!(
        assemble_gestalt_weapon(&pkg, def_ref, &[]),
        Err(GestaltMeshError::EmptyFragmentList)
    );
    assert_eq!(
        assemble_gestalt_weapon(&pkg, def_ref, &["ToyPart"]),
        Err(GestaltMeshError::ExternalSkeletalMesh {
            reference: ext_mesh,
            path: "ExternalWeapPkg.ExternalGestaltMesh".into(),
        })
    );
}

#[test]
fn filter_gestalt_mesh_handles_multi_material_fragment_and_first_seen_socket_precedence() {
    let base = synthetic_base_mesh();
    // ToyBody spans BOTH material 0 (indices 0..6, 2 tris) AND material 1 (indices 6..9, 1 tri).
    let mut def = synthetic_gestalt_def();
    def.parts[1].fragment_name = "ToyBody".into();
    // Request both ToyBarrelA and ToyBarrelB? Put two mappings for "Muzzle" on ToyBody and ToyBarrelB.
    def.socket_mappings = vec![
        GestaltSocketMapping::new("ToyBody", "Muzzle", "ToyBarrelA_Muzzle"),
        GestaltSocketMapping::new("ToyBarrelB", "Muzzle", "ToyBarrelB_Muzzle"),
    ];

    let assembled = filter_gestalt_mesh(&base, &def, &["ToyBody", "ToyBarrelB"]).unwrap();
    // ToyBody appears only once in kept_fragments despite spanning 2 material rows.
    assert_eq!(assembled.kept_fragments, vec!["ToyBody", "ToyBarrelB"]);
    assert_eq!(assembled.triangle_count, 4); // 2 (mat 0) + 1 (mat 1 ToyBody) + 1 (mat 1 ToyBarrelB)
    assert_eq!(assembled.mesh.sections.len(), 2);
    assert_eq!(assembled.mesh.sections[0], SkinSection::new(0, 0, 2));
    assert_eq!(assembled.mesh.sections[1], SkinSection::new(1, 6, 2));

    // First-seen socket wins: ToyBody's Muzzle (at x=25) beats ToyBarrelB's Muzzle (at x=40).
    let muzzle = assembled.socket("Muzzle").unwrap();
    assert_eq!(muzzle.fragment_name, "ToyBody");
    assert_eq!(muzzle.mangled_name, "ToyBarrelA_Muzzle");
    assert_eq!(muzzle.socket.relative_location[0], 25.0);
}

#[test]
fn decode_gestalt_def_refuses_wrong_class_missing_infos_negative_fields_and_normal_mismatch() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let gestalt_cls = b.add_import("Core", "Class", 0, "GestaltSkeletalMeshDefinition");
    let other_cls = b.add_import("Core", "Class", 0, "StaticMesh");

    let mut wrong = words(&[0]);
    wrong.extend(b.none());
    let wrong_ref = b.add_export(other_cls, "NotGestalt", wrong);

    let mut no_infos = words(&[0]);
    no_infos.extend(b.none());
    let no_infos_ref = b.add_export(gestalt_cls, "NoInfos", no_infos);

    // Negative FirstIndex inside GestaltInfos[0].Parts.
    let mut neg_part = Vec::new();
    neg_part.extend(b.name_tag("SkeletalMeshFragmentName", "ToyNeg"));
    neg_part.extend(b.int_tag("FirstIndex", -3));
    neg_part.extend(b.int_tag("NumPrimitives", 1));
    neg_part.extend(b.none());
    let mut info0 = Vec::new();
    info0.extend(b.array_tag("Parts", 1, &neg_part));
    info0.extend(b.none());
    let mut neg_def = words(&[0]);
    neg_def.extend(b.array_tag("GestaltInfos", 1, &info0));
    neg_def.extend(b.none());
    let neg_ref = b.add_export(gestalt_cls, "NegDef", neg_def);

    // Missing GestaltSkeletalMesh (null = 0) on assemble_gestalt_weapon.
    let mut ok_part = Vec::new();
    ok_part.extend(b.name_tag("SkeletalMeshFragmentName", "ToyOk"));
    ok_part.extend(b.int_tag("NumPrimitives", 1));
    ok_part.extend(b.none());
    let mut ok_info = Vec::new();
    ok_info.extend(b.array_tag("Parts", 1, &ok_part));
    ok_info.extend(b.none());
    let mut null_mesh = words(&[0]);
    null_mesh.extend(b.array_tag("GestaltInfos", 1, &ok_info));
    null_mesh.extend(b.none());
    let null_mesh_ref = b.add_export(gestalt_cls, "NullMesh", null_mesh);

    let pkg = Package::from_decoded(Default::default(), "bad_defs".into(), b.build()).unwrap();

    assert_eq!(
        decode_gestalt_def(&pkg, wrong_ref),
        Err(GestaltMeshError::NotGestaltDefinition("StaticMesh".into()))
    );
    assert_eq!(
        decode_gestalt_def(&pkg, no_infos_ref),
        Err(GestaltMeshError::MissingGestaltInfos)
    );
    assert_eq!(
        decode_gestalt_def(&pkg, neg_ref),
        Err(GestaltMeshError::NegativeField {
            property: "Parts",
            field: "FirstIndex",
            value: -3,
        })
    );
    assert_eq!(
        assemble_gestalt_weapon(&pkg, null_mesh_ref, &["ToyOk"]),
        Err(GestaltMeshError::MissingSkeletalMesh)
    );

    // NormalCountMismatch in filter_gestalt_mesh.
    let mut mismatched = synthetic_base_mesh();
    mismatched.normals.pop();
    assert_eq!(
        filter_gestalt_mesh(&mismatched, &synthetic_gestalt_def(), &["ToyBody"]),
        Err(GestaltMeshError::NormalCountMismatch {
            vertices: 13,
            normals: 12,
        })
    );
}
