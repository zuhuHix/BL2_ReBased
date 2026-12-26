//! Owner: lane G1-NATIVE-SKELMESH-GESTALT (Track G Wave 1). Native UE3 832/46
//! `GestaltSkeletalMeshDefinition` decoder and 3D Gestalt weapon mesh assembler.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Direct Rust port of the project's observed Gestalt
//! fragment-filtering and socket-mapping rules (`tools/filter_gestalt_gltf.py`,
//! `tools/gestalt_sockets.py`, `docs/verification/WEAPON_VISUALS.md` section 17, and
//! `docs/verification/NATIVE_GESTALT_DATA_LAYER.md`).
//!
//! **Status (AGENTS.md rule 7):** Every decoded/fitted Gestalt assembly rule here — `GestaltInfos[0].Parts`
//! index-buffer slicing, vertex compaction, material section grouping, `GestaltSocketMappings` remapping,
//! and `GestaltPartBounds` unioning — is **UNVERIFIED** in the running game.

use std::collections::BTreeMap;
use std::fmt;

use ow_core::num::sqrt_f64;
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayTyper, PropEntry, PropError, PropValue};

use crate::skeletal::{SkeletalMesh, SkinSection, SkinVertex};
use crate::skeletal_lods::{
    LodCountError, NativeSkeletalMesh, SKELETAL_MESH_PROPERTY_OFFSET, SkeletalSocket,
    lod0_to_skeletal_mesh_with_offset,
};
use crate::texture::{AssetError, class_name};

/// Standard UE3 property stream byte offset for `GestaltSkeletalMeshDefinition` exports.
pub const GESTALT_DEF_PROPERTY_OFFSET: usize = SKELETAL_MESH_PROPERTY_OFFSET;

/// Why decoding or assembling a Gestalt weapon mesh failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum GestaltMeshError {
    Asset(AssetError),
    SkeletalMesh(LodCountError),
    /// The export is not a `GestaltSkeletalMeshDefinition`.
    NotGestaltDefinition(String),
    /// `GestaltSkeletalMesh` is absent or null (`0`) on the definition export.
    MissingSkeletalMesh,
    /// `GestaltSkeletalMesh` is an import (`< 0`) pointing to another package; decode that package
    /// separately with `lod0_to_skeletal_mesh` and call [`filter_gestalt_mesh`].
    ExternalSkeletalMesh {
        reference: i32,
        path: String,
    },
    /// `GestaltInfos` is absent, empty, or did not decode.
    MissingGestaltInfos,
    /// A required or typed property on the Gestalt definition had an unexpected shape.
    MalformedProperty {
        property: &'static str,
        reason: &'static str,
    },
    /// An integer field (`MaterialIndex`, `FirstIndex`, `NumPrimitives`) was negative.
    NegativeField {
        property: &'static str,
        field: &'static str,
        value: i32,
    },
    /// Caller requested zero fragment names.
    EmptyFragmentList,
    /// None of the requested fragment names matched any row in `GestaltInfos[0].Parts`.
    NoMatchingFragments {
        missing: Vec<String>,
    },
    /// `base.normals.len()` did not equal `base.mesh.vertices.len()`.
    NormalCountMismatch {
        vertices: usize,
        normals: usize,
    },
    /// A fragment's `MaterialIndex` exceeded the base mesh's resolved material table.
    MaterialIndexOutOfBounds {
        fragment: String,
        material_index: usize,
        material_count: usize,
    },
    /// `FirstIndex + 3 * NumPrimitives` overflowed `usize`.
    IndexRangeOverflow {
        fragment: String,
        first_index: usize,
        num_primitives: usize,
    },
    /// `FirstIndex + 3 * NumPrimitives` exceeded the LOD 0 index buffer length.
    IndexRangeOutOfBounds {
        fragment: String,
        first_index: usize,
        num_primitives: usize,
        index_buffer_len: usize,
    },
    /// An index inside a selected fragment pointed past the base mesh's vertex buffer.
    VertexIndexOutOfBounds {
        fragment: String,
        vertex_index: u32,
        vertex_count: usize,
    },
    /// Compacted vertex count exceeded `u32::MAX`.
    VertexIndexOverflow,
}

impl fmt::Display for GestaltMeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GestaltMeshError::Asset(e) => write!(f, "{e}"),
            GestaltMeshError::SkeletalMesh(e) => write!(f, "{e}"),
            GestaltMeshError::NotGestaltDefinition(cls) => {
                write!(f, "export is a {cls}, not a GestaltSkeletalMeshDefinition")
            }
            GestaltMeshError::MissingSkeletalMesh => {
                write!(f, "GestaltSkeletalMeshDefinition has no GestaltSkeletalMesh reference")
            }
            GestaltMeshError::ExternalSkeletalMesh { reference, path } => write!(
                f,
                "GestaltSkeletalMesh ({reference}, {path}) is an import outside this package; load it and call filter_gestalt_mesh"
            ),
            GestaltMeshError::MissingGestaltInfos => {
                write!(f, "GestaltSkeletalMeshDefinition has no decoded GestaltInfos[0]")
            }
            GestaltMeshError::MalformedProperty { property, reason } => {
                write!(f, "GestaltSkeletalMeshDefinition.{property}: {reason}")
            }
            GestaltMeshError::NegativeField { property, field, value } => {
                write!(f, "GestaltSkeletalMeshDefinition.{property}.{field} is negative ({value})")
            }
            GestaltMeshError::EmptyFragmentList => {
                write!(f, "cannot assemble Gestalt weapon from an empty fragment list")
            }
            GestaltMeshError::NoMatchingFragments { missing } => {
                write!(f, "none of the requested Gestalt fragments matched ({} missing)", missing.len())
            }
            GestaltMeshError::NormalCountMismatch { vertices, normals } => {
                write!(f, "base mesh vertex count ({vertices}) differs from normal count ({normals})")
            }
            GestaltMeshError::MaterialIndexOutOfBounds {
                fragment,
                material_index,
                material_count,
            } => write!(
                f,
                "fragment {fragment} names material index {material_index}, outside {material_count} materials"
            ),
            GestaltMeshError::IndexRangeOverflow {
                fragment,
                first_index,
                num_primitives,
            } => write!(
                f,
                "fragment {fragment} index span overflow (first_index={first_index}, num_primitives={num_primitives})"
            ),
            GestaltMeshError::IndexRangeOutOfBounds {
                fragment,
                first_index,
                num_primitives,
                index_buffer_len,
            } => write!(
                f,
                "fragment {fragment} index span [{first_index}..+{num_primitives}*3] exceeds LOD 0 index buffer ({index_buffer_len})"
            ),
            GestaltMeshError::VertexIndexOutOfBounds {
                fragment,
                vertex_index,
                vertex_count,
            } => write!(
                f,
                "fragment {fragment} references vertex {vertex_index} outside base mesh ({vertex_count} vertices)"
            ),
            GestaltMeshError::VertexIndexOverflow => {
                write!(f, "compacted vertex count exceeds u32::MAX")
            }
        }
    }
}

impl std::error::Error for GestaltMeshError {}

impl From<AssetError> for GestaltMeshError {
    fn from(e: AssetError) -> Self {
        GestaltMeshError::Asset(e)
    }
}

impl From<LodCountError> for GestaltMeshError {
    fn from(e: LodCountError) -> Self {
        GestaltMeshError::SkeletalMesh(e)
    }
}

impl From<PackageError> for GestaltMeshError {
    fn from(e: PackageError) -> Self {
        GestaltMeshError::Asset(AssetError::Package(e))
    }
}

impl From<PropError> for GestaltMeshError {
    fn from(e: PropError) -> Self {
        GestaltMeshError::Asset(AssetError::Props(e))
    }
}

/// One LOD 0 fragment row from `GestaltInfos[0].Parts` (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestaltPartInfo {
    pub fragment_name: String,
    pub material_index: usize,
    pub first_index: usize,
    pub num_primitives: usize,
}

impl GestaltPartInfo {
    pub fn new(
        fragment_name: impl Into<String>,
        material_index: usize,
        first_index: usize,
        num_primitives: usize,
    ) -> Self {
        GestaltPartInfo {
            fragment_name: fragment_name.into(),
            material_index,
            first_index,
            num_primitives,
        }
    }
}

/// A UE3 `BoxSphereBounds` in game uu (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GestaltBounds {
    pub origin: [f32; 3],
    pub box_extent: [f32; 3],
    pub sphere_radius: f32,
}

impl GestaltBounds {
    pub fn new(origin: [f32; 3], box_extent: [f32; 3], sphere_radius: f32) -> Self {
        GestaltBounds {
            origin,
            box_extent,
            sphere_radius,
        }
    }
}

/// One fragment's reference-pose bounds row from `GestaltPartBounds` (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct GestaltPartBounds {
    pub fragment_name: String,
    pub bounds: GestaltBounds,
}

impl GestaltPartBounds {
    pub fn new(fragment_name: impl Into<String>, bounds: GestaltBounds) -> Self {
        GestaltPartBounds {
            fragment_name: fragment_name.into(),
            bounds,
        }
    }
}

/// One socket remap row from `GestaltSocketMappings` (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GestaltSocketMapping {
    pub fragment_name: String,
    pub original_socket_name: String,
    pub mangled_socket_name: String,
}

impl GestaltSocketMapping {
    pub fn new(
        fragment_name: impl Into<String>,
        original_socket_name: impl Into<String>,
        mangled_socket_name: impl Into<String>,
    ) -> Self {
        GestaltSocketMapping {
            fragment_name: fragment_name.into(),
            original_socket_name: original_socket_name.into(),
            mangled_socket_name: mangled_socket_name.into(),
        }
    }
}

/// Decoded metadata of a `GestaltSkeletalMeshDefinition` export (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedGestaltDef {
    /// Package-relative object reference of `GestaltSkeletalMesh` (`0` if omitted/null).
    pub skeletal_mesh_ref: i32,
    /// Resolved `Package.Group.Object` path of `GestaltSkeletalMesh` when non-zero.
    pub skeletal_mesh_path: Option<String>,
    /// LOD 0 fragment rows from `GestaltInfos[0].Parts`, in package order.
    pub parts: Vec<GestaltPartInfo>,
    /// Per-fragment reference-pose bounds from `GestaltPartBounds`, in package order.
    pub part_bounds: Vec<GestaltPartBounds>,
    /// Per-fragment socket remap entries from `GestaltSocketMappings`, in package order.
    pub socket_mappings: Vec<GestaltSocketMapping>,
}

impl DecodedGestaltDef {
    pub fn new(
        skeletal_mesh_ref: i32,
        skeletal_mesh_path: Option<String>,
        parts: Vec<GestaltPartInfo>,
        part_bounds: Vec<GestaltPartBounds>,
        socket_mappings: Vec<GestaltSocketMapping>,
    ) -> Self {
        DecodedGestaltDef {
            skeletal_mesh_ref,
            skeletal_mesh_path,
            parts,
            part_bounds,
            socket_mappings,
        }
    }
}

/// One resolved weapon socket mapped through `GestaltSocketMappings` (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedGestaltSocket {
    /// Fragment name that contributed this socket (e.g. barrel fragment for `Muzzle`).
    pub fragment_name: String,
    /// Logical weapon socket name (`Muzzle`, `EjectPort`, `FrontSight`, ...).
    pub original_name: String,
    /// Mangled socket name stored inside the shared `GestaltSkeletalMesh`.
    pub mangled_name: String,
    /// Resolved socket transform from the shared mesh (with `socket_name` set to `original_name`).
    pub socket: SkeletalSocket,
}

/// A filtered, vertex-compacted 3D Gestalt weapon mesh ready for GPU skinning and drawing.
///
/// Every filtering, compaction, socket-mapping, and bounds-union rule is **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct AssembledGestaltMesh {
    /// Compacted bind-pose skeletal mesh: only vertices referenced by the selected fragments,
    /// remapped indices grouped by `material_index`, full reference skeleton, and resolved material paths.
    pub mesh: SkeletalMesh,
    /// Compacted per-vertex unit normals (1:1 with `mesh.vertices`).
    pub normals: Vec<[f32; 3]>,
    /// Preserved material paths from the base mesh (`section.material` indexes directly into this table).
    pub material_paths: Vec<String>,
    /// Resolved sockets for the selected fragments, keyed by `OriginalSocketName` (first-seen wins when
    /// multiple fragments define the same logical socket name).
    pub sockets: BTreeMap<String, ResolvedGestaltSocket>,
    /// Socket mappings on selected fragments whose `MangledSocketName` did not exist on the base mesh.
    pub missing_sockets: Vec<GestaltSocketMapping>,
    /// Unique fragment names kept (in `GestaltInfos[0].Parts` order).
    pub kept_fragments: Vec<String>,
    /// Requested fragment names that were absent from `GestaltInfos[0].Parts` (in caller order, deduplicated).
    pub missing_fragments: Vec<String>,
    /// Number of triangles in the assembled weapon mesh (`mesh.triangle_count()`).
    pub triangle_count: usize,
    /// Number of compacted vertices in the assembled weapon mesh (`mesh.vertices.len()`).
    pub vertex_count: usize,
    /// Union of `GestaltPartBounds` across the selected fragments, when bounds entries are present.
    pub reference_pose_bounds: Option<GestaltBounds>,
}

impl AssembledGestaltMesh {
    /// Finds a mapped weapon socket by logical `OriginalSocketName` (ASCII case-insensitive),
    /// e.g. `"Muzzle"`, `"EjectPort"`, or `"FrontSight"`.
    pub fn socket(&self, original_name: &str) -> Option<&ResolvedGestaltSocket> {
        self.sockets
            .get(original_name)
            .or_else(|| {
                self.sockets
                    .values()
                    .find(|s| s.original_name.eq_ignore_ascii_case(original_name))
            })
    }
}

/// Scoped `ArrayTyper` implementing `tools/gestalt-arrays.schema` for a `GestaltSkeletalMeshDefinition` export.
struct GestaltDefTyper<'a>(&'a dyn ArrayTyper);

impl ArrayTyper for GestaltDefTyper<'_> {
    fn element(&self, scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if scope.path.is_empty() {
            if property.eq_ignore_ascii_case("GestaltInfos") {
                return Some(props::ElementType::Struct("GestaltInfo".into()));
            }
            if property.eq_ignore_ascii_case("GestaltSocketMappings") {
                return Some(props::ElementType::Struct("GestaltSocketMapping".into()));
            }
            if property.eq_ignore_ascii_case("GestaltPartBounds") {
                return Some(props::ElementType::Struct("GestaltPartBounds".into()));
            }
        } else if scope.path.len() == 1
            && scope.path[0].eq_ignore_ascii_case("GestaltInfos")
            && property.eq_ignore_ascii_case("Parts")
        {
            return Some(props::ElementType::Struct("GestaltPartInfo".into()));
        }
        self.0.element(scope, property)
    }
}

/// Decodes a `GestaltSkeletalMeshDefinition` export using [`GESTALT_DEF_PROPERTY_OFFSET`] (= 4).
/// **UNVERIFIED** in the running game.
pub fn decode_gestalt_def(
    package: &Package,
    gestalt_def_export: i32,
) -> Result<DecodedGestaltDef, GestaltMeshError> {
    decode_gestalt_def_with_offset(
        package,
        gestalt_def_export,
        GESTALT_DEF_PROPERTY_OFFSET,
        &props::NoArrayTypes,
    )
}

/// Decodes a `GestaltSkeletalMeshDefinition` export with a custom property offset and array typer.
/// **UNVERIFIED** in the running game.
pub fn decode_gestalt_def_with_offset(
    package: &Package,
    gestalt_def_export: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<DecodedGestaltDef, GestaltMeshError> {
    let cls = class_name(package, gestalt_def_export)?;
    if cls != "GestaltSkeletalMeshDefinition" {
        return Err(GestaltMeshError::NotGestaltDefinition(cls));
    }
    let scoped = GestaltDefTyper(typer);
    let walked = props::read_tagged(package, gestalt_def_export, property_offset, &scoped)?;
    let find = |name: &str| {
        walked
            .entries
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name) && e.index == 0)
    };

    // GestaltSkeletalMesh (ObjectProperty)
    let (skeletal_mesh_ref, skeletal_mesh_path) = match find("GestaltSkeletalMesh") {
        None => (0, None),
        Some(PropEntry { value: PropValue::Object(r), .. }) => {
            let path = if *r != 0 { Some(package.path_of(*r)?) } else { None };
            (*r, path)
        }
        Some(_) => {
            return Err(GestaltMeshError::MalformedProperty {
                property: "GestaltSkeletalMesh",
                reason: "expected an ObjectProperty reference",
            });
        }
    };

    // GestaltInfos[0].Parts
    let parts = match find("GestaltInfos") {
        Some(PropEntry { value: PropValue::Array(infos), .. }) => {
            let Some(first_info) = infos.first() else {
                return Err(GestaltMeshError::MissingGestaltInfos);
            };
            parse_gestalt_info_parts(first_info)?
        }
        _ => return Err(GestaltMeshError::MissingGestaltInfos),
    };

    // GestaltPartBounds (optional)
    let part_bounds = match find("GestaltPartBounds") {
        None => Vec::new(),
        Some(PropEntry { value: PropValue::Array(items), .. }) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(parse_part_bounds(item)?);
            }
            out
        }
        Some(_) => {
            return Err(GestaltMeshError::MalformedProperty {
                property: "GestaltPartBounds",
                reason: "did not decode as an array of structs",
            });
        }
    };

    // GestaltSocketMappings (optional)
    let socket_mappings = match find("GestaltSocketMappings") {
        None => Vec::new(),
        Some(PropEntry { value: PropValue::Array(items), .. }) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(parse_socket_mapping(item)?);
            }
            out
        }
        Some(_) => {
            return Err(GestaltMeshError::MalformedProperty {
                property: "GestaltSocketMappings",
                reason: "did not decode as an array of structs",
            });
        }
    };

    Ok(DecodedGestaltDef {
        skeletal_mesh_ref,
        skeletal_mesh_path,
        parts,
        part_bounds,
        socket_mappings,
    })
}

/// Assembles a Gestalt weapon directly from a single `Package` containing both the
/// `GestaltSkeletalMeshDefinition` export and its shared `GestaltSkeletalMesh` export.
///
/// If `GestaltSkeletalMesh` is an import (`< 0`) pointing to another package, returns
/// [`GestaltMeshError::ExternalSkeletalMesh`] so the caller can load that package and call
/// [`filter_gestalt_mesh`]. **UNVERIFIED** in the running game.
pub fn assemble_gestalt_weapon(
    package: &Package,
    gestalt_def_export: i32,
    fragment_names: &[&str],
) -> Result<AssembledGestaltMesh, GestaltMeshError> {
    assemble_gestalt_weapon_with_offset(
        package,
        gestalt_def_export,
        fragment_names,
        GESTALT_DEF_PROPERTY_OFFSET,
        &props::NoArrayTypes,
    )
}

/// [`assemble_gestalt_weapon`] with a custom property offset and array typer.
/// **UNVERIFIED** in the running game.
pub fn assemble_gestalt_weapon_with_offset(
    package: &Package,
    gestalt_def_export: i32,
    fragment_names: &[&str],
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<AssembledGestaltMesh, GestaltMeshError> {
    if fragment_names.is_empty() {
        return Err(GestaltMeshError::EmptyFragmentList);
    }
    let def = decode_gestalt_def_with_offset(package, gestalt_def_export, property_offset, typer)?;
    if def.skeletal_mesh_ref == 0 {
        return Err(GestaltMeshError::MissingSkeletalMesh);
    }
    if def.skeletal_mesh_ref < 0 {
        return Err(GestaltMeshError::ExternalSkeletalMesh {
            reference: def.skeletal_mesh_ref,
            path: def.skeletal_mesh_path.unwrap_or_default(),
        });
    }
    let base = lod0_to_skeletal_mesh_with_offset(package, def.skeletal_mesh_ref, property_offset, typer)?;
    filter_gestalt_mesh(&base, &def, fragment_names)
}

/// Pure data assembler: filters `base` (LOD 0 shared Gestalt `SkeletalMesh`) down to only the triangles
/// belonging to `fragment_names` according to `def`, compacts vertices and remaps indices, preserves
/// per-section `material_index` and `material_paths`, maps selected fragment sockets through
/// `GestaltSocketMappings`, and unions `GestaltPartBounds`.
///
/// Works identically for same-package and cross-package Gestalt definitions. **UNVERIFIED** in the running game.
pub fn filter_gestalt_mesh(
    base: &NativeSkeletalMesh,
    def: &DecodedGestaltDef,
    fragment_names: &[&str],
) -> Result<AssembledGestaltMesh, GestaltMeshError> {
    if fragment_names.is_empty() {
        return Err(GestaltMeshError::EmptyFragmentList);
    }
    let base_vertex_count = base.mesh.vertices.len();
    if base.normals.len() != base_vertex_count {
        return Err(GestaltMeshError::NormalCountMismatch {
            vertices: base_vertex_count,
            normals: base.normals.len(),
        });
    }
    let base_index_count = base.mesh.indices.len();

    // Collect selected parts in package `def.parts` order (one copy per matching part row, even if a
    // fragment name is repeated in `fragment_names`: NATIVE_GESTALT_DATA_LAYER.md section 2 step 8).
    let mut parts_by_material: BTreeMap<usize, Vec<&GestaltPartInfo>> = BTreeMap::new();
    let mut kept_fragments: Vec<String> = Vec::new();
    for part in &def.parts {
        if !fragment_names
            .iter()
            .any(|req| req.eq_ignore_ascii_case(&part.fragment_name))
        {
            continue;
        }
        if !base.material_paths.is_empty() && part.material_index >= base.material_paths.len() {
            return Err(GestaltMeshError::MaterialIndexOutOfBounds {
                fragment: part.fragment_name.clone(),
                material_index: part.material_index,
                material_count: base.material_paths.len(),
            });
        }
        let span_indices = part.num_primitives.checked_mul(3).ok_or_else(|| {
            GestaltMeshError::IndexRangeOverflow {
                fragment: part.fragment_name.clone(),
                first_index: part.first_index,
                num_primitives: part.num_primitives,
            }
        })?;
        let end_index = part.first_index.checked_add(span_indices).ok_or_else(|| {
            GestaltMeshError::IndexRangeOverflow {
                fragment: part.fragment_name.clone(),
                first_index: part.first_index,
                num_primitives: part.num_primitives,
            }
        })?;
        if end_index > base_index_count {
            return Err(GestaltMeshError::IndexRangeOutOfBounds {
                fragment: part.fragment_name.clone(),
                first_index: part.first_index,
                num_primitives: part.num_primitives,
                index_buffer_len: base_index_count,
            });
        }
        let Some(span) = base.mesh.indices.get(part.first_index..end_index) else {
            return Err(GestaltMeshError::IndexRangeOutOfBounds {
                fragment: part.fragment_name.clone(),
                first_index: part.first_index,
                num_primitives: part.num_primitives,
                index_buffer_len: base_index_count,
            });
        };
        for &vi in span {
            let vi_usize = usize::try_from(vi).map_err(|_| GestaltMeshError::VertexIndexOutOfBounds {
                fragment: part.fragment_name.clone(),
                vertex_index: vi,
                vertex_count: base_vertex_count,
            })?;
            if vi_usize >= base_vertex_count {
                return Err(GestaltMeshError::VertexIndexOutOfBounds {
                    fragment: part.fragment_name.clone(),
                    vertex_index: vi,
                    vertex_count: base_vertex_count,
                });
            }
        }
        if !kept_fragments
            .iter()
            .any(|k| k.eq_ignore_ascii_case(&part.fragment_name))
        {
            kept_fragments.push(part.fragment_name.clone());
        }
        parts_by_material
            .entry(part.material_index)
            .or_default()
            .push(part);
    }

    // Report requested fragments absent from `def.parts` in caller order (deduplicated).
    let mut missing_fragments: Vec<String> = Vec::new();
    for &req in fragment_names {
        let found = kept_fragments.iter().any(|k| k.eq_ignore_ascii_case(req));
        if !found && !missing_fragments.iter().any(|m| m.eq_ignore_ascii_case(req)) {
            missing_fragments.push(req.to_string());
        }
    }

    if kept_fragments.is_empty() {
        return Err(GestaltMeshError::NoMatchingFragments {
            missing: missing_fragments,
        });
    }

    // Compact vertices and remap triangle indices per material section.
    let mut old_to_new: Vec<u32> = Vec::new();
    old_to_new
        .try_reserve_exact(base_vertex_count)
        .map_err(|_| GestaltMeshError::VertexIndexOverflow)?;
    old_to_new.resize(base_vertex_count, u32::MAX);
    let mut vertices: Vec<SkinVertex> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut sections: Vec<SkinSection> = Vec::new();

    for (material_index, parts) in parts_by_material {
        let section_first_index = indices.len();
        let mut section_tris = 0usize;
        for part in parts {
            if part.num_primitives == 0 {
                continue;
            }
            let span_indices = part.num_primitives.checked_mul(3).ok_or_else(|| {
                GestaltMeshError::IndexRangeOverflow {
                    fragment: part.fragment_name.clone(),
                    first_index: part.first_index,
                    num_primitives: part.num_primitives,
                }
            })?;
            let end_index = part.first_index.checked_add(span_indices).ok_or_else(|| {
                GestaltMeshError::IndexRangeOverflow {
                    fragment: part.fragment_name.clone(),
                    first_index: part.first_index,
                    num_primitives: part.num_primitives,
                }
            })?;
            let Some(span) = base.mesh.indices.get(part.first_index..end_index) else {
                return Err(GestaltMeshError::IndexRangeOutOfBounds {
                    fragment: part.fragment_name.clone(),
                    first_index: part.first_index,
                    num_primitives: part.num_primitives,
                    index_buffer_len: base_index_count,
                });
            };
            for &old_vi in span {
                let old_idx =
                    usize::try_from(old_vi).map_err(|_| GestaltMeshError::VertexIndexOutOfBounds {
                        fragment: part.fragment_name.clone(),
                        vertex_index: old_vi,
                        vertex_count: base_vertex_count,
                    })?;
                let slot = old_to_new
                    .get_mut(old_idx)
                    .ok_or_else(|| GestaltMeshError::VertexIndexOutOfBounds {
                        fragment: part.fragment_name.clone(),
                        vertex_index: old_vi,
                        vertex_count: base_vertex_count,
                    })?;
                let mapped = if *slot == u32::MAX {
                    let next_idx = u32::try_from(vertices.len())
                        .map_err(|_| GestaltMeshError::VertexIndexOverflow)?;
                    let src_v = base.mesh.vertices.get(old_idx).ok_or_else(|| {
                        GestaltMeshError::VertexIndexOutOfBounds {
                            fragment: part.fragment_name.clone(),
                            vertex_index: old_vi,
                            vertex_count: base_vertex_count,
                        }
                    })?;
                    let src_n = base.normals.get(old_idx).copied().ok_or_else(|| {
                        GestaltMeshError::VertexIndexOutOfBounds {
                            fragment: part.fragment_name.clone(),
                            vertex_index: old_vi,
                            vertex_count: base_vertex_count,
                        }
                    })?;
                    let mut v = src_v.clone();
                    v.point = usize::try_from(next_idx)
                        .map_err(|_| GestaltMeshError::VertexIndexOverflow)?;
                    vertices.push(v);
                    normals.push(src_n);
                    *slot = next_idx;
                    next_idx
                } else {
                    *slot
                };
                indices.push(mapped);
            }
            section_tris = section_tris.saturating_add(part.num_primitives);
        }
        if section_tris > 0 {
            sections.push(SkinSection::new(material_index, section_first_index, section_tris));
        }
    }

    // Map selected fragment sockets via `GestaltSocketMappings` (first-seen original socket name wins,
    // walking requested fragments in caller order: WEAPON_VISUALS.md section 17 &
    // NATIVE_GESTALT_DATA_LAYER.md section 2 step 9).
    let mut sockets: BTreeMap<String, ResolvedGestaltSocket> = BTreeMap::new();
    let mut missing_sockets: Vec<GestaltSocketMapping> = Vec::new();
    for &req in fragment_names {
        for mapping in &def.socket_mappings {
            if !mapping.fragment_name.eq_ignore_ascii_case(req) {
                continue;
            }
            let Some(base_socket) = base.socket(&mapping.mangled_socket_name) else {
                if !missing_sockets.contains(mapping) {
                    missing_sockets.push(mapping.clone());
                }
                continue;
            };
            let already_present = sockets
                .keys()
                .any(|k| k.eq_ignore_ascii_case(&mapping.original_socket_name));
            if !already_present {
                let resolved_socket = SkeletalSocket::new(
                    mapping.original_socket_name.clone(),
                    base_socket.bone_name.clone(),
                    base_socket.relative_location,
                    base_socket.relative_rotation,
                    base_socket.relative_scale,
                );
                sockets.insert(
                    mapping.original_socket_name.clone(),
                    ResolvedGestaltSocket {
                        fragment_name: mapping.fragment_name.clone(),
                        original_name: mapping.original_socket_name.clone(),
                        mangled_name: mapping.mangled_socket_name.clone(),
                        socket: resolved_socket,
                    },
                );
            }
        }
    }

    // Union reference-pose bounds for matched fragments (NATIVE_GESTALT_DATA_LAYER.md section 2 step 9.2,
    // UNVERIFIED in the running game).
    let mut reference_pose_bounds: Option<GestaltBounds> = None;
    for &req in fragment_names {
        for entry in &def.part_bounds {
            if !entry.fragment_name.eq_ignore_ascii_case(req) {
                continue;
            }
            reference_pose_bounds = Some(match reference_pose_bounds {
                None => entry.bounds,
                Some(cur) if cur.sphere_radius <= 0.0 => entry.bounds,
                Some(cur) => union_bounds(cur, entry.bounds),
            });
        }
    }

    let vertex_count = vertices.len();
    let triangle_count = indices.len() / 3;
    let material_paths = base.material_paths.clone();
    let mesh = SkeletalMesh::new(
        base.mesh.bones.clone(),
        vertices,
        indices,
        sections,
        material_paths.clone(),
    );

    Ok(AssembledGestaltMesh {
        mesh,
        normals,
        material_paths,
        sockets,
        missing_sockets,
        kept_fragments,
        missing_fragments,
        triangle_count,
        vertex_count,
        reference_pose_bounds,
    })
}

/// Combines two `BoxSphereBounds` following `NATIVE_GESTALT_DATA_LAYER.md` section 2 (rule N3: `sqrt_f64`).
/// **UNVERIFIED** in the running game.
fn union_bounds(a: GestaltBounds, b: GestaltBounds) -> GestaltBounds {
    let mut lo = [0.0f32; 3];
    let mut hi = [0.0f32; 3];
    let mut extent = [0.0f32; 3];
    let mut origin = [0.0f32; 3];
    for axis in 0..3 {
        let a_lo = a.origin[axis] - a.box_extent[axis];
        let a_hi = a.origin[axis] + a.box_extent[axis];
        let b_lo = b.origin[axis] - b.box_extent[axis];
        let b_hi = b.origin[axis] + b.box_extent[axis];
        lo[axis] = a_lo.min(a_hi).min(b_lo).min(b_hi);
        hi[axis] = a_lo.max(a_hi).max(b_lo).max(b_hi);
        extent[axis] = (hi[axis] - lo[axis]) * 0.5;
        origin[axis] = extent[axis] + lo[axis];
    }
    let d_sq = (extent[1] * extent[1] + extent[0] * extent[0]) + extent[2] * extent[2];
    let d = sqrt_f64(f64::from(d_sq)) as f32;
    let da = [
        a.origin[0] - origin[0],
        a.origin[1] - origin[1],
        a.origin[2] - origin[2],
    ];
    let db = [
        b.origin[0] - origin[0],
        b.origin[1] - origin[1],
        b.origin[2] - origin[2],
    ];
    let ra_sq = (da[1] * da[1] + da[0] * da[0]) + da[2] * da[2];
    let rb_sq = (db[1] * db[1] + db[0] * db[0]) + db[2] * db[2];
    let ra = (sqrt_f64(f64::from(ra_sq)) as f32) + a.sphere_radius;
    let rb = (sqrt_f64(f64::from(rb_sq)) as f32) + b.sphere_radius;
    let m = if rb <= ra { ra } else { rb };
    let sphere_radius = if m < d { m } else { d };
    GestaltBounds {
        origin,
        box_extent: extent,
        sphere_radius,
    }
}

fn parse_gestalt_info_parts(value: &PropValue) -> Result<Vec<GestaltPartInfo>, GestaltMeshError> {
    let PropValue::Struct { fields, .. } = value else {
        return Err(GestaltMeshError::MalformedProperty {
            property: "GestaltInfos",
            reason: "GestaltInfos[0] is not a struct",
        });
    };
    let Some(parts_entry) = fields.iter().find(|f| f.name.eq_ignore_ascii_case("Parts")) else {
        return Ok(Vec::new());
    };
    let PropValue::Array(items) = &parts_entry.value else {
        return Err(GestaltMeshError::MalformedProperty {
            property: "GestaltInfos",
            reason: "GestaltInfos[0].Parts did not decode as a struct array",
        });
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let PropValue::Struct { fields, .. } = item else {
            return Err(GestaltMeshError::MalformedProperty {
                property: "Parts",
                reason: "element is not a struct",
            });
        };
        let fragment_name = require_name_field(fields, "Parts", "SkeletalMeshFragmentName")?;
        // UE3 omits zero-valued struct fields in cooked packages: absent int fields default to 0.
        let material_index = optional_non_negative_int(fields, "Parts", "MaterialIndex")?;
        let first_index = optional_non_negative_int(fields, "Parts", "FirstIndex")?;
        let num_primitives = optional_non_negative_int(fields, "Parts", "NumPrimitives")?;
        out.push(GestaltPartInfo {
            fragment_name,
            material_index,
            first_index,
            num_primitives,
        });
    }
    Ok(out)
}

fn parse_part_bounds(value: &PropValue) -> Result<GestaltPartBounds, GestaltMeshError> {
    let PropValue::Struct { fields, .. } = value else {
        return Err(GestaltMeshError::MalformedProperty {
            property: "GestaltPartBounds",
            reason: "element is not a struct",
        });
    };
    let fragment_name = require_name_field(fields, "GestaltPartBounds", "SkeletalMeshFragmentName")?;
    let bounds = match fields
        .iter()
        .find(|f| f.name.eq_ignore_ascii_case("ReferencePoseBounds"))
    {
        None => GestaltBounds::new([0.0; 3], [0.0; 3], 0.0),
        Some(entry) => parse_box_sphere_bounds(&entry.value)?,
    };
    Ok(GestaltPartBounds {
        fragment_name,
        bounds,
    })
}

fn parse_box_sphere_bounds(value: &PropValue) -> Result<GestaltBounds, GestaltMeshError> {
    let PropValue::Struct { fields, .. } = value else {
        return Err(GestaltMeshError::MalformedProperty {
            property: "GestaltPartBounds",
            reason: "ReferencePoseBounds is not a struct",
        });
    };
    let origin = match fields.iter().find(|f| f.name.eq_ignore_ascii_case("Origin")) {
        None => [0.0; 3],
        Some(e) => parse_vector_field(&e.value, "GestaltPartBounds")?,
    };
    let box_extent = match fields.iter().find(|f| f.name.eq_ignore_ascii_case("BoxExtent")) {
        None => [0.0; 3],
        Some(e) => parse_vector_field(&e.value, "GestaltPartBounds")?,
    };
    let sphere_radius = match fields.iter().find(|f| f.name.eq_ignore_ascii_case("SphereRadius")) {
        None => 0.0,
        Some(PropEntry { value: PropValue::Float(r), .. }) if r.is_finite() => *r,
        Some(_) => {
            return Err(GestaltMeshError::MalformedProperty {
                property: "GestaltPartBounds",
                reason: "ReferencePoseBounds.SphereRadius is not a finite float",
            });
        }
    };
    Ok(GestaltBounds {
        origin,
        box_extent,
        sphere_radius,
    })
}

fn parse_vector_field(value: &PropValue, property: &'static str) -> Result<[f32; 3], GestaltMeshError> {
    let PropValue::Struct { fields, .. } = value else {
        return Err(GestaltMeshError::MalformedProperty {
            property,
            reason: "expected a Vector struct",
        });
    };
    let mut out = [0.0f32; 3];
    for (axis, name) in ["X", "Y", "Z"].iter().enumerate() {
        if let Some(entry) = fields.iter().find(|f| f.name.eq_ignore_ascii_case(name)) {
            match entry.value {
                PropValue::Float(v) if v.is_finite() => out[axis] = v,
                _ => {
                    return Err(GestaltMeshError::MalformedProperty {
                        property,
                        reason: "Vector component is not a finite float",
                    });
                }
            }
        }
    }
    Ok(out)
}

fn parse_socket_mapping(value: &PropValue) -> Result<GestaltSocketMapping, GestaltMeshError> {
    let PropValue::Struct { fields, .. } = value else {
        return Err(GestaltMeshError::MalformedProperty {
            property: "GestaltSocketMappings",
            reason: "element is not a struct",
        });
    };
    let fragment_name =
        require_name_field(fields, "GestaltSocketMappings", "SkeletalMeshFragmentName")?;
    let original_socket_name =
        require_name_field(fields, "GestaltSocketMappings", "OriginalSocketName")?;
    let mangled_socket_name =
        require_name_field(fields, "GestaltSocketMappings", "MangledSocketName")?;
    Ok(GestaltSocketMapping {
        fragment_name,
        original_socket_name,
        mangled_socket_name,
    })
}

fn require_name_field(
    fields: &[PropEntry],
    property: &'static str,
    field: &'static str,
) -> Result<String, GestaltMeshError> {
    match fields.iter().find(|f| f.name.eq_ignore_ascii_case(field)) {
        Some(PropEntry { value: PropValue::Name(s), .. }) => Ok(s.clone()),
        _ => Err(GestaltMeshError::MalformedProperty {
            property,
            reason: "missing or non-name field",
        }),
    }
}

fn optional_non_negative_int(
    fields: &[PropEntry],
    property: &'static str,
    field: &'static str,
) -> Result<usize, GestaltMeshError> {
    match fields.iter().find(|f| f.name.eq_ignore_ascii_case(field)) {
        None => Ok(0),
        Some(PropEntry { value: PropValue::Int(v), .. }) => {
            usize::try_from(*v).map_err(|_| GestaltMeshError::NegativeField {
                property,
                field,
                value: *v,
            })
        }
        Some(_) => Err(GestaltMeshError::MalformedProperty {
            property,
            reason: "expected an IntProperty field",
        }),
    }
}

#[cfg(test)]
mod tests;
