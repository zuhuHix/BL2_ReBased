//! Owner: lane SKELMESH-LOD-LAYER. A `SkeletalMesh` export's native data, read from the 832/46 package: the prefix up
//! to its LOD model count ([`read_lod_count`]), the count `SkeletalMeshComponent.SetSkeletalMesh`'s LOD row asks for
//! (NATIVE_SKELMESH_MESH_CHANGE.md row 15, `ow_world::world::skeletal::lod_count`), and the LOD models to the export's
//! end ([`read_lod_models`]). AI-assisted (Claude Code). Decision 2026-11-25-09; the reference skeleton (lane SKELMESH-REFSKELETON), decision 2026-11-25-27.
//!
//! **Fitted, UNVERIFIED** (AGENTS.md rule 4: no public spec). Recovered from the installed packages and checked with
//! structural oracles, as decision 2026-11-25-09 records. After the tagged properties, in order:
//! 1. the bounds: 28 bytes (an origin, a box extent, a sphere radius), seven finite floats;
//! 2. the materials: a count, then one 4-byte object reference each;
//! 3. the origin and the rotation origin: 12 bytes each;
//! 4. the reference skeleton: a count, then one 52-byte bone each: a name (an 8-byte name-table entry), 4 bytes of
//!    flags (zero in every census bone; anything else is refused, its bits not decoded), a rotation (16: a unit
//!    quaternion, its length within a thousandth of 1), a position (12), the child count, the parent index, and a
//!    4-byte colour. [`read_lod_models`] returns the bones as [`RefBone`]s (lane SKELMESH-REFSKELETON); their names,
//!    parents, rotations and positions equal, bone for bone, the `.psk` reader's for UModel's export of the same
//!    mesh in all 106 census meshes (1,398 bones);
//! 5. the skeletal depth: the longest root-to-leaf bone chain, counting both ends;
//! 6. **the LOD model count**.
//!
//! **The checks** (each failure is [`LodCountError`], never a guess):
//! - every count fits the export's bytes;
//! - every material reference names an object of the package;
//! - every bone name is a valid name-table entry and every position and rotation number is finite;
//! - bone 0 is its own parent (the root) and every other bone's parent comes before it;
//! - the stored depth equals the depth the parent chain gives;
//! - the LOD count is between 1 and 32 and **equals the number of decoded entries of the mesh's own tagged `LODInfo`
//!   array** (one entry per LOD), read independently from the tag stream. Each entry is decoded as a tagged
//!   `SkeletalMeshLODInfo` struct, and the entries must fill the tag's size exactly, so a declared count with a body
//!   that does not hold that many entries is refused (review r1 of #673, item 1).
//!
//! The child counts are not checked. In the census each bone's stored count equals its actual children in 104 of 106
//! meshes; the other two (one composite gestalt mesh, one prop) each hold one bone whose count differs, so their
//! meaning there is not settled.
//!
//! [`read_lod_count`] reads nothing past the count.
//!
//! **The LOD models** ([`read_lod_models`]): one model per LOD, each in this order, with what is checked:
//! 1. the sections: a count (at least one), then 13 bytes each: a material index (2; not checked, because a
//!    placeholder cube in the census holds 255 against one material), a chunk index (2; must name a chunk of the
//!    model), the first index (4), the triangle count (4), a sort byte. After the chunks are read, **each section's
//!    span** (first index plus three per triangle, in checked arithmetic) must fit the index buffer, and every index
//!    in it must name a vertex of the section's own chunk;
//! 2. the index buffer: a CPU-access word (0 or 1), the index width byte (2 or 4), then an array whose element size
//!    must equal that width and whose length must be **three times the sections' triangles**. Every index is
//!    decoded and must name a vertex of the model;
//! 3. the active bones: a count, then 2-byte bone indices (each a bone of the skeleton);
//! 4. the chunks: a count, then each: its first vertex (**the sum of the chunks before it**), two vertex arrays that
//!    must be empty (cooked meshes strip them; a non-empty one is refused, not decoded), a bone map (2-byte bone
//!    indices), the rigid and soft vertex counts, and an influence count (1 to 4);
//! 5. **an unidentified word** (not checked; zero in the census), then the vertex count, which must **equal the
//!    chunks' vertices**;
//! 6. the required bones: a count, then one bone index byte each;
//! 7. a bulk-data block: flags (0), an element count (0), a size (0), and a position that must be **the block's own
//!    position in the package**. The block must be empty, the only state seen: a non-empty one is refused, because
//!    its elements are not decoded;
//! 8. the vertex buffer: the UV set count (1 to 4) twice, which must agree, a full-precision UV flag (0, the only
//!    value seen), a packed-position flag (0 or 1), two finite 3-vectors, then an array whose element size must be
//!    **28 + 4 per UV set** and whose length must equal the vertex count. **Every vertex is decoded field by field**
//!    (the layout is fitted from the census; each field's meaning is UNVERIFIED):
//!    - bytes 0-7, two packed vectors (by fit, the tangent basis' X and Z; a byte `b` stands for `b / 127.5 - 1`):
//!      each of unit length within 0.02 or a zero vector (shorter than 0.01), with a dot product within 0.03 of 0.
//!      Byte 3 is 127 or 128, and byte 7 (by fit, the basis' sign) is 0 or 255;
//!    - bytes 8-15, the influences: four bone indices, then four weights. The weights must sum to 255, and every
//!      weighted index must name an entry of the bone map of the chunk that holds the vertex;
//!    - bytes 16-27, the position: three finite floats inside the mesh's bounds (the prefix's origin plus or minus
//!      its box extent, with a slack of a thousandth of the largest extent);
//!    - from byte 28, one pair of 16-bit values per UV set. Sets 0 and 1 must be finite half floats. Sets 2 and 3
//!      are read as fixed-width pairs with no check: three composite (gestalt) meshes of the census hold values there
//!      that are not finite halves, so what those sets hold is not settled;
//! 9. when the mesh's tagged `bHasVertexColors` is true (and only then), a colour array of 4-byte elements, one per
//!    vertex, each read as a fixed-width value (every 4-byte value is a colour, so the stride and count checks are
//!    the checks);
//! 10. **the trailing count**: an unidentified LOD-model field, like item 5's word. Zero in every census LOD; a
//!     non-zero count is refused ([`LodCountError::TrailingArray`]), because its elements are not decoded.
//!
//! After the last model: the bone-name map, one (name, bone) pair per bone, where **each name must be that bone's own
//! name** in the reference skeleton and each bone appears once; then three words (zero, refused otherwise), an array of
//! either no entry or one word per material (each zero, the only value seen, refused otherwise), and an array of
//! exactly four finite floats (the only shape seen). **The last byte read must be the export's last.**

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use ow_core::install;
use ow_core::num::{pow_f64, sqrt_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::{self, ArrayTyper, PropEntry, PropValue};
use ow_package::reader::Reader;

use crate::anim_seq::load_anim_set;
use crate::animation::{AnimSet, BoundClip};
use crate::skeletal::{Bone, BoneTransform, Influence, MAX_INFLUENCES, SkeletalMesh, SkinSection, SkinVertex, conjugate};
use crate::skill_tree::VaultHunterId;
use crate::texture::{
    AssetError, GpuTexture, TextureAsset, TextureMip, check, class_name, count, read_texture_for_gpu, real,
};

/// Standard UE3 property stream byte offset for `SkeletalMesh` and `SkeletalMeshSocket` exports.
pub const SKELETAL_MESH_PROPERTY_OFFSET: usize = 4;

/// The bytes of one reference-skeleton bone (module documentation, item 4).
pub const BONE_BYTES: usize = 52;
/// The most bytes the bones' names may take as text, together (review r1 of #693, item 1). The census' largest
/// skeleton needs a few kilobytes; a name-table entry repeated across many bones is refused before any is built.
pub const MAX_SKELETON_NAME_BYTES: usize = 1 << 20;
/// The highest LOD count the reader accepts.
pub const MAX_LODS: usize = 32;
/// The bytes of one LOD-model section: material (2), chunk (2), first index (4), triangle count (4), a sort byte.
pub const SECTION_BYTES: usize = 13;
/// The fewest bytes a chunk takes: its first vertex, two empty vertex arrays, an empty bone map, three counts.
const CHUNK_MIN_BYTES: usize = 28;
/// A vertex's bytes before its UV sets, each of which adds 4 (fitted from the census, where it holds for every LOD).
pub const VERTEX_BASE_BYTES: usize = 28;
/// Where a vertex's four bone-index bytes start, followed by its four weight bytes (fitted from the census: the
/// weights sum to 255 in every vertex, and every weighted index names an entry of the vertex's chunk bone map).
pub const VERTEX_INFLUENCE_AT: usize = 8;
/// The packed-vector checks of a vertex (fitted from the census): a zero vector is shorter than this.
const PACKED_ZERO: f32 = 0.01;
const PACKED_ZERO_SQ: f32 = PACKED_ZERO * PACKED_ZERO;
/// A unit vector's length is within this of 1.
const PACKED_UNIT: f32 = 0.02;
const PACKED_UNIT_LOW: f32 = (1.0 - PACKED_UNIT) * (1.0 - PACKED_UNIT);
const PACKED_UNIT_HIGH: f32 = (1.0 + PACKED_UNIT) * (1.0 + PACKED_UNIT);
/// The two packed vectors' dot product is at most this far from 0.
const PACKED_RIGHT_ANGLE: f32 = 0.03;
/// Exact lookup table for `f32::from(b) / 127.5 - 1.0` over all `u8` values.
const UNPACK_U8_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let mut i = 0usize;
    while i < 256 {
        lut[i] = (i as f32) / 127.5 - 1.0;
        i += 1;
    }
    lut
};
/// Exact lookup table for `(f64::from(w) * (1.0 / 255.0)) as f32` over all 8-bit bone weights.
const WEIGHT_255_LUT: [f32; 256] = {
    let mut lut = [0.0f32; 256];
    let inv = 1.0f64 / 255.0f64;
    let mut i = 0usize;
    while i < 256 {
        lut[i] = ((i as f64) * inv) as f32;
        i += 1;
    }
    lut
};
/// The UV sets whose halves must be finite (sets 2 and 3 are read unchecked; [`check_vertex`]).
const CHECKED_UV_SETS: usize = 2;
/// A bone rotation's squared length lies in `UNIT_LOW..=UNIT_HIGH`: within a thousandth of 1 in length (the census'
/// largest departure is under 2e-7). Squares, so no root is taken (rule N3).
const UNIT_LOW: f32 = 0.999 * 0.999;
const UNIT_HIGH: f32 = 1.001 * 1.001;
/// The length of the trailer's last array (the only length the census holds).
const TRAILER_FLOATS: usize = 4;

/// What the reader returns: the counts up to and including the LOD count.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletalLods {
    pub materials: usize,
    pub bones: usize,
    pub depth: usize,
    pub lod_count: usize,
    /// The absolute package position just after the LOD count, where the first LOD model starts.
    pub lods_at: usize,
    /// The absolute position where the export's payload ends.
    pub object_end: usize,
    /// The bounds' origin and box extent (item 1): every vertex position must lie within them.
    pub bounds_origin: [f32; 3],
    pub bounds_extent: [f32; 3],
}

/// Why a `SkeletalMesh` prefix was refused.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum LodCountError {
    Asset(AssetError),
    /// The export is not a `SkeletalMesh`.
    NotSkeletalMesh(String),
    /// A bone's position or rotation holds a non-finite number.
    NonFinite { bone: usize },
    /// A bone's parent index is out of order.
    Parent { bone: usize, parent: i32 },
    /// A negative child count.
    Children { bone: usize, children: i32 },
    /// The bones' names would take more than [`MAX_SKELETON_NAME_BYTES`] as text.
    NamesTooLong { bytes: usize },
    /// A bone's flags word is not zero (the only value seen; its bits are not decoded).
    BoneFlags { bone: usize, flags: u32 },
    /// A bone's rotation is not a unit quaternion.
    NotUnit { bone: usize },
    /// The stored depth differs from the parent chain's.
    Depth { stored: i32, computed: usize },
    /// The LOD count is out of range.
    LodRange(i32),
    /// The mesh has no tagged `LODInfo` array to check the count against.
    NoLodInfo,
    /// The tagged `LODInfo` array's elements did not decode.
    LodInfoUndecoded,
    /// The native count and the tagged `LODInfo` length differ.
    LodInfo { native: usize, tagged: i32 },
    /// A LOD-model field outside the fitted layout: the LOD, the field, the value found.
    LodModel { lod: usize, field: &'static str, found: i64 },
    /// A LOD model's trailing count is not zero: its elements are not decoded.
    TrailingArray { lod: usize, count: i32 },
    /// The bone-name map's length, or its entry `entry`, does not match the reference skeleton.
    NameMap { entry: usize },
    /// The trailer after the name map holds a value the fitted layout does not accept.
    Trailer(i64),
    /// The fitted layout ends this many bytes before the export does.
    Leftover { bytes: usize },
    /// A socket entry in `Sockets` or its `SkeletalMeshSocket` export could not be decoded.
    Socket { index: i32, reason: &'static str },
}

impl fmt::Display for LodCountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LodCountError::Asset(e) => write!(f, "{e}"),
            LodCountError::NotSkeletalMesh(class) => write!(f, "the export is a {class}, not a SkeletalMesh"),
            LodCountError::NonFinite { bone } => write!(f, "bone {bone} holds a non-finite number"),
            LodCountError::Parent { bone, parent } => write!(f, "bone {bone} names parent {parent}"),
            LodCountError::Children { bone, children } => write!(f, "bone {bone} holds a child count of {children}"),
            LodCountError::BoneFlags { bone, flags } => write!(f, "bone {bone} holds flags {flags:#x}, not decoded"),
            LodCountError::NamesTooLong { bytes } => {
                write!(f, "the bone names would take {bytes} bytes as text (at most {MAX_SKELETON_NAME_BYTES})")
            }
            LodCountError::NotUnit { bone } => write!(f, "bone {bone}'s rotation is not a unit quaternion"),
            LodCountError::Depth { stored, computed } => {
                write!(f, "the stored skeletal depth {stored} differs from the bones' {computed}")
            }
            LodCountError::LodRange(n) => write!(f, "a LOD count of {n} (1 to {MAX_LODS} accepted)"),
            LodCountError::NoLodInfo => write!(f, "no tagged LODInfo array to check the LOD count against"),
            LodCountError::LodInfoUndecoded => write!(f, "the tagged LODInfo array's elements did not decode"),
            LodCountError::LodInfo { native, tagged } => {
                write!(f, "the LOD count {native} differs from the tagged LODInfo array's {tagged} entries")
            }
            LodCountError::LodModel { lod, field, found } => {
                write!(f, "LOD model {lod}: a {field} of {found}, outside the fitted layout")
            }
            LodCountError::TrailingArray { lod, count } => {
                write!(f, "LOD model {lod}: a trailing count of {count}, whose elements are not decoded")
            }
            LodCountError::NameMap { entry } => write!(f, "the bone-name map's entry {entry} misfits the skeleton"),
            LodCountError::Trailer(v) => write!(f, "a trailer value of {v}, outside the fitted layout"),
            LodCountError::Leftover { bytes } => write!(f, "{bytes} bytes left after the fitted layout"),
            LodCountError::Socket { index, reason } => write!(f, "socket export {index}: {reason}"),
        }
    }
}

impl std::error::Error for LodCountError {}

impl<E: Into<AssetError>> From<E> for LodCountError {
    fn from(e: E) -> Self {
        LodCountError::Asset(e.into())
    }
}

/// Reads export `index`'s native prefix up to its LOD count (module documentation): its tags from `property_offset`,
/// walked with `typer`, then the fitted fields, every check made.
pub fn read_lod_count(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<SkeletalLods, LodCountError> {
    read_prefix(package, index, property_offset, typer).map(|p| p.lods)
}

/// What the prefix read leaves for the LOD-model read: the counts, the tagged `bHasVertexColors`, the material
/// references, optional decoded `Sockets` export references, and the bones with their names still as validated
/// name-table references (review r1 of #693, item 1: no name text is built until the whole export has passed every
/// check).
struct Prefix {
    lods: SkeletalLods,
    vertex_colors: bool,
    material_refs: Vec<i32>,
    socket_refs: Vec<i32>,
    skeleton: Vec<RefBone<(i32, i32)>>,
}

/// One bone of the reference skeleton (module documentation, item 4), as the package stores it. Fitted and
/// UNVERIFIED in meaning: the rotation and position equal, bone for bone, what the project's `.psk` reader gives for
/// UModel's export of the same mesh (decision 2026-11-25-27), and that is the evidence for their convention: the
/// bone's transform relative to its parent, `p_parent = q p q* + t` (Hamilton, `(x, y, z, w)`), in the game's frame.
///
/// `N` is the name: its text (`name_<number - 1>` for a numbered name) in what [`read_lod_models`] returns; inside
/// the reader, the validated name-table reference until every check has held.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct RefBone<N = String> {
    pub name: N,
    /// `None` for the root (bone 0, stored as its own parent).
    pub parent: Option<usize>,
    /// A unit quaternion `(x, y, z, w)`.
    pub rotation: [f32; 4],
    pub position: [f32; 3],
    /// The stored child count. Not checked: it equals the bone's actual children in all but two census meshes.
    pub children: usize,
    /// A 4-byte colour (every value is a colour).
    pub colour: u32,
}

/// The caller's array typer, with `LODInfo`'s elements typed as tagged `SkeletalMeshLODInfo` structs, so the walk
/// decodes them (the struct's own fields are not used here).
struct LodInfoTyper<'a>(&'a dyn ArrayTyper);

impl ArrayTyper for LodInfoTyper<'_> {
    fn element(&self, scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        // The export's own root tag only (review r2 of #673): a nested array of that name goes to the caller's typer.
        if scope.path.is_empty() && property.eq_ignore_ascii_case("LODInfo") {
            return Some(props::ElementType::Struct("SkeletalMeshLODInfo".into()));
        }
        self.0.element(scope, property)
    }
}

/// The caller's array typer, with root `LODInfo` typed as `SkeletalMeshLODInfo` and root `Sockets` typed as
/// `ObjectProperty`, used by [`read_lod0`] / [`lod0_to_skeletal_mesh`].
struct SkeletalMeshTyper<'a>(&'a dyn ArrayTyper);

impl ArrayTyper for SkeletalMeshTyper<'_> {
    fn element(&self, scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if scope.path.is_empty() {
            if property.eq_ignore_ascii_case("LODInfo") {
                return Some(props::ElementType::Struct("SkeletalMeshLODInfo".into()));
            }
            if property.eq_ignore_ascii_case("Sockets") {
                return Some(props::ElementType::Object);
            }
        }
        self.0.element(scope, property)
    }
}

fn read_prefix(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<Prefix, LodCountError> {
    read_prefix_inner(package, index, property_offset, typer, false)
}

fn read_prefix_inner(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    decode_sockets: bool,
) -> Result<Prefix, LodCountError> {
    let class = class_name(package, index)?;
    if class != "SkeletalMesh" {
        return Err(LodCountError::NotSkeletalMesh(class));
    }
    let (_, object_end) = props::property_range(package, index, property_offset).map_err(AssetError::from)?;
    let walked = if decode_sockets {
        let typer = SkeletalMeshTyper(typer);
        props::read_tagged(package, index, property_offset, &typer).map_err(AssetError::from)?
    } else {
        let typer = LodInfoTyper(typer);
        props::read_tagged(package, index, property_offset, &typer).map_err(AssetError::from)?
    };
    // The decoded entries, not the declared count (review r1 of #673, item 1): the walker decodes each element as a
    // tagged struct and requires the elements to fill the tag's size exactly.
    let tagged = match walked.entries.iter().find(|e| e.name.eq_ignore_ascii_case("LODInfo") && e.index == 0) {
        Some(e) => match &e.value {
            props::PropValue::Array(elements) => i32::try_from(elements.len()).unwrap_or(i32::MAX),
            _ => return Err(LodCountError::LodInfoUndecoded),
        },
        None => return Err(LodCountError::NoLodInfo),
    };
    let vertex_colors = walked
        .entries
        .iter()
        .any(|e| e.name.eq_ignore_ascii_case("bHasVertexColors") && e.value == props::PropValue::Bool(true));
    let mut socket_refs = Vec::new();
    if decode_sockets {
        if let Some(entry) = walked.entries.iter().find(|e| e.name.eq_ignore_ascii_case("Sockets") && e.index == 0) {
            match &entry.value {
                PropValue::Array(elements) => {
                    socket_refs
                        .try_reserve_exact(elements.len())
                        .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
                    for elem in elements {
                        match elem {
                            PropValue::Object(obj) => socket_refs.push(*obj),
                            _ => {
                                return Err(LodCountError::Socket {
                                    index,
                                    reason: "Sockets array element is not an object reference",
                                });
                            }
                        }
                    }
                }
                _ => {
                    return Err(LodCountError::Socket {
                        index,
                        reason: "Sockets property did not decode as an object array",
                    });
                }
            }
        }
    }
    let base = usize::try_from(package.object(index)?.offset)
        .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    let mut r = package.reader();
    let props_abs = base
        .checked_add(walked.end)
        .ok_or(LodCountError::Asset(AssetError::ArrayPastPayload))?;
    r.set_pos(props_abs);
    r.set_limit(object_end);
    let mut bounds = [0f32; 7];
    for b in &mut bounds {
        *b = real(&mut r)?;
    }
    let (bounds_origin, bounds_extent) = ([bounds[0], bounds[1], bounds[2]], [bounds[3], bounds[4], bounds[5]]);
    let materials = count(&mut r, 4)?;
    let mut material_refs = Vec::new();
    material_refs
        .try_reserve_exact(materials)
        .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    for _ in 0..materials {
        let m = r.i32()?;
        if m != 0 {
            package.object(m)?;
        }
        material_refs.push(m);
    }
    r.skip(24)?;
    let bones = count(&mut r, BONE_BYTES)?;
    check(bones > 0, AssetError::NegativeCount)?;
    let names = i32::try_from(package.names.len()).unwrap_or(i32::MAX);
    let mut level: Vec<usize> = Vec::new();
    level
        .try_reserve_exact(bones)
        .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    let mut skeleton = Vec::new();
    skeleton
        .try_reserve_exact(bones)
        .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    for bone in 0..bones {
        let name = r.name(names)?;
        let flags = r.u32()?;
        if flags != 0 {
            return Err(LodCountError::BoneFlags { bone, flags });
        }
        let mut numbers = [0f32; 7];
        for n in &mut numbers {
            *n = f32::from_bits(r.u32()?);
            if !n.is_finite() {
                return Err(LodCountError::NonFinite { bone });
            }
        }
        let rotation = [numbers[0], numbers[1], numbers[2], numbers[3]];
        let square = rotation.iter().map(|q| q * q).sum::<f32>();
        if !square.is_finite() || !(UNIT_LOW..=UNIT_HIGH).contains(&square) {
            return Err(LodCountError::NotUnit { bone });
        }
        let children = r.i32()?;
        if children < 0 {
            return Err(LodCountError::Children { bone, children });
        }
        let parent = r.i32()?;
        let parent_usize = usize::try_from(parent).ok();
        let ok = if bone == 0 {
            parent == 0
        } else {
            parent_usize.is_some_and(|p| p < bone)
        };
        if !ok {
            return Err(LodCountError::Parent { bone, parent });
        }
        let next_level = if bone == 0 {
            1usize
        } else {
            let p = parent_usize.ok_or(LodCountError::Parent { bone, parent })?;
            level
                .get(p)
                .copied()
                .and_then(|lv| lv.checked_add(1))
                .ok_or(LodCountError::Parent { bone, parent })?
        };
        level.push(next_level);
        let colour = r.u32()?;
        skeleton.push(RefBone {
            name,
            parent: (bone > 0).then_some(parent_usize.unwrap_or(0)),
            rotation,
            position: [numbers[4], numbers[5], numbers[6]],
            children: usize::try_from(children).unwrap_or(0),
            colour,
        });
    }
    let computed = level.iter().copied().max().unwrap_or(0);
    let stored = r.i32()?;
    if usize::try_from(stored).ok() != Some(computed) {
        return Err(LodCountError::Depth { stored, computed });
    }
    let lods = r.i32()?;
    let lod_count = usize::try_from(lods).ok().filter(|n| (1..=MAX_LODS).contains(n)).ok_or(LodCountError::LodRange(lods))?;
    if i32::try_from(lod_count).ok() != Some(tagged) {
        return Err(LodCountError::LodInfo { native: lod_count, tagged });
    }
    let lods = SkeletalLods { materials, bones, depth: computed, lod_count, lods_at: r.pos(), object_end, bounds_origin, bounds_extent };
    Ok(Prefix { lods, vertex_colors, material_refs, socket_refs, skeleton })
}

/// One LOD model's counts (module documentation, "The LOD models").
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LodModel {
    pub sections: usize,
    pub triangles: usize,
    pub chunks: usize,
    pub vertices: usize,
    /// The texture-coordinate sets of the vertex buffer.
    pub uv_sets: usize,
    /// Whether the model carries the per-vertex colour buffer (the mesh's tagged `bHasVertexColors`).
    pub vertex_colors: bool,
    /// The count word that ends the model, an unidentified field (as is the word before the vertex count). A read
    /// that succeeds has it at zero, because a non-zero count is refused ([`LodCountError::TrailingArray`]): its
    /// elements are not decoded.
    pub trailing: usize,
}

/// A `SkeletalMesh` export read to its end: the prefix's counts and every LOD model.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletalLodModels {
    pub prefix: SkeletalLods,
    pub models: Vec<LodModel>,
    /// The reference skeleton, bone by bone (lane SKELMESH-REFSKELETON). Given only by a read of the whole export,
    /// so every check of the export has held.
    pub skeleton: Vec<RefBone>,
}

/// A LOD-model field outside what the fitted layout accepts.
fn misfit(lod: usize, field: &'static str, found: i64) -> LodCountError {
    LodCountError::LodModel { lod, field, found }
}

/// Reads export `index` to its end (module documentation, "The LOD models"): the prefix of [`read_lod_count`], every
/// LOD model, the bone-name map and the trailer, every check made. The last byte read must be the export's last.
pub fn read_lod_models(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<SkeletalLodModels, LodCountError> {
    match read_export_full(package, index, property_offset, typer, false)? {
        ExportReadResult::Models(models) => Ok(models),
        ExportReadResult::Lod0(_) => Err(misfit(0, "LOD 0 model", 0)),
    }
}

enum ExportReadResult {
    Models(SkeletalLodModels),
    Lod0(DecodedLod0),
}

/// Internal full-export reader shared by [`read_lod_models`] and [`read_lod0`]. Every structural oracle of
/// [`read_lod_models`] runs regardless of `capture_lod0`; when `capture_lod0` is true, LOD 0 geometry, material refs,
/// and `Sockets` exports are returned directly without cloning `prefix` or `skeleton`.
fn read_export_full(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    capture_lod0: bool,
) -> Result<ExportReadResult, LodCountError> {
    let Prefix {
        lods: prefix,
        vertex_colors,
        material_refs,
        socket_refs,
        skeleton,
    } = read_prefix_inner(package, index, property_offset, typer, capture_lod0)?;
    let mut r = package.reader();
    r.set_pos(prefix.lods_at);
    r.set_limit(prefix.object_end);
    let mut models = if capture_lod0 { Vec::new() } else { Vec::with_capacity(prefix.lod_count) };
    let mut captured_lod0 = None;
    for lod in 0..prefix.lod_count {
        let (model, captured) = read_model(&mut r, lod, &prefix, vertex_colors, capture_lod0 && lod == 0)?;
        if capture_lod0 {
            if lod == 0 {
                captured_lod0 = captured;
            }
        } else {
            models.push(model);
        }
    }
    // The bone-name map: one (name, bone) pair per bone, each name the bone's own, each bone once.
    let entries = count(&mut r, 12)?;
    if entries != prefix.bones {
        return Err(LodCountError::NameMap { entry: entries });
    }
    let names = i32::try_from(package.names.len()).unwrap_or(i32::MAX);
    let mut seen = vec![false; prefix.bones];
    for entry in 0..entries {
        let name = r.name(names)?;
        match usize::try_from(r.i32()?).ok().filter(|&b| b < prefix.bones && !seen[b]) {
            Some(b) if skeleton[b].name == name => seen[b] = true,
            _ => return Err(LodCountError::NameMap { entry }),
        }
    }
    // The trailer, every element decoded (review r1 of #673, item 2): three words (zero in the census; anything else
    // is refused), an array of no entry or one 4-byte word per material (each zero, the only value seen), and an
    // array of exactly four finite floats (the only shape seen).
    for _ in 0..3 {
        let word = r.u32()?;
        if word != 0 {
            return Err(LodCountError::Trailer(i64::from(word)));
        }
    }
    let per_material = count(&mut r, 4)?;
    if per_material != 0 && per_material != prefix.materials {
        return Err(LodCountError::Trailer(per_material as i64));
    }
    for _ in 0..per_material {
        let word = r.u32()?;
        if word != 0 {
            return Err(LodCountError::Trailer(i64::from(word)));
        }
    }
    let last = count(&mut r, 4)?;
    if last != TRAILER_FLOATS {
        return Err(LodCountError::Trailer(last as i64));
    }
    for _ in 0..last {
        real(&mut r)?;
    }
    if r.pos() != prefix.object_end {
        return Err(LodCountError::Leftover { bytes: prefix.object_end.saturating_sub(r.pos()) });
    }
    let skeleton = name_bones(package, skeleton)?;
    if capture_lod0 {
        let raw = captured_lod0.ok_or_else(|| misfit(0, "LOD 0 model", 0))?;
        let sockets = read_sockets(package, &socket_refs, property_offset, typer)?;
        Ok(ExportReadResult::Lod0(DecodedLod0 {
            prefix,
            material_refs,
            skeleton,
            sections: raw.sections,
            indices: raw.indices,
            chunks: raw.chunks,
            vertices: raw.vertices,
            sockets,
        }))
    } else {
        Ok(ExportReadResult::Models(SkeletalLodModels { prefix, models, skeleton }))
    }
}

/// The text length of name-table entry `(index, number)`: the entry's own, plus `_` and the digits of `number - 1`
/// for a numbered name. The reference was checked by `Reader::name`.
fn name_bytes(package: &Package, (index, number): (i32, i32)) -> usize {
    let base = usize::try_from(index).ok().and_then(|i| package.names.get(i)).map_or(0, String::len);
    if number == 0 {
        return base;
    }
    let (mut digits, mut rest) = (1, number - 1);
    while rest >= 10 {
        digits += 1;
        rest /= 10;
    }
    base + 1 + digits
}

/// The bones with their names as text, built only after every check of the export has held, and only when the
/// names' total length stays within [`MAX_SKELETON_NAME_BYTES`] (checked arithmetic, before anything is built;
/// review r1 of #693, item 1).
fn name_bones(package: &Package, raw: Vec<RefBone<(i32, i32)>>) -> Result<Vec<RefBone>, LodCountError> {
    let total = raw.iter().try_fold(0usize, |sum, b| sum.checked_add(name_bytes(package, b.name)));
    match total {
        Some(bytes) if bytes <= MAX_SKELETON_NAME_BYTES => {}
        _ => return Err(LodCountError::NamesTooLong { bytes: total.unwrap_or(usize::MAX) }),
    }
    raw.into_iter()
        .map(|b| {
            let name = ow_package::tables::name_text(&package.names, b.name.0, b.name.1)?;
            Ok(RefBone { name, parent: b.parent, rotation: b.rotation, position: b.position, children: b.children, colour: b.colour })
        })
        .collect()
}

/// A byte at the cursor.
fn byte(r: &mut Reader<'_>) -> Result<u8, LodCountError> {
    Ok(r.take(1)?[0])
}

/// A bone index that must name a bone of the reference skeleton.
fn bone(index: u16, lod: usize, prefix: &SkeletalLods, field: &'static str) -> Result<(), LodCountError> {
    if usize::from(index) < prefix.bones { Ok(()) } else { Err(misfit(lod, field, i64::from(index))) }
}

/// A packed unit-vector byte as a number in -1..=1 (`b / 127.5 - 1`).
#[inline]
fn unpack(b: u8) -> f32 {
    UNPACK_U8_LUT[usize::from(b)]
}

/// The three packed components at `v[at..at + 3]`, and their squared length (compared against squared bounds, so
/// no root is taken: rule N3 keeps float functions in `ow_core::num`).
#[inline]
fn packed_vector(v: &[u8], at: usize) -> ([f32; 3], f32) {
    let x = [unpack(v[at]), unpack(v[at + 1]), unpack(v[at + 2])];
    (x, x[0] * x[0] + x[1] * x[1] + x[2] * x[2])
}

/// A half-precision float's bits hold a finite number (its exponent bits are not all set).
#[inline]
fn finite_half(bits: u16) -> bool {
    bits & 0x7C00 != 0x7C00
}

/// Validates one vertex of the GPU-skin buffer (module documentation, item 8) without retaining fields.
/// Every check and error order matches the census structural oracles identically.
#[inline]
fn check_vertex(
    v: &[u8],
    lod: usize,
    map: usize,
    checked_uv_sets: usize,
    bounds_origin: [f32; 3],
    bounds_limit: [f32; 3],
) -> Result<(), LodCountError> {
    let head = v
        .get(..VERTEX_BASE_BYTES)
        .ok_or_else(|| misfit(lod, "vertex buffer count", v.len() as i64))?;
    // Bytes 0-7: two packed vectors (by fit, the tangent basis' X and Z), each unit length or a zero vector, at right
    // angles; byte 3 is 127 or 128, byte 7 (by fit, the basis' sign) 0 or 255.
    let (x, x_square) = packed_vector(head, 0);
    let (z, z_square) = packed_vector(head, 4);
    if !(x_square < PACKED_ZERO_SQ || (PACKED_UNIT_LOW..=PACKED_UNIT_HIGH).contains(&x_square)) {
        return Err(misfit(lod, "vertex packed vector X", (x_square * 1000.0) as i64));
    }
    if !(z_square < PACKED_ZERO_SQ || (PACKED_UNIT_LOW..=PACKED_UNIT_HIGH).contains(&z_square)) {
        return Err(misfit(lod, "vertex packed vector Z", (z_square * 1000.0) as i64));
    }
    let dot = x[0] * z[0] + x[1] * z[1] + x[2] * z[2];
    if dot.abs() > PACKED_RIGHT_ANGLE {
        return Err(misfit(lod, "vertex packed vectors' angle", (dot * 1000.0) as i64));
    }
    if head[3] != 127 && head[3] != 128 {
        return Err(misfit(lod, "vertex byte 3", i64::from(head[3])));
    }
    if head[7] != 0 && head[7] != 255 {
        return Err(misfit(lod, "vertex byte 7", i64::from(head[7])));
    }
    // Bytes 8-15: the influences. The weights sum to 255, and every weighted index names an entry of the chunk's
    // bone map.
    let total = u32::from(head[12]) + u32::from(head[13]) + u32::from(head[14]) + u32::from(head[15]);
    if total != 255 {
        return Err(misfit(lod, "vertex weight total", i64::from(total)));
    }
    for k in 0..4 {
        if head[12 + k] > 0 && usize::from(head[8 + k]) >= map {
            return Err(misfit(lod, "vertex bone index", i64::from(head[8 + k])));
        }
    }
    // Bytes 16-27: the position, three finite floats inside the mesh's bounds.
    let p0 = f32::from_le_bytes([head[16], head[17], head[18], head[19]]);
    if !p0.is_finite() || (p0 - bounds_origin[0]).abs() > bounds_limit[0] {
        return Err(misfit(lod, "vertex position", 0));
    }
    let p1 = f32::from_le_bytes([head[20], head[21], head[22], head[23]]);
    if !p1.is_finite() || (p1 - bounds_origin[1]).abs() > bounds_limit[1] {
        return Err(misfit(lod, "vertex position", 1));
    }
    let p2 = f32::from_le_bytes([head[24], head[25], head[26], head[27]]);
    if !p2.is_finite() || (p2 - bounds_origin[2]).abs() > bounds_limit[2] {
        return Err(misfit(lod, "vertex position", 2));
    }
    // Bytes 28 on: one pair of 16-bit values per UV set. Sets 0 and 1 are finite half floats. Sets 2 and 3 are read
    // as fixed-width 16-bit pairs with no check: in three composite (gestalt) meshes of the census they hold values
    // that are not finite halves, so their meaning there is not settled.
    for set in 0..checked_uv_sets {
        let off = set
            .checked_mul(4)
            .and_then(|o| VERTEX_BASE_BYTES.checked_add(o))
            .ok_or_else(|| misfit(lod, "vertex UV", set as i64))?;
        let uv_bytes = v
            .get(off..off.checked_add(4).ok_or_else(|| misfit(lod, "vertex UV", set as i64))?)
            .ok_or_else(|| misfit(lod, "vertex UV", set as i64))?;
        let u_bits = u16::from_le_bytes([uv_bytes[0], uv_bytes[1]]);
        let v_bits = u16::from_le_bytes([uv_bytes[2], uv_bytes[3]]);
        if !finite_half(u_bits) || !finite_half(v_bits) {
            return Err(misfit(lod, "vertex UV", set as i64));
        }
    }
    Ok(())
}

/// Validates and decodes one LOD 0 GPU-skin vertex in a single pass, reusing the unpacked tangent Z,
/// position, influences, and checked half-float UV bits without redundant parsing.
#[inline]
fn check_and_decode_lod0_vertex(
    v: &[u8],
    lod: usize,
    map: usize,
    uv_sets: usize,
    bounds_origin: [f32; 3],
    bounds_limit: [f32; 3],
) -> Result<Lod0Vertex, LodCountError> {
    let head = v
        .get(..VERTEX_BASE_BYTES + 4)
        .ok_or_else(|| misfit(lod, "vertex buffer count", v.len() as i64))?;
    let (x, x_square) = packed_vector(head, 0);
    let (z, z_square) = packed_vector(head, 4);
    if !(x_square < PACKED_ZERO_SQ || (PACKED_UNIT_LOW..=PACKED_UNIT_HIGH).contains(&x_square)) {
        return Err(misfit(lod, "vertex packed vector X", (x_square * 1000.0) as i64));
    }
    let tangent_z_zero = z_square < PACKED_ZERO_SQ;
    if !(tangent_z_zero || (PACKED_UNIT_LOW..=PACKED_UNIT_HIGH).contains(&z_square)) {
        return Err(misfit(lod, "vertex packed vector Z", (z_square * 1000.0) as i64));
    }
    let dot = x[0] * z[0] + x[1] * z[1] + x[2] * z[2];
    if dot.abs() > PACKED_RIGHT_ANGLE {
        return Err(misfit(lod, "vertex packed vectors' angle", (dot * 1000.0) as i64));
    }
    if head[3] != 127 && head[3] != 128 {
        return Err(misfit(lod, "vertex byte 3", i64::from(head[3])));
    }
    if head[7] != 0 && head[7] != 255 {
        return Err(misfit(lod, "vertex byte 7", i64::from(head[7])));
    }
    let bone_indices = [head[8], head[9], head[10], head[11]];
    let bone_weights = [head[12], head[13], head[14], head[15]];
    let total = u32::from(bone_weights[0])
        + u32::from(bone_weights[1])
        + u32::from(bone_weights[2])
        + u32::from(bone_weights[3]);
    if total != 255 {
        return Err(misfit(lod, "vertex weight total", i64::from(total)));
    }
    for k in 0..4 {
        if bone_weights[k] > 0 && usize::from(bone_indices[k]) >= map {
            return Err(misfit(lod, "vertex bone index", i64::from(bone_indices[k])));
        }
    }
    let p0 = f32::from_le_bytes([head[16], head[17], head[18], head[19]]);
    if !p0.is_finite() || (p0 - bounds_origin[0]).abs() > bounds_limit[0] {
        return Err(misfit(lod, "vertex position", 0));
    }
    let p1 = f32::from_le_bytes([head[20], head[21], head[22], head[23]]);
    if !p1.is_finite() || (p1 - bounds_origin[1]).abs() > bounds_limit[1] {
        return Err(misfit(lod, "vertex position", 1));
    }
    let p2 = f32::from_le_bytes([head[24], head[25], head[26], head[27]]);
    if !p2.is_finite() || (p2 - bounds_origin[2]).abs() > bounds_limit[2] {
        return Err(misfit(lod, "vertex position", 2));
    }
    let u0_bits = u16::from_le_bytes([head[28], head[29]]);
    let v0_bits = u16::from_le_bytes([head[30], head[31]]);
    if !finite_half(u0_bits) || !finite_half(v0_bits) {
        return Err(misfit(lod, "vertex UV", 0));
    }
    let uv0 = [decode_half_finite(u0_bits), decode_half_finite(v0_bits)];
    let uv1 = if uv_sets >= 2 {
        let uv1_bytes = v
            .get(VERTEX_BASE_BYTES + 4..VERTEX_BASE_BYTES + 8)
            .ok_or_else(|| misfit(lod, "vertex UV", 1))?;
        let u1_bits = u16::from_le_bytes([uv1_bytes[0], uv1_bytes[1]]);
        let v1_bits = u16::from_le_bytes([uv1_bytes[2], uv1_bytes[3]]);
        if !finite_half(u1_bits) || !finite_half(v1_bits) {
            return Err(misfit(lod, "vertex UV", 1));
        }
        [decode_half_finite(u1_bits), decode_half_finite(v1_bits)]
    } else {
        uv0
    };
    Ok(Lod0Vertex {
        tangent_z: z,
        tangent_z_zero,
        bone_indices,
        bone_weights,
        position: [p0, p1, p2],
        uv0,
        uv1,
    })
}

/// One LOD model (module documentation, "The LOD models"). When `capture` is true, retains the decoded sections,
/// indices, chunks (including `bone_map`), and per-vertex fields for LOD 0 conversion.
fn read_model(
    r: &mut Reader<'_>,
    lod: usize,
    prefix: &SkeletalLods,
    vertex_colors: bool,
    capture: bool,
) -> Result<(LodModel, Option<CapturedLod0>), LodCountError> {
    // 1. The sections: (chunk, first index, triangles) kept for the span checks after the chunks.
    let sections = count(r, SECTION_BYTES)?;
    if sections == 0 {
        return Err(misfit(lod, "section count", 0));
    }
    let section_total = sections
        .checked_mul(SECTION_BYTES)
        .ok_or_else(|| misfit(lod, "section count", sections as i64))?;
    let section_bytes = r.take(section_total)?;
    let mut triangles = 0usize;
    let mut spans = Vec::new();
    spans
        .try_reserve_exact(sections)
        .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    let mut captured_sections = Vec::new();
    if capture {
        captured_sections
            .try_reserve_exact(sections)
            .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    }
    for s in section_bytes.chunks_exact(SECTION_BYTES) {
        // The material index is not checked: a placeholder cube in the census holds 255 against one material.
        let material_index = u16::from_le_bytes([s[0], s[1]]);
        let chunk_u16 = u16::from_le_bytes([s[2], s[3]]);
        let chunk = usize::from(chunk_u16);
        let first = u32::from_le_bytes([s[4], s[5], s[6], s[7]]) as usize;
        let tris = u32::from_le_bytes([s[8], s[9], s[10], s[11]]) as usize;
        triangles = triangles.checked_add(tris).ok_or(misfit(lod, "section triangle count", tris as i64))?;
        let sort = s[12];
        spans.push((chunk, first, tris));
        if capture {
            captured_sections.push(Lod0Section {
                material_index,
                chunk_index: chunk_u16,
                first_index: first,
                triangle_count: tris,
                sort,
            });
        }
    }
    // 2. The index buffer, every index decoded (into `Vec<u32>` when capturing LOD 0; validated directly
    // from the zero-copy byte slice otherwise).
    let access = r.u32()?;
    if access > 1 {
        return Err(misfit(lod, "index CPU-access word", i64::from(access)));
    }
    let width = byte(r)?;
    if width != 2 && width != 4 {
        return Err(misfit(lod, "index width", i64::from(width)));
    }
    let stride = r.u32()?;
    if stride != u32::from(width) {
        return Err(misfit(lod, "index stride", i64::from(stride)));
    }
    let width_usize = usize::from(width);
    let count_of_indices = count(r, width_usize)?;
    if Some(count_of_indices) != triangles.checked_mul(3) {
        return Err(misfit(lod, "index count", count_of_indices as i64));
    }
    let index_total = count_of_indices
        .checked_mul(width_usize)
        .ok_or_else(|| misfit(lod, "index count", count_of_indices as i64))?;
    let index_bytes = r.take(index_total)?;
    let mut captured_indices = Vec::new();
    if capture {
        captured_indices
            .try_reserve_exact(count_of_indices)
            .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    }
    if capture {
        if width == 2 {
            for b in index_bytes.chunks_exact(2) {
                captured_indices.push(u32::from(u16::from_le_bytes([b[0], b[1]])));
            }
        } else {
            for b in index_bytes.chunks_exact(4) {
                captured_indices.push(u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
            }
        }
    }
    // 3. The active bones.
    let active = count(r, 2)?;
    let active_total = active
        .checked_mul(2)
        .ok_or_else(|| misfit(lod, "active bone count", active as i64))?;
    let active_bytes = r.take(active_total)?;
    for b in active_bytes.chunks_exact(2) {
        bone(u16::from_le_bytes([b[0], b[1]]), lod, prefix, "active bone")?;
    }
    // 4. The chunks, each starting where the one before ends: (first vertex, vertex count, bone map length).
    let chunk_count = count(r, CHUNK_MIN_BYTES)?;
    let mut chunks = Vec::with_capacity(chunk_count);
    let mut captured_chunks = if capture { Vec::with_capacity(chunk_count) } else { Vec::new() };
    let mut vertices = 0usize;
    for _ in 0..chunk_count {
        let first = r.u32()? as usize;
        if first != vertices {
            return Err(misfit(lod, "chunk first vertex", first as i64));
        }
        for field in ["chunk rigid vertex array", "chunk soft vertex array"] {
            let n = r.i32()?;
            if n != 0 {
                return Err(misfit(lod, field, i64::from(n)));
            }
        }
        let map = count(r, 2)?;
        let map_total = map
            .checked_mul(2)
            .ok_or_else(|| misfit(lod, "chunk bone map count", map as i64))?;
        let map_bytes = r.take(map_total)?;
        let mut bone_map = Vec::new();
        if capture {
            bone_map
                .try_reserve_exact(map)
                .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
        }
        for b in map_bytes.chunks_exact(2) {
            let entry = u16::from_le_bytes([b[0], b[1]]);
            bone(entry, lod, prefix, "chunk bone map entry")?;
            if capture {
                bone_map.push(entry);
            }
        }
        let mut own = 0usize;
        for field in ["chunk rigid vertex count", "chunk soft vertex count"] {
            let n = r.i32()?;
            let n = usize::try_from(n).map_err(|_| misfit(lod, field, i64::from(n)))?;
            own = own.checked_add(n).ok_or(misfit(lod, field, n as i64))?;
        }
        vertices = vertices.checked_add(own).ok_or(misfit(lod, "chunk vertex count", own as i64))?;
        let influences = r.i32()?;
        if !(1..=4).contains(&influences) {
            return Err(misfit(lod, "chunk influence count", i64::from(influences)));
        }
        chunks.push((first, own, map));
        if capture {
            captured_chunks.push(Lod0Chunk {
                first_vertex: first,
                vertex_count: own,
                bone_map,
            });
        }
    }
    // The sections against the index buffer and the chunks (review r1 of #673, item 3): each span fits the index
    // buffer, with checked arithmetic, and every index it covers names a vertex of the section's own chunk.
    let mut prev_span_end = 0usize;
    let mut spans_partition_all = true;
    for &(chunk, first, tris) in &spans {
        let Some(&(chunk_first, chunk_vertices, _)) = chunks.get(chunk) else {
            return Err(misfit(lod, "section chunk", chunk as i64));
        };
        let end = tris.checked_mul(3).and_then(|n| first.checked_add(n)).filter(|&e| e <= count_of_indices);
        let Some(end) = end else {
            return Err(misfit(lod, "section index span", first as i64));
        };
        if capture {
            let span = captured_indices
                .get(first..end)
                .ok_or_else(|| misfit(lod, "section index span", first as i64))?;
            for &raw in span {
                let i = usize::try_from(raw).map_err(|_| misfit(lod, "section index", i64::from(raw)))?;
                if i < chunk_first || i - chunk_first >= chunk_vertices {
                    return Err(misfit(lod, "section index", i as i64));
                }
            }
        } else if width == 2 {
            let byte_start = first.checked_mul(2).ok_or_else(|| misfit(lod, "section index span", first as i64))?;
            let byte_end = end.checked_mul(2).ok_or_else(|| misfit(lod, "section index span", first as i64))?;
            let span = index_bytes
                .get(byte_start..byte_end)
                .ok_or_else(|| misfit(lod, "section index span", first as i64))?;
            for b in span.chunks_exact(2) {
                let i = usize::from(u16::from_le_bytes([b[0], b[1]]));
                if i < chunk_first || i - chunk_first >= chunk_vertices {
                    return Err(misfit(lod, "section index", i as i64));
                }
            }
        } else {
            let byte_start = first.checked_mul(4).ok_or_else(|| misfit(lod, "section index span", first as i64))?;
            let byte_end = end.checked_mul(4).ok_or_else(|| misfit(lod, "section index span", first as i64))?;
            let span = index_bytes
                .get(byte_start..byte_end)
                .ok_or_else(|| misfit(lod, "section index span", first as i64))?;
            for b in span.chunks_exact(4) {
                let raw = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                let i = usize::try_from(raw).map_err(|_| misfit(lod, "section index", i64::from(raw)))?;
                if i < chunk_first || i - chunk_first >= chunk_vertices {
                    return Err(misfit(lod, "section index", i as i64));
                }
            }
        }
        if first == prev_span_end {
            prev_span_end = end;
        } else {
            spans_partition_all = false;
        }
    }
    // Every index inside a validated chunk span already satisfies `i < chunk_first + chunk_vertices <= vertices`,
    // so the whole-buffer vertex-range sweep is only needed when section spans do not partition `0..count_of_indices`.
    if !(spans_partition_all && prev_span_end == count_of_indices) {
        if capture {
            if let Some(&i) = captured_indices.iter().find(|&&i| (i as usize) >= vertices) {
                return Err(misfit(lod, "index", i64::from(i)));
            }
        } else if width == 2 {
            for b in index_bytes.chunks_exact(2) {
                let i = usize::from(u16::from_le_bytes([b[0], b[1]]));
                if i >= vertices {
                    return Err(misfit(lod, "index", i as i64));
                }
            }
        } else {
            for b in index_bytes.chunks_exact(4) {
                let i = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize;
                if i >= vertices {
                    return Err(misfit(lod, "index", i as i64));
                }
            }
        }
    }
    // 5. An unidentified word (not checked), then the vertex count.
    r.u32()?;
    let stated = r.u32()? as usize;
    if stated != vertices {
        return Err(misfit(lod, "vertex count", stated as i64));
    }
    // 6. The required bones, one byte each.
    let required = count(r, 1)?;
    let req_bytes = r.take(required)?;
    for &b in req_bytes {
        bone(u16::from(b), lod, prefix, "required bone")?;
    }
    // 7. A bulk-data block: flags, element count, size, and its own position in the package. It must be empty (the
    // only state seen): its elements are not decoded (review r1 of #673, item 2).
    let flags = r.u32()?;
    if flags != 0 {
        return Err(misfit(lod, "bulk flags", i64::from(flags)));
    }
    let elements = r.i32()?;
    if elements != 0 {
        return Err(misfit(lod, "bulk element count", i64::from(elements)));
    }
    let size = r.i32()?;
    if size != 0 {
        return Err(misfit(lod, "bulk size", i64::from(size)));
    }
    let at = r.u32()? as usize;
    if at != r.pos() {
        return Err(misfit(lod, "bulk position", at as i64));
    }
    // 8. The vertex buffer.
    let uv_sets = r.u32()? as usize;
    let again = r.u32()? as usize;
    if !(1..=4).contains(&uv_sets) || again != uv_sets {
        return Err(misfit(lod, "UV set count", again as i64));
    }
    let full_uvs = r.u32()?;
    if full_uvs != 0 {
        return Err(misfit(lod, "full-precision UV flag", i64::from(full_uvs)));
    }
    let packed = r.u32()?;
    if packed > 1 {
        return Err(misfit(lod, "packed-position flag", i64::from(packed)));
    }
    for _ in 0..6 {
        real(r)?;
    }
    let stride = r.u32()? as usize;
    if stride != VERTEX_BASE_BYTES + 4 * uv_sets {
        return Err(misfit(lod, "vertex stride", stride as i64));
    }
    let buffered = count(r, stride)?;
    if buffered != vertices {
        return Err(misfit(lod, "vertex buffer count", buffered as i64));
    }
    // Each vertex decoded field by field (fitted, UNVERIFIED meanings; reviews r1 and r2 of #673): module
    // documentation, item 8.
    let vertex_total = vertices
        .checked_mul(stride)
        .ok_or_else(|| misfit(lod, "vertex buffer count", vertices as i64))?;
    let vertex_bytes = r.take(vertex_total)?;
    let bounds_origin = prefix.bounds_origin;
    let bounds_extent = prefix.bounds_extent;
    let bounds_slack = 1e-3 * 1.0f32.max(bounds_extent[0]).max(bounds_extent[1]).max(bounds_extent[2]);
    let bounds_limit = [
        bounds_extent[0] + bounds_slack,
        bounds_extent[1] + bounds_slack,
        bounds_extent[2] + bounds_slack,
    ];
    let checked_uv_sets = uv_sets.min(CHECKED_UV_SETS);
    let mut captured_vertices = Vec::new();
    if capture {
        captured_vertices
            .try_reserve_exact(vertices)
            .map_err(|_| LodCountError::Asset(AssetError::ArrayPastPayload))?;
    }
    let mut remaining_vertices = vertex_bytes;
    if capture {
        for &(_, own, map) in &chunks {
            let chunk_bytes = own
                .checked_mul(stride)
                .ok_or_else(|| misfit(lod, "chunk vertex count", own as i64))?;
            let (chunk_slice, rest) = remaining_vertices
                .split_at_checked(chunk_bytes)
                .ok_or_else(|| misfit(lod, "chunk vertex count", own as i64))?;
            remaining_vertices = rest;
            for vertex in chunk_slice.chunks_exact(stride) {
                captured_vertices.push(check_and_decode_lod0_vertex(
                    vertex,
                    lod,
                    map,
                    uv_sets,
                    bounds_origin,
                    bounds_limit,
                )?);
            }
        }
    } else {
        for &(_, own, map) in &chunks {
            let chunk_bytes = own
                .checked_mul(stride)
                .ok_or_else(|| misfit(lod, "chunk vertex count", own as i64))?;
            let (chunk_slice, rest) = remaining_vertices
                .split_at_checked(chunk_bytes)
                .ok_or_else(|| misfit(lod, "chunk vertex count", own as i64))?;
            remaining_vertices = rest;
            for vertex in chunk_slice.chunks_exact(stride) {
                check_vertex(vertex, lod, map, checked_uv_sets, bounds_origin, bounds_limit)?;
            }
        }
    }
    // 9. The colour buffer, when the mesh's tag says it has one: one 4-byte colour per vertex, each read as a
    // fixed-width value (every 4-byte value is a colour, so the stride and count checks are the checks).
    if vertex_colors {
        let stride = r.u32()?;
        let colours = count(r, 4)?;
        if stride != 4 || colours != vertices {
            return Err(misfit(lod, "colour buffer count", colours as i64));
        }
        let colour_bytes = colours
            .checked_mul(4)
            .ok_or_else(|| misfit(lod, "colour buffer count", colours as i64))?;
        r.skip(colour_bytes)?;
    }
    // 10. The trailing count.
    let trailing = r.i32()?;
    if trailing != 0 {
        return Err(LodCountError::TrailingArray { lod, count: trailing });
    }
    let captured = capture.then_some(CapturedLod0 {
        sections: captured_sections,
        indices: captured_indices,
        chunks: captured_chunks,
        vertices: captured_vertices,
    });
    Ok((
        LodModel { sections, triangles, chunks: chunk_count, vertices, uv_sets, vertex_colors, trailing: 0 },
        captured,
    ))
}

/// One socket decoded from a `SkeletalMesh` export's tagged `Sockets` array (`Engine.SkeletalMeshSocket`).
///
/// Omitted fields default to UE3 engine defaults (`relative_location = [0.0; 3]`,
/// `relative_rotation = Rotator::default()`, `relative_scale = [1.0; 3]`), matching `tools/gestalt_sockets.py`.
/// **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletalSocket {
    pub socket_name: String,
    pub bone_name: String,
    pub relative_location: [f32; 3],
    pub relative_rotation: Rotator,
    pub relative_scale: [f32; 3],
}

impl SkeletalSocket {
    pub fn new(
        socket_name: impl Into<String>,
        bone_name: impl Into<String>,
        relative_location: [f32; 3],
        relative_rotation: Rotator,
        relative_scale: [f32; 3],
    ) -> Self {
        SkeletalSocket {
            socket_name: socket_name.into(),
            bone_name: bone_name.into(),
            relative_location,
            relative_rotation,
            relative_scale,
        }
    }
}

/// One decoded LOD 0 section record (fitted from the census; **UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lod0Section {
    pub material_index: u16,
    pub chunk_index: u16,
    pub first_index: usize,
    pub triangle_count: usize,
    pub sort: u8,
}

/// One decoded LOD 0 skinning chunk and its local-to-skeleton bone map (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lod0Chunk {
    pub first_vertex: usize,
    pub vertex_count: usize,
    pub bone_map: Vec<u16>,
}

/// One decoded LOD 0 GPU-skin vertex (**UNVERIFIED** in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lod0Vertex {
    /// Unpacked tangent-basis Z vector (`b / 127.5 - 1`).
    pub tangent_z: [f32; 3],
    /// True when the packed tangent-basis Z vector was shorter than `PACKED_ZERO`.
    pub tangent_z_zero: bool,
    /// Four chunk-local bone indices.
    pub bone_indices: [u8; 4],
    /// Four 8-bit weights (sum to 255 in every validated vertex).
    pub bone_weights: [u8; 4],
    /// Bind-pose position in game uu.
    pub position: [f32; 3],
    /// UV set 0 decoded from IEEE-754 binary16 halves.
    pub uv0: [f32; 2],
    /// UV set 1 decoded from IEEE-754 binary16 halves when `uv_sets >= 2`, else equal to `uv0`.
    pub uv1: [f32; 2],
}

struct CapturedLod0 {
    sections: Vec<Lod0Section>,
    indices: Vec<u32>,
    chunks: Vec<Lod0Chunk>,
    vertices: Vec<Lod0Vertex>,
}

/// Full LOD 0 geometry, material references, reference skeleton, and sockets decoded from a `SkeletalMesh` export.
///
/// Every structural oracle of [`read_lod_models`] has held before this value is returned. All fitted field meanings
/// remain **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedLod0 {
    pub prefix: SkeletalLods,
    pub material_refs: Vec<i32>,
    pub skeleton: Vec<RefBone>,
    pub sections: Vec<Lod0Section>,
    pub indices: Vec<u32>,
    pub chunks: Vec<Lod0Chunk>,
    pub vertices: Vec<Lod0Vertex>,
    pub sockets: Vec<SkeletalSocket>,
}

/// A native LOD 0 `SkeletalMesh` decoded directly from an 832/46 `.upk` package without UModel `.psk`/`.gltf` exports.
///
/// Bone rotations come directly from [`RefBone::rotation`] (unit-normalized, no non-root conjugation; equal bone for
/// bone to `.psk` across 106/106 census meshes / 1,398 bones, decision 2026-11-25-27). Triangle indices remain in
/// native UE3 order (matching `skeletal::read_psk`'s unmirrored game order). Every decoded rule remains
/// **UNVERIFIED** in the running game.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NativeSkeletalMesh {
    pub mesh: SkeletalMesh,
    /// Per-vertex unit normals (1:1 with `mesh.vertices`), unpacked from LOD 0 tangent-basis Z or computed from UE3
    /// face normals when a packed tangent-basis Z is zero.
    pub normals: Vec<[f32; 3]>,
    /// Full `Package.Group.Object` material paths resolved from the mesh's native material table (`"None"` for null
    /// slots).
    pub material_paths: Vec<String>,
    /// Sockets decoded from the export's tagged `Sockets` array (`Engine.SkeletalMeshSocket`).
    pub sockets: Vec<SkeletalSocket>,
    /// Native prefix bounds origin (game uu).
    pub bounds_origin: [f32; 3],
    /// Native prefix bounds half-extent (game uu).
    pub bounds_extent: [f32; 3],
}

impl NativeSkeletalMesh {
    pub fn new(
        mesh: SkeletalMesh,
        normals: Vec<[f32; 3]>,
        material_paths: Vec<String>,
        sockets: Vec<SkeletalSocket>,
        bounds_origin: [f32; 3],
        bounds_extent: [f32; 3],
    ) -> Self {
        NativeSkeletalMesh {
            mesh,
            normals,
            material_paths,
            sockets,
            bounds_origin,
            bounds_extent,
        }
    }

    /// Finds the first socket matching `name` (ASCII case-insensitive).
    pub fn socket(&self, name: &str) -> Option<&SkeletalSocket> {
        self.sockets.iter().find(|s| s.socket_name.eq_ignore_ascii_case(name))
    }
}

/// Reads export `export_index` to its end (enforcing all structural oracles of [`read_lod_models`]) and retains its
/// LOD 0 geometry, material refs, reference skeleton, and `Sockets`. **UNVERIFIED** in the running game.
pub fn read_lod0(
    package: &Package,
    export_index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<DecodedLod0, LodCountError> {
    match read_export_full(package, export_index, property_offset, typer, true)? {
        ExportReadResult::Lod0(decoded) => Ok(decoded),
        ExportReadResult::Models(_) => Err(misfit(0, "LOD 0 model", 0)),
    }
}

/// Decodes a `SkeletalMesh` export's LOD 0 directly into a [`NativeSkeletalMesh`] using the standard UE3 property
/// offset ([`SKELETAL_MESH_PROPERTY_OFFSET`] = 4). **UNVERIFIED** in the running game.
pub fn lod0_to_skeletal_mesh(package: &Package, export_index: i32) -> Result<NativeSkeletalMesh, LodCountError> {
    lod0_to_skeletal_mesh_with_offset(package, export_index, SKELETAL_MESH_PROPERTY_OFFSET, &props::NoArrayTypes)
}

/// Decodes a `SkeletalMesh` export's LOD 0 into a [`NativeSkeletalMesh`] with a caller-supplied property offset and
/// array typer. **UNVERIFIED** in the running game.
pub fn lod0_to_skeletal_mesh_with_offset(
    package: &Package,
    export_index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<NativeSkeletalMesh, LodCountError> {
    let decoded = read_lod0(package, export_index, property_offset, typer)?;
    into_skeletal_mesh(package, decoded)
}

/// Converts an owned [`DecodedLod0`] into a [`NativeSkeletalMesh`] without cloning bone names, indices, or sockets.
fn into_skeletal_mesh(package: &Package, decoded: DecodedLod0) -> Result<NativeSkeletalMesh, LodCountError> {
    if decoded.skeleton.is_empty() {
        return Err(LodCountError::Asset(AssetError::NegativeCount));
    }
    let material_paths = resolve_material_paths(package, &decoded.material_refs)?;
    let mut bones = Vec::with_capacity(decoded.skeleton.len());
    for (bone_idx, b) in decoded.skeleton.into_iter().enumerate() {
        if !b.rotation.iter().all(|c| c.is_finite()) || !b.position.iter().all(|c| c.is_finite()) {
            return Err(LodCountError::NonFinite { bone: bone_idx });
        }
        let rot = normalize_quat(b.rotation).ok_or(LodCountError::NotUnit { bone: bone_idx })?;
        bones.push(Bone::new(b.name, b.parent, BoneTransform::new(rot, b.position)));
    }
    let (vertices, normals, sections) = build_skeletal_mesh_geometry(
        &decoded.chunks,
        &decoded.vertices,
        &decoded.indices,
        &decoded.sections,
        bones.len(),
    )?;
    let mesh = SkeletalMesh::new(
        bones,
        vertices,
        decoded.indices,
        sections,
        material_paths.clone(),
    );
    Ok(NativeSkeletalMesh {
        mesh,
        normals,
        material_paths,
        sockets: decoded.sockets,
        bounds_origin: decoded.prefix.bounds_origin,
        bounds_extent: decoded.prefix.bounds_extent,
    })
}

/// Converts a validated [`DecodedLod0`] into a [`NativeSkeletalMesh`], resolving material paths from `package`,
/// mapping per-chunk vertex bone indices into skeleton bone indices, normalizing bone quaternions and 4-bone weights,
/// unpacking UV set 0 and tangent-basis Z normals (with UE3 face-normal fallback for zero packed normals), and
/// preserving UE3 triangle winding. **UNVERIFIED** in the running game.
pub fn to_skeletal_mesh(package: &Package, decoded: &DecodedLod0) -> Result<NativeSkeletalMesh, LodCountError> {
    if decoded.skeleton.is_empty() {
        return Err(LodCountError::Asset(AssetError::NegativeCount));
    }
    let material_paths = resolve_material_paths(package, &decoded.material_refs)?;

    // RefBone.rotation already matches ow_assets::skeletal::BoneTransform.rotation directly across all 106 census
    // meshes (1,398 bones, decision 2026-11-25-27); only unit-normalize for clean f32 length.
    let mut bones = Vec::with_capacity(decoded.skeleton.len());
    for (bone_idx, b) in decoded.skeleton.iter().enumerate() {
        if !b.rotation.iter().all(|c| c.is_finite()) || !b.position.iter().all(|c| c.is_finite()) {
            return Err(LodCountError::NonFinite { bone: bone_idx });
        }
        let rot = normalize_quat(b.rotation).ok_or(LodCountError::NotUnit { bone: bone_idx })?;
        bones.push(Bone::new(
            b.name.clone(),
            b.parent,
            BoneTransform::new(rot, b.position),
        ));
    }

    let (vertices, normals, sections) = build_skeletal_mesh_geometry(
        &decoded.chunks,
        &decoded.vertices,
        &decoded.indices,
        &decoded.sections,
        bones.len(),
    )?;

    let mesh = SkeletalMesh::new(
        bones,
        vertices,
        decoded.indices.clone(),
        sections,
        material_paths.clone(),
    );
    Ok(NativeSkeletalMesh {
        mesh,
        normals,
        material_paths,
        sockets: decoded.sockets.clone(),
        bounds_origin: decoded.prefix.bounds_origin,
        bounds_extent: decoded.prefix.bounds_extent,
    })
}

fn resolve_material_paths(package: &Package, material_refs: &[i32]) -> Result<Vec<String>, LodCountError> {
    let mut material_paths = Vec::with_capacity(material_refs.len());
    for &mat_ref in material_refs {
        if mat_ref != 0 {
            material_paths.push(package.path_of(mat_ref)?);
        } else {
            material_paths.push(String::from("None"));
        }
    }
    Ok(material_paths)
}

#[allow(clippy::type_complexity)]
fn build_skeletal_mesh_geometry(
    chunks: &[Lod0Chunk],
    decoded_vertices: &[Lod0Vertex],
    indices: &[u32],
    decoded_sections: &[Lod0Section],
    bones_len: usize,
) -> Result<(Vec<SkinVertex>, Vec<[f32; 3]>, Vec<SkinSection>), LodCountError> {
    // Validate chunk coverage and build SkinVertices + unpacked normals.
    let vertex_count = decoded_vertices.len();
    let mut covered = 0usize;
    let mut vertices = Vec::with_capacity(vertex_count);
    let mut normals = Vec::with_capacity(vertex_count);
    // Lazily allocated only if at least one vertex has a zero/non-normalizable packed tangent Z.
    let mut zero_normal_flags: Vec<bool> = Vec::new();

    for chunk in chunks {
        if chunk.first_vertex != covered {
            return Err(misfit(0, "chunk first vertex", chunk.first_vertex as i64));
        }
        let chunk_end = chunk
            .first_vertex
            .checked_add(chunk.vertex_count)
            .filter(|&e| e <= vertex_count)
            .ok_or_else(|| misfit(0, "chunk vertex count", chunk.vertex_count as i64))?;
        let bone_map = chunk.bone_map.as_slice();
        let bone_map_all_valid = bone_map.iter().all(|&b| usize::from(b) < bones_len);
        let chunk_slice = decoded_vertices
            .get(chunk.first_vertex..chunk_end)
            .ok_or_else(|| misfit(0, "chunk vertex count", chunk.vertex_count as i64))?;
        for (vi, v) in chunk_slice
            .iter()
            .enumerate()
            .map(|(offset, v)| (chunk.first_vertex + offset, v))
        {
            if !(v.position[0].is_finite() && v.position[1].is_finite() && v.position[2].is_finite()) {
                return Err(misfit(0, "vertex position", vi as i64));
            }
            if !(v.uv0[0].is_finite() && v.uv0[1].is_finite()) {
                return Err(misfit(0, "vertex UV", 0));
            }
            if !(v.uv1[0].is_finite() && v.uv1[1].is_finite()) {
                return Err(misfit(0, "vertex UV", 1));
            }
            let bw = v.bone_weights;
            let bi = v.bone_indices;
            let total_u32 = u32::from(bw[0]) + u32::from(bw[1]) + u32::from(bw[2]) + u32::from(bw[3]);
            if total_u32 == 0 {
                return Err(misfit(0, "vertex weight total", 0));
            }
            let influences = if bw[0] == 255 && total_u32 == 255 {
                let &skel_u16 = bone_map
                    .get(usize::from(bi[0]))
                    .ok_or_else(|| misfit(0, "vertex bone index", i64::from(bi[0])))?;
                let skel_bone = usize::from(skel_u16);
                if !bone_map_all_valid && skel_bone >= bones_len {
                    return Err(misfit(0, "chunk bone map entry", i64::from(skel_u16)));
                }
                vec![Influence::new(skel_bone, WEIGHT_255_LUT[255])]
            } else {
                let mut stack_infs = [Influence::new(0, 0.0); MAX_INFLUENCES];
                let mut inf_len = 0usize;
                let exact_255 = total_u32 == 255;
                let inv_total = if exact_255 { 0.0 } else { 1.0f64 / f64::from(total_u32) };
                for k in 0..MAX_INFLUENCES {
                    let raw_w = bw[k];
                    if raw_w == 0 {
                        continue;
                    }
                    let &skel_u16 = bone_map
                        .get(usize::from(bi[k]))
                        .ok_or_else(|| misfit(0, "vertex bone index", i64::from(bi[k])))?;
                    let skel_bone = usize::from(skel_u16);
                    if !bone_map_all_valid && skel_bone >= bones_len {
                        return Err(misfit(0, "chunk bone map entry", i64::from(skel_u16)));
                    }
                    let w = if exact_255 {
                        WEIGHT_255_LUT[usize::from(raw_w)]
                    } else {
                        (f64::from(raw_w) * inv_total) as f32
                    };
                    let mut merged = false;
                    for existing in &mut stack_infs[..inf_len] {
                        if existing.bone == skel_bone {
                            existing.weight += w;
                            merged = true;
                            break;
                        }
                    }
                    if !merged {
                        stack_infs[inf_len] = Influence::new(skel_bone, w);
                        inf_len += 1;
                    }
                }
                stack_infs[..inf_len].to_vec()
            };
            vertices.push(SkinVertex::new(v.position, v.uv0, vi, influences).with_uv1(v.uv1));

            if v.tangent_z_zero {
                if zero_normal_flags.is_empty() {
                    zero_normal_flags.resize(vertex_count, false);
                }
                zero_normal_flags[vi] = true;
                normals.push([0.0, 0.0, 0.0]);
            } else if let Some(unit) = normalize_vec3(v.tangent_z) {
                normals.push(unit);
            } else {
                if zero_normal_flags.is_empty() {
                    zero_normal_flags.resize(vertex_count, false);
                }
                zero_normal_flags[vi] = true;
                normals.push([0.0, 0.0, 0.0]);
            }
        }
        covered = chunk_end;
    }
    if covered != vertex_count {
        return Err(misfit(0, "vertex buffer count", vertex_count as i64));
    }

    if indices.len() % 3 != 0 {
        return Err(misfit(0, "index count", indices.len() as i64));
    }
    for &idx in indices {
        if (idx as usize) >= vertex_count {
            return Err(misfit(0, "index", i64::from(idx)));
        }
    }

    let mut sections = Vec::with_capacity(decoded_sections.len());
    for s in decoded_sections {
        let end = s
            .triangle_count
            .checked_mul(3)
            .and_then(|n| s.first_index.checked_add(n))
            .filter(|&e| e <= indices.len())
            .ok_or_else(|| misfit(0, "section index span", s.first_index as i64))?;
        let _ = end;
        sections.push(SkinSection::new(
            usize::from(s.material_index),
            s.first_index,
            s.triangle_count,
        ));
    }

    // Native UE3 LOD 0 indices are already in game winding order (no corner swap; ActorX .psk only swaps corners to
    // undo UModel's Y-mirror export). Fill any zero packed normals using UE3 outward face normals (-(e1 x e2)).
    if !zero_normal_flags.is_empty() {
        fill_zero_normals(&vertices, indices, &zero_normal_flags, &mut normals);
    }

    Ok((vertices, normals, sections))
}

/// Decodes an IEEE-754 binary16 half-float whose exponent has already been verified finite (`bits & 0x7C00 != 0x7C00`).
/// Bit-for-bit identical to [`decode_half`] for every finite half-float, with no float library calls (rule N3).
#[inline]
fn decode_half_finite(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exp = u32::from((bits >> 10) & 31);
    let mant = u32::from(bits & 1023);
    if exp != 0 {
        f32::from_bits(sign | ((exp + 112) << 23) | (mant << 13))
    } else if mant == 0 {
        f32::from_bits(sign)
    } else {
        let mag = (mant as f32) * power_of_two(-24);
        f32::from_bits(sign | mag.to_bits())
    }
}

/// Decodes an IEEE-754 binary16 half-float (matching `crate::mesh::half`, no float library calls: rule N3).
#[cfg(test)]
fn decode_half(bits: u16) -> Result<f32, AssetError> {
    check(finite_half(bits), AssetError::NonFiniteHalf)?;
    Ok(decode_half_finite(bits))
}

/// Exact `2^e` for `e` in `-24..=5`, built from IEEE-754 float bits.
fn power_of_two(e: i32) -> f32 {
    f32::from_bits(((e + 127) as u32) << 23)
}

/// Unit-normalizes a quaternion using `ow_core::num::sqrt_f64` (rule N3).
fn normalize_quat(q: [f32; 4]) -> Option<[f32; 4]> {
    let sq = f64::from(q[0]) * f64::from(q[0])
        + f64::from(q[1]) * f64::from(q[1])
        + f64::from(q[2]) * f64::from(q[2])
        + f64::from(q[3]) * f64::from(q[3]);
    let len = sqrt_f64(sq);
    if len > 0.0 && len.is_finite() {
        let out = [
            (f64::from(q[0]) / len) as f32,
            (f64::from(q[1]) / len) as f32,
            (f64::from(q[2]) / len) as f32,
            (f64::from(q[3]) / len) as f32,
        ];
        out.iter().all(|c| c.is_finite()).then_some(out)
    } else {
        None
    }
}

/// Unit-normalizes a 3-vector using `ow_core::num::sqrt_f64` (rule N3).
fn normalize_vec3(v: [f32; 3]) -> Option<[f32; 3]> {
    if !v.iter().all(|c| c.is_finite()) {
        return None;
    }
    let sq = f64::from(v[0]) * f64::from(v[0])
        + f64::from(v[1]) * f64::from(v[1])
        + f64::from(v[2]) * f64::from(v[2]);
    let len = sqrt_f64(sq);
    if len > 0.0 && len.is_finite() {
        let out = [
            (f64::from(v[0]) / len) as f32,
            (f64::from(v[1]) / len) as f32,
            (f64::from(v[2]) / len) as f32,
        ];
        out.iter().all(|c| c.is_finite()).then_some(out)
    } else {
        None
    }
}

/// Computes area-weighted outward face normals in UE3 winding (`-(e1 x e2)`, matching `ow-host::anim::gpu::bind_normals`)
/// for vertices whose packed tangent-basis Z vector was zero. Falls back to `[0.0, 0.0, 1.0]` for isolated or
/// degenerate vertices.
fn fill_zero_normals(
    vertices: &[SkinVertex],
    indices: &[u32],
    zero_flags: &[bool],
    normals: &mut [[f32; 3]],
) {
    let mut accum = vec![[0.0f64; 3]; vertices.len()];
    for tri in indices.chunks_exact(3) {
        let (ia, ib, ic) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if !(zero_flags[ia] || zero_flags[ib] || zero_flags[ic]) {
            continue;
        }
        let pa = vertices[ia].position.map(f64::from);
        let pb = vertices[ib].position.map(f64::from);
        let pc = vertices[ic].position.map(f64::from);
        let e1 = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
        let e2 = [pc[0] - pa[0], pc[1] - pa[1], pc[2] - pa[2]];
        let n = [
            -(e1[1] * e2[2] - e1[2] * e2[1]),
            -(e1[2] * e2[0] - e1[0] * e2[2]),
            -(e1[0] * e2[1] - e1[1] * e2[0]),
        ];
        for i in [ia, ib, ic] {
            if zero_flags[i] {
                accum[i][0] += n[0];
                accum[i][1] += n[1];
                accum[i][2] += n[2];
            }
        }
    }
    for (i, &is_zero) in zero_flags.iter().enumerate() {
        if !is_zero {
            continue;
        }
        let a = accum[i];
        let len = sqrt_f64(a[0] * a[0] + a[1] * a[1] + a[2] * a[2]);
        if len > 0.0 && len.is_finite() {
            let unit = [(a[0] / len) as f32, (a[1] / len) as f32, (a[2] / len) as f32];
            normals[i] = if unit.iter().all(|c| c.is_finite()) { unit } else { [0.0, 0.0, 1.0] };
        } else {
            normals[i] = [0.0, 0.0, 1.0];
        }
    }
}

/// Decodes each non-null `SkeletalMeshSocket` export referenced by a `SkeletalMesh`'s `Sockets` array.
fn read_sockets(
    package: &Package,
    socket_refs: &[i32],
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<Vec<SkeletalSocket>, LodCountError> {
    let mut out = Vec::with_capacity(socket_refs.len());
    for &sock_ref in socket_refs {
        if sock_ref == 0 {
            continue;
        }
        if sock_ref < 0 {
            return Err(LodCountError::Socket {
                index: sock_ref,
                reason: "socket reference is an import outside this package",
            });
        }
        let cls = class_name(package, sock_ref)?;
        if cls != "SkeletalMeshSocket" {
            return Err(LodCountError::Socket {
                index: sock_ref,
                reason: "referenced export is not a SkeletalMeshSocket",
            });
        }
        let walked = props::read_tagged(package, sock_ref, property_offset, typer).map_err(AssetError::from)?;
        out.push(parse_socket_entries(sock_ref, &walked.entries)?);
    }
    Ok(out)
}

fn parse_socket_entries(index: i32, entries: &[PropEntry]) -> Result<SkeletalSocket, LodCountError> {
    let find = |name: &str| entries.iter().find(|e| e.name.eq_ignore_ascii_case(name) && e.index == 0);
    let socket_name = match find("SocketName") {
        Some(PropEntry { value: PropValue::Name(s), .. }) => s.clone(),
        _ => {
            return Err(LodCountError::Socket {
                index,
                reason: "missing or non-name SocketName",
            });
        }
    };
    let bone_name = match find("BoneName") {
        Some(PropEntry { value: PropValue::Name(s), .. }) => s.clone(),
        _ => {
            return Err(LodCountError::Socket {
                index,
                reason: "missing or non-name BoneName",
            });
        }
    };
    let relative_location = match find("RelativeLocation") {
        None => [0.0, 0.0, 0.0],
        Some(e) => parse_socket_vector(index, &e.value, [0.0, 0.0, 0.0])?,
    };
    let relative_rotation = match find("RelativeRotation") {
        None => Rotator::default(),
        Some(e) => parse_socket_rotator(index, &e.value)?,
    };
    let relative_scale = match find("RelativeScale") {
        None => [1.0, 1.0, 1.0],
        Some(e) => parse_socket_vector(index, &e.value, [1.0, 1.0, 1.0])?,
    };
    Ok(SkeletalSocket {
        socket_name,
        bone_name,
        relative_location,
        relative_rotation,
        relative_scale,
    })
}

fn parse_socket_vector(index: i32, value: &PropValue, default: [f32; 3]) -> Result<[f32; 3], LodCountError> {
    let PropValue::Struct { fields, .. } = value else {
        return Err(LodCountError::Socket {
            index,
            reason: "vector socket property is not a struct",
        });
    };
    let mut out = default;
    for (axis, name) in ["X", "Y", "Z"].iter().enumerate() {
        if let Some(entry) = fields.iter().find(|f| f.name.eq_ignore_ascii_case(name)) {
            match entry.value {
                PropValue::Float(v) if v.is_finite() => out[axis] = v,
                _ => {
                    return Err(LodCountError::Socket {
                        index,
                        reason: "vector socket component is not a finite float",
                    });
                }
            }
        }
    }
    Ok(out)
}

fn parse_socket_rotator(index: i32, value: &PropValue) -> Result<Rotator, LodCountError> {
    let PropValue::Struct { fields, .. } = value else {
        return Err(LodCountError::Socket {
            index,
            reason: "RelativeRotation property is not a struct",
        });
    };
    let mut pitch = 0i32;
    let mut yaw = 0i32;
    let mut roll = 0i32;
    for (name, slot) in [("Pitch", &mut pitch), ("Yaw", &mut yaw), ("Roll", &mut roll)] {
        if let Some(entry) = fields.iter().find(|f| f.name.eq_ignore_ascii_case(name)) {
            match entry.value {
                PropValue::Int(v) => *slot = v,
                _ => {
                    return Err(LodCountError::Socket {
                        index,
                        reason: "RelativeRotation component is not an integer",
                    });
                }
            }
        }
    }
    Ok(Rotator::new(pitch, yaw, roll))
}

// ---------------------------------------------------------------------------------------------------------------
// All-6 Vault Hunter 3rd-person podium mesh extractor (lane WF2; AI-assisted (Antigravity / Gemini 4 Neon))
// ---------------------------------------------------------------------------------------------------------------

/// Static package, skeletal mesh, texture, and idle animation specification for one Borderlands 2
/// Vault Hunter's 3rd-person podium model (**UNVERIFIED** in the running game; package and export
/// paths confirmed from installed cooked packages; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VaultHunterPodiumSpec {
    pub id: VaultHunterId,
    /// Streaming `.upk` package hints containing the 3rd-person body `SkeletalMesh`, body
    /// textures, and 3rd-person `AnimSet`s (checked under `CookedPCConsole` and DLC content roots).
    pub body_package_hints: &'static [&'static str],
    /// Exact full UE3 export path of the 3rd-person body `SkeletalMesh`.
    pub body_mesh_path: &'static str,
    /// Ordered exact UE3 export paths (falling back to case-insensitive leaf substring match) for
    /// the body diffuse `Texture2D`.
    pub body_diffuse_paths: &'static [&'static str],
    /// Ordered exact UE3 export paths (falling back to case-insensitive leaf substring match) for
    /// the body tangent-space normal `Texture2D`.
    pub body_normal_paths: &'static [&'static str],
    /// Default head `.upk` package hints containing the default 3rd-person head `SkeletalMesh`
    /// and head textures.
    pub head_package_hints: &'static [&'static str],
    /// Exact full UE3 export path of the default 3rd-person head `SkeletalMesh`.
    pub head_mesh_path: &'static str,
    /// Ordered exact UE3 export paths (falling back to case-insensitive leaf substring match) for
    /// the head diffuse `Texture2D`.
    pub head_diffuse_paths: &'static [&'static str],
    /// Ordered exact UE3 export paths (falling back to case-insensitive leaf substring match) for
    /// the head tangent-space normal `Texture2D`.
    pub head_normal_paths: &'static [&'static str],
    /// Optional default skin `.upk` package hints searched as a secondary texture fallback.
    pub skin_package_hints: &'static [&'static str],
    /// Ordered `(AnimSet export path, SequenceName)` candidates for the 3rd-person podium idle
    /// animation (`Idle_Inventory` preferred, with unarmed/base idle fallbacks; **UNVERIFIED**).
    pub idle_anim_candidates: &'static [(&'static str, &'static str)],
    /// Fallback RGB skin-tint / body color multiplier used only when no diffuse texture decodes
    /// (**UNVERIFIED** clean-room host stand-in).
    pub fallback_tint_rgb: [u8; 3],
    /// Whether this Vault Hunter ships in an optional DLC package rather than base
    /// `WillowGame/CookedPCConsole`.
    pub is_dlc: bool,
}

const SIREN_PODIUM_SPEC: VaultHunterPodiumSpec = VaultHunterPodiumSpec {
    id: VaultHunterId::Siren,
    body_package_hints: &["GD_Siren_Streaming_SF.upk"],
    body_mesh_path: "Char_Siren.Mesh.Skel_SirenBody",
    body_diffuse_paths: &["Char_Siren.Texture.SirenBody_Dif"],
    body_normal_paths: &["Char_Siren.Texture.SirenBody_Nrm"],
    head_package_hints: &["CD_Siren_Head_Default_SF.upk"],
    head_mesh_path: "CD_Heads_Siren_MainGame.Skel_Siren000",
    head_diffuse_paths: &["Char_Siren.Texture.SirenHead_Dif"],
    head_normal_paths: &["Char_Siren.Texture.SirenHead_Nrm"],
    skin_package_hints: &["CD_Siren_Skin_Default_SF.upk"],
    idle_anim_candidates: &[
        ("Anim_Siren.Base_Siren", "Idle_Inventory"),
        ("Anim_Siren.Rifle_Siren", "Idle_Inventory"),
        ("Anim_Siren.Base_Siren", "Idle_var1"),
        ("Anim_Siren.Unarmed_Siren", "Idle_var1"),
        ("Anim_Siren.Unarmed_Siren", "Idle"),
    ],
    // UNVERIFIED clean-room host fallback tint when diffuse textures are unavailable.
    fallback_tint_rgb: [198, 174, 152],
    is_dlc: false,
};

const COMMANDO_PODIUM_SPEC: VaultHunterPodiumSpec = VaultHunterPodiumSpec {
    id: VaultHunterId::Commando,
    body_package_hints: &["GD_Soldier_Streaming_SF.upk"],
    body_mesh_path: "Char_Soldier.Mesh.Skel_SoldierBody",
    body_diffuse_paths: &["Char_Soldier.Textures.SoldierBody_Dif"],
    body_normal_paths: &["Char_Soldier.Textures.SoldierBody_Nrm"],
    head_package_hints: &["CD_Soldier_Head_Default_SF.upk"],
    head_mesh_path: "CD_Heads_Soldier_MainGame.Skel_Soldier000",
    head_diffuse_paths: &["Char_Soldier.Textures.SoldierHead_Dif"],
    head_normal_paths: &["Char_Soldier.Textures.SoldierHead_Nrm"],
    skin_package_hints: &["CD_Soldier_Skin_Default_SF.upk"],
    idle_anim_candidates: &[
        ("Anim_Soldier.Base_Soldier", "Idle_Inventory"),
        ("Anim_Soldier.Rifle_Base", "Idle_Inventory"),
        ("Anim_Soldier.Base_Soldier", "Idle_var1"),
        ("Anim_Soldier.Unarmed_Soldier", "Idle_var1"),
        ("Anim_Soldier.Unarmed_Soldier", "Idle"),
        ("Anim_Soldier.Base_Soldier", "Idle"),
    ],
    // UNVERIFIED clean-room host fallback tint when diffuse textures are unavailable.
    fallback_tint_rgb: [148, 156, 134],
    is_dlc: false,
};

const GUNZERKER_PODIUM_SPEC: VaultHunterPodiumSpec = VaultHunterPodiumSpec {
    id: VaultHunterId::Gunzerker,
    body_package_hints: &["GD_Mercenary_Streaming_SF.upk"],
    body_mesh_path: "Char_Merc.Mesh.Char_MercBody",
    body_diffuse_paths: &["Char_Merc.Textures.MercBody_Dif"],
    body_normal_paths: &["Char_Merc.Textures.MercBody_Nrm"],
    head_package_hints: &["CD_Mercenary_Head_Default_SF.upk"],
    head_mesh_path: "CD_Heads_Mercenary_MainGame.Skel_Merc000",
    head_diffuse_paths: &["Char_Merc.Textures.MercHead_Dif"],
    head_normal_paths: &["Char_Merc.Textures.MercHead_Nrm"],
    skin_package_hints: &["CD_Mercenary_Skin_Default_SF.upk"],
    idle_anim_candidates: &[
        ("Anim_Merc.Base_Merc", "Idle_Inventory"),
        ("Anim_Merc.Rifle_Merc", "Idle_Inventory"),
        ("Anim_Merc.Base_Merc", "Idle_var1"),
        ("Anim_Merc.Unarmed_Merc", "Idle_var1"),
        ("Anim_Merc.Unarmed_Merc", "Idle"),
        ("Anim_Merc.Base_Merc", "Idle"),
    ],
    // UNVERIFIED clean-room host fallback tint when diffuse textures are unavailable.
    fallback_tint_rgb: [176, 148, 118],
    is_dlc: false,
};

const ASSASSIN_PODIUM_SPEC: VaultHunterPodiumSpec = VaultHunterPodiumSpec {
    id: VaultHunterId::Assassin,
    body_package_hints: &["GD_Assassin_Streaming_SF.upk"],
    body_mesh_path: "Char_Assassin.Mesh.Skel_AssassinBody",
    body_diffuse_paths: &["Char_Assassin.Textures.AssassinBody_Dif"],
    body_normal_paths: &["Char_Assassin.Textures.AssassinBody_Nrm"],
    head_package_hints: &["CD_Assassin_Head_Default_SF.upk"],
    head_mesh_path: "CD_Heads_Assassin_MainGame.Skel_Zero000",
    head_diffuse_paths: &["Char_Assassin.Textures.AssassinHead_Dif"],
    head_normal_paths: &["Char_Assassin.Textures.AssassinHead_Nrm"],
    skin_package_hints: &["CD_Assassin_Skin_Default_SF.upk"],
    idle_anim_candidates: &[
        ("Anim_Assassin.Base_Assassin", "Idle_Inventory"),
        ("Anim_Assassin.Rifle_Assassin", "Idle_Inventory"),
        ("Anim_Assassin.Base_Assassin", "Idle_var1"),
        ("Anim_Assassin.Unarmed_Assassin", "Idle_var1"),
        ("Anim_Assassin.Unarmed_Assassin", "Idle"),
        ("Anim_Assassin.Base_Assassin", "Idle"),
    ],
    // UNVERIFIED clean-room host fallback tint when diffuse textures are unavailable.
    fallback_tint_rgb: [94, 108, 128],
    is_dlc: false,
};

const MECHROMANCER_PODIUM_SPEC: VaultHunterPodiumSpec = VaultHunterPodiumSpec {
    id: VaultHunterId::Mechromancer,
    body_package_hints: &[
        "GD_Tulip_Mechro_Streaming_SF.upk",
        "DLC/Tulip/Compat/Content/GD_Tulip_Mechro_Streaming_SF.upk",
    ],
    body_mesh_path: "Tulip_Char_Mechromancer.Mesh.Skel_MechromancerBody",
    body_diffuse_paths: &["Tulip_Char_Mechromancer.Textures.MechromancerBody_Dif"],
    body_normal_paths: &["Tulip_Char_Mechromancer.Textures.MechromancerBody_Nrm"],
    head_package_hints: &[
        "CD_Mechro_Head_Default_SF.upk",
        "DLC/Tulip/Compat/Content/CD_Mechro_Head_Default_SF.upk",
    ],
    head_mesh_path: "CD_Heads_Mechro_Tulip.Skel_Mechro000",
    head_diffuse_paths: &["Tulip_Char_Mechromancer.Textures.MechromancerHead_Dif"],
    head_normal_paths: &["Tulip_Char_Mechromancer.Textures.MechromancerHead_Nrm"],
    skin_package_hints: &[
        "CD_Mechro_Skin_Default_SF.upk",
        "DLC/Tulip/Compat/Content/CD_Mechro_Skin_Default_SF.upk",
    ],
    idle_anim_candidates: &[
        ("Anim_Mechromancer.Anim_Mechromancer", "Idle_Inventory"),
        ("Anim_Mechromancer.Rifle_Mechromancer", "Idle_Inventory"),
        ("Anim_Mechromancer.Anim_Mechromancer", "Idle_var1"),
        ("Anim_Mechromancer.Anim_Unarmed", "Idle_var1"),
        ("Anim_Mechromancer.Anim_Unarmed", "Idle"),
        ("Anim_Mechromancer.Anim_Mechromancer", "Idle"),
    ],
    // UNVERIFIED clean-room host fallback tint when diffuse textures are unavailable.
    fallback_tint_rgb: [194, 146, 134],
    is_dlc: true,
};

const PSYCHO_PODIUM_SPEC: VaultHunterPodiumSpec = VaultHunterPodiumSpec {
    id: VaultHunterId::Psycho,
    body_package_hints: &[
        "GD_Lilac_Psycho_Streaming_SF.upk",
        "DLC/Lilac/Compat/Content/GD_Lilac_Psycho_Streaming_SF.upk",
    ],
    body_mesh_path: "Lilac_Char_Psycho.Mesh.Skel_PsychoBody",
    body_diffuse_paths: &["Lilac_Char_Psycho.Texture.Char_PsychoBody_D"],
    body_normal_paths: &["Lilac_Char_Psycho.Texture.Char_PsychoBody_N"],
    head_package_hints: &[
        "CD_Psycho_Head_Default_SF.upk",
        "DLC/Lilac/Compat/Content/CD_Psycho_Head_Default_SF.upk",
    ],
    head_mesh_path: "CD_Heads_Psycho_Lilac.Skel_Psycho000",
    head_diffuse_paths: &["Lilac_Char_Psycho.Texture.Char_PsychoHead000_D"],
    head_normal_paths: &["Lilac_Char_Psycho.Texture.Char_PsychoHead000_N"],
    skin_package_hints: &[
        "CD_Psycho_Skin_Default_SF.upk",
        "DLC/Lilac/Compat/Content/CD_Psycho_Skin_Default_SF.upk",
    ],
    idle_anim_candidates: &[
        ("Anim_PsychoDLC.Base_PsychoDLC", "Idle_Inventory"),
        ("Anim_PsychoDLC.Rifle_Psycho", "Idle_Inventory"),
        ("Anim_PsychoDLC.Base_PsychoDLC", "Idle_var1"),
        ("Anim_PsychoDLC.Unarmed_PsychoDLC", "Idle_var1"),
        ("Anim_PsychoDLC.Unarmed_PsychoDLC", "Idle"),
        ("Anim_PsychoDLC.Base_PsychoDLC", "Idle"),
    ],
    // UNVERIFIED clean-room host fallback tint when diffuse textures are unavailable.
    fallback_tint_rgb: [188, 132, 112],
    is_dlc: true,
};

/// Returns the static 3rd-person podium asset specification for Vault Hunter `id`
/// (**UNVERIFIED** in the running game; AI-assisted (Antigravity / Gemini 4 Neon)).
pub const fn vault_hunter_podium_spec(id: VaultHunterId) -> VaultHunterPodiumSpec {
    match id {
        VaultHunterId::Siren => SIREN_PODIUM_SPEC,
        VaultHunterId::Commando => COMMANDO_PODIUM_SPEC,
        VaultHunterId::Gunzerker => GUNZERKER_PODIUM_SPEC,
        VaultHunterId::Assassin => ASSASSIN_PODIUM_SPEC,
        VaultHunterId::Mechromancer => MECHROMANCER_PODIUM_SPEC,
        VaultHunterId::Psycho => PSYCHO_PODIUM_SPEC,
    }
}

/// Decoded 3rd-person Vault Hunter podium mesh, optional head mesh, GPU-ready diffuse/normal
/// textures, and bound `Idle_Inventory` (or fallback idle) animation clip & bone-name-matched
/// poses (**UNVERIFIED** in the running game; AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone)]
pub struct LoadedVaultHunterPodiumMesh {
    pub id: VaultHunterId,
    pub spec: VaultHunterPodiumSpec,
    /// Decoded LOD 0 3rd-person body mesh, normals, material paths, and sockets.
    pub body_mesh: NativeSkeletalMesh,
    /// Optional decoded body diffuse texture ready for GPU upload.
    pub body_diffuse: Option<GpuTexture>,
    /// Optional decoded body tangent-space normal map ready for GPU upload.
    pub body_normal: Option<GpuTexture>,
    /// Optional decoded LOD 0 default 3rd-person head mesh.
    pub head_mesh: Option<NativeSkeletalMesh>,
    /// Optional decoded head diffuse texture ready for GPU upload.
    pub head_diffuse: Option<GpuTexture>,
    /// Optional decoded head tangent-space normal map ready for GPU upload.
    pub head_normal: Option<GpuTexture>,
    /// Optional bound podium idle clip (`Idle_Inventory` preferred, with idle fallbacks).
    pub idle_clip: Option<BoundClip>,
    /// Source `(AnimSet path, SequenceName)` pair that produced [`Self::idle_clip`], when bound.
    pub idle_anim_source: Option<(String, String)>,
    /// Frame-0 bone-name-matched local transforms for `body_mesh.mesh` (falls back to bind pose
    /// when no clip bound).
    pub body_idle_pose: Vec<BoneTransform>,
    /// Bone-name-matched master-pose index map from each `head_mesh` bone to its corresponding
    /// `body_mesh` bone index (`None` for head-only bones such as hair strands).
    pub head_to_body_bone_map: Vec<Option<usize>>,
}

/// Maps each bone in `child` to its matching bone index in `master` (exact name first, then ASCII
/// case-insensitive), matching UE3 `ParentAnimComponent` master-pose bone transfer (**UNVERIFIED**).
pub fn build_master_pose_bone_map(master: &SkeletalMesh, child: &SkeletalMesh) -> Vec<Option<usize>> {
    let mut exact = BTreeMap::new();
    for (i, m) in master.bones.iter().enumerate() {
        exact.entry(m.name.as_str()).or_insert(i);
    }
    let mut out = Vec::with_capacity(child.bones.len());
    for bone in &child.bones {
        let found = exact.get(bone.name.as_str()).copied().or_else(|| {
            master
                .bones
                .iter()
                .position(|m| m.name.eq_ignore_ascii_case(&bone.name))
        });
        out.push(found);
    }
    out
}

/// Binds sequence `seq_idx` of `anim_set` to `mesh`, trying strict [`AnimSet::bind`] first and
/// falling back to bone-name-matched binding (exact first, then ASCII case-insensitive) that
/// ignores extra animation tracks not present on `mesh` while preserving the same non-root
/// quaternion conjugation convention as [`crate::anim_seq::decode_anim_sequence`] (**UNVERIFIED**).
pub fn bind_sequence_by_bone_name(
    anim_set: &AnimSet,
    seq_idx: usize,
    mesh: &SkeletalMesh,
) -> Option<BoundClip> {
    if let Ok(bound) = anim_set.bind(seq_idx, mesh) {
        return Some(bound);
    }
    let seq = anim_set.sequences.get(seq_idx)?;
    let tracks_n = anim_set.track_bones.len();
    let total_needed = seq.frame_count.checked_mul(tracks_n)?;
    if tracks_n == 0 || seq.frame_count == 0 || seq.keys.len() < total_needed {
        return None;
    }
    let mut exact = BTreeMap::new();
    for (i, b) in mesh.bones.iter().enumerate() {
        exact.entry(b.name.as_str()).or_insert(i);
    }
    let mut tracks: Vec<Option<Vec<BoneTransform>>> = vec![None; mesh.bones.len()];
    let mut matched = 0usize;
    for (t, track_name) in anim_set.track_bones.iter().enumerate() {
        let Some(bone_idx) = exact.get(track_name.as_str()).copied().or_else(|| {
            mesh.bones
                .iter()
                .position(|b| b.name.eq_ignore_ascii_case(track_name))
        }) else {
            continue;
        };
        if tracks[bone_idx].is_some() {
            continue;
        }
        let mut keys = Vec::with_capacity(seq.frame_count);
        let mut idx = t;
        if t > 0 {
            for _ in 0..seq.frame_count {
                let k = &seq.keys[idx];
                idx += tracks_n;
                keys.push(BoneTransform::new(conjugate(k.rotation), k.translation));
            }
        } else {
            for _ in 0..seq.frame_count {
                let k = &seq.keys[idx];
                idx += tracks_n;
                keys.push(BoneTransform::new(k.rotation, k.translation));
            }
        }
        tracks[bone_idx] = Some(keys);
        matched += 1;
    }
    if matched == 0 {
        return None;
    }
    Some(BoundClip::new(
        seq.name.clone(),
        seq.frame_rate,
        seq.frame_count,
        tracks,
    ))
}

fn podium_frame0_pose(mesh: &SkeletalMesh, clip: Option<&BoundClip>) -> Vec<BoneTransform> {
    mesh.bones
        .iter()
        .enumerate()
        .map(|(i, bone)| {
            clip.and_then(|c| c.tracks.get(i))
                .and_then(|t| t.as_ref())
                .and_then(|keys| keys.first().copied())
                .unwrap_or(bone.bind)
        })
        .collect()
}

/// Resolves `game_root` (which may be either a Borderlands 2 install root containing
/// `WillowGame/CookedPCConsole` or `CookedPCConsole` directly, or a flat test directory) into the
/// effective cooked directory.
fn resolve_podium_cooked_dir(game_root: &Path) -> PathBuf {
    if let Ok(Some(cooked)) = install::cooked_folder(game_root) {
        return cooked;
    }
    game_root.to_path_buf()
}

fn discover_podium_subpath(base: &Path, rel: &str) -> Option<PathBuf> {
    if let Ok(Some(found)) = install::resolve(base, rel)
        && found.is_file()
    {
        return Some(found);
    }
    if let Some(parent) = base.parent()
        && let Ok(Some(found)) = install::resolve(parent, rel)
        && found.is_file()
    {
        return Some(found);
    }
    if let Some(grandparent) = base.parent().and_then(Path::parent)
        && let Ok(Some(found)) = install::resolve(grandparent, rel)
        && found.is_file()
    {
        return Some(found);
    }
    None
}

/// Resolves a base or DLC package from `hints` relative to `game_root` / `cooked`, handling
/// absent optional DLC packages cleanly by returning `Ok(None)`.
fn resolve_podium_package(game_root: &Path, cooked: &Path, hints: &[&str]) -> Option<PathBuf> {
    for hint in hints {
        if let Ok(Some(found)) = install::resolve(cooked, hint)
            && found.is_file()
        {
            return Some(found);
        }
    }
    for hint in hints {
        if hint.contains('/') {
            if let Some(found) = discover_podium_subpath(game_root, hint) {
                return Some(found);
            }
            if let Some(found) = discover_podium_subpath(cooked, hint) {
                return Some(found);
            }
        }
    }
    let dlc_roots = install::dlc_content_roots(cooked);
    for dlc_root in &dlc_roots {
        for hint in hints {
            let file_name = hint.rsplit('/').next().unwrap_or(hint);
            if let Ok(Some(found)) = install::resolve_child(dlc_root, file_name)
                && found.is_file()
            {
                return Some(found);
            }
        }
    }
    None
}

fn export_class_ends_with(pkg: &Package, class_ref: i32, suffix: &str) -> bool {
    if class_ref == 0 {
        return false;
    }
    let Ok(cls_obj) = pkg.object(class_ref) else {
        return false;
    };
    cls_obj.name.ends_with(suffix)
}

fn find_skeletal_mesh_export(pkg: &Package, full_path: &str) -> Option<i32> {
    let wanted_leaf = full_path.rsplit('.').next().unwrap_or(full_path);
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(obj) = pkg.object(exp) else { continue };
        if !export_class_ends_with(pkg, obj.class, "SkeletalMesh") {
            continue;
        }
        if !obj.name.contains('.') && !obj.name.eq_ignore_ascii_case(wanted_leaf) {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        if !cls.ends_with("SkeletalMesh") {
            continue;
        }
        if pkg
            .path_of(exp)
            .is_ok_and(|p| p.eq_ignore_ascii_case(full_path))
        {
            return Some(exp);
        }
    }
    None
}

fn find_texture2d_export(pkg: &Package, candidates: &[&str]) -> Option<i32> {
    if candidates.is_empty() {
        return None;
    }
    // Pass 1: exact (ASCII case-insensitive) export path match.
    for &wanted in candidates {
        let wanted_leaf = wanted.rsplit('.').next().unwrap_or(wanted);
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Ok(obj) = pkg.object(exp) else { continue };
            if !export_class_ends_with(pkg, obj.class, "Texture2D") {
                continue;
            }
            if !obj.name.contains('.') && !obj.name.eq_ignore_ascii_case(wanted_leaf) {
                continue;
            }
            let Ok(cls) = pkg.path_of(obj.class) else { continue };
            if !cls.ends_with("Texture2D") {
                continue;
            }
            if pkg
                .path_of(exp)
                .is_ok_and(|p| p.eq_ignore_ascii_case(wanted))
            {
                return Some(exp);
            }
        }
    }
    // Pass 2: case-insensitive leaf name match for packages with renamed group prefixes.
    for &wanted in candidates {
        let leaf = wanted.rsplit('.').next().unwrap_or(wanted).to_ascii_lowercase();
        let leaf_len = leaf.len();
        for idx in 1..=pkg.exports.len() {
            let Ok(exp) = i32::try_from(idx) else { break };
            let Ok(obj) = pkg.object(exp) else { continue };
            if !export_class_ends_with(pkg, obj.class, "Texture2D") {
                continue;
            }
            if !obj.name.is_empty()
                && !obj.name.contains('.')
                && (obj.name.len() < leaf_len
                    || !obj.name.as_bytes()[obj.name.len() - leaf_len..]
                        .eq_ignore_ascii_case(leaf.as_bytes()))
            {
                continue;
            }
            let Ok(cls) = pkg.path_of(obj.class) else { continue };
            if !cls.ends_with("Texture2D") {
                continue;
            }
            if pkg
                .path_of(exp)
                .is_ok_and(|p| p.to_ascii_lowercase().ends_with(&leaf))
            {
                return Some(exp);
            }
        }
    }
    None
}

fn load_podium_texture(
    pkgs: &[&Package],
    cooked: &Path,
    candidates: &[&str],
) -> Option<GpuTexture> {
    if candidates.is_empty() {
        return None;
    }
    for &pkg in pkgs {
        let Some(exp_idx) = find_texture2d_export(pkg, candidates) else {
            continue;
        };
        if let Ok(tex) =
            read_texture_for_gpu(pkg, exp_idx, SKELETAL_MESH_PROPERTY_OFFSET, &props::NoArrayTypes, cooked)
        {
            return Some(tex);
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------------------------
// Master_Player 3-zone skin color compositing (lane POLISH-SKIN; AI-assisted (Antigravity / Gemini 4 Neon))
// ---------------------------------------------------------------------------------------------------------------

/// Upper bound on linear RGB components accepted from cooked `Master_Player` `VectorParameterValues`
/// (preserves HDR paint stops such as Gaige's `> 2.0` highlights while guarding against overflow).
const MAX_LINEAR_SKIN_COLOR: f32 = 64.0;
/// Upper bound on `p_ShadowsIntensity` / `p_HighlightsIntensity` scalar multipliers (`UNVERIFIED`).
const MAX_SKIN_LIGHT_INTENSITY: f32 = 4.0;
/// Default `p_ShadowsIntensity` / `p_HighlightsIntensity` on `Common_Materials.Player.Master_Player`
/// (confirmed from `MaterialExpressionScalarParameter` defaults in installed cooked `.upk`s).
const DEFAULT_SKIN_LIGHT_INTENSITY: f32 = 2.0;

/// Three-stop linear RGB color ramp (shadow / midtone / highlight) for one `Master_Player`
/// customizable paint zone (`A`, `B`, or `C`).
///
/// Parameter names (`p_{A,B,C}Color{Shadow,Midtone,Hilight}`) are confirmed from installed
/// `CD_*_Skin_Default_SF.upk` packages; the clean-room 3-stop evaluation formula remains
/// **UNVERIFIED** in the running game (AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerSkinZoneRamp {
    pub shadow: [f32; 3],
    pub midtone: [f32; 3],
    pub hilight: [f32; 3],
}

impl Default for PlayerSkinZoneRamp {
    fn default() -> Self {
        Self {
            shadow: [1.0, 1.0, 1.0],
            midtone: [1.0, 1.0, 1.0],
            hilight: [1.0, 1.0, 1.0],
        }
    }
}

impl PlayerSkinZoneRamp {
    /// Constructs a 3-stop linear RGB ramp for one `Master_Player` paint zone.
    pub const fn new(shadow: [f32; 3], midtone: [f32; 3], hilight: [f32; 3]) -> Self {
        Self {
            shadow,
            midtone,
            hilight,
        }
    }

    /// Evaluates the 3-stop ramp (`Midtone -> Hilight -> Shadow`), guarding non-finite and
    /// negative inputs (**UNVERIFIED** clean-room host approximation).
    pub fn eval(&self, high: f32, low: f32) -> [f32; 3] {
        let h = if high.is_finite() { high.clamp(0.0, 1.0) } else { 0.0 };
        let l = if low.is_finite() { low.clamp(0.0, 1.0) } else { 0.0 };
        let mid = sanitize_skin_rgb(self.midtone);
        let hi = sanitize_skin_rgb(self.hilight);
        let sh = sanitize_skin_rgb(self.shadow);
        let mh = lerp3(mid, hi, h);
        lerp3(mh, sh, l)
    }
}

/// Decoded 3-zone (`A` / `B` / `C`) 3-stop paint parameters for a `Common_Materials.Player.Master_Player`
/// `MaterialInstanceConstant` (`Mati_Default_Body` / `Mati_Default_Head`).
///
/// Parameter names (`p_{A,B,C}Color{Shadow,Midtone,Hilight}`, `p_ShadowsIntensity`,
/// `p_HighlightsIntensity`) and `Master_Player` scalar defaults (`2.0`) are confirmed from installed
/// cooked `.upk` packages; the clean-room compositing formula remains **UNVERIFIED** in the running
/// game (AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlayerSkinPaintParams {
    pub zone_a: PlayerSkinZoneRamp,
    pub zone_b: PlayerSkinZoneRamp,
    pub zone_c: PlayerSkinZoneRamp,
    pub shadows_intensity: f32,
    pub highlights_intensity: f32,
}

impl Default for PlayerSkinPaintParams {
    fn default() -> Self {
        Self {
            zone_a: PlayerSkinZoneRamp::default(),
            zone_b: PlayerSkinZoneRamp::default(),
            zone_c: PlayerSkinZoneRamp::default(),
            shadows_intensity: DEFAULT_SKIN_LIGHT_INTENSITY,
            highlights_intensity: DEFAULT_SKIN_LIGHT_INTENSITY,
        }
    }
}

impl PlayerSkinPaintParams {
    /// Constructs 3-zone `Master_Player` paint parameters.
    pub const fn new(
        zone_a: PlayerSkinZoneRamp,
        zone_b: PlayerSkinZoneRamp,
        zone_c: PlayerSkinZoneRamp,
        shadows_intensity: f32,
        highlights_intensity: f32,
    ) -> Self {
        Self {
            zone_a,
            zone_b,
            zone_c,
            shadows_intensity,
            highlights_intensity,
        }
    }
}

/// Extracted `Master_Player` `MaterialInstanceConstant` skin data from a customization `.upk`
/// (`CD_*_Skin_Default_SF.upk`): resolved `p_Diffuse`, `p_Normal`, `p_Masks` texture object paths
/// and decoded [`PlayerSkinPaintParams`] (**UNVERIFIED** in the running game; AI-assisted
/// (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedSkinMati {
    pub material_path: String,
    pub diffuse_path: Option<String>,
    pub normal_path: Option<String>,
    pub masks_path: Option<String>,
    pub paint_params: PlayerSkinPaintParams,
}

struct SkinMatiArrayTyper;

impl ArrayTyper for SkinMatiArrayTyper {
    fn element(&self, scope: &props::ArrayScope<'_>, property: &str) -> Option<props::ElementType> {
        if !scope.path.is_empty() {
            return None;
        }
        if property.eq_ignore_ascii_case("VectorParameterValues") {
            Some(props::ElementType::Struct("VectorParameterValue".into()))
        } else if property.eq_ignore_ascii_case("ScalarParameterValues") {
            Some(props::ElementType::Struct("ScalarParameterValue".into()))
        } else if property.eq_ignore_ascii_case("TextureParameterValues") {
            Some(props::ElementType::Struct("TextureParameterValue".into()))
        } else {
            None
        }
    }
}

fn find_skin_struct_field<'a>(fields: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    fields
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .map(|e| &e.value)
}

fn sanitize_skin_component(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_LINEAR_SKIN_COLOR)
    } else {
        0.0
    }
}

fn sanitize_skin_rgb(rgb: [f32; 3]) -> [f32; 3] {
    [
        sanitize_skin_component(rgb[0]),
        sanitize_skin_component(rgb[1]),
        sanitize_skin_component(rgb[2]),
    ]
}

fn sanitize_skin_intensity(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_SKIN_LIGHT_INTENSITY)
    } else {
        0.0
    }
}

fn parse_skin_linear_color(val: &PropValue) -> Option<[f32; 3]> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let comp = |k: &str| match find_skin_struct_field(fields, k) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(v.clamp(0.0, MAX_LINEAR_SKIN_COLOR)),
        _ => None,
    };
    Some([comp("R")?, comp("G")?, comp("B")?])
}

fn is_zone_color_param(name: &str) -> bool {
    const NAMES: [&str; 9] = [
        "p_AColorShadow",
        "p_AColorMidtone",
        "p_AColorHilight",
        "p_BColorShadow",
        "p_BColorMidtone",
        "p_BColorHilight",
        "p_CColorShadow",
        "p_CColorMidtone",
        "p_CColorHilight",
    ];
    NAMES.iter().any(|n| name.eq_ignore_ascii_case(n))
}

/// Parses `Master_Player` 3-zone `VectorParameterValues` and `ScalarParameterValues` entries from
/// a decoded `MaterialInstanceConstant` property list into [`PlayerSkinPaintParams`].
///
/// Returns `None` when no valid zone color vector (`p_{A,B,C}Color{Shadow,Midtone,Hilight}`) is
/// present. Non-finite color/scalar entries are rejected safely, negative linear color components
/// are clamped to `0.0`, omitted zones default to neutral `[1.0, 1.0, 1.0]` (preserving raw
/// diffuse), and omitted `p_ShadowsIntensity` / `p_HighlightsIntensity` inherit `Master_Player`'s
/// `2.0` default (**UNVERIFIED** in the running game; AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn parse_player_skin_paint_params(entries: &[PropEntry]) -> Option<PlayerSkinPaintParams> {
    let mut vectors: Vec<(String, [f32; 3])> = Vec::new();
    let mut scalars: Vec<(String, f32)> = Vec::new();

    for entry in entries {
        if entry.name.eq_ignore_ascii_case("VectorParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_skin_struct_field(fields, "ParameterName")
                    && let Some(val) = find_skin_struct_field(fields, "ParameterValue")
                    && let Some(rgb) = parse_skin_linear_color(val)
                {
                    vectors.push((param_name.clone(), rgb));
                }
            }
        } else if entry.name.eq_ignore_ascii_case("ScalarParameterValues")
            && let PropValue::Array(items) = &entry.value
        {
            for item in items {
                if let PropValue::Struct { fields, .. } = item
                    && let Some(PropValue::Name(param_name)) =
                        find_skin_struct_field(fields, "ParameterName")
                    && let Some(PropValue::Float(v)) =
                        find_skin_struct_field(fields, "ParameterValue")
                    && v.is_finite()
                {
                    scalars.push((param_name.clone(), *v));
                }
            }
        }
    }

    if !vectors.iter().any(|(n, _)| is_zone_color_param(n)) {
        return None;
    }

    let find_vec = |name: &str, fb: [f32; 3]| -> [f32; 3] {
        vectors
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };
    let find_sca = |name: &str, fb: f32| -> f32 {
        scalars
            .iter()
            .rev()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .unwrap_or(fb)
    };

    let zone = |prefix: &str| {
        let mid = find_vec(&format!("p_{prefix}ColorMidtone"), [1.0, 1.0, 1.0]);
        let hi = find_vec(&format!("p_{prefix}ColorHilight"), mid);
        let sh = find_vec(&format!("p_{prefix}ColorShadow"), mid);
        PlayerSkinZoneRamp {
            shadow: sh,
            midtone: mid,
            hilight: hi,
        }
    };

    Some(PlayerSkinPaintParams {
        zone_a: zone("A"),
        zone_b: zone("B"),
        zone_c: zone("C"),
        shadows_intensity: find_sca("p_ShadowsIntensity", DEFAULT_SKIN_LIGHT_INTENSITY)
            .clamp(0.0, MAX_SKIN_LIGHT_INTENSITY),
        highlights_intensity: find_sca("p_HighlightsIntensity", DEFAULT_SKIN_LIGHT_INTENSITY)
            .clamp(0.0, MAX_SKIN_LIGHT_INTENSITY),
    })
}

fn parse_skin_texture_params(
    pkg: &Package,
    entries: &[PropEntry],
) -> (Option<String>, Option<String>, Option<String>) {
    let mut diffuse = None;
    let mut normal = None;
    let mut masks = None;
    for entry in entries {
        if !entry.name.eq_ignore_ascii_case("TextureParameterValues") {
            continue;
        }
        let PropValue::Array(items) = &entry.value else {
            continue;
        };
        for item in items {
            let PropValue::Struct { fields, .. } = item else {
                continue;
            };
            let Some(PropValue::Name(param_name)) = find_skin_struct_field(fields, "ParameterName")
            else {
                continue;
            };
            let Some(PropValue::Object(obj_ref)) = find_skin_struct_field(fields, "ParameterValue")
            else {
                continue;
            };
            if *obj_ref == 0 {
                continue;
            }
            let Ok(tex_path) = pkg.path_of(*obj_ref) else {
                continue;
            };
            if param_name.eq_ignore_ascii_case("p_Diffuse") {
                diffuse = Some(tex_path);
            } else if param_name.eq_ignore_ascii_case("p_Normal") {
                normal = Some(tex_path);
            } else if param_name.eq_ignore_ascii_case("p_Masks") {
                masks = Some(tex_path);
            }
        }
    }
    (diffuse, normal, masks)
}

fn custom_skin_type_matches_hint(entries: &[PropEntry], hint_lower: &str) -> bool {
    entries.iter().any(|e| {
        if !e.name.eq_ignore_ascii_case("CustomSkinType") {
            return false;
        }
        match &e.value {
            PropValue::Name(s) | PropValue::Str(s) | PropValue::Enum(s) => {
                s.to_ascii_lowercase().contains(hint_lower)
            }
            _ => false,
        }
    })
}

/// Extracts a `Master_Player` skin `MaterialInstanceConstant` matching `body_or_head_hint` (e.g.
/// `"body"`, `"head"`, or an explicit export path) from `pkg`, decoding `VectorParameterValues`,
/// `ScalarParameterValues`, and `TextureParameterValues` (`p_Diffuse`, `p_Normal`, `p_Masks`).
///
/// Export matching ranks exact path matches first, then `Mati_Default_<hint>` / default-named
/// exports, then path substring matches, and finally `CustomSkinType` matches so both base-game
/// skins (`CUSTSKIN_Body`/`CUSTSKIN_Head`) and DLC skins whose `CustomSkinType` is unset (such as
/// Mechromancer `CD_Skins_Mechro_Tulip.Mati_Default_Body`) resolve reliably (**UNVERIFIED** in
/// the running game; AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn extract_skin_mati_from_package(
    pkg: &Package,
    body_or_head_hint: &str,
) -> Option<ExtractedSkinMati> {
    let hint_lower = body_or_head_hint.trim().to_ascii_lowercase();
    if hint_lower.is_empty() {
        return None;
    }
    let default_leaf = format!("mati_default_{hint_lower}");

    let mut ranked: Vec<(u8, i32, String)> = Vec::new();
    let mut fallback_mat_exports: Vec<(i32, String)> = Vec::new();
    for idx in 1..=pkg.exports.len() {
        let Ok(exp) = i32::try_from(idx) else { break };
        let Ok(obj) = pkg.object(exp) else { continue };
        if !export_class_ends_with(pkg, obj.class, "MaterialInstanceConstant") {
            continue;
        }
        let Ok(cls) = pkg.path_of(obj.class) else { continue };
        if !cls.ends_with("MaterialInstanceConstant") {
            continue;
        }
        let Ok(path) = pkg.path_of(exp) else { continue };
        let path_lower = path.to_ascii_lowercase();
        let leaf_lower = path_lower.rsplit('.').next().unwrap_or(&path_lower);
        if path_lower == hint_lower {
            ranked.push((0, exp, path));
        } else if leaf_lower == default_leaf
            || (leaf_lower.contains(&hint_lower) && leaf_lower.contains("default"))
        {
            ranked.push((1, exp, path));
        } else if path_lower.contains(&hint_lower) {
            ranked.push((2, exp, path));
        } else {
            fallback_mat_exports.push((exp, path));
        }
    }
    ranked.sort_by_key(|(tier, exp, _)| (*tier, *exp));

    let try_decode = |exp: i32, path: String, require_skin_type: bool| -> Option<ExtractedSkinMati> {
        let walked =
            props::read_tagged(pkg, exp, SKELETAL_MESH_PROPERTY_OFFSET, &SkinMatiArrayTyper).ok()?;
        if require_skin_type && !custom_skin_type_matches_hint(&walked.entries, &hint_lower) {
            return None;
        }
        let paint_params = parse_player_skin_paint_params(&walked.entries)?;
        let (diffuse_path, normal_path, masks_path) =
            parse_skin_texture_params(pkg, &walked.entries);
        Some(ExtractedSkinMati {
            material_path: path,
            diffuse_path,
            normal_path,
            masks_path,
            paint_params,
        })
    };

    for (_, exp, path) in ranked {
        if let Some(extracted) = try_decode(exp, path, false) {
            return Some(extracted);
        }
    }
    for (exp, path) in fallback_mat_exports {
        if let Some(extracted) = try_decode(exp, path, true) {
            return Some(extracted);
        }
    }
    None
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let inv = 1.0 - t;
    [
        a[0] * inv + b[0] * t,
        a[1] * inv + b[1] * t,
        a[2] * inv + b[2] * t,
    ]
}

fn skin_srgb_u8_to_linear(v: u8) -> f32 {
    pow_f64(f64::from(v) / 255.0, 2.2) as f32
}

fn skin_linear_to_srgb_u8(v: f32) -> u8 {
    let clamped = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    let s = pow_f64(f64::from(clamped), 1.0 / 2.2);
    let q = trunc_i32_f64(s * 255.0 + 0.5);
    q.clamp(0, 255) as u8
}

fn valid_mask_mip(mip: &TextureMip) -> bool {
    if mip.width == 0 || mip.height == 0 {
        return false;
    }
    (mip.width as usize)
        .checked_mul(mip.height as usize)
        .and_then(|n| n.checked_mul(4))
        .is_some_and(|need| mip.rgba.len() >= need)
}

fn select_mask_mip<'a>(mask: &'a TextureAsset, d_w: u32, d_h: u32) -> Option<&'a TextureMip> {
    mask.mips
        .iter()
        .find(|m| m.width == d_w && m.height == d_h && m.width >= 2 && valid_mask_mip(m))
        .or_else(|| {
            mask.mips
                .iter()
                .filter(|m| m.width >= 2 && valid_mask_mip(m))
                .max_by_key(|m| u64::from(m.width) * u64::from(m.height))
        })
        .or_else(|| {
            mask.mips
                .iter()
                .filter(|m| valid_mask_mip(m))
                .max_by_key(|m| u64::from(m.width) * u64::from(m.height))
        })
}

/// Composites `Master_Player`'s 3-zone (`A` / `B` / `C`) 3-stop paint model onto a decoded RGBA8
/// diffuse [`TextureAsset`] using its paired two-half side-by-side `p_Masks` [`TextureAsset`]:
/// - Left half (`u * 0.5`): `R = highlight map`, `G = shadow map`
/// - Right half (`u * 0.5 + 0.5`): `R = Zone A`, `G = Zone B`, `B = Zone C`
///
/// Unmasked pixels (`R = G = B = 0` in the right half, such as faces, hands, eyes, and bare skin)
/// are left untouched byte-for-byte; alpha is preserved; resolution mismatches between `diffuse`
/// and `mask` are handled via integer UV mapping; non-finite and negative color/scalar components
/// are sanitized safely.
///
/// Layout and parameter names are confirmed from installed BL2 `.upk` packages across all 6 Vault
/// Hunters; the clean-room compositing formula remains **UNVERIFIED** in the running game
/// (AI-assisted (Antigravity / Gemini 4 Neon)).
const SKIN_SRGB_LUT_STEPS: usize = 4096;

fn skin_srgb_to_linear_lut() -> &'static [f32; 256] {
    static LUT: OnceLock<[f32; 256]> = OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| skin_srgb_u8_to_linear(i as u8)))
}

fn skin_linear_to_srgb_lut() -> &'static [u8; SKIN_SRGB_LUT_STEPS + 1] {
    static LUT: OnceLock<Box<[u8; SKIN_SRGB_LUT_STEPS + 1]>> = OnceLock::new();
    LUT.get_or_init(|| {
        let mut table = Box::new([0u8; SKIN_SRGB_LUT_STEPS + 1]);
        for (i, slot) in table.iter_mut().enumerate() {
            *slot = skin_linear_to_srgb_u8(i as f32 / SKIN_SRGB_LUT_STEPS as f32);
        }
        table
    })
}

pub fn composite_player_skin_paint(
    diffuse: &mut TextureAsset,
    mask: &TextureAsset,
    params: &PlayerSkinPaintParams,
) {
    let srgb_to_linear = skin_srgb_to_linear_lut();
    let linear_to_srgb_lut = skin_linear_to_srgb_lut();
    let to_srgb = |v: f32| -> u8 {
        let clamped = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
        let q = trunc_i32_f64(f64::from(clamped) * (SKIN_SRGB_LUT_STEPS as f64) + 0.5);
        let idx = q.clamp(0, SKIN_SRGB_LUT_STEPS as i32) as usize;
        linear_to_srgb_lut[idx]
    };

    let hi_scale = sanitize_skin_intensity(params.highlights_intensity);
    let lo_scale = sanitize_skin_intensity(params.shadows_intensity);
    let sanitize_zone = |z: &PlayerSkinZoneRamp| PlayerSkinZoneRamp {
        shadow: sanitize_skin_rgb(z.shadow),
        midtone: sanitize_skin_rgb(z.midtone),
        hilight: sanitize_skin_rgb(z.hilight),
    };
    let zone_a = sanitize_zone(&params.zone_a);
    let zone_b = sanitize_zone(&params.zone_b);
    let zone_c = sanitize_zone(&params.zone_c);
    let eval_clean = |z: &PlayerSkinZoneRamp, high: f32, low: f32| -> [f32; 3] {
        let mh = lerp3(z.midtone, z.hilight, high);
        lerp3(mh, z.shadow, low)
    };

    for d_mip in &mut diffuse.mips {
        if !valid_mask_mip(d_mip) {
            continue;
        }
        let Some(m_mip) = select_mask_mip(mask, d_mip.width, d_mip.height) else {
            continue;
        };
        let dw = d_mip.width as usize;
        let dh = d_mip.height as usize;
        let mw = m_mip.width as usize;
        let mh = m_mip.height as usize;
        let two_half = mw >= 2;
        let half_mw = mw / 2;
        let right_w = mw - half_mw;

        for y in 0..dh {
            let my = if mh == dh {
                y
            } else {
                ((y as u64 * mh as u64) / dh as u64) as usize
            };
            let m_row = my * mw;
            let d_row = y * dw;
            for x in 0..dw {
                let zone_off = if two_half {
                    let mx_zone = half_mw
                        + if right_w == dw {
                            x
                        } else {
                            ((x as u64 * right_w as u64) / dw as u64) as usize
                        }
                        .min(right_w - 1);
                    (m_row + mx_zone) * 4
                } else {
                    m_row * 4
                };

                // Fast-skip unmasked pixels before reading the light half: for any u8 byte `b`,
                // `f32::from(b) / 255.0 <= 1e-3` holds if and only if `b == 0`.
                let za_b = m_mip.rgba[zone_off];
                let zb_b = m_mip.rgba[zone_off + 1];
                let zc_b = m_mip.rgba[zone_off + 2];
                if (za_b | zb_b | zc_b) == 0 {
                    continue;
                }

                let (high, low) = if two_half {
                    let mx_light = if half_mw == dw {
                        x
                    } else {
                        ((x as u64 * half_mw as u64) / dw as u64) as usize
                    }
                    .min(half_mw - 1);
                    let l_off = (m_row + mx_light) * 4;
                    let hi = (f32::from(m_mip.rgba[l_off]) / 255.0 * hi_scale).clamp(0.0, 1.0);
                    let lo = (f32::from(m_mip.rgba[l_off + 1]) / 255.0 * lo_scale).clamp(0.0, 1.0);
                    (hi, lo)
                } else {
                    (0.0, 0.0)
                };

                let mut paint = [1.0f32, 1.0, 1.0];
                if za_b != 0 {
                    let za_w = f32::from(za_b) / 255.0;
                    paint = lerp3(paint, eval_clean(&zone_a, high, low), za_w);
                }
                if zb_b != 0 {
                    let zb_w = f32::from(zb_b) / 255.0;
                    paint = lerp3(paint, eval_clean(&zone_b, high, low), zb_w);
                }
                if zc_b != 0 {
                    let zc_w = f32::from(zc_b) / 255.0;
                    paint = lerp3(paint, eval_clean(&zone_c, high, low), zc_w);
                }

                let d_off = (d_row + x) * 4;
                let dr = srgb_to_linear[usize::from(d_mip.rgba[d_off])] * paint[0];
                let dg = srgb_to_linear[usize::from(d_mip.rgba[d_off + 1])] * paint[1];
                let db = srgb_to_linear[usize::from(d_mip.rgba[d_off + 2])] * paint[2];
                d_mip.rgba[d_off] = to_srgb(dr);
                d_mip.rgba[d_off + 1] = to_srgb(dg);
                d_mip.rgba[d_off + 2] = to_srgb(db);
            }
        }
    }
}

/// Extracts RGBA pixels for `Master_Player` skin paint compositing without discarding an already
/// decoded compressed `GpuTexture` if `to_rgba()` fails.
fn take_or_decode_rgba_for_skin_paint(tex: &mut Option<GpuTexture>) -> Option<TextureAsset> {
    match tex {
        Some(GpuTexture::Rgba(_)) => match tex.take() {
            Some(GpuTexture::Rgba(rgba)) => Some(rgba),
            _ => None,
        },
        Some(other) => other.clone().to_rgba().ok(),
        None => None,
    }
}

/// Applies `Master_Player` 3-zone default skin paint onto `diffuse` in place when both `mati` and
/// its `p_Masks` texture are available; leaves `diffuse` untouched otherwise.
fn apply_podium_skin_paint(
    diffuse: &mut Option<GpuTexture>,
    mati: Option<&ExtractedSkinMati>,
    mask_pkgs: &[&Package],
    cooked: &Path,
) {
    if diffuse.is_none() {
        return;
    }
    let Some(mati) = mati else {
        return;
    };
    let Some(masks_path) = mati.masks_path.as_deref() else {
        return;
    };
    let Some(mask_gpu) = load_podium_texture(mask_pkgs, cooked, &[masks_path]) else {
        return;
    };
    let Ok(mask_rgba) = mask_gpu.to_rgba() else {
        return;
    };
    let Some(mut diff_rgba) = take_or_decode_rgba_for_skin_paint(diffuse) else {
        return;
    };
    composite_player_skin_paint(&mut diff_rgba, &mask_rgba, &mati.paint_params);
    *diffuse = Some(GpuTexture::Rgba(diff_rgba));
}

/// Loads and decodes Vault Hunter `id`'s 3rd-person podium body mesh, optional default head mesh,
/// `Master_Player`-composited diffuse textures and normal maps (via existing `.upk` + `.tfc`
/// helpers), and `Idle_Inventory` (or fallback idle) animation clip from `game_root` (accepting
/// either the Borderlands 2 install root or `WillowGame/CookedPCConsole`).
///
/// When `CD_*_Skin_Default_SF.upk` and its `p_Masks` textures are present, both `body_diffuse`
/// and `head_diffuse` are composited with [`composite_player_skin_paint`] using `Mati_Default_Body`
/// and `Mati_Default_Head`; if absent, raw diffuse textures are kept cleanly. Missing DLC packages
/// (`Mechromancer` / `Tulip`, `Psycho` / `Lilac`) return a clean descriptive `Err(String)` without
/// panicking (**UNVERIFIED** in the running game; AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn load_vault_hunter_podium_mesh(
    game_root: &Path,
    id: VaultHunterId,
) -> Result<LoadedVaultHunterPodiumMesh, String> {
    let spec = vault_hunter_podium_spec(id);
    let cooked = resolve_podium_cooked_dir(game_root);

    let body_pkg_path = resolve_podium_package(game_root, &cooked, spec.body_package_hints)
        .ok_or_else(|| {
            if spec.is_dlc {
                format!(
                    "optional DLC package for {:?} not installed (tried {:?} under {})",
                    id,
                    spec.body_package_hints,
                    game_root.display()
                )
            } else {
                format!(
                    "streaming package for {:?} not found (tried {:?} under {})",
                    id,
                    spec.body_package_hints,
                    game_root.display()
                )
            }
        })?;
    let body_pkg = Package::load(&body_pkg_path)
        .map_err(|e| format!("loading {}: {e}", body_pkg_path.display()))?;
    let body_exp = find_skeletal_mesh_export(&body_pkg, spec.body_mesh_path).ok_or_else(|| {
        format!(
            "SkeletalMesh export {} not found in {}",
            spec.body_mesh_path,
            body_pkg_path.display()
        )
    })?;
    let body_mesh = lod0_to_skeletal_mesh(&body_pkg, body_exp)
        .map_err(|e| format!("decoding {}: {e}", spec.body_mesh_path))?;

    let skin_pkg = resolve_podium_package(game_root, &cooked, spec.skin_package_hints)
        .and_then(|p| Package::load(&p).ok());
    let body_skin_mati = skin_pkg
        .as_ref()
        .and_then(|sp| extract_skin_mati_from_package(sp, "body"))
        .or_else(|| extract_skin_mati_from_package(&body_pkg, "body"));
    let mut body_tex_pkgs: Vec<&Package> = vec![&body_pkg];
    let mut body_mask_pkgs: Vec<&Package> = Vec::with_capacity(2);
    if let Some(ref sp) = skin_pkg {
        body_tex_pkgs.push(sp);
        body_mask_pkgs.push(sp);
    }
    body_mask_pkgs.push(&body_pkg);

    let mut body_diffuse = load_podium_texture(&body_tex_pkgs, &cooked, spec.body_diffuse_paths)
        .or_else(|| {
            body_skin_mati
                .as_ref()
                .and_then(|m| m.diffuse_path.as_deref())
                .and_then(|p| load_podium_texture(&body_tex_pkgs, &cooked, &[p]))
        });
    apply_podium_skin_paint(
        &mut body_diffuse,
        body_skin_mati.as_ref(),
        &body_mask_pkgs,
        &cooked,
    );
    let body_normal = load_podium_texture(&body_tex_pkgs, &cooked, spec.body_normal_paths)
        .or_else(|| {
            body_skin_mati
                .as_ref()
                .and_then(|m| m.normal_path.as_deref())
                .and_then(|p| load_podium_texture(&body_tex_pkgs, &cooked, &[p]))
        });

    // Load Idle_Inventory (or fallback idle) clip with bone-name-matched binding.
    let mut idle_clip = None;
    let mut idle_anim_source = None;
    let mut loaded_anim_sets: Vec<(&str, AnimSet)> = Vec::new();
    for &(set_path, seq_name) in spec.idle_anim_candidates {
        let anim_set = if let Some((_, existing)) =
            loaded_anim_sets.iter().find(|(p, _)| p.eq_ignore_ascii_case(set_path))
        {
            existing
        } else {
            let Ok(decoded_set) = load_anim_set(&body_pkg, set_path) else {
                continue;
            };
            loaded_anim_sets.push((set_path, decoded_set));
            let Some((_, pushed)) = loaded_anim_sets.last() else {
                continue;
            };
            pushed
        };
        let Some(seq_idx) = anim_set
            .sequences
            .iter()
            .position(|s| s.name.eq_ignore_ascii_case(seq_name))
        else {
            continue;
        };
        if let Some(bound) = bind_sequence_by_bone_name(anim_set, seq_idx, &body_mesh.mesh) {
            idle_anim_source = Some((set_path.to_string(), anim_set.sequences[seq_idx].name.clone()));
            idle_clip = Some(bound);
            break;
        }
    }
    // Secondary fallback: if none of the explicit sequence names matched, pick the first sequence
    // containing "Idle_Inventory" or "Idle" in any already-decoded AnimSet.
    if idle_clip.is_none() {
        'outer: for (set_path, anim_set) in &loaded_anim_sets {
            for needle in ["idle_inventory", "idle_var1", "idle"] {
                if let Some(seq_idx) = anim_set
                    .sequences
                    .iter()
                    .position(|s| s.name.to_ascii_lowercase().contains(needle))
                    && let Some(bound) = bind_sequence_by_bone_name(anim_set, seq_idx, &body_mesh.mesh)
                {
                    idle_anim_source =
                        Some(((*set_path).to_string(), anim_set.sequences[seq_idx].name.clone()));
                    idle_clip = Some(bound);
                    break 'outer;
                }
            }
        }
    }
    let body_idle_pose = podium_frame0_pose(&body_mesh.mesh, idle_clip.as_ref());

    // Optional default 3rd-person head mesh + Master_Player-composited textures + bone-name master-pose map.
    let mut head_mesh = None;
    let mut head_diffuse = None;
    let mut head_normal = None;
    let mut head_to_body_bone_map = Vec::new();
    if let Some(head_pkg_path) = resolve_podium_package(game_root, &cooked, spec.head_package_hints)
        && let Ok(head_pkg) = Package::load(&head_pkg_path)
        && let Some(head_exp) = find_skeletal_mesh_export(&head_pkg, spec.head_mesh_path)
        && let Ok(decoded_head) = lod0_to_skeletal_mesh(&head_pkg, head_exp)
    {
        let head_skin_mati = skin_pkg
            .as_ref()
            .and_then(|sp| extract_skin_mati_from_package(sp, "head"))
            .or_else(|| extract_skin_mati_from_package(&head_pkg, "head"))
            .or_else(|| extract_skin_mati_from_package(&body_pkg, "head"));
        let mut head_tex_pkgs: Vec<&Package> = vec![&head_pkg, &body_pkg];
        let mut head_mask_pkgs: Vec<&Package> = Vec::with_capacity(3);
        if let Some(ref sp) = skin_pkg {
            head_tex_pkgs.push(sp);
            head_mask_pkgs.push(sp);
        }
        head_mask_pkgs.push(&head_pkg);
        head_mask_pkgs.push(&body_pkg);

        head_diffuse = load_podium_texture(&head_tex_pkgs, &cooked, spec.head_diffuse_paths)
            .or_else(|| {
                head_skin_mati
                    .as_ref()
                    .and_then(|m| m.diffuse_path.as_deref())
                    .and_then(|p| load_podium_texture(&head_tex_pkgs, &cooked, &[p]))
            });
        apply_podium_skin_paint(
            &mut head_diffuse,
            head_skin_mati.as_ref(),
            &head_mask_pkgs,
            &cooked,
        );
        head_normal = load_podium_texture(&head_tex_pkgs, &cooked, spec.head_normal_paths)
            .or_else(|| {
                head_skin_mati
                    .as_ref()
                    .and_then(|m| m.normal_path.as_deref())
                    .and_then(|p| load_podium_texture(&head_tex_pkgs, &cooked, &[p]))
            });
        head_to_body_bone_map = build_master_pose_bone_map(&body_mesh.mesh, &decoded_head.mesh);
        head_mesh = Some(decoded_head);
    }

    Ok(LoadedVaultHunterPodiumMesh {
        id,
        spec,
        body_mesh,
        body_diffuse,
        body_normal,
        head_mesh,
        head_diffuse,
        head_normal,
        idle_clip,
        idle_anim_source,
        body_idle_pose,
        head_to_body_bone_map,
    })
}

#[cfg(test)]
#[path = "skeletal_lods_tests.rs"]
mod tests;

#[cfg(test)]
mod podium_tests {
    use super::*;
    use crate::animation::{AnimSequence, RawKey};

    #[test]
    fn all_six_vault_hunter_podium_specs_are_complete_and_distinct() {
        assert_eq!(VaultHunterId::ALL.len(), 6);
        let mut body_paths = Vec::new();
        let mut head_paths = Vec::new();
        for &id in VaultHunterId::ALL {
            let spec = vault_hunter_podium_spec(id);
            assert_eq!(spec.id, id);
            assert_eq!(spec.is_dlc, id.is_dlc());
            assert!(!spec.body_package_hints.is_empty(), "{id:?} body package hints");
            assert!(!spec.body_mesh_path.is_empty(), "{id:?} body mesh path");
            assert!(!spec.body_diffuse_paths.is_empty(), "{id:?} body diffuse paths");
            assert!(!spec.body_normal_paths.is_empty(), "{id:?} body normal paths");
            assert!(!spec.head_package_hints.is_empty(), "{id:?} head package hints");
            assert!(!spec.head_mesh_path.is_empty(), "{id:?} head mesh path");
            assert!(!spec.head_diffuse_paths.is_empty(), "{id:?} head diffuse paths");
            assert!(!spec.idle_anim_candidates.is_empty(), "{id:?} idle anim candidates");
            assert!(
                spec.idle_anim_candidates
                    .iter()
                    .any(|&(_, seq)| seq.eq_ignore_ascii_case("Idle_Inventory")),
                "{id:?} should prioritize Idle_Inventory"
            );
            assert!(!body_paths.contains(&spec.body_mesh_path), "duplicate body mesh path");
            assert!(!head_paths.contains(&spec.head_mesh_path), "duplicate head mesh path");
            body_paths.push(spec.body_mesh_path);
            head_paths.push(spec.head_mesh_path);
        }
        // Verify DLC flags match Tulip (Mechromancer) and Lilac (Psycho).
        assert!(!vault_hunter_podium_spec(VaultHunterId::Siren).is_dlc);
        assert!(!vault_hunter_podium_spec(VaultHunterId::Commando).is_dlc);
        assert!(!vault_hunter_podium_spec(VaultHunterId::Gunzerker).is_dlc);
        assert!(!vault_hunter_podium_spec(VaultHunterId::Assassin).is_dlc);
        assert!(vault_hunter_podium_spec(VaultHunterId::Mechromancer).is_dlc);
        assert!(vault_hunter_podium_spec(VaultHunterId::Psycho).is_dlc);
    }

    #[test]
    fn missing_dlc_and_empty_dir_return_clean_err_without_panicking() {
        let dir = std::env::temp_dir().join(format!("ow-wf2-podium-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("WillowGame").join("CookedPCConsole")).unwrap();

        for &id in VaultHunterId::ALL {
            let err = load_vault_hunter_podium_mesh(&dir, id).unwrap_err();
            if id.is_dlc() {
                assert!(
                    err.contains("DLC"),
                    "expected DLC mention in error for {id:?}, got: {err}"
                );
            } else {
                assert!(
                    err.contains("not found"),
                    "expected not found in error for {id:?}, got: {err}"
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bind_sequence_by_bone_name_handles_extra_tracks_and_case_folding() {
        let body = SkeletalMesh::new(
            vec![
                Bone::new("Root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
                Bone::new("Pelvis", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 50.0])),
                Bone::new("Head", Some(1), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 100.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        let head = SkeletalMesh::new(
            vec![
                Bone::new("root", None, BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 0.0])),
                Bone::new("HEAD", Some(0), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 100.0])),
                Bone::new("HairStrand_01", Some(1), BoneTransform::new([0.0, 0.0, 0.0, 1.0], [0.0, 5.0, 0.0])),
            ],
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        );
        // AnimSet has an extra unknown bone ("TurretSocket") and lowercase "pelvis".
        let anim_set = AnimSet {
            version: 0,
            track_bones: vec![
                "Root".to_string(),
                "pelvis".to_string(),
                "TurretSocket".to_string(),
            ],
            sequences: vec![AnimSequence {
                name: "Idle_Inventory".to_string(),
                group: String::new(),
                frame_rate: 30.0,
                frame_count: 2,
                track_time: 2.0,
                keys: vec![
                    // Frame 0
                    RawKey { translation: [0.0, 0.0, 1.0], rotation: [0.0, 0.0, 0.0, 1.0] },
                    RawKey { translation: [0.0, 0.0, 52.0], rotation: [0.0, 0.0, 0.5, 0.8660254] },
                    RawKey { translation: [1.0, 2.0, 3.0], rotation: [0.0, 0.0, 0.0, 1.0] },
                    // Frame 1
                    RawKey { translation: [0.0, 0.0, 1.5], rotation: [0.0, 0.0, 0.0, 1.0] },
                    RawKey { translation: [0.0, 0.0, 53.0], rotation: [0.0, 0.0, -0.5, 0.8660254] },
                    RawKey { translation: [1.0, 2.0, 3.0], rotation: [0.0, 0.0, 0.0, 1.0] },
                ],
            }],
            ignored_chunks: Vec::new(),
        };
        // Strict bind refuses extra track; bone-name-matched bind succeeds cleanly.
        assert!(anim_set.bind(0, &body).is_err());
        let bound = bind_sequence_by_bone_name(&anim_set, 0, &body).expect("bone-name bind");
        assert_eq!(bound.name, "Idle_Inventory");
        assert_eq!(bound.frame_count, 2);
        assert!(bound.tracks[0].is_some());
        assert!(bound.tracks[1].is_some());
        assert!(bound.tracks[2].is_none());
        // Track 1 (non-root) is conjugated back from anim_seq convention.
        let pelvis_f0 = bound.tracks[1].as_ref().unwrap()[0];
        assert!((pelvis_f0.translation[2] - 52.0).abs() < 1e-5);
        assert!((pelvis_f0.rotation[2] - (-0.5)).abs() < 1e-5);

        let pose0 = podium_frame0_pose(&body, Some(&bound));
        assert_eq!(pose0.len(), 3);
        assert!((pose0[1].translation[2] - 52.0).abs() < 1e-5);
        // Unmatched Head bone keeps its bind pose.
        assert!((pose0[2].translation[2] - 100.0).abs() < 1e-5);

        let map = build_master_pose_bone_map(&body, &head);
        assert_eq!(map, vec![Some(0), Some(2), None]);
    }

    fn synth_prop(name: &str, value: PropValue) -> PropEntry {
        PropEntry::new(name, 0, value, None)
    }

    fn synth_vec_param(param_name: &str, rgba: [f32; 4]) -> PropValue {
        PropValue::Struct {
            ty: "VectorParameterValue".to_string(),
            start: 0,
            fields: vec![
                synth_prop("ParameterName", PropValue::Name(param_name.to_string())),
                synth_prop(
                    "ParameterValue",
                    PropValue::Struct {
                        ty: "LinearColor".to_string(),
                        start: 0,
                        fields: vec![
                            synth_prop("R", PropValue::Float(rgba[0])),
                            synth_prop("G", PropValue::Float(rgba[1])),
                            synth_prop("B", PropValue::Float(rgba[2])),
                            synth_prop("A", PropValue::Float(rgba[3])),
                        ],
                    },
                ),
            ],
        }
    }

    fn synth_scalar_param(param_name: &str, value: f32) -> PropValue {
        PropValue::Struct {
            ty: "ScalarParameterValue".to_string(),
            start: 0,
            fields: vec![
                synth_prop("ParameterName", PropValue::Name(param_name.to_string())),
                synth_prop("ParameterValue", PropValue::Float(value)),
            ],
        }
    }

    fn synth_rgba_texture(path: &str, width: u32, height: u32, rgba: Vec<u8>) -> TextureAsset {
        TextureAsset {
            path: path.to_string(),
            format: crate::texture::PixelFormat::A8R8G8B8,
            cache_name: String::new(),
            serialized_mip_count: 1,
            mips: vec![TextureMip {
                index: 0,
                flags: 0,
                decoded_bytes: rgba.len() as u32,
                stored_bytes: rgba.len() as u32,
                offset: 0,
                width,
                height,
                rgba,
            }],
        }
    }

    #[test]
    fn parse_player_skin_paint_params_decodes_three_zones_and_guards_bad_values() {
        // Property list without any zone color vector returns None (even with emissive).
        let emissive_only = vec![synth_prop(
            "VectorParameterValues",
            PropValue::Array(vec![synth_vec_param("p_EmissiveColor", [0.2, 4.0, 8.0, 1.0])]),
        )];
        assert!(parse_player_skin_paint_params(&emissive_only).is_none());

        // Synthetic 3-zone parameters: includes HDR > 2.0, negative clamp, NaN ignored, and
        // omitted Zone C defaulting cleanly to [1.0, 1.0, 1.0].
        let entries = vec![
            synth_prop(
                "VectorParameterValues",
                PropValue::Array(vec![
                    synth_vec_param("p_AColorMidtone", [0.15, 0.25, 0.85, 1.0]),
                    synth_vec_param("p_AColorHilight", [0.40, 0.65, 2.50, 1.0]),
                    synth_vec_param("p_AColorShadow", [-0.50, 0.05, 0.20, 1.0]),
                    // Non-finite override after valid midtone must be ignored.
                    synth_vec_param("p_AColorMidtone", [f32::NAN, 0.5, 0.5, 1.0]),
                    synth_vec_param("p_BColorMidtone", [0.80, 0.20, 0.10, 1.0]),
                    synth_vec_param("p_EmissiveColor", [0.0, 10.0, 12.0, 1.0]),
                ]),
            ),
            synth_prop(
                "ScalarParameterValues",
                PropValue::Array(vec![
                    synth_scalar_param("p_HighlightsIntensity", 1.5),
                    synth_scalar_param("p_ShadowsIntensity", f32::INFINITY),
                ]),
            ),
        ];

        let parsed = parse_player_skin_paint_params(&entries).expect("valid skin paint params");
        assert!((parsed.zone_a.midtone[2] - 0.85).abs() < 1e-5);
        assert!((parsed.zone_a.hilight[2] - 2.50).abs() < 1e-5, "HDR > 2.0 preserved");
        assert!((parsed.zone_a.shadow[0] - 0.0).abs() < 1e-5, "negative clamped to 0");
        // Zone B shadow/hilight fall back to midtone when omitted.
        assert_eq!(parsed.zone_b.shadow, parsed.zone_b.midtone);
        assert_eq!(parsed.zone_b.hilight, parsed.zone_b.midtone);
        // Omitted Zone C defaults to neutral [1.0, 1.0, 1.0].
        assert_eq!(parsed.zone_c.midtone, [1.0, 1.0, 1.0]);
        assert!((parsed.highlights_intensity - 1.5).abs() < 1e-5);
        // Non-finite shadow scalar ignored -> Master_Player default 2.0.
        assert!((parsed.shadows_intensity - 2.0).abs() < 1e-5);
    }

    #[test]
    fn composite_player_skin_paint_paints_rgb_zones_and_preserves_unmasked_skin() {
        let params = PlayerSkinPaintParams::new(
            // Zone A: vivid blue (shadow deep navy, midtone royal blue, highlight bright cyan-blue)
            PlayerSkinZoneRamp::new([0.02, 0.04, 0.20], [0.08, 0.14, 0.80], [0.35, 0.70, 1.00]),
            // Zone B: vivid orange-red
            PlayerSkinZoneRamp::new([0.30, 0.05, 0.01], [0.90, 0.25, 0.04], [1.00, 0.60, 0.10]),
            // Zone C: vivid green
            PlayerSkinZoneRamp::new([0.02, 0.20, 0.04], [0.06, 0.75, 0.12], [0.30, 1.00, 0.35]),
            1.0,
            1.0,
        );

        // 4x2 diffuse:
        // Row 0: neutral grey [180, 180, 180, 210] across all 4 columns
        // Row 1: col0 grey, col1 grey, col2 warm skin [212, 164, 136, 255], col3 neutral grey
        let dif_rgba = vec![
            180, 180, 180, 210, 180, 180, 180, 210, 180, 180, 180, 210, 180, 180, 180, 210,
            180, 180, 180, 255, 180, 180, 180, 255, 212, 164, 136, 255, 180, 180, 180, 255,
        ];
        let mut diff = synth_rgba_texture("Synth.Body_Dif", 4, 2, dif_rgba);

        // 8x2 side-by-side mask (left half x=0..4 light map; right half x=4..8 zone mask):
        // Row 0:
        //   col0: light=(0,0)     zone=A(255,0,0)   -> Zone A midtone (blue)
        //   col1: light=(255,0)   zone=A(255,0,0)   -> Zone A highlight (brighter cyan-blue)
        //   col2: light=(0,0)     zone=B(0,255,0)   -> Zone B midtone (orange-red)
        //   col3: light=(0,0)     zone=C(0,0,255)   -> Zone C midtone (green)
        // Row 1:
        //   col0: light=(0,255)   zone=A(255,0,0)   -> Zone A shadow (darker navy)
        //   col1: light=(0,0)     zone=A(128,0,0)   -> 50% blended Zone A
        //   col2: light=(255,255) zone=(0,0,0)      -> Unmasked skin (MUST stay untouched!)
        //   col3: light=(0,0)     zone=(0,0,0)      -> Unmasked grey (MUST stay untouched!)
        let mask_rgba = vec![
            // Row 0 left half (light: R=hi, G=lo)
            0, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255,
            // Row 0 right half (zones: R=A, G=B, B=C)
            255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255,
            // Row 1 left half
            0, 255, 0, 255, 0, 0, 0, 255, 255, 255, 0, 255, 0, 0, 0, 255,
            // Row 1 right half
            255, 0, 0, 255, 128, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0, 255,
        ];
        let mask = synth_rgba_texture("Synth.Body_Msk", 8, 2, mask_rgba);

        composite_player_skin_paint(&mut diff, &mask, &params);
        let px = &diff.mips[0].rgba;
        let at = |x: usize, y: usize| -> [u8; 4] {
            let o = (y * 4 + x) * 4;
            [px[o], px[o + 1], px[o + 2], px[o + 3]]
        };

        let za_mid = at(0, 0);
        let za_hi = at(1, 0);
        let zb_mid = at(2, 0);
        let zc_mid = at(3, 0);
        let za_sh = at(0, 1);
        let za_half = at(1, 1);
        let unmasked_skin = at(2, 1);
        let unmasked_grey = at(3, 1);

        // Alpha preserved on painted row.
        assert_eq!(za_mid[3], 210);
        // Zone A is vivid blue, highlight brighter than midtone, shadow darker than midtone.
        assert!(za_mid[2] > za_mid[0] + 60 && za_mid[2] > za_mid[1] + 50, "Zone A blue: {za_mid:?}");
        assert!(za_hi[1] > za_mid[1] + 40 && za_hi[2] >= za_mid[2], "Zone A highlight: {za_hi:?}");
        assert!(za_sh[2] < za_mid[2] - 40, "Zone A shadow: {za_sh:?}");
        // Zone B is orange-red.
        assert!(zb_mid[0] > zb_mid[1] + 40 && zb_mid[1] > zb_mid[2] + 30, "Zone B orange: {zb_mid:?}");
        // Zone C is vivid green.
        assert!(zc_mid[1] > zc_mid[0] + 60 && zc_mid[1] > zc_mid[2] + 50, "Zone C green: {zc_mid:?}");
        // 50% weight lands strictly between unmasked grey [180] and full Zone A midtone.
        assert!(
            za_half[0] > za_mid[0] && za_half[0] < 180,
            "partial Zone A blend: {za_half:?} vs mid {za_mid:?}"
        );
        // Unmasked skin and grey are preserved byte-for-byte.
        assert_eq!(unmasked_skin, [212, 164, 136, 255], "unmasked face/skin must stay untouched");
        assert_eq!(unmasked_grey, [180, 180, 180, 255], "unmasked grey must stay untouched");
    }

    #[test]
    fn composite_player_skin_paint_handles_mismatched_dims_and_non_finite_params() {
        // 1. Resolution mismatch: 8x4 diffuse paired with 4x2 mask (left=light, right=zones).
        let mut diff_hi = synth_rgba_texture("Synth.Hi_Dif", 8, 4, vec![192, 192, 192, 255].repeat(32));
        // 4x2 mask: left half=(0,0), right half col2=Zone A(255,0,0), col3=Unmasked(0,0,0).
        let mask_lo = synth_rgba_texture(
            "Synth.Lo_Msk",
            4,
            2,
            vec![
                0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255,
                0, 0, 0, 255, 0, 0, 0, 255, 255, 0, 0, 255, 0, 0, 0, 255,
            ],
        );
        let params = PlayerSkinPaintParams::new(
            PlayerSkinZoneRamp::new([0.05, 0.05, 0.05], [0.05, 0.05, 0.05], [0.05, 0.05, 0.05]),
            PlayerSkinZoneRamp::default(),
            PlayerSkinZoneRamp::default(),
            1.0,
            1.0,
        );
        composite_player_skin_paint(&mut diff_hi, &mask_lo, &params);
        // Left half of diffuse (x=0..4) maps to right-half col 2 (Zone A -> matte dark).
        assert!(diff_hi.mips[0].rgba[0] < 70, "left half painted dark: {:?}", &diff_hi.mips[0].rgba[0..4]);
        // Right half of diffuse (x=4..8) maps to right-half col 3 (unmasked -> 192 untouched).
        let right_off = 4 * 4;
        assert_eq!(&diff_hi.mips[0].rgba[right_off..right_off + 4], &[192, 192, 192, 255]);

        // 2. Non-finite & negative parameters must never panic and must produce valid clamped bytes.
        let bad_params = PlayerSkinPaintParams::new(
            PlayerSkinZoneRamp::new(
                [f32::NAN, f32::INFINITY, -3.0],
                [f32::NEG_INFINITY, f32::NAN, -1.0],
                [f32::INFINITY, -2.0, f32::NAN],
            ),
            PlayerSkinZoneRamp::default(),
            PlayerSkinZoneRamp::default(),
            f32::NAN,
            f32::INFINITY,
        );
        let mut diff_bad = synth_rgba_texture("Synth.Bad_Dif", 2, 1, vec![160, 140, 120, 255, 200, 150, 110, 255]);
        composite_player_skin_paint(&mut diff_bad, &mask_lo, &bad_params);
        // Pixel 0 (Zone A with NaN/negative/Inf stops sanitized -> finite clamped dark/saturated output).
        assert_eq!(diff_bad.mips[0].rgba[3], 255);
        // Pixel 1 (unmasked) stays completely untouched.
        assert_eq!(&diff_bad.mips[0].rgba[4..8], &[200, 150, 110, 255]);
    }

    #[test]
    #[ignore = "requires a local Borderlands 2 installation (OW_BL2_ROOT or Steam default)"]
    fn real_install_all_six_vault_hunters_apply_master_player_skin_paint() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(root.is_dir(), "BL2 install root not found at {}", root.display());
        let cooked = resolve_podium_cooked_dir(&root);

        // Computes (mean_r_x10, mean_g_x10, mean_b_x10, mean_sat_pct_x10) on the top mip using
        // integer arithmetic so formatting obeys rule N6.
        let rgba_stats = |tex: &TextureAsset| -> (u64, u64, u64, u64) {
            let mip = tex.mips.first().expect("non-empty mip");
            let px_count = (mip.width as u64) * (mip.height as u64);
            assert!(px_count > 0);
            let mut sr = 0u64;
            let mut sg = 0u64;
            let mut sb = 0u64;
            let mut ssat = 0u64;
            for px in mip.rgba.chunks_exact(4).take(px_count as usize) {
                let (r, g, b) = (u64::from(px[0]), u64::from(px[1]), u64::from(px[2]));
                sr += r;
                sg += g;
                sb += b;
                let max_c = r.max(g).max(b);
                let min_c = r.min(g).min(b);
                if max_c > 0 {
                    ssat += ((max_c - min_c) * 1000) / max_c;
                }
            }
            (
                (sr * 10) / px_count,
                (sg * 10) / px_count,
                (sb * 10) / px_count,
                ssat / px_count,
            )
        };

        let mean_abs_delta_x10 = |a: &TextureAsset, b: &TextureAsset| -> u64 {
            let ma = a.mips.first().expect("mip a");
            let mb = b.mips.first().expect("mip b");
            assert_eq!((ma.width, ma.height), (mb.width, mb.height));
            let px_count = (ma.width as u64) * (ma.height as u64);
            let mut sum = 0u64;
            for (pa, pb) in ma.rgba.chunks_exact(4).zip(mb.rgba.chunks_exact(4)).take(px_count as usize) {
                sum += u64::from(pa[0].abs_diff(pb[0]))
                    + u64::from(pa[1].abs_diff(pb[1]))
                    + u64::from(pa[2].abs_diff(pb[2]));
            }
            (sum * 10) / (px_count * 3)
        };

        let mut verified = 0usize;
        for &id in VaultHunterId::ALL {
            let spec = vault_hunter_podium_spec(id);
            let loaded = load_vault_hunter_podium_mesh(&root, id)
                .unwrap_or_else(|e| panic!("failed to load {id:?}: {e}"));
            let skin_pkg_path = resolve_podium_package(&root, &cooked, spec.skin_package_hints)
                .unwrap_or_else(|| panic!("skin package missing for {id:?}"));
            let skin_pkg = Package::load(&skin_pkg_path).expect("load skin pkg");
            let body_pkg_path = resolve_podium_package(&root, &cooked, spec.body_package_hints)
                .expect("body pkg path");
            let body_pkg = Package::load(&body_pkg_path).expect("load body pkg");
            let head_pkg_path = resolve_podium_package(&root, &cooked, spec.head_package_hints)
                .expect("head pkg path");
            let head_pkg = Package::load(&head_pkg_path).expect("load head pkg");

            let body_mati = extract_skin_mati_from_package(&skin_pkg, "body")
                .unwrap_or_else(|| panic!("{id:?} missing body MATI"));
            let head_mati = extract_skin_mati_from_package(&skin_pkg, "head")
                .unwrap_or_else(|| panic!("{id:?} missing head MATI"));
            assert!(body_mati.masks_path.is_some(), "{id:?} body p_Masks path");
            assert!(head_mati.masks_path.is_some(), "{id:?} head p_Masks path");
            assert!(loaded.body_normal.is_some(), "{id:?} body normal map");
            assert!(loaded.head_normal.is_some(), "{id:?} head normal map");

            let raw_body = load_podium_texture(&[&body_pkg, &skin_pkg], &cooked, spec.body_diffuse_paths)
                .expect("raw body diffuse")
                .to_rgba()
                .expect("raw body rgba");
            let raw_head = load_podium_texture(&[&head_pkg, &body_pkg, &skin_pkg], &cooked, spec.head_diffuse_paths)
                .expect("raw head diffuse")
                .to_rgba()
                .expect("raw head rgba");

            let GpuTexture::Rgba(ref baked_body) = loaded.body_diffuse.expect("baked body diffuse") else {
                panic!("{id:?} body_diffuse was not composited into GpuTexture::Rgba");
            };
            let GpuTexture::Rgba(ref baked_head) = loaded.head_diffuse.expect("baked head diffuse") else {
                panic!("{id:?} head_diffuse was not composited into GpuTexture::Rgba");
            };

            let (br0, bg0, bb0, bs0) = rgba_stats(&raw_body);
            let (br1, bg1, bb1, bs1) = rgba_stats(baked_body);
            let b_delta = mean_abs_delta_x10(&raw_body, baked_body);

            let (hr0, hg0, hb0, hs0) = rgba_stats(&raw_head);
            let (hr1, hg1, hb1, hs1) = rgba_stats(baked_head);
            let h_delta = mean_abs_delta_x10(&raw_head, baked_head);

            eprintln!(
                "[POLISH-SKIN] {id:?} BODY ({} | masks={}): before RGB=({}.{},{}.{},{}.{}) sat={}.{}% -> after RGB=({}.{},{}.{},{}.{}) sat={}.{}% | delta={}.{}",
                body_mati.material_path,
                body_mati.masks_path.as_deref().unwrap_or("NONE"),
                br0 / 10, br0 % 10, bg0 / 10, bg0 % 10, bb0 / 10, bb0 % 10, bs0 / 10, bs0 % 10,
                br1 / 10, br1 % 10, bg1 / 10, bg1 % 10, bb1 / 10, bb1 % 10, bs1 / 10, bs1 % 10,
                b_delta / 10, b_delta % 10,
            );
            eprintln!(
                "[POLISH-SKIN] {id:?} HEAD ({} | masks={}): before RGB=({}.{},{}.{},{}.{}) sat={}.{}% -> after RGB=({}.{},{}.{},{}.{}) sat={}.{}% | delta={}.{}",
                head_mati.material_path,
                head_mati.masks_path.as_deref().unwrap_or("NONE"),
                hr0 / 10, hr0 % 10, hg0 / 10, hg0 % 10, hb0 / 10, hb0 % 10, hs0 / 10, hs0 % 10,
                hr1 / 10, hr1 % 10, hg1 / 10, hg1 % 10, hb1 / 10, hb1 % 10, hs1 / 10, hs1 % 10,
                h_delta / 10, h_delta % 10,
            );

            assert!(b_delta > 20, "{id:?} body paint delta too small ({b_delta})");
            assert!(h_delta > 20, "{id:?} head paint delta too small ({h_delta})");

            match id {
                VaultHunterId::Siren => {
                    assert!(hb1 > hg1, "Maya head must shift blue for her hair (after B={hb1} vs G={hg1})");
                }
                VaultHunterId::Assassin => {
                    assert!(br1 * 2 < br0, "Zer0 body must turn matte dark (before R={br0}, after R={br1})");
                    assert!(hr1 * 2 < hr0, "Zer0 head must turn matte dark (before R={hr0}, after R={hr1})");
                }
                VaultHunterId::Psycho => {
                    assert!(bs1 > bs0, "Krieg body saturation must increase (before={bs0}, after={bs1})");
                    assert!(br1 > bb1 + 200, "Krieg body must shift warm orange (after R={br1} vs B={bb1})");
                }
                _ => {}
            }
            verified += 1;
        }
        assert_eq!(verified, 6, "all 6/6 Vault Hunters must decode and composite Master_Player skin paint");
    }

    #[test]
    #[ignore = "requires a local Borderlands 2 installation (OW_BL2_ROOT or Steam default)"]
    fn real_install_all_six_vault_hunter_podium_meshes_decode() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        assert!(
            root.is_dir(),
            "BL2 install root not found at {}",
            root.display()
        );

        let mut decoded_count = 0usize;
        for &id in VaultHunterId::ALL {
            match load_vault_hunter_podium_mesh(&root, id) {
                Ok(loaded) => {
                    decoded_count += 1;
                    let body_verts = loaded.body_mesh.mesh.vertices.len();
                    let body_tris = loaded.body_mesh.mesh.indices.len() / 3;
                    let body_bones = loaded.body_mesh.mesh.bones.len();
                    let (head_verts, head_tris, head_bones, head_matched) =
                        if let Some(ref hm) = loaded.head_mesh {
                            (
                                hm.mesh.vertices.len(),
                                hm.mesh.indices.len() / 3,
                                hm.mesh.bones.len(),
                                loaded.head_to_body_bone_map.iter().filter(|m| m.is_some()).count(),
                            )
                        } else {
                            (0, 0, 0, 0)
                        };
                    let anim_desc = match (&loaded.idle_anim_source, &loaded.idle_clip) {
                        (Some((set_p, seq_n)), Some(clip)) => {
                            let tracked = clip.tracks.iter().filter(|t| t.is_some()).count();
                            format!("{set_p}:{seq_n} ({} frames, {tracked}/{body_bones} bones)", clip.frame_count)
                        }
                        _ => "NONE".to_string(),
                    };
                    eprintln!(
                        "[WF2] {id:?}: body=({body_verts} verts, {body_tris} tris, {body_bones} bones) \
                         head=({head_verts} verts, {head_tris} tris, {head_bones} bones, {head_matched} mapped) \
                         tex=(body_dif={}, body_nrm={}, head_dif={}, head_nrm={}) anim={anim_desc}",
                        loaded.body_diffuse.is_some(),
                        loaded.body_normal.is_some(),
                        loaded.head_diffuse.is_some(),
                        loaded.head_normal.is_some(),
                    );
                    assert!(body_verts > 0, "{id:?} body verts");
                    assert!(body_tris > 0, "{id:?} body tris");
                    assert!(loaded.body_diffuse.is_some(), "{id:?} body diffuse texture");
                    assert!(loaded.head_mesh.is_some(), "{id:?} head mesh");
                    assert!(loaded.head_diffuse.is_some(), "{id:?} head diffuse texture");
                    assert!(loaded.idle_clip.is_some(), "{id:?} idle animation clip");
                }
                Err(err) => {
                    eprintln!("[WF2] {id:?}: FAILED -> {err}");
                    if !id.is_dlc() {
                        panic!("base Vault Hunter {id:?} failed to decode: {err}");
                    }
                }
            }
        }
        eprintln!("[WF2] Decoded {decoded_count}/6 Vault Hunter podium meshes.");
        assert!(decoded_count >= 4, "at least all 4 base classes must decode");

        // Also confirm CookedPCConsole path input (used by `ow-host::play::rerez_maya`) resolves
        // both base and installed DLC classes + TFC textures identically.
        let cooked = install::cooked_folder(&root).unwrap().expect("CookedPCConsole");
        let mut cooked_decoded = 0usize;
        for &id in VaultHunterId::ALL {
            if let Ok(loaded) = load_vault_hunter_podium_mesh(&cooked, id) {
                cooked_decoded += 1;
                assert!(loaded.body_diffuse.is_some(), "{id:?} cooked-path body diffuse");
                assert!(loaded.idle_clip.is_some(), "{id:?} cooked-path idle clip");
            }
        }
        assert_eq!(
            cooked_decoded, decoded_count,
            "CookedPCConsole path must decode the same Vault Hunters as install root"
        );
    }
}
