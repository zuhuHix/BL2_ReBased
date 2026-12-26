//! Owner: lane W2-ASSETS. Static mesh reads: the port of `assets::readMesh` and `readLod` (`src/assets.cpp`).
//! `StaticMesh` and `WiringMesh` exports (GearboxFramework's generated cables, which serialize with the StaticMesh
//! layout: DECISIONS 2026-10-21): the native header after the tags, then every LOD's sections, positions, normals
//! and UVs, colours and indices.
//!
//! The layout is the C++ reader's, recovered from the packages and checked with structural oracles there (sizes
//! meet, indices stay below the vertex count, section ranges fit); nothing is re-derived (AGENTS.md rule 4). Which
//! of a doubled colour stream's entries the renderer binds is UNVERIFIED (colours are not exported), as in the C++.

use ow_package::package::Package;
use ow_package::props::ArrayTyper;
use ow_package::reader::Reader;

use crate::texture::{
    AssetError, bulk_array_skip, check, class_name_str, count, walk_properties,
};

/// Exact lookup table for UE3 packed tangent-Z normal bytes: `b / 127.5 - 1.0`.
const PACKED_NORMAL: [f32; 256] = {
    let mut table = [0.0f32; 256];
    let mut i = 0usize;
    while i < 256 {
        table[i] = (i as f32) / 127.5 - 1.0;
        i += 1;
    }
    table
};

/// One vertex of a LOD. Not kept yet: the TangentX word the reader skips; fields may be added.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshVertex {
    pub position: [f32; 3],
    /// The packed tangent-Z normal, each byte mapped to `b / 127.5 - 1`.
    pub normal: [f32; 3],
    /// One (U, V) per UV set.
    pub uvs: Vec<[f32; 2]>,
    pub color: [u8; 4],
    pub has_color: bool,
}

/// A section: a material and a run of triangles. Not kept yet: the section's remaining skipped words and fragment list;
/// fields may be added.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshSection {
    /// The material reference (0: none).
    pub material: i32,
    /// The material's object path, or `None`.
    pub material_path: String,
    /// UE3 `FStaticMeshElement.EnableCollision` (word 0 after `material`; verified against `Glacial_P.upk`
    /// `StaticMesh` exports such as `Prop_Papers.Meshes.CrumpledPaper` (`0`) vs `Env_Glacial.Mesh.Igloo_Top` (`1`);
    /// **UNVERIFIED** in a live `Borderlands2.exe` session). Defaults to `true` for synthetic `MeshSection::default()`.
    pub enable_collision: bool,
    pub first_index: u32,
    pub face_count: u32,
    pub min_vertex: u32,
    pub max_vertex: u32,
}

impl Default for MeshSection {
    fn default() -> Self {
        Self {
            material: 0,
            material_path: String::new(),
            enable_collision: true,
            first_index: 0,
            face_count: 0,
            min_vertex: 0,
            max_vertex: 0,
        }
    }
}

/// One level of detail. Not kept yet: the extra entries of a doubled colour stream; fields may be added.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshLod {
    pub vertices: Vec<MeshVertex>,
    pub indices: Vec<u32>,
    pub sections: Vec<MeshSection>,
    /// 2 or 4 bytes per stored index.
    pub index_width: u32,
    pub uv_set_count: usize,
}

/// A static mesh export. Not kept yet: the native header and bulk arrays before the LODs; fields may be added.
#[non_exhaustive]
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshAsset {
    pub path: String,
    /// The `RB_BodySetup` reference (0: none).
    pub body_setup: i32,
    pub lods: Vec<MeshLod>,
}

/// Reads static mesh export `index`: its tags from `property_offset` (walked with `typer` for their checks and
/// end, as the C++ does), then the native data and every LOD.
pub fn read_mesh(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<MeshAsset, AssetError> {
    let class = class_name_str(package, index)?;
    check(
        class == "StaticMesh" || class == "WiringMesh",
        AssetError::NotStaticMesh,
    )?;
    let (native_at, object_end) = walk_properties(package, index, property_offset, typer)?;
    let mut r = package.reader();
    r.set_pos(native_at);
    r.set_limit(object_end);
    r.skip(28)?;
    let body = r.i32()?;
    if body != 0 {
        package.object(body)?;
    }
    r.skip(24)?;
    bulk_array_skip(&mut r)?;
    bulk_array_skip(&mut r)?;
    r.u32()?;
    check(r.u32()? == 0, AssetError::SourceLod)?;
    let skipped = count(&mut r, 7)?;
    let skip_bytes = skipped.checked_mul(7).ok_or(AssetError::ArrayPastPayload)?;
    r.skip(skip_bytes)?;
    r.u32()?;
    let lod_count = count(&mut r, 16)?;
    check(lod_count > 0 && lod_count <= 32, AssetError::LodCount)?;

    let mut asset = MeshAsset {
        path: package.path_of(index)?,
        body_setup: body,
        lods: Vec::with_capacity(lod_count),
    };
    for _ in 0..lod_count {
        asset.lods.push(read_lod(package, &mut r)?);
    }
    Ok(asset)
}

/// A half-precision UV value (C++ `half`): Inf and NaN are refused. Bit-exact IEEE-754 half-to-single conversion
/// matching `(1024 + mant) * 2^(exp - 25)` for normals and `mant * 2^-24` for subnormals, with signed zero preserved.
#[inline]
fn half(value: u16) -> Result<f32, AssetError> {
    let exp = (value >> 10) & 31;
    check(exp != 31, AssetError::NonFiniteHalf)?;
    let sign_bit = u32::from(value & 0x8000) << 16;
    let mant = value & 0x03ff;
    if exp != 0 {
        let bits = sign_bit | ((u32::from(exp) + 112) << 23) | (u32::from(mant) << 13);
        Ok(f32::from_bits(bits))
    } else if mant == 0 {
        Ok(f32::from_bits(sign_bit))
    } else {
        // Subnormal: normalize 10-bit non-zero mantissa (`mant * 2^-24`).
        let lz = mant.leading_zeros() - 5;
        let norm_exp = (113 - lz) << 23;
        let norm_mant = (u32::from(mant) << (lz + 13)) & 0x007f_ffff;
        Ok(f32::from_bits(sign_bit | norm_exp | norm_mant))
    }
}

#[inline]
fn unpack_normal(chunk: &[u8]) -> [f32; 3] {
    [
        PACKED_NORMAL[usize::from(chunk[4])],
        PACKED_NORMAL[usize::from(chunk[5])],
        PACKED_NORMAL[usize::from(chunk[6])],
    ]
}

/// One LOD (C++ `readLod`).
fn read_lod(package: &Package, r: &mut Reader<'_>) -> Result<MeshLod, AssetError> {
    let flags = r.u32()?;
    r.u32()?;
    let stored = r.u32()?;
    r.u32()?;
    if flags & 1 == 0 && flags & 32 == 0 {
        r.skip(stored as usize)?;
    }

    let section_count = count(r, 41)?;
    let mut sections = Vec::with_capacity(section_count);
    for _ in 0..section_count {
        let material = r.i32()?;
        let material_path = if material != 0 {
            package.path_of(material)?
        } else {
            String::from("None")
        };
        let hdr = r.take(32)?;
        let enable_collision = u32::from_le_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) != 0;
        let first_index = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]);
        let face_count = u32::from_le_bytes([hdr[16], hdr[17], hdr[18], hdr[19]]);
        let min_vertex = u32::from_le_bytes([hdr[20], hdr[21], hdr[22], hdr[23]]);
        let max_vertex = u32::from_le_bytes([hdr[24], hdr[25], hdr[26], hdr[27]]);
        let skipped = count(r, 8)?;
        let skip_bytes = skipped.checked_mul(8).ok_or(AssetError::ArrayPastPayload)?;
        r.skip(skip_bytes)?;
        check(r.take(1)?[0] == 0, AssetError::Ps3Section)?;
        sections.push(MeshSection {
            material,
            material_path,
            enable_collision,
            first_index,
            face_count,
            min_vertex,
            max_vertex,
        });
    }

    let position_stride = r.u32()?;
    let vertex_count = r.u32()?;
    check(
        position_stride == 12 && vertex_count > 0,
        AssetError::PositionStream,
    )?;
    check(r.u32()? == 12, AssetError::PositionBulkStride)?;
    let vcount = vertex_count as usize;
    check(count(r, 12)? == vcount, AssetError::PositionCount)?;
    let pos_byte_len = vcount.checked_mul(12).ok_or(AssetError::ArrayPastPayload)?;
    let pos_bytes = r.take(pos_byte_len)?;
    let (pos_chunks, _) = pos_bytes.as_chunks::<12>();
    let mut vertices = Vec::with_capacity(vcount);
    for chunk in pos_chunks {
        let x = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let y = f32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        let z = f32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
        check(
            x.is_finite() && y.is_finite() && z.is_finite(),
            AssetError::NonFiniteCoordinate,
        )?;
        vertices.push(MeshVertex {
            position: [x, y, z],
            normal: [0.0; 3],
            uvs: Vec::new(),
            color: [0; 4],
            has_color: false,
        });
    }

    let uv_sets = r.u32()?;
    let uv_stride = r.u32()?;
    let uv_count = r.u32()?;
    let full_precision = r.u32()?;
    check(
        (1..=8).contains(&uv_sets)
            && full_precision <= 1
            && uv_count == vertex_count
            && u64::from(uv_stride)
                == 8 + u64::from(uv_sets) * if full_precision != 0 { 8 } else { 4 },
        AssetError::UvStream,
    )?;
    check(r.u32()? == uv_stride, AssetError::UvBulkStride)?;
    let uv_stride_usize = uv_stride as usize;
    check(count(r, uv_stride_usize)? == vcount, AssetError::UvBulkCount)?;
    let uv_sets_usize = uv_sets as usize;
    let uv_byte_len = vcount
        .checked_mul(uv_stride_usize)
        .ok_or(AssetError::ArrayPastPayload)?;
    let uv_bytes = r.take(uv_byte_len)?;
    if full_precision == 0 {
        if uv_sets_usize == 1 {
            let (uv_chunks, _) = uv_bytes.as_chunks::<12>();
            for (vertex, chunk) in vertices.iter_mut().zip(uv_chunks) {
                vertex.normal = unpack_normal(chunk);
                let u = half(u16::from_le_bytes([chunk[8], chunk[9]]))?;
                let v = half(u16::from_le_bytes([chunk[10], chunk[11]]))?;
                vertex.uvs = vec![[u, v]];
            }
        } else {
            for (vertex, chunk) in vertices.iter_mut().zip(uv_bytes.chunks_exact(uv_stride_usize)) {
                vertex.normal = unpack_normal(chunk);
                let mut uvs = Vec::with_capacity(uv_sets_usize);
                let (pairs, _) = chunk[8..].as_chunks::<4>();
                for p in pairs {
                    let u = half(u16::from_le_bytes([p[0], p[1]]))?;
                    let v = half(u16::from_le_bytes([p[2], p[3]]))?;
                    uvs.push([u, v]);
                }
                vertex.uvs = uvs;
            }
        }
    } else if uv_sets_usize == 1 {
        let (uv_chunks, _) = uv_bytes.as_chunks::<16>();
        for (vertex, chunk) in vertices.iter_mut().zip(uv_chunks) {
            vertex.normal = unpack_normal(chunk);
            let u = f32::from_le_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
            let v = f32::from_le_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
            check(u.is_finite() && v.is_finite(), AssetError::NonFiniteCoordinate)?;
            vertex.uvs = vec![[u, v]];
        }
    } else {
        for (vertex, chunk) in vertices.iter_mut().zip(uv_bytes.chunks_exact(uv_stride_usize)) {
            vertex.normal = unpack_normal(chunk);
            let mut uvs = Vec::with_capacity(uv_sets_usize);
            let (pairs, _) = chunk[8..].as_chunks::<8>();
            for p in pairs {
                let u = f32::from_le_bytes([p[0], p[1], p[2], p[3]]);
                let v = f32::from_le_bytes([p[4], p[5], p[6], p[7]]);
                check(u.is_finite() && v.is_finite(), AssetError::NonFiniteCoordinate)?;
                uvs.push([u, v]);
            }
            vertex.uvs = uvs;
        }
    }

    let color_stride = r.u32()?;
    let colors = r.u32()?;
    // A few cooked meshes store exactly twice as many colour entries as vertices, with a matching bulk count; only
    // the first vertex-count entries are read and the rest skipped (C++ note, DECISIONS 2026-10-21; which entries
    // the renderer binds is UNVERIFIED).
    check(
        colors == 0
            || (color_stride == 4
                && (colors == vertex_count
                    || vertex_count.checked_mul(2).is_some_and(|d| colors == d))
                && colors >= vertex_count),
        AssetError::ColorStream,
    )?;
    if colors != 0 {
        check(r.u32()? == color_stride, AssetError::ColorBulkStride)?;
        check(
            count(r, color_stride as usize)? == colors as usize,
            AssetError::ColorBulkCount,
        )?;
        let colors_byte_len = (colors as usize)
            .checked_mul(4)
            .ok_or(AssetError::ArrayPastPayload)?;
        let vcount_color_bytes = vcount.checked_mul(4).ok_or(AssetError::ArrayPastPayload)?;
        let color_bytes = r.take(colors_byte_len)?;
        let color_slice = color_bytes
            .get(..vcount_color_bytes)
            .ok_or(AssetError::ArrayPastPayload)?;
        let (color_chunks, _) = color_slice.as_chunks::<4>();
        for (vertex, &rgba) in vertices.iter_mut().zip(color_chunks) {
            vertex.color = rgba;
            vertex.has_color = true;
        }
    }

    check(r.u32()? == vertex_count, AssetError::LodVertexCount)?;
    let index_width = r.u32()?;
    check(index_width == 2 || index_width == 4, AssetError::IndexWidth)?;
    let index_count = count(r, index_width as usize)?;
    check(index_count % 3 == 0, AssetError::NonTriangle)?;
    let idx_byte_len = index_count
        .checked_mul(index_width as usize)
        .ok_or(AssetError::ArrayPastPayload)?;
    let idx_bytes = r.take(idx_byte_len)?;
    let mut indices = vec![0u32; index_count];
    if index_width == 2 {
        let (chunks, _) = idx_bytes.as_chunks::<2>();
        let mut max_idx = 0u32;
        for (dst, &b) in indices.iter_mut().zip(chunks) {
            let value = u32::from(u16::from_le_bytes(b));
            max_idx = max_idx.max(value);
            *dst = value;
        }
        if index_count > 0 {
            check(max_idx < vertex_count, AssetError::IndexRange)?;
        }
    } else {
        let (chunks, _) = idx_bytes.as_chunks::<4>();
        let mut max_idx = 0u32;
        for (dst, &b) in indices.iter_mut().zip(chunks) {
            let value = u32::from_le_bytes(b);
            max_idx = max_idx.max(value);
            *dst = value;
        }
        if index_count > 0 {
            check(max_idx < vertex_count, AssetError::IndexRange)?;
        }
    }

    let total = indices.len();
    for section in &sections {
        let first = section.first_index as usize;
        check(
            first <= total
                && section.face_count as usize <= (total - first) / 3
                && section.min_vertex <= section.max_vertex
                && section.max_vertex < vertex_count,
            AssetError::SectionRange,
        )?;
    }
    Ok(MeshLod {
        vertices,
        indices,
        sections,
        index_width,
        uv_set_count: uv_sets_usize,
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use ow_package::schema::SchemaTyper;
    use ow_package::testkit::{PackageBuilder, words};

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    /// `assets_test.py`'s `mesh()` (invented values): one LOD, one section over 3 vertices, half or full UVs, an
    /// optional colour stream, three 16-bit indices.
    pub(crate) fn mesh_payload(
        bad_index: bool,
        full: bool,
        colors: u32,
        bulk: Option<u32>,
    ) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let mut native = vec![0u8; 28 + 4 + 24];
        native.extend(words(&[6, 0, 8, 0, 18, 0, 0, 0, 1]));
        native.extend(words(&[0, 0, 0, 0, 1]));
        native.extend(words(&[0, 0, 0, 1, 0, 1, 0, 2, 0, 0]));
        native.push(0);
        native.extend(words(&[12, 3, 12, 3]));
        native.extend(f32s(&[0.0, 0.0, 0.0, 100.0, 0.0, 0.0, 0.0, 100.0, 0.0]));
        let stride = if full { 16 } else { 12 };
        native.extend(words(&[1, stride, 3, u32::from(full), stride, 3]));
        for (u, v) in [(0.0f32, 0.0f32), (1.0, 0.0), (0.0, 1.0)] {
            native.extend([255, 128, 128, 255, 128, 128, 255, 255]);
            if full {
                native.extend(f32s(&[u, v]));
            } else {
                // 0.0 and 1.0 as IEEE halves.
                for x in [u, v] {
                    native.extend(if x == 0.0 { [0u8, 0] } else { [0, 0x3c] });
                }
            }
        }
        if colors != 0 {
            native.extend(words(&[4, colors, 4, bulk.unwrap_or(colors)]));
            native.extend((0..4 * colors).map(|i| i as u8));
        } else {
            native.extend(words(&[0, 0]));
        }
        native.extend(words(&[3, 2, 3]));
        for i in [0u16, 1, if bad_index { 9 } else { 2 }] {
            native.extend(i.to_le_bytes());
        }
        let mut payload = words(&[0]);
        payload.extend(b.none());
        payload.extend(native);
        payload
    }

    pub(crate) fn mesh_package(class: &str, payload: Vec<u8>) -> Package {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let cls = b.add_import("Core", "Class", 0, class);
        b.add_export(cls, "Probe", payload);
        Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap()
    }

    fn read(package: &Package) -> Result<MeshAsset, AssetError> {
        read_mesh(package, 1, 4, &SchemaTyper::new_empty())
    }

    #[test]
    fn halves_are_exact() {
        assert_eq!(half(0x3c00), Ok(1.0));
        assert_eq!(half(0xc000), Ok(-2.0));
        assert_eq!(half(0x0001), Ok(5.960_464_5e-8));
        assert_eq!(half(0x7bff), Ok(65504.0));
        assert!(half(0x8000).unwrap().is_sign_negative());
        assert_eq!(half(0x7c00), Err(AssetError::NonFiniteHalf));
    }

    #[test]
    fn a_triangle_reads_in_both_uv_precisions() {
        for full in [false, true] {
            let mesh = read(&mesh_package(
                "StaticMesh",
                mesh_payload(false, full, 0, None),
            ))
            .unwrap();
            assert_eq!(
                (mesh.path.as_str(), mesh.lods.len(), mesh.body_setup),
                ("Probe", 1, 0)
            );
            let lod = &mesh.lods[0];
            assert_eq!(
                (lod.vertices.len(), lod.indices.as_slice(), lod.index_width),
                (3, &[0, 1, 2][..], 2)
            );
            assert_eq!(lod.vertices[1].position, [100.0, 0.0, 0.0]);
            assert_eq!(lod.vertices[1].uvs, vec![[1.0, 0.0]]);
            assert_eq!(lod.sections[0].material_path, "None");
            assert_eq!(lod.vertices[0].normal[1], 128.0 / 127.5 - 1.0);
        }
        assert!(
            read(&mesh_package(
                "WiringMesh",
                mesh_payload(false, false, 0, None)
            ))
            .is_ok()
        );
    }

    #[test]
    fn colour_streams_hold_one_or_two_entries_per_vertex() {
        for colors in [3, 6] {
            let mesh = read(&mesh_package(
                "StaticMesh",
                mesh_payload(false, false, colors, None),
            ))
            .unwrap();
            assert_eq!(mesh.lods[0].vertices[2].color, [8, 9, 10, 11]);
        }
        assert_eq!(
            read(&mesh_package(
                "StaticMesh",
                mesh_payload(false, false, 5, None)
            )),
            Err(AssetError::ColorStream)
        );
        assert_eq!(
            read(&mesh_package(
                "StaticMesh",
                mesh_payload(false, false, 6, Some(3))
            )),
            Err(AssetError::ColorBulkCount)
        );
    }

    #[test]
    fn corrupt_meshes_are_refused() {
        assert_eq!(
            read(&mesh_package(
                "StaticMesh",
                mesh_payload(true, false, 0, None)
            )),
            Err(AssetError::IndexRange)
        );
        assert_eq!(
            read(&mesh_package(
                "Texture2D",
                mesh_payload(false, false, 0, None)
            )),
            Err(AssetError::NotStaticMesh)
        );
        let full = mesh_payload(false, false, 0, None);
        for end in (0..full.len()).step_by(7) {
            assert!(
                read(&mesh_package("StaticMesh", full[..end].to_vec())).is_err(),
                "{end}"
            );
        }
    }

    #[test]
    fn reads_section_enable_collision_word() {
        // Default test payload encodes word 0 after `material` as 0 -> `enable_collision == false`.
        let non_colliding = read(&mesh_package(
            "StaticMesh",
            mesh_payload(false, false, 0, None),
        ))
        .unwrap();
        assert!(!non_colliding.lods[0].sections[0].enable_collision);

        // Flip section word 0 (`EnableCollision`) to 1 in the synthetic payload -> `enable_collision == true`.
        let mut raw = mesh_payload(false, false, 0, None);
        // Header: 4B prefix + 8B None + 56B native + 9*4B header words + 5*4B LOD header + 4B material = 128B.
        let enable_col_offset = 4 + 8 + (28 + 4 + 24) + 9 * 4 + 5 * 4 + 4;
        raw[enable_col_offset..enable_col_offset + 4].copy_from_slice(&1u32.to_le_bytes());
        let colliding = read(&mesh_package("StaticMesh", raw)).unwrap();
        assert!(colliding.lods[0].sections[0].enable_collision);
    }

    #[test]
    fn half_and_packed_normal_tables_are_exhaustively_bit_exact() {
        fn reference_half(value: u16) -> Result<f32, AssetError> {
            let exponent = i32::from((value >> 10) & 31);
            let mantissa = f32::from(value & 1023);
            check(exponent != 31, AssetError::NonFiniteHalf)?;
            let sign = if value & 32768 != 0 { -1.0f32 } else { 1.0 };
            let pow2 = |e: i32| f32::from_bits(((e + 127) as u32) << 23);
            let magnitude = if exponent != 0 {
                (1024.0 + mantissa) * pow2(exponent - 25)
            } else {
                mantissa * pow2(-24)
            };
            Ok(sign * magnitude)
        }

        for raw in 0..=u16::MAX {
            match (half(raw), reference_half(raw)) {
                (Ok(got), Ok(want)) => assert_eq!(
                    got.to_bits(),
                    want.to_bits(),
                    "half(0x{raw:04x}) bit mismatch: got {got:?}, want {want:?}"
                ),
                (Err(e1), Err(e2)) => assert_eq!(e1, e2, "half(0x{raw:04x}) error mismatch"),
                (got, want) => panic!("half(0x{raw:04x}) mismatch: got {got:?}, want {want:?}"),
            }
        }

        for b in 0..=u8::MAX {
            let want = f32::from(b) / 127.5 - 1.0;
            assert_eq!(
                PACKED_NORMAL[usize::from(b)].to_bits(),
                want.to_bits(),
                "PACKED_NORMAL[{b}] bit mismatch"
            );
        }
    }

    fn custom_mesh_payload(
        uv_sets: u32,
        full_uv: bool,
        index_width: u32,
        colors: u32,
        index_override: Option<u32>,
        bad_pos_nan: bool,
        bad_uv_nonfinite: bool,
    ) -> Vec<u8> {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let mut native = vec![0u8; 28 + 4 + 24];
        // Two empty bulk arrays, u32(18), SourceLod=0, skipped=0, u32(0), lod_count=1.
        native.extend(words(&[6, 0, 8, 0, 18, 0, 0, 0, 1]));
        // LOD header (flags=0, 0, stored=0, 0) + 2 sections over 6 indices (2 triangles).
        native.extend(words(&[0, 0, 0, 0, 2]));
        // Section 0: material=0, enable_collision=1, skip(8), first=0, faces=1, min=0, max=2, pad=0, skipped=0, ps3=0
        native.extend(words(&[0, 1, 0, 0, 0, 1, 0, 2, 0, 0]));
        native.push(0);
        // Section 1: material=0, enable_collision=0, skip(8), first=3, faces=1, min=1, max=3, pad=0, skipped=0, ps3=0
        native.extend(words(&[0, 0, 0, 0, 3, 1, 1, 3, 0, 0]));
        native.push(0);

        let vcount = 4u32;
        native.extend(words(&[12, vcount, 12, vcount]));
        let pos0_x = if bad_pos_nan { f32::NAN } else { -12.5 };
        native.extend(f32s(&[
            pos0_x, 0.0, 1.0,
            10.0, 20.0, 30.0,
            -5.0, 15.0, 25.0,
            40.0, -50.0, 60.0,
        ]));

        let uv_stride = 8 + uv_sets * if full_uv { 8 } else { 4 };
        native.extend(words(&[
            uv_sets,
            uv_stride,
            vcount,
            u32::from(full_uv),
            uv_stride,
            vcount,
        ]));
        for vi in 0..vcount {
            let n0 = (vi * 50) as u8;
            let n1 = (vi * 30 + 64) as u8;
            let n2 = (255 - vi * 40) as u8;
            native.extend([10, 20, 30, 255, n0, n1, n2, 255]);
            for set in 0..uv_sets {
                if full_uv {
                    let u = if bad_uv_nonfinite && vi == 2 && set == uv_sets - 1 {
                        f32::INFINITY
                    } else {
                        (vi as f32) * 0.25 + (set as f32)
                    };
                    let v = (vi as f32) * -0.5 - (set as f32);
                    native.extend(f32s(&[u, v]));
                } else {
                    let u_half: u16 = if bad_uv_nonfinite && vi == 2 && set == uv_sets - 1 {
                        0x7c00
                    } else {
                        0x3c00 + ((vi + set) as u16) * 0x0100
                    };
                    let v_half: u16 = 0xbc00 + ((vi * 2 + set) as u16) * 0x0080;
                    native.extend(u_half.to_le_bytes());
                    native.extend(v_half.to_le_bytes());
                }
            }
        }

        if colors != 0 {
            native.extend(words(&[4, colors, 4, colors]));
            native.extend((0..4 * colors).map(|i| (i.wrapping_mul(7) & 0xff) as u8));
        } else {
            native.extend(words(&[0, 0]));
        }

        native.extend(words(&[vcount, index_width, 6]));
        let idxs = [0u32, 1, 2, 1, 2, index_override.unwrap_or(3)];
        if index_width == 2 {
            for i in idxs {
                native.extend((i as u16).to_le_bytes());
            }
        } else {
            for i in idxs {
                native.extend(i.to_le_bytes());
            }
        }

        let mut payload = words(&[0]);
        payload.extend(b.none());
        payload.extend(native);
        payload
    }

    #[test]
    fn multi_uv_32bit_indices_and_multi_section_meshes_parse_bit_exact() {
        for full_uv in [false, true] {
            for uv_sets in [1u32, 3u32] {
                for index_width in [2u32, 4u32] {
                    let payload =
                        custom_mesh_payload(uv_sets, full_uv, index_width, 8, None, false, false);
                    let mesh = read(&mesh_package("StaticMesh", payload)).unwrap();
                    let lod = &mesh.lods[0];
                    assert_eq!(lod.vertices.len(), 4);
                    assert_eq!(lod.uv_set_count, uv_sets as usize);
                    assert_eq!(lod.index_width, index_width);
                    assert_eq!(lod.indices, vec![0, 1, 2, 1, 2, 3]);
                    assert_eq!(lod.sections.len(), 2);
                    assert!(lod.sections[0].enable_collision);
                    assert!(!lod.sections[1].enable_collision);
                    assert_eq!(lod.sections[1].first_index, 3);
                    assert_eq!(lod.vertices[0].position, [-12.5, 0.0, 1.0]);
                    assert_eq!(lod.vertices[3].position, [40.0, -50.0, 60.0]);
                    assert!(lod.vertices.iter().all(|v| v.has_color));
                    assert_eq!(lod.vertices[0].color, [0, 7, 14, 21]);
                    assert_eq!(lod.vertices[3].color, [84, 91, 98, 105]);
                    for (vi, v) in lod.vertices.iter().enumerate() {
                        assert_eq!(v.uvs.len(), uv_sets as usize);
                        let n0 = (vi * 50) as u8;
                        let n1 = (vi * 30 + 64) as u8;
                        let n2 = (255 - vi * 40) as u8;
                        assert_eq!(
                            v.normal,
                            [
                                f32::from(n0) / 127.5 - 1.0,
                                f32::from(n1) / 127.5 - 1.0,
                                f32::from(n2) / 127.5 - 1.0,
                            ]
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn nonfinite_streams_32bit_oob_and_every_byte_truncation_are_refused() {
        // Non-finite position float.
        assert_eq!(
            read(&mesh_package(
                "StaticMesh",
                custom_mesh_payload(1, false, 2, 0, None, true, false)
            )),
            Err(AssetError::NonFiniteCoordinate)
        );
        // Non-finite half UV in both single-UV and multi-UV paths.
        for uv_sets in [1u32, 3u32] {
            assert_eq!(
                read(&mesh_package(
                    "StaticMesh",
                    custom_mesh_payload(uv_sets, false, 2, 0, None, false, true)
                )),
                Err(AssetError::NonFiniteHalf)
            );
            assert_eq!(
                read(&mesh_package(
                    "StaticMesh",
                    custom_mesh_payload(uv_sets, true, 4, 0, None, false, true)
                )),
                Err(AssetError::NonFiniteCoordinate)
            );
        }
        // Out-of-range index in both 16-bit and 32-bit index buffers.
        for index_width in [2u32, 4u32] {
            assert_eq!(
                read(&mesh_package(
                    "StaticMesh",
                    custom_mesh_payload(2, false, index_width, 0, Some(4), false, false)
                )),
                Err(AssetError::IndexRange)
            );
        }
        // Exhaustive byte-by-byte truncation check.
        let full = custom_mesh_payload(2, false, 4, 4, None, false, false);
        for end in 0..full.len() {
            assert!(
                read(&mesh_package("StaticMesh", full[..end].to_vec())).is_err(),
                "truncated mesh at byte {end} unexpectedly succeeded"
            );
        }
    }
}
