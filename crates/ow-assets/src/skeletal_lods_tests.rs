//! Tests of the `SkeletalMesh` LOD reader on invented packages (AGENTS.md rule 9; every value invented).

use ow_package::schema::SchemaTyper;
use ow_package::testkit::{PackageBuilder, words};

use super::*;

/// One invented bone: (name, child count, parent).
type Bone<'a> = (&'a str, i32, i32);

/// The knobs of an invented mesh.
struct Mesh<'a> {
    class: &'a str,
    materials: usize,
    bones: Vec<Bone<'a>>,
    depth: i32,
    lods: i32,
    lod_info: Option<i32>,
    position: f32,
    /// The bone count word, when it should differ from the bones written.
    claimed_bones: Option<u32>,
    /// The material reference, when it should differ from the material import.
    material: Option<i32>,
    /// The tagged `bHasVertexColors`, and whether the LOD models carry the colour buffer.
    colours_tag: bool,
    colours: bool,
    /// LOD model 0's trailing count.
    trailing: i32,
    /// Swap the bone-name map's first two bones.
    swap_names: bool,
    /// The triangle count the section claims (the index buffer holds 2).
    triangles: u32,
    /// The first chunk's first vertex.
    chunk_first: u32,
    /// Added to the bulk block's own position.
    bulk_shift: u32,
    /// Bytes added after the trailer.
    extra: usize,
    /// The `LODInfo` array's body, when it should differ from one empty tagged struct per entry.
    lod_info_body: Option<Vec<u8>>,
    /// The section's first index.
    first_index: u32,
    /// The index buffer's last index.
    last_index: u16,
    /// Every vertex's four weight bytes, and its first bone index.
    weights: [u8; 4],
    first_bone: u8,
    /// The bulk block's element count and size.
    bulk: [i32; 2],
    /// The trailer's per-material word and the length of its last array.
    per_material_word: u32,
    last_floats: u32,
    /// Bytes cut from the end of the mesh's payload, and whether a second export follows it in the file.
    cut: usize,
    next_export: bool,
    /// Every vertex's first eight bytes (two packed vectors), its position, and its first UV half's bits.
    packed: [u8; 8],
    vertex_position: [f32; 3],
    uv: u16,
    /// Every bone's flags word, and its rotation's `w`.
    bone_flags: u32,
    rotation_w: f32,
}

fn mesh<'a>() -> Mesh<'a> {
    Mesh {
        class: "SkeletalMesh",
        materials: 1,
        bones: vec![("ToyRoot", 2, 0), ("ToyHips", 1, 0), ("ToySpine", 0, 1), ("ToyArm", 0, 0)],
        depth: 3,
        lods: 2,
        lod_info: Some(2),
        position: 1.5,
        claimed_bones: None,
        material: None,
        colours_tag: false,
        colours: false,
        trailing: 0,
        swap_names: false,
        triangles: 2,
        chunk_first: 0,
        bulk_shift: 0,
        extra: 0,
        lod_info_body: None,
        first_index: 0,
        last_index: 0,
        weights: [255, 0, 0, 0],
        first_bone: 0,
        bulk: [0, 0],
        per_material_word: 0,
        last_floats: 4,
        cut: 0,
        next_export: false,
        packed: [255, 128, 128, 128, 128, 128, 255, 255],
        vertex_position: [1.0, -2.0, 3.0],
        uv: 0x3C00,
        bone_flags: 0,
        rotation_w: 1.0,
    }
}

/// One invented LOD model (module documentation, "The LOD models") starting at absolute position `at`: one section
/// of two triangles, one chunk of three rigid vertices, one UV set.
fn lod_model(m: &Mesh<'_>, lod: usize, at: usize) -> Vec<u8> {
    // The sections.
    let mut v = words(&[1]);
    v.extend([0u8, 0, 0, 0]);
    v.extend(words(&[m.first_index, m.triangles]));
    v.push(0);
    // The index buffer.
    v.extend(words(&[1]));
    v.push(2);
    v.extend(words(&[2, 6]));
    for i in [0u16, 1, 2, 2, 1, m.last_index] {
        v.extend(i.to_le_bytes());
    }
    // The active bones, then one chunk.
    v.extend(words(&[1]));
    v.extend(1u16.to_le_bytes());
    v.extend(words(&[1, m.chunk_first, 0, 0, 1]));
    v.extend(0u16.to_le_bytes());
    v.extend(words(&[3, 0, 1]));
    // A word, the vertex count, the required bones.
    v.extend(words(&[0, 3, 1]));
    v.push(0);
    // The bulk block, naming its own position.
    v.extend(words(&[0]));
    v.extend(m.bulk[0].to_le_bytes());
    v.extend(m.bulk[1].to_le_bytes());
    let here = (at + v.len() + 4) as u32;
    v.extend(words(&[here + m.bulk_shift]));
    // The vertex buffer.
    v.extend(words(&[1, 1, 0, 1]));
    for f in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
        v.extend(f.to_le_bytes());
    }
    v.extend(words(&[32, 3]));
    for _ in 0..3 {
        // Two packed vectors (8), bone indices (4), weights (4), the position (12), one UV set (4).
        let mut vertex = m.packed.to_vec();
        vertex.extend([m.first_bone, 0, 0, 0]);
        vertex.extend(m.weights);
        for p in m.vertex_position {
            vertex.extend(p.to_le_bytes());
        }
        vertex.extend(m.uv.to_le_bytes());
        vertex.extend(0u16.to_le_bytes());
        v.extend(vertex);
    }
    if m.colours {
        v.extend(words(&[4, 3]));
        v.extend(vec![0xFFu8; 12]);
    }
    v.extend((if lod == 0 { m.trailing } else { 0 }).to_le_bytes());
    v
}

fn package(m: &Mesh<'_>) -> Package {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, m.class);
    let mat = b.add_import("Core", "Class", 0, "ToyMaterial");
    let mut payload = words(&[0]);
    if let Some(n) = m.lod_info {
        let none = b.none();
        let body = m.lod_info_body.clone().unwrap_or_else(|| none.repeat(n.max(0) as usize));
        payload.extend(b.array_tag("LODInfo", n, &body));
    }
    if m.colours_tag {
        payload.extend(b.bool_tag("bHasVertexColors", true));
    }
    payload.extend(b.none());
    // The bounds: origin 0, a box extent of 10 on every axis, a radius of 20.
    for f in [0.0f32, 0.0, 0.0, 10.0, 10.0, 10.0, 20.0] {
        payload.extend(f.to_le_bytes());
    }
    payload.extend(words(&[m.materials as u32]));
    for _ in 0..m.materials {
        payload.extend(m.material.unwrap_or(mat).to_le_bytes());
    }
    payload.extend(vec![0u8; 24]);
    payload.extend(words(&[m.claimed_bones.unwrap_or(m.bones.len() as u32)]));
    let mut bone_names = Vec::new();
    for &(name, children, parent) in &m.bones {
        let n = b.name(name);
        bone_names.push(n);
        payload.extend(n.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(words(&[m.bone_flags]));
        for v in [0.0f32, 0.0, 0.0, m.rotation_w, m.position, 0.0, 2.0] {
            payload.extend(v.to_le_bytes());
        }
        payload.extend(children.to_le_bytes());
        payload.extend(parent.to_le_bytes());
        payload.extend(words(&[u32::MAX]));
    }
    payload.extend(m.depth.to_le_bytes());
    payload.extend(m.lods.to_le_bytes());
    // The LOD models need their absolute position: a first build finds where the payload lands.
    let next = words(&[0xDEAD_BEEF; 8]);
    let base = {
        let mut probe = b.clone();
        probe.add_export(cls, "ToyMesh", payload.clone());
        if m.next_export {
            probe.add_export(cls, "ToyNext", next.clone());
        }
        let pkg = Package::from_decoded(Default::default(), "probe".into(), probe.build()).unwrap();
        pkg.object(1).unwrap().offset as usize
    };
    for lod in 0..m.lods.clamp(0, 4) as usize {
        let at = base + payload.len();
        payload.extend(lod_model(m, lod, at));
    }
    // The bone-name map, then the trailer.
    payload.extend(words(&[m.bones.len() as u32]));
    for (i, &n) in bone_names.iter().enumerate() {
        let bone = if m.swap_names && i < 2 { 1 - i } else { i };
        payload.extend(n.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend((bone as i32).to_le_bytes());
    }
    payload.extend(words(&[0, 0, 0, m.materials as u32]));
    for _ in 0..m.materials {
        payload.extend(words(&[m.per_material_word]));
    }
    payload.extend(words(&[m.last_floats]));
    for _ in 0..m.last_floats {
        payload.extend(1.0f32.to_le_bytes());
    }
    payload.extend(vec![0u8; m.extra]);
    payload.truncate(payload.len() - m.cut);
    let length = payload.len();
    b.add_export(cls, "ToyMesh", payload);
    if m.next_export {
        b.add_export(cls, "ToyNext", next);
    }
    let pkg = Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap();
    assert_eq!(pkg.object(1).unwrap().offset as usize, base, "the payload's place is stable");
    if m.next_export {
        assert_eq!(pkg.object(2).unwrap().offset as usize, base + length, "the second export follows at once");
    }
    pkg
}

fn read(m: &Mesh<'_>) -> Result<SkeletalLods, LodCountError> {
    read_lod_count(&package(m), 1, 4, &SchemaTyper::new_empty())
}

fn models(m: &Mesh<'_>) -> Result<SkeletalLodModels, LodCountError> {
    read_lod_models(&package(m), 1, 4, &SchemaTyper::new_empty())
}

/// A well-formed invented mesh: its counts, the depth from the parent chain, and the LOD count.
#[test]
fn a_well_formed_mesh_gives_its_lod_count() {
    let got = read(&mesh()).unwrap();
    assert_eq!((got.materials, got.bones, got.depth, got.lod_count), (1, 4, 3, 2));
    let mut one = mesh();
    one.lods = 1;
    one.lod_info = Some(1);
    assert_eq!(read(&one).unwrap().lod_count, 1);
    let mut no_materials = mesh();
    no_materials.materials = 0;
    assert_eq!(read(&no_materials).unwrap().materials, 0);
}

/// The LOD count must agree with the tagged `LODInfo` array, which must be there, and be in range.
#[test]
fn the_lod_count_is_checked_against_the_tagged_lod_info() {
    let mut differ = mesh();
    differ.lod_info = Some(3);
    assert_eq!(read(&differ), Err(LodCountError::LodInfo { native: 2, tagged: 3 }));
    let mut absent = mesh();
    absent.lod_info = None;
    assert_eq!(read(&absent), Err(LodCountError::NoLodInfo));
    for bad in [0, -1, 33] {
        let mut m = mesh();
        m.lods = bad;
        assert_eq!(read(&m), Err(LodCountError::LodRange(bad)), "{bad}");
    }
}

/// The skeleton's structural checks: the parent order, the stored depth, finite numbers, non-negative child counts.
#[test]
fn the_skeleton_checks_refuse_a_misfit() {
    let mut root = mesh();
    root.bones[0].2 = 1;
    assert_eq!(read(&root), Err(LodCountError::Parent { bone: 0, parent: 1 }));
    let mut forward = mesh();
    forward.bones[1].2 = 2;
    assert_eq!(read(&forward), Err(LodCountError::Parent { bone: 1, parent: 2 }));
    let mut depth = mesh();
    depth.depth = 4;
    assert_eq!(read(&depth), Err(LodCountError::Depth { stored: 4, computed: 3 }));
    let mut nan = mesh();
    nan.position = f32::NAN;
    assert_eq!(read(&nan), Err(LodCountError::NonFinite { bone: 0 }));
    let mut kids = mesh();
    kids.bones[2].1 = -1;
    assert_eq!(read(&kids), Err(LodCountError::Children { bone: 2, children: -1 }));
}

/// Not a `SkeletalMesh`, a bone count past the export's end, and a material reference outside the package are refused.
#[test]
fn the_class_counts_and_references_are_checked() {
    let mut other = mesh();
    other.class = "StaticMesh";
    assert_eq!(read(&other), Err(LodCountError::NotSkeletalMesh("StaticMesh".into())));
    let mut past = mesh();
    past.claimed_bones = Some(1000);
    assert_eq!(read(&past), Err(LodCountError::Asset(AssetError::ArrayPastPayload)));
    let mut stray = mesh();
    stray.material = Some(99);
    assert!(matches!(read(&stray), Err(LodCountError::Asset(_))), "{:?}", read(&stray));
    let mut one = mesh();
    one.bones = vec![("ToyRoot", 0, 0)];
    one.depth = 1;
    assert_eq!(read(&one).unwrap().bones, 1, "a one-bone mesh reads");
}

/// The full read of a well-formed invented mesh: every LOD model's counts, the colour buffer read only when the tag
/// says so, every trailing count zero, and the read ending at the export's end.
#[test]
fn a_well_formed_mesh_reads_to_its_end() {
    let got = models(&mesh()).unwrap();
    assert_eq!(got.prefix.lod_count, 2);
    assert_eq!(got.models.len(), 2);
    for model in &got.models {
        let shape = (model.sections, model.triangles, model.chunks, model.vertices, model.uv_sets);
        assert_eq!(shape, (1, 2, 1, 3, 1));
        assert!(!model.vertex_colors);
        assert_eq!(model.trailing, 0);
    }
    let mut coloured = mesh();
    coloured.colours_tag = true;
    coloured.colours = true;
    assert!(models(&coloured).unwrap().models.iter().all(|m| m.vertex_colors));
    let mut one = mesh();
    one.lods = 1;
    one.lod_info = Some(1);
    assert_eq!(models(&one).unwrap().models.len(), 1);
}

/// The colour buffer follows the tag: a buffer without the tag, or the tag without a buffer, misfits.
#[test]
fn the_colour_buffer_follows_the_tag() {
    let mut untagged = mesh();
    untagged.colours = true;
    assert_eq!(models(&untagged), Err(LodCountError::TrailingArray { lod: 0, count: 4 }));
    let mut missing = mesh();
    missing.colours_tag = true;
    let got = models(&missing);
    assert!(matches!(got, Err(LodCountError::LodModel { lod: 0, field: "colour buffer count", .. })), "{got:?}");
}

/// A non-zero trailing count is refused, not stepped over: its elements are not decoded.
#[test]
fn a_trailing_count_is_refused() {
    let mut m = mesh();
    m.trailing = 1;
    assert_eq!(models(&m), Err(LodCountError::TrailingArray { lod: 0, count: 1 }));
}

/// The structural checks inside a LOD model: the index count meets the triangles, the chunks meet end to end, and
/// the bulk block names its own position.
#[test]
fn the_lod_model_checks_refuse_a_misfit() {
    let mut tris = mesh();
    tris.triangles = 3;
    assert_eq!(models(&tris), Err(LodCountError::LodModel { lod: 0, field: "index count", found: 6 }));
    let mut first = mesh();
    first.chunk_first = 5;
    assert_eq!(models(&first), Err(LodCountError::LodModel { lod: 0, field: "chunk first vertex", found: 5 }));
    let mut bulk = mesh();
    bulk.bulk_shift = 4;
    let got = models(&bulk);
    assert!(matches!(got, Err(LodCountError::LodModel { lod: 0, field: "bulk position", .. })), "{got:?}");
}

/// After the LOD models: the bone-name map must name each bone by its own name, and the read must end at the
/// export's end.
#[test]
fn the_name_map_and_the_end_are_checked() {
    let mut swapped = mesh();
    swapped.swap_names = true;
    assert_eq!(models(&swapped), Err(LodCountError::NameMap { entry: 0 }));
    let mut extra = mesh();
    extra.extra = 3;
    assert_eq!(models(&extra), Err(LodCountError::Leftover { bytes: 3 }));
}

/// Review r1 of #673, item 1: the decoded `LODInfo` entries are compared, not the declared count. A tag declaring two
/// entries with an empty body is refused by the walk, and so are bytes that are not two tagged structs.
#[test]
fn the_lod_info_entries_must_decode() {
    let mut empty = mesh();
    empty.lod_info_body = Some(Vec::new());
    assert!(matches!(read(&empty), Err(LodCountError::Asset(_))), "{:?}", read(&empty));
    assert!(matches!(models(&empty), Err(LodCountError::Asset(_))));
    let mut raw = mesh();
    raw.lod_info_body = Some(vec![0xEEu8; 8]);
    assert!(read(&raw).is_err(), "{:?}", read(&raw));
}

/// Review r1 of #673, item 2: a non-empty bulk block is refused (its elements are not decoded), and so is the
/// trailer's per-material word or last array in a shape not seen.
#[test]
fn undecoded_contents_are_refused() {
    for (bulk, field) in [([-1, 0], "bulk element count"), ([0, 4], "bulk size")] {
        let mut m = mesh();
        m.bulk = bulk;
        let got = models(&m);
        assert!(matches!(got, Err(LodCountError::LodModel { lod: 0, field: f, .. }) if f == field), "{got:?}");
    }
    let mut word = mesh();
    word.per_material_word = 7;
    assert_eq!(models(&word), Err(LodCountError::Trailer(7)));
    let mut five = mesh();
    five.last_floats = 5;
    assert_eq!(models(&five), Err(LodCountError::Trailer(5)));
}

/// Review r1 of #673, item 3: each section's span must fit the index buffer (checked arithmetic), and every index
/// must name a vertex of the section's chunk.
#[test]
fn each_section_span_and_index_is_checked() {
    let mut far = mesh();
    far.first_index = u32::MAX;
    let got = models(&far);
    assert!(matches!(got, Err(LodCountError::LodModel { field: "section index span", .. })), "{got:?}");
    let mut past = mesh();
    past.last_index = 3;
    assert_eq!(models(&past), Err(LodCountError::LodModel { lod: 0, field: "section index", found: 3 }));
}

/// Review r1 of #673, item 2: every vertex's influences are decoded: the weights sum to 255, and a weighted bone
/// index names an entry of its chunk's bone map.
#[test]
fn every_vertex_influence_is_checked() {
    let mut light = mesh();
    light.weights = [200, 0, 0, 0];
    assert_eq!(models(&light), Err(LodCountError::LodModel { lod: 0, field: "vertex weight total", found: 200 }));
    let mut stray = mesh();
    stray.first_bone = 1;
    assert_eq!(models(&stray), Err(LodCountError::LodModel { lod: 0, field: "vertex bone index", found: 1 }));
}

/// Review r1 of #673: the export boundary holds. With a second export right after the mesh in the file, a mesh cut
/// short is refused, never read on into the next export; uncut, the same layout reads.
#[test]
fn a_cut_export_is_refused_at_its_boundary() {
    let mut whole = mesh();
    whole.next_export = true;
    assert_eq!(models(&whole).unwrap().models.len(), 2);
    for cut in [4, 16] {
        let mut m = mesh();
        m.next_export = true;
        m.cut = cut;
        let got = models(&m);
        assert!(matches!(got, Err(LodCountError::Asset(_))), "cut {cut}: {got:?}");
    }
}

/// Review r2 of #673, item 1: every vertex field is decoded. The packed vectors must be unit or zero and at right
/// angles, bytes 3 and 7 in their seen values, the position inside the bounds, and UV sets 0 and 1 finite halves.
#[test]
fn every_vertex_field_is_checked() {
    let field = |m: &Mesh<'_>| match models(m) {
        Err(LodCountError::LodModel { field, .. }) => field,
        other => panic!("{other:?}"),
    };
    let mut short = mesh();
    short.packed = [200, 128, 128, 128, 128, 128, 255, 255];
    assert_eq!(field(&short), "vertex packed vector X");
    let mut zero = mesh();
    zero.packed = [128, 128, 128, 128, 128, 128, 255, 255];
    assert!(models(&zero).is_ok(), "a zero vector is accepted: {:?}", models(&zero));
    let mut slant = mesh();
    slant.packed = [255, 128, 128, 128, 255, 128, 128, 255];
    assert_eq!(field(&slant), "vertex packed vectors' angle");
    let mut third = mesh();
    third.packed = [255, 128, 128, 5, 128, 128, 255, 255];
    assert_eq!(field(&third), "vertex byte 3");
    let mut sign = mesh();
    sign.packed = [255, 128, 128, 128, 128, 128, 255, 7];
    assert_eq!(field(&sign), "vertex byte 7");
    let mut outside = mesh();
    outside.vertex_position = [1.0, 10.5, 3.0];
    assert_eq!(models(&outside), Err(LodCountError::LodModel { lod: 0, field: "vertex position", found: 1 }));
    let mut nan = mesh();
    nan.vertex_position = [f32::NAN, 0.0, 0.0];
    assert_eq!(field(&nan), "vertex position");
    let mut uv = mesh();
    uv.uv = 0x7C00;
    assert_eq!(models(&uv), Err(LodCountError::LodModel { lod: 0, field: "vertex UV", found: 0 }));
}

/// Review r2 of #673, item 2: only the export's own root `LODInfo` tag is typed by the reader; a nested array of that
/// name goes to the caller's typer.
#[test]
fn only_the_root_lod_info_is_typed() {
    let root = props::StreamRoot::new("SkeletalMesh", None);
    let typer = LodInfoTyper(&props::NoArrayTypes);
    let nested = vec!["Outer".to_string()];
    let at_root = props::ArrayScope::new("SkeletalMesh", None, &[], &root);
    let inside = props::ArrayScope::new("Outer", None, &nested, &root);
    assert_eq!(typer.element(&at_root, "LODInfo"), Some(props::ElementType::Struct("SkeletalMeshLODInfo".into())));
    assert_eq!(typer.element(&inside, "LODInfo"), None, "a nested LODInfo is the caller's");
}

/// Lane SKELMESH-REFSKELETON: the full read gives the reference skeleton bone by bone (name text, parent, rotation,
/// position, stored child count, colour), and refuses a bone with flags set or a rotation that is not a unit
/// quaternion.
#[test]
fn the_reference_skeleton_is_read_bone_by_bone() {
    let got = models(&mesh()).unwrap();
    let names: Vec<&str> = got.skeleton.iter().map(|b| b.name.as_str()).collect();
    assert_eq!(names, ["ToyRoot", "ToyHips", "ToySpine", "ToyArm"]);
    let parents: Vec<Option<usize>> = got.skeleton.iter().map(|b| b.parent).collect();
    assert_eq!(parents, [None, Some(0), Some(1), Some(0)]);
    let hips = &got.skeleton[1];
    assert_eq!((hips.rotation, hips.position), ([0.0, 0.0, 0.0, 1.0], [1.5, 0.0, 2.0]));
    assert_eq!((hips.children, hips.colour), (1, u32::MAX));
    let mut flagged = mesh();
    flagged.bone_flags = 4;
    assert_eq!(models(&flagged), Err(LodCountError::BoneFlags { bone: 0, flags: 4 }));
    let mut long = mesh();
    long.rotation_w = 1.01;
    assert_eq!(models(&long), Err(LodCountError::NotUnit { bone: 0 }));
    let mut near = mesh();
    near.rotation_w = 1.0005;
    assert!(models(&near).is_ok(), "within a thousandth: {:?}", models(&near));
}

/// Review r1 of #693, item 1: many bones naming one long name-table entry. Every structural check holds, but the
/// names would take more than `MAX_SKELETON_NAME_BYTES` as text, so the full read refuses before building any name;
/// the prefix read, which builds no names, still gives the counts. Under the limit the same layout reads.
#[test]
fn many_bones_naming_one_long_entry_are_refused_before_any_name_is_built() {
    let long = "ToyLongName".repeat(3000);
    let bones = 40;
    let mut m = mesh();
    m.bones = std::iter::once((long.as_str(), bones - 1, 0)).chain((1..bones).map(|_| (long.as_str(), 0, 0))).collect();
    m.depth = 2;
    let total = long.len() * bones as usize;
    assert!(total > MAX_SKELETON_NAME_BYTES, "the fixture is over the limit");
    assert_eq!(models(&m), Err(LodCountError::NamesTooLong { bytes: total }));
    assert_eq!(read(&m).unwrap().bones, bones as usize, "the prefix read builds no names");
    let mut few = mesh();
    few.bones = vec![(long.as_str(), 1, 0), (long.as_str(), 0, 0)];
    few.depth = 2;
    let got = models(&few).unwrap();
    assert_eq!(got.skeleton.len(), 2);
    assert_eq!(got.skeleton[1].name, long);
}

/// Helper: build a fixed-layout `Vector` (3 LE f32s) and `Rotator` (3 LE i32s).
fn vec3_bytes(v: [f32; 3]) -> Vec<u8> {
    v.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn rotator_bytes(pitch: i32, yaw: i32, roll: i32) -> Vec<u8> {
    [pitch, yaw, roll].iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// Builds a synthetic 2-chunk, 2-material `SkeletalMesh` export with custom bone rotations, chunk bone maps,
/// 4-bone weights, half-float UVs, optional zero packed normals, and two `SkeletalMeshSocket` exports.
fn rich_lod0_package(zero_normals: bool) -> (Package, i32) {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let skel_cls = b.add_import("Core", "Class", 0, "SkeletalMesh");
    let sock_cls = b.add_import("Core", "Class", 0, "SkeletalMeshSocket");
    let mat_pkg = b.add_import("Core", "Package", 0, "ToyMatPkg");
    let mat_grp = b.add_import("Core", "Package", mat_pkg, "Materials");
    let mat0 = b.add_import("Engine", "MaterialInstanceConstant", mat_grp, "ToyMatA");
    let mat1 = b.add_import("Engine", "MaterialInstanceConstant", mat_grp, "ToyMatB");

    // Socket 1: all fields explicitly populated.
    let mut s1 = words(&[0]);
    s1.extend(b.name_tag("SocketName", "ToyMuzzleSocket"));
    s1.extend(b.name_tag("BoneName", "ToyBarrel"));
    let loc_bytes = vec3_bytes([12.5, -1.25, 3.0]);
    s1.extend(b.struct_tag("RelativeLocation", "Vector", &loc_bytes));
    let rot_bytes = rotator_bytes(1024, -16384, 512);
    s1.extend(b.struct_tag("RelativeRotation", "Rotator", &rot_bytes));
    let scale_bytes = vec3_bytes([1.0, 2.0, 0.5]);
    s1.extend(b.struct_tag("RelativeScale", "Vector", &scale_bytes));
    s1.extend(b.none());
    let sock1_ref = b.add_export(sock_cls, "ToySocket_0", s1);

    // Socket 2: omits RelativeLocation, RelativeRotation, RelativeScale -> engine defaults.
    let mut s2 = words(&[0]);
    s2.extend(b.name_tag("SocketName", "ToyEjectSocket"));
    s2.extend(b.name_tag("BoneName", "ToyRoot"));
    s2.extend(b.none());
    let sock2_ref = b.add_export(sock_cls, "ToySocket_1", s2);

    // Build SkeletalMesh tagged properties: LODInfo (1 entry) + Sockets ([sock1, 0, sock2]).
    let mut payload = words(&[0]);
    let none = b.none();
    payload.extend(b.array_tag("LODInfo", 1, &none));
    let mut sock_body = Vec::new();
    for r in [sock1_ref, 0i32, sock2_ref] {
        sock_body.extend(r.to_le_bytes());
    }
    payload.extend(b.array_tag("Sockets", 3, &sock_body));
    payload.extend(b.none());

    // Bounds: origin 0, extent 50, radius 90.
    for f in [0.0f32, 0.0, 0.0, 50.0, 50.0, 50.0, 90.0] {
        payload.extend(f.to_le_bytes());
    }
    // 2 materials: [mat0, mat1]
    payload.extend(words(&[2]));
    payload.extend(mat0.to_le_bytes());
    payload.extend(mat1.to_le_bytes());
    // Origin + RotOrigin (24 zero bytes)
    payload.extend(vec![0u8; 24]);

    // 4 bones with non-trivial child rotation matching skeletal.rs convention (no non-root conjugation).
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let bones: [(&str, i32, i32, [f32; 4], [f32; 3]); 4] = [
        ("ToyRoot", 2, 0, [0.0, 0.0, 0.6, -0.8], [0.0, 0.0, 0.0]),
        ("ToyBody", 1, 0, [0.0, 0.0, s, s], [0.0, 5.0, 0.0]),
        ("ToyBarrel", 0, 1, [0.0, 0.0, 0.0, 1.0], [10.0, 0.0, 2.0]),
        ("ToyStock", 0, 0, [0.0, 0.0, 0.0, 1.0], [-8.0, 0.0, 0.0]),
    ];
    payload.extend(words(&[bones.len() as u32]));
    let mut bone_names = Vec::new();
    for (name, kids, parent, rot, pos) in &bones {
        let n = b.name(name);
        bone_names.push(n);
        payload.extend(n.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(words(&[0])); // flags
        for v in [rot[0], rot[1], rot[2], rot[3], pos[0], pos[1], pos[2]] {
            payload.extend(v.to_le_bytes());
        }
        payload.extend(kids.to_le_bytes());
        payload.extend(parent.to_le_bytes());
        payload.extend(words(&[u32::MAX]));
    }
    payload.extend(3i32.to_le_bytes()); // depth
    payload.extend(1i32.to_le_bytes()); // lod_count

    // Probe offset where this export's payload lands.
    let mesh_ref = b.next_export();
    let base = {
        let mut probe = b.clone();
        probe.add_export(skel_cls, "ToyRichMesh", payload.clone());
        let pkg = Package::from_decoded(Default::default(), "probe".into(), probe.build()).unwrap();
        pkg.object(mesh_ref).unwrap().offset as usize
    };
    let lod_at = base + payload.len();

    // LOD 0: 2 sections (sec 0: mat 0, chunk 0, first 0, 1 tri; sec 1: mat 1, chunk 1, first 3, 1 tri).
    let mut lod = words(&[2]);
    // Section 0
    lod.extend(0u16.to_le_bytes()); // mat 0
    lod.extend(0u16.to_le_bytes()); // chunk 0
    lod.extend(words(&[0, 1])); // first=0, tris=1
    lod.push(0);
    // Section 1
    lod.extend(1u16.to_le_bytes()); // mat 1
    lod.extend(1u16.to_le_bytes()); // chunk 1
    lod.extend(words(&[3, 1])); // first=3, tris=1
    lod.push(0);

    // Index buffer: 6 u16 indices -> tri 0 = (0, 2, 1) (UE3 winding: -(e1 x e2) points +Z), tri 1 = (3, 5, 4).
    lod.extend(words(&[1]));
    lod.push(2);
    lod.extend(words(&[2, 6]));
    for idx in [0u16, 2, 1, 3, 5, 4] {
        lod.extend(idx.to_le_bytes());
    }

    // Active bones: all 4
    lod.extend(words(&[4]));
    for bi in 0u16..4 {
        lod.extend(bi.to_le_bytes());
    }

    // 2 Chunks with distinct bone maps!
    // Chunk 0: first=0, 3 verts, bone_map = [2 (ToyBarrel), 0 (ToyRoot)]
    // Chunk 1: first=3, 3 verts, bone_map = [3 (ToyStock), 1 (ToyBody)]
    lod.extend(words(&[2]));
    // Chunk 0
    lod.extend(words(&[0, 0, 0, 2]));
    for bm in [2u16, 0] {
        lod.extend(bm.to_le_bytes());
    }
    lod.extend(words(&[1, 2, 2])); // rigid=1, soft=2, max_influences=2
    // Chunk 1
    lod.extend(words(&[3, 0, 0, 2]));
    for bm in [3u16, 1] {
        lod.extend(bm.to_le_bytes());
    }
    lod.extend(words(&[0, 3, 2])); // rigid=0, soft=3, max_influences=2

    // Unidentified word, vertex count = 6, required bones = [0, 1, 2, 3].
    lod.extend(words(&[0, 6, 4]));
    lod.extend([0u8, 1, 2, 3]);

    // Empty bulk block pointing to its own position.
    lod.extend(words(&[0, 0, 0]));
    let here = (lod_at + lod.len() + 4) as u32;
    lod.extend(words(&[here]));

    // Vertex buffer: 1 UV set, stride 32, 6 vertices.
    lod.extend(words(&[1, 1, 0, 1]));
    for f in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
        lod.extend(f.to_le_bytes());
    }
    lod.extend(words(&[32, 6]));

    let packed_normal = if zero_normals {
        [128u8, 128, 128, 128, 128, 128, 128, 255]
    } else {
        [255u8, 128, 128, 128, 128, 128, 255, 255] // X=+1, Z=+1
    };
    let verts: [([f32; 3], [u8; 4], [u8; 4], [u16; 2]); 6] = [
        // Chunk 0 (bone_map [2, 0]): local 0 -> skel 2, local 1 -> skel 0
        ([0.0, 0.0, 0.0], [0, 1, 0, 0], [153, 102, 0, 0], [0x0000, 0x0000]), // 0.6 / 0.4, uv (0, 0)
        ([10.0, 0.0, 0.0], [0, 0, 0, 0], [255, 0, 0, 0], [0x3C00, 0x3800]),  // 1.0 on skel 2, uv (1.0, 0.5)
        ([0.0, 10.0, 0.0], [1, 0, 0, 0], [255, 0, 0, 0], [0xBC00, 0x3C00]),  // 1.0 on skel 0, uv (-1.0, 1.0)
        // Chunk 1 (bone_map [3, 1]): local 0 -> skel 3, local 1 -> skel 1
        ([20.0, 0.0, 0.0], [0, 1, 0, 0], [51, 204, 0, 0], [0x3800, 0x3800]), // 0.2 on skel 3, 0.8 on skel 1
        ([30.0, 0.0, 0.0], [1, 0, 0, 0], [255, 0, 0, 0], [0x4000, 0x0000]),  // uv (2.0, 0.0)
        ([20.0, 10.0, 0.0], [0, 0, 0, 0], [255, 0, 0, 0], [0x0000, 0x4000]), // uv (0.0, 2.0)
    ];
    for (pos, bi, bw, uv) in verts {
        lod.extend(packed_normal);
        lod.extend(bi);
        lod.extend(bw);
        for c in pos {
            lod.extend(c.to_le_bytes());
        }
        lod.extend(uv[0].to_le_bytes());
        lod.extend(uv[1].to_le_bytes());
    }
    lod.extend(0i32.to_le_bytes()); // trailing count = 0
    payload.extend(lod);

    // Bone-name map + trailer.
    payload.extend(words(&[bones.len() as u32]));
    for (i, &n) in bone_names.iter().enumerate() {
        payload.extend(n.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend((i as i32).to_le_bytes());
    }
    payload.extend(words(&[0, 0, 0, 2, 0, 0, 4]));
    for _ in 0..4 {
        payload.extend(1.0f32.to_le_bytes());
    }

    let got_ref = b.add_export(skel_cls, "ToyRichMesh", payload);
    assert_eq!(got_ref, mesh_ref);
    let pkg = Package::from_decoded(Default::default(), "rich_lod0".into(), b.build()).unwrap();
    (pkg, mesh_ref)
}

#[test]
fn lod0_to_skeletal_mesh_converts_bones_chunks_weights_uvs_materials_and_sockets() {
    let (pkg, mesh_ref) = rich_lod0_package(false);
    let native = lod0_to_skeletal_mesh(&pkg, mesh_ref).unwrap();

    // Material paths resolved via package.path_of(mat_ref).
    assert_eq!(
        native.material_paths,
        vec![
            "ToyMatPkg.Materials.ToyMatA".to_string(),
            "ToyMatPkg.Materials.ToyMatB".to_string(),
        ]
    );
    assert_eq!(native.mesh.materials, native.material_paths);

    // Reference skeleton: 1:1 bones, unit quaternions matching skeletal::read_psk (no non-root conjugation).
    assert_eq!(native.mesh.bones.len(), 4);
    assert_eq!(native.mesh.bones[0].name, "ToyRoot");
    assert_eq!(native.mesh.bones[0].parent, None);
    assert!((native.mesh.bones[0].bind.rotation[2] - 0.6).abs() < 1e-6);
    assert!((native.mesh.bones[0].bind.rotation[3] - (-0.8)).abs() < 1e-6);
    let s = std::f32::consts::FRAC_1_SQRT_2;
    assert_eq!(native.mesh.bones[1].name, "ToyBody");
    assert_eq!(native.mesh.bones[1].parent, Some(0));
    assert_eq!(native.mesh.bones[1].bind.translation, [0.0, 5.0, 0.0]);
    assert!((native.mesh.bones[1].bind.rotation[2] - s).abs() < 1e-6);
    assert!((native.mesh.bones[1].bind.rotation[3] - s).abs() < 1e-6);

    // Chunk bone-map remapping + normalized 4-bone weights.
    // Vertex 0 (chunk 0, bone_map [2, 0]): weights [153, 102] -> 0.6 on bone 2, 0.4 on bone 0.
    let v0 = &native.mesh.vertices[0];
    assert_eq!(v0.influences.len(), 2);
    assert_eq!(v0.influences[0].bone, 2);
    assert!((v0.influences[0].weight - 0.6).abs() < 1e-6);
    assert_eq!(v0.influences[1].bone, 0);
    assert!((v0.influences[1].weight - 0.4).abs() < 1e-6);

    // Vertex 3 (chunk 1, bone_map [3, 1]): weights [51, 204] -> 0.2 on bone 3, 0.8 on bone 1.
    let v3 = &native.mesh.vertices[3];
    assert_eq!(v3.influences.len(), 2);
    assert_eq!(v3.influences[0].bone, 3);
    assert!((v3.influences[0].weight - 0.2).abs() < 1e-6);
    assert_eq!(v3.influences[1].bone, 1);
    assert!((v3.influences[1].weight - 0.8).abs() < 1e-6);

    // Half-float UV set 0 decoding.
    assert_eq!(native.mesh.vertices[0].uv, [0.0, 0.0]);
    assert_eq!(native.mesh.vertices[1].uv, [1.0, 0.5]);
    assert_eq!(native.mesh.vertices[2].uv, [-1.0, 1.0]);
    assert_eq!(native.mesh.vertices[4].uv, [2.0, 0.0]);

    // Sections and UE3 native triangle winding preserved.
    assert_eq!(native.mesh.indices, vec![0, 2, 1, 3, 5, 4]);
    assert_eq!(native.mesh.sections.len(), 2);
    assert_eq!(native.mesh.sections[0], SkinSection::new(0, 0, 1));
    assert_eq!(native.mesh.sections[1], SkinSection::new(1, 3, 1));

    // Packed tangent-basis Z normal unpacked & normalized to +Z.
    assert_eq!(native.normals.len(), 6);
    for n in &native.normals {
        assert!(n.iter().all(|c| c.is_finite()));
        assert!(n[2] > 0.99, "expected +Z normal, got {n:?}");
    }

    // Sockets decoded (null entry skipped, explicit fields read, omitted fields default to UE3 engine defaults).
    assert_eq!(native.sockets.len(), 2);
    let muzzle = native.socket("ToyMuzzleSocket").unwrap();
    assert_eq!(muzzle.bone_name, "ToyBarrel");
    assert_eq!(muzzle.relative_location, [12.5, -1.25, 3.0]);
    assert_eq!(muzzle.relative_rotation, Rotator::new(1024, -16384, 512));
    assert_eq!(muzzle.relative_scale, [1.0, 2.0, 0.5]);

    let eject = native.socket("toyejectsocket").unwrap();
    assert_eq!(eject.bone_name, "ToyRoot");
    assert_eq!(eject.relative_location, [0.0, 0.0, 0.0]);
    assert_eq!(eject.relative_rotation, Rotator::default());
    assert_eq!(eject.relative_scale, [1.0, 1.0, 1.0]);
}

#[test]
fn lod0_to_skeletal_mesh_computes_ue3_face_normals_when_packed_normal_is_zero() {
    let (pkg, mesh_ref) = rich_lod0_package(true);
    let native = lod0_to_skeletal_mesh(&pkg, mesh_ref).unwrap();
    // Triangle (0, 2, 1) has p0=(0,0,0), p2=(0,10,0), p1=(10,0,0):
    // e1 = p2 - p0 = (0,10,0), e2 = p1 - p0 = (10,0,0), e1 x e2 = (0,0,-100),
    // UE3 outward normal = -(e1 x e2) = (0,0,+100) -> normalized (0, 0, 1).
    for n in &native.normals {
        assert!(n[0].abs() < 1e-6 && n[1].abs() < 1e-6 && (n[2] - 1.0).abs() < 1e-6, "{n:?}");
    }
}

#[test]
fn lod0_bone_rotation_matches_psk_convention_without_conjugation() {
    // Compare the exact same 2-bone hierarchy read through skeletal::read_psk (which conjugates non-root ActorX
    // bones) and lod0_to_skeletal_mesh (which keeps RefBone.rotation unit-normalized directly).
    let psk = crate::skeletal::tests::quad_psk(&[
        (1.0, 0, 0),
        (0.25, 1, 0),
        (0.75, 1, 1),
        (1.0, 2, 1),
        (0.5, 3, 0),
        (0.5, 3, 1),
    ]);
    let from_psk = crate::skeletal::read_psk(&psk).unwrap();
    let (pkg, mesh_ref) = rich_lod0_package(false);
    let from_native = lod0_to_skeletal_mesh(&pkg, mesh_ref).unwrap();

    // Bone 0 (root) and bone 1 (child) carry the same logical rotations and translations.
    for i in 0..2 {
        assert_eq!(from_native.mesh.bones[i].parent, from_psk.bones[i].parent);
        assert_eq!(from_native.mesh.bones[i].bind.translation, from_psk.bones[i].bind.translation);
        for axis in 0..4 {
            assert!(
                (from_native.mesh.bones[i].bind.rotation[axis] - from_psk.bones[i].bind.rotation[axis]).abs() < 1e-6,
                "bone {i} axis {axis}: native {:?} vs psk {:?}",
                from_native.mesh.bones[i].bind.rotation,
                from_psk.bones[i].bind.rotation
            );
        }
    }
}

#[test]
fn decode_half_handles_zero_subnormals_normals_negatives_and_refuses_inf_nan() {
    assert_eq!(decode_half(0x0000).unwrap(), 0.0);
    assert_eq!(decode_half(0x3C00).unwrap(), 1.0);
    assert_eq!(decode_half(0x3800).unwrap(), 0.5);
    assert_eq!(decode_half(0xBC00).unwrap(), -1.0);
    assert_eq!(decode_half(0x7BFF).unwrap(), 65504.0);
    assert!(decode_half(0x0001).unwrap() > 0.0);
    assert_eq!(decode_half(0x7C00), Err(AssetError::NonFiniteHalf));
    assert_eq!(decode_half(0x7E00), Err(AssetError::NonFiniteHalf));
}

#[test]
fn lod0_to_skeletal_mesh_refuses_bad_socket_export_and_import_refs() {
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let sock_cls = b.add_import("Core", "Class", 0, "SkeletalMeshSocket");
    let other_cls = b.add_import("Core", "Class", 0, "StaticMesh");
    let ext_sock = b.add_import("Engine", "SkeletalMeshSocket", 0, "ExtSock");

    let mut wrong_class = words(&[0]);
    wrong_class.extend(b.none());
    let wrong_ref = b.add_export(other_cls, "Wrong", wrong_class);

    let mut missing_bone = words(&[0]);
    missing_bone.extend(b.name_tag("SocketName", "Muzzle"));
    missing_bone.extend(b.none());
    let missing_bone_ref = b.add_export(sock_cls, "MissingBone", missing_bone);

    let pkg = Package::from_decoded(Default::default(), "socks".into(), b.build()).unwrap();
    assert!(matches!(
        read_sockets(&pkg, &[ext_sock], 4, &props::NoArrayTypes),
        Err(LodCountError::Socket { index, .. }) if index == ext_sock
    ));
    assert!(matches!(
        read_sockets(&pkg, &[wrong_ref], 4, &props::NoArrayTypes),
        Err(LodCountError::Socket { index, .. }) if index == wrong_ref
    ));
    assert!(matches!(
        read_sockets(&pkg, &[missing_bone_ref], 4, &props::NoArrayTypes),
        Err(LodCountError::Socket { index, .. }) if index == missing_bone_ref
    ));
}

#[test]
fn lod0_to_skeletal_mesh_decodes_uv1_when_two_uv_sets_present_and_preserves_through_gestalt_filter() {
    use crate::gestalt_mesh::{DecodedGestaltDef, GestaltPartInfo, filter_gestalt_mesh};

    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let skel_cls = b.add_import("Core", "Class", 0, "SkeletalMesh");
    let mat = b.add_import("ToyPkg", "Material", 0, "ToyMat");

    let mut payload = words(&[0]);
    let none = b.none();
    payload.extend(b.array_tag("LODInfo", 1, &none));
    payload.extend(b.none());

    for f in [0.0f32, 0.0, 0.0, 100.0, 100.0, 100.0, 150.0] {
        payload.extend(f.to_le_bytes());
    }
    payload.extend(words(&[1]));
    payload.extend(mat.to_le_bytes());
    payload.extend(vec![0u8; 24]);

    payload.extend(words(&[1]));
    let root_name = b.name("ToyRoot");
    payload.extend(root_name.to_le_bytes());
    payload.extend(0i32.to_le_bytes());
    payload.extend(words(&[0]));
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
        payload.extend(f.to_le_bytes());
    }
    payload.extend(0i32.to_le_bytes());
    payload.extend(0i32.to_le_bytes());
    payload.extend(words(&[u32::MAX]));
    payload.extend(1i32.to_le_bytes()); // depth
    payload.extend(1i32.to_le_bytes()); // lod_count

    let base = {
        let mut probe = b.clone();
        probe.add_export(skel_cls, "ToyUv1Mesh", payload.clone());
        let pkg = Package::from_decoded(Default::default(), "uv1_probe".into(), probe.build()).unwrap();
        pkg.object(1).unwrap().offset as usize
    };
    let lod_at = base + payload.len();

    let mut lod = words(&[1]);
    lod.extend([0u8, 0, 0, 0]);
    lod.extend(words(&[0, 1]));
    lod.push(0);
    // Index buffer: 3 u16 indices.
    lod.extend(words(&[1]));
    lod.push(2);
    lod.extend(words(&[2, 3]));
    for idx in [0u16, 1, 2] {
        lod.extend(idx.to_le_bytes());
    }
    // Active bones + 1 chunk of 3 vertices.
    lod.extend(words(&[1]));
    lod.extend(0u16.to_le_bytes());
    lod.extend(words(&[1, 0, 0, 0, 1]));
    lod.extend(0u16.to_le_bytes());
    lod.extend(words(&[3, 0, 1]));
    lod.extend(words(&[0, 3, 1]));
    lod.push(0);
    lod.extend(words(&[0, 0, 0]));
    let here = (lod_at + lod.len() + 4) as u32;
    lod.extend(words(&[here]));

    // Vertex buffer: 2 UV sets, stride = 28 + 4 * 2 = 36, 3 vertices.
    lod.extend(words(&[2, 2, 0, 1]));
    for f in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
        lod.extend(f.to_le_bytes());
    }
    lod.extend(words(&[36, 3]));
    let packed = [255u8, 128, 128, 128, 128, 128, 255, 255];
    let verts: [([f32; 3], [u16; 2], [u16; 2]); 3] = [
        ([0.0, 0.0, 0.0], [0x0000, 0x3C00], [0x3800, 0x3400]),   // uv0=(0, 1), uv1=(0.5, 0.25)
        ([10.0, 0.0, 0.0], [0x3C00, 0x0000], [0x4000, 0xBC00]),  // uv0=(1, 0), uv1=(2.0, -1.0)
        ([0.0, 10.0, 0.0], [0x3800, 0x3800], [0x3000, 0x3E00]),  // uv0=(0.5, 0.5), uv1=(0.125, 1.5)
    ];
    for (pos, uv0, uv1) in verts {
        lod.extend(packed);
        lod.extend([0u8, 0, 0, 0]);
        lod.extend([255u8, 0, 0, 0]);
        for c in pos {
            lod.extend(c.to_le_bytes());
        }
        lod.extend(uv0[0].to_le_bytes());
        lod.extend(uv0[1].to_le_bytes());
        lod.extend(uv1[0].to_le_bytes());
        lod.extend(uv1[1].to_le_bytes());
    }
    lod.extend(0i32.to_le_bytes());
    payload.extend(lod);

    // Bone-name map + trailer.
    payload.extend(words(&[1]));
    payload.extend(root_name.to_le_bytes());
    payload.extend(0i32.to_le_bytes());
    payload.extend(0i32.to_le_bytes());
    payload.extend(words(&[0, 0, 0, 1, 0, 4]));
    for _ in 0..4 {
        payload.extend(1.0f32.to_le_bytes());
    }
    b.add_export(skel_cls, "ToyUv1Mesh", payload);
    let pkg = Package::from_decoded(Default::default(), "uv1_pkg".into(), b.build()).unwrap();

    let native = lod0_to_skeletal_mesh(&pkg, 1).unwrap();
    assert_eq!(native.mesh.vertices[0].uv, [0.0, 1.0]);
    assert_eq!(native.mesh.vertices[0].uv1, [0.5, 0.25]);
    assert_eq!(native.mesh.vertices[1].uv, [1.0, 0.0]);
    assert_eq!(native.mesh.vertices[1].uv1, [2.0, -1.0]);
    assert_eq!(native.mesh.vertices[2].uv, [0.5, 0.5]);
    assert_eq!(native.mesh.vertices[2].uv1, [0.125, 1.5]);

    // Gestalt filtering compacts vertices while preserving uv1 verbatim.
    let def = DecodedGestaltDef::new(
        1,
        Some("ToyUv1Mesh".into()),
        vec![GestaltPartInfo::new("Body_Toy", 0, 0, 1)],
        Vec::new(),
        Vec::new(),
    );
    let assembled = filter_gestalt_mesh(&native, &def, &["Body_Toy"]).unwrap();
    assert_eq!(assembled.mesh.vertices[0].uv1, [0.5, 0.25]);
    assert_eq!(assembled.mesh.vertices[1].uv1, [2.0, -1.0]);
    assert_eq!(assembled.mesh.vertices[2].uv1, [0.125, 1.5]);

    // Single-UV-set meshes default uv1 == uv0.
    let (one_uv_pkg, one_uv_ref) = rich_lod0_package(false);
    let one_uv = lod0_to_skeletal_mesh(&one_uv_pkg, one_uv_ref).unwrap();
    for v in &one_uv.mesh.vertices {
        assert_eq!(v.uv1, v.uv);
    }
}

#[test]
fn lut_and_fast_half_decode_match_reference_formulas_bit_for_bit() {
    for b in 0u8..=255 {
        let expected_unpack = f32::from(b) / 127.5 - 1.0;
        assert_eq!(
            unpack(b).to_bits(),
            expected_unpack.to_bits(),
            "UNPACK_U8_LUT mismatch at byte {b}"
        );
        let expected_weight = (f64::from(b) * (1.0f64 / 255.0f64)) as f32;
        assert_eq!(
            WEIGHT_255_LUT[usize::from(b)].to_bits(),
            expected_weight.to_bits(),
            "WEIGHT_255_LUT mismatch at weight {b}"
        );
    }

    // Exhaustively check all 65,536 IEEE-754 binary16 bit patterns against the reference formula.
    for bits in 0u16..=u16::MAX {
        let exponent = i32::from((bits >> 10) & 31);
        if exponent == 31 {
            assert_eq!(
                decode_half(bits),
                Err(AssetError::NonFiniteHalf),
                "Inf/NaN half {bits:#06x} must be refused"
            );
            assert!(!finite_half(bits));
        } else {
            assert!(finite_half(bits));
            let mantissa = f32::from(bits & 1023);
            let sign = if bits & 0x8000 != 0 { -1.0f32 } else { 1.0 };
            let magnitude = if exponent != 0 {
                (1024.0 + mantissa) * power_of_two(exponent - 25)
            } else {
                mantissa * power_of_two(-24)
            };
            let reference = sign * magnitude;
            let got = decode_half(bits).expect("finite half must decode");
            assert_eq!(
                got.to_bits(),
                reference.to_bits(),
                "half-float bit mismatch at {bits:#06x}: got {got:?}, ref {reference:?}"
            );
            assert_eq!(decode_half_finite(bits).to_bits(), reference.to_bits());
        }
    }
}

fn assert_native_meshes_bit_identical(a: &NativeSkeletalMesh, b: &NativeSkeletalMesh) {
    assert_eq!(a.material_paths, b.material_paths);
    assert_eq!(a.sockets, b.sockets);
    assert_eq!(a.bounds_origin.map(f32::to_bits), b.bounds_origin.map(f32::to_bits));
    assert_eq!(a.bounds_extent.map(f32::to_bits), b.bounds_extent.map(f32::to_bits));
    assert_eq!(a.mesh.indices, b.mesh.indices);
    assert_eq!(a.mesh.sections, b.mesh.sections);
    assert_eq!(a.mesh.materials, b.mesh.materials);
    assert_eq!(a.mesh.bones.len(), b.mesh.bones.len());
    for (ba, bb) in a.mesh.bones.iter().zip(&b.mesh.bones) {
        assert_eq!(ba.name, bb.name);
        assert_eq!(ba.parent, bb.parent);
        assert_eq!(ba.bind.rotation.map(f32::to_bits), bb.bind.rotation.map(f32::to_bits));
        assert_eq!(
            ba.bind.translation.map(f32::to_bits),
            bb.bind.translation.map(f32::to_bits)
        );
    }
    assert_eq!(a.mesh.vertices.len(), b.mesh.vertices.len());
    for (va, vb) in a.mesh.vertices.iter().zip(&b.mesh.vertices) {
        assert_eq!(va.point, vb.point);
        assert_eq!(va.position.map(f32::to_bits), vb.position.map(f32::to_bits));
        assert_eq!(va.uv.map(f32::to_bits), vb.uv.map(f32::to_bits));
        assert_eq!(va.uv1.map(f32::to_bits), vb.uv1.map(f32::to_bits));
        assert_eq!(va.influences.len(), vb.influences.len());
        for (ia, ib) in va.influences.iter().zip(&vb.influences) {
            assert_eq!(ia.bone, ib.bone);
            assert_eq!(ia.weight.to_bits(), ib.weight.to_bits());
        }
    }
    assert_eq!(a.normals.len(), b.normals.len());
    for (na, nb) in a.normals.iter().zip(&b.normals) {
        assert_eq!(na.map(f32::to_bits), nb.map(f32::to_bits));
    }
}

#[test]
fn lod0_owned_and_borrowed_conversion_match_bit_for_bit_and_enforce_bounds() {
    for zero_normals in [false, true] {
        let (pkg, mesh_ref) = rich_lod0_package(zero_normals);
        let owned = lod0_to_skeletal_mesh(&pkg, mesh_ref).expect("owned lod0 decode");
        let decoded = read_lod0(&pkg, mesh_ref, SKELETAL_MESH_PROPERTY_OFFSET, &props::NoArrayTypes)
            .expect("read_lod0");
        let borrowed = to_skeletal_mesh(&pkg, &decoded).expect("borrowed to_skeletal_mesh");
        assert_native_meshes_bit_identical(&owned, &borrowed);
    }

    // Weight merging on stack + non-255 fallback + strict error checks on synthetic DecodedLod0.
    let (pkg, mesh_ref) = rich_lod0_package(false);
    let base = read_lod0(&pkg, mesh_ref, SKELETAL_MESH_PROPERTY_OFFSET, &props::NoArrayTypes)
        .expect("read_lod0");

    // 1. Duplicate local bone indices merge their weights cleanly, and unreferenced bad bone_map
    // entries do not spuriously reject vertices that do not weight them.
    let mut merged = base.clone();
    merged.chunks[0].bone_map.push(999);
    merged.vertices[0].bone_indices = [0, 1, 0, 2];
    merged.vertices[0].bone_weights = [100, 100, 55, 0];
    let merged_mesh = to_skeletal_mesh(&pkg, &merged).expect("duplicate bone weights merge");
    let infs = &merged_mesh.mesh.vertices[0].influences;
    assert_eq!(infs.len(), 2);
    assert_eq!(infs[0].bone, 2); // chunk 0 bone_map[0] -> skel 2
    assert!((infs[0].weight - (155.0 / 255.0)).abs() < 1e-6);
    assert_eq!(infs[1].bone, 0); // chunk 0 bone_map[1] -> skel 0
    assert!((infs[1].weight - (100.0 / 255.0)).abs() < 1e-6);

    // 2. Weighting the out-of-range chunk bone_map slot (999) is strictly refused.
    let mut bad_skel_bone = merged.clone();
    bad_skel_bone.vertices[0].bone_weights = [100, 100, 54, 1];
    assert_eq!(
        to_skeletal_mesh(&pkg, &bad_skel_bone),
        Err(LodCountError::LodModel {
            lod: 0,
            field: "chunk bone map entry",
            found: 999,
        })
    );

    // 3. Non-255 positive total falls back to exact dynamic normalization.
    let mut custom_sum = base.clone();
    custom_sum.vertices[0].bone_indices = [0, 1, 0, 0];
    custom_sum.vertices[0].bone_weights = [50, 50, 0, 0];
    let custom_mesh = to_skeletal_mesh(&pkg, &custom_sum).expect("non-255 positive weights");
    assert!((custom_mesh.mesh.vertices[0].influences[0].weight - 0.5).abs() < 1e-6);
    assert!((custom_mesh.mesh.vertices[0].influences[1].weight - 0.5).abs() < 1e-6);

    // 4. Zero weight sum, out-of-range local bone index, non-finite position/UV, and bad index bounds fail.
    let mut zero_w = base.clone();
    zero_w.vertices[0].bone_weights = [0, 0, 0, 0];
    assert_eq!(
        to_skeletal_mesh(&pkg, &zero_w),
        Err(LodCountError::LodModel { lod: 0, field: "vertex weight total", found: 0 })
    );

    let mut oob_local = base.clone();
    oob_local.vertices[0].bone_indices = [9, 0, 0, 0];
    oob_local.vertices[0].bone_weights = [255, 0, 0, 0];
    assert_eq!(
        to_skeletal_mesh(&pkg, &oob_local),
        Err(LodCountError::LodModel { lod: 0, field: "vertex bone index", found: 9 })
    );

    let mut bad_uv = base.clone();
    bad_uv.vertices[0].uv1 = [f32::NAN, 0.0];
    assert_eq!(
        to_skeletal_mesh(&pkg, &bad_uv),
        Err(LodCountError::LodModel { lod: 0, field: "vertex UV", found: 1 })
    );

    let mut bad_idx = base.clone();
    bad_idx.indices[5] = 42;
    assert_eq!(
        to_skeletal_mesh(&pkg, &bad_idx),
        Err(LodCountError::LodModel { lod: 0, field: "index", found: 42 })
    );
}

#[test]
fn lod_reader_enforces_32bit_indices_and_uncovered_index_bounds_for_all_lods() {
    let build_u32_lod_pkg = |lod0_tail_idx: u32, lod1_tail_idx: u32| -> Package {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls = b.add_import("Core", "Class", 0, "SkeletalMesh");
        let mat = b.add_import("Core", "Class", 0, "ToyMaterial");

        let mut payload = words(&[0]);
        let none = b.none();
        payload.extend(b.array_tag("LODInfo", 2, &none.repeat(2)));
        payload.extend(b.bool_tag("bHasVertexColors", true));
        payload.extend(b.none());

        for f in [0.0f32, 0.0, 0.0, 20.0, 20.0, 20.0, 40.0] {
            payload.extend(f.to_le_bytes());
        }
        payload.extend(words(&[1]));
        payload.extend(mat.to_le_bytes());
        payload.extend(vec![0u8; 24]);

        payload.extend(words(&[1]));
        let root_name = b.name("ToyRoot");
        payload.extend(root_name.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(words(&[0]));
        for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0] {
            payload.extend(f.to_le_bytes());
        }
        payload.extend(0i32.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(words(&[u32::MAX]));
        payload.extend(1i32.to_le_bytes()); // depth
        payload.extend(2i32.to_le_bytes()); // 2 LODs

        let base = {
            let mut probe = b.clone();
            probe.add_export(cls, "ToyU32Mesh", payload.clone());
            let pkg = Package::from_decoded(Default::default(), "u32_probe".into(), probe.build()).unwrap();
            pkg.object(1).unwrap().offset as usize
        };

        for tail_idx in [lod0_tail_idx, lod1_tail_idx] {
            let at = base + payload.len();
            // Two overlapping sections (both cover indices 0..3; total tris = 2 -> 6 indices),
            // leaving indices 3..6 uncovered by section spans so the whole-buffer sweep MUST catch `tail_idx`.
            let mut lod = words(&[2]);
            for _ in 0..2 {
                lod.extend(0u16.to_le_bytes()); // material 0
                lod.extend(0u16.to_le_bytes()); // chunk 0
                lod.extend(words(&[0, 1]));     // first=0, tris=1 (overlapping!)
                lod.push(0);
            }
            // 32-bit index buffer: width=4, stride=4, count=6.
            lod.extend(words(&[1]));
            lod.push(4);
            lod.extend(words(&[4, 6]));
            for idx in [0u32, 1, 2, 0, 1, tail_idx] {
                lod.extend(idx.to_le_bytes());
            }
            // Active bones, 1 chunk of 3 vertices.
            lod.extend(words(&[1]));
            lod.extend(0u16.to_le_bytes());
            lod.extend(words(&[1, 0, 0, 0, 1]));
            lod.extend(0u16.to_le_bytes());
            lod.extend(words(&[3, 0, 1]));
            lod.extend(words(&[0, 3, 1]));
            lod.push(0);
            // Empty bulk block pointing to its own position.
            lod.extend(words(&[0, 0, 0]));
            let here = (at + lod.len() + 4) as u32;
            lod.extend(words(&[here]));
            // Vertex buffer: 3 UV sets (sets 0 & 1 checked, set 2 unchecked), stride = 28 + 12 = 40.
            lod.extend(words(&[3, 3, 0, 1]));
            for f in [1.0f32, 1.0, 1.0, 0.0, 0.0, 0.0] {
                lod.extend(f.to_le_bytes());
            }
            lod.extend(words(&[40, 3]));
            let packed = [255u8, 128, 128, 128, 128, 128, 255, 255];
            for pos in [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]] {
                lod.extend(packed);
                lod.extend([0u8, 0, 0, 0]);
                lod.extend([255u8, 0, 0, 0]);
                for c in pos {
                    lod.extend(c.to_le_bytes());
                }
                lod.extend(0x3C00u16.to_le_bytes()); // uv0.u = 1.0
                lod.extend(0x0000u16.to_le_bytes()); // uv0.v = 0.0
                lod.extend(0x3800u16.to_le_bytes()); // uv1.u = 0.5
                lod.extend(0x3800u16.to_le_bytes()); // uv1.v = 0.5
                lod.extend(0x7FFFu16.to_le_bytes()); // uv2 (unchecked NaN bits, allowed by census oracle)
                lod.extend(0x7C00u16.to_le_bytes());
            }
            // Colour buffer (bHasVertexColors = true): stride=4, count=3.
            lod.extend(words(&[4, 3]));
            lod.extend([0xFFu8; 12]);
            // Trailing count = 0.
            lod.extend(0i32.to_le_bytes());
            payload.extend(lod);
        }

        // Bone-name map + trailer.
        payload.extend(words(&[1]));
        payload.extend(root_name.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(0i32.to_le_bytes());
        payload.extend(words(&[0, 0, 0, 1, 0, 4]));
        for _ in 0..4 {
            payload.extend(1.0f32.to_le_bytes());
        }

        b.add_export(cls, "ToyU32Mesh", payload);
        Package::from_decoded(Default::default(), "u32_pkg".into(), b.build()).unwrap()
    };

    // Valid 32-bit indices + vertex colours + 3 UV sets decode cleanly across both readers.
    let ok_pkg = build_u32_lod_pkg(2, 2);
    let models = read_lod_models(&ok_pkg, 1, 4, &SchemaTyper::new_empty()).expect("valid u32 LODs");
    assert_eq!(models.models.len(), 2);
    assert_eq!(models.models[0].uv_sets, 3);
    assert!(models.models[0].vertex_colors);
    let native = lod0_to_skeletal_mesh(&ok_pkg, 1).expect("valid u32 lod0_to_skeletal_mesh");
    assert_eq!(native.mesh.indices, vec![0, 1, 2, 0, 1, 2]);
    assert_eq!(native.mesh.vertices[0].uv1, [0.5, 0.5]);

    // Uncovered trailing out-of-bounds index on LOD 0 must be refused in BOTH capture=false and capture=true!
    let bad_lod0 = build_u32_lod_pkg(7, 2);
    assert_eq!(
        read_lod_models(&bad_lod0, 1, 4, &SchemaTyper::new_empty()),
        Err(LodCountError::LodModel { lod: 0, field: "index", found: 7 })
    );
    assert_eq!(
        lod0_to_skeletal_mesh(&bad_lod0, 1),
        Err(LodCountError::LodModel { lod: 0, field: "index", found: 7 })
    );

    // Uncovered trailing out-of-bounds index on LOD 1 (capture=false) must also be refused during lod0 read!
    let bad_lod1 = build_u32_lod_pkg(2, 9);
    assert_eq!(
        read_lod_models(&bad_lod1, 1, 4, &SchemaTyper::new_empty()),
        Err(LodCountError::LodModel { lod: 1, field: "index", found: 9 })
    );
    assert_eq!(
        lod0_to_skeletal_mesh(&bad_lod1, 1),
        Err(LodCountError::LodModel { lod: 1, field: "index", found: 9 })
    );
}
