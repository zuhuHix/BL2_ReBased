//! Owner: lane V3-BSP-RENDER (Track V: Sanctuary Visuals Polish). UE3 BSP (`Engine.Model` and
//! `Engine.ModelComponent`) binary decoder, polygon validator/triangulator, UV projector, and
//! material-grouped surface batch builder.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Direct Rust port of the repo's observed package
//! decoder (`tools/bsp_decode.py`, `tools/prepare_bsp.py`, `tools/calibrate_bsp_uv.py`,
//! `docs/verification/SANCTUARY_BSP_POLYGONS.md`, `docs/verification/BSP_TEXTURE_AXES.md`).
//!
//! **What is observed versus UNVERIFIED.**
//! - Array framing, node/surface/vertex cross-references, plane agreement, convexity, component
//!   membership, and surface texture-axis field roles (`Base`, `TextureU`, `TextureV`) follow the
//!   observed Sanctuary root `Engine.Model` / `Engine.ModelComponent` layout and editor `Polys`
//!   cross-check (`tools/crosscheck_bsp_polys.py`).
//! - `PolyFlags` bit masks (`PF_INVISIBLE`, `PF_NOT_SOLID`, `PF_FAKE_BACKDROP`, `PF_TWO_SIDED`,
//!   `PF_PORTAL`), the default texel scale (`DEFAULT_TEXEL_SCALE = 128.0`), UV V-axis orientation,
//!   optional trailing `NumSharedSides` interpretation, lighting blocks, and in-game rendering
//!   parity all remain **UNVERIFIED** in the running game (AGENTS.md rule 7).

use std::fmt;

use ow_core::num::sqrt_f64;
use ow_core::{DetMap, DetSet};
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, ArrayTyper, PropError};
use ow_package::reader::ReadError;

/// Maximum element count accepted in any serialized BSP array (`tools/bsp_decode.py` `MAX_ITEMS`).
pub const MAX_ITEMS: u32 = 1_000_000;
/// Maximum allowed distance (cm / uu) of a polygon vertex from its node or surface plane
/// (`tools/bsp_decode.py` `PLANE_TOLERANCE`).
pub const PLANE_TOLERANCE: f64 = 0.02;
/// Maximum allowed deviation from unit length or between stored normal vector and surface plane normal.
pub const NORMAL_TOLERANCE: f64 = 0.001;
/// Minimum allowed dot product between node plane normal and surface plane normal.
pub const PLANE_DOT_MIN: f64 = 0.999;
/// Minimum allowed polygon boundary edge length (uu).
pub const MIN_EDGE_LENGTH: f64 = 1e-6;
/// Default world units (uu) per texture repeat for unit-length surface texture axes
/// (`tools/prepare_bsp.py` `TEXEL_SCALE`). **UNVERIFIED** in the running game.
pub const DEFAULT_TEXEL_SCALE: f32 = 128.0;

/// Expected root `Engine.Model` property prefix (bytes before the tagged property stream).
pub const MODEL_PROPERTY_OFFSET: usize = 4;
/// Expected root `Engine.ModelComponent` property prefix (bytes before the tagged property stream).
pub const MODEL_COMPONENT_PROPERTY_OFFSET: usize = 8;

/// Standard UE3 `EPolyFlags` bit: surface is invisible (not drawn). **UNVERIFIED** for BL2.
pub const PF_INVISIBLE: u32 = 0x0000_0001;
/// Standard UE3 `EPolyFlags` bit: surface is non-solid. **UNVERIFIED** for BL2.
pub const PF_NOT_SOLID: u32 = 0x0000_0008;
/// Standard UE3 `EPolyFlags` bit: fake backdrop / sky portal surface. **UNVERIFIED** for BL2.
pub const PF_FAKE_BACKDROP: u32 = 0x0000_0040;
/// Standard UE3 `EPolyFlags` bit: surface renders two-sided. **UNVERIFIED** for BL2.
pub const PF_TWO_SIDED: u32 = 0x0000_0100;
/// Standard UE3 `EPolyFlags` bit: zone portal (non-renderable). **UNVERIFIED** for BL2.
pub const PF_PORTAL: u32 = 0x0400_0000;
/// Default bitmask of non-renderable surface flags omitted when building render batches
/// (`PF_INVISIBLE | PF_FAKE_BACKDROP | PF_PORTAL`). **UNVERIFIED** for BL2.
pub const PF_NON_RENDERABLE_MASK: u32 = PF_INVISIBLE | PF_FAKE_BACKDROP | PF_PORTAL;

const ROOT_PREFIX_BYTES: usize = 28;
const VECTOR_STRIDE: u32 = 12;
const POINT_STRIDE: u32 = 12;
const NODE_STRIDE: u32 = 64;
const SURFACE_STRIDE: u32 = 60;
const VERTEX_STRIDE: u32 = 24;
const LIGHTING_BLOCK_KIND_NONE: u32 = 0;
const LIGHTING_BLOCK_KIND_MAP: u32 = 2;
const LIGHTING_BLOCK_FIXED_BYTES: usize = 64;

/// Why a BSP model, component, or surface batch decode failed.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BspError {
    Read(ReadError),
    Package(PackageError),
    Props(PropError),
    /// Export is not a direct child of `TheWorld.PersistentLevel` (`Engine.Level`) of the expected class.
    NotPersistentLevelRoot { expected_class: &'static str },
    /// Payload ended before a required field or array completed.
    TruncatedPayload { needed: usize, remaining: usize },
    /// Root Model native prefix was not 28 zero bytes (or contained non-finite floats in relaxed mode).
    UnsupportedPrefix,
    /// Bulk array header stride did not match the expected element stride.
    UnsupportedArrayStride { expected: u32, actual: u32 },
    /// Serialized array count exceeded `MAX_ITEMS` or the remaining payload capacity.
    InvalidArrayCount { count: u32 },
    /// Model self-reference did not match the export index.
    SelfReferenceMismatch { expected: i32, actual: i32 },
    /// A vector, point, plane, or prefix float was NaN or infinite.
    NonFiniteGeometry,
    /// Node vertex range or surface index was invalid.
    InvalidPolygonRange { node: usize },
    /// Surface normal index fell outside the vector pool.
    InvalidNormalIndex { surface: usize, index: i32 },
    /// Surface normal vector disagreed with the surface plane normal.
    NormalDisagreement { surface: usize },
    /// Surface texture base point or U/V axis index fell outside its pool.
    InvalidTextureAxisReference { surface: usize },
    /// Vertex record point index fell outside the point pool.
    InvalidPointReference { node: usize, point: i32 },
    /// Polygon had fewer than 3 points or duplicate points.
    DegeneratePolygon { node: usize },
    /// Node plane normal was not unit length.
    NonUnitPlane { node: usize },
    /// A polygon point lay farther than `PLANE_TOLERANCE` from its plane.
    PointOffPlane { node: usize },
    /// Polygon contained a zero-length boundary edge.
    ZeroLengthEdge { node: usize },
    /// Polygon was non-convex or reversed relative to its plane normal.
    NonConvexOrReversedPolygon { node: usize },
    /// Fan triangulation produced a negatively oriented triangle.
    ReversedFanTriangle { node: usize },
    /// Polygon produced no non-degenerate fan triangles.
    ZeroAreaPolygon { node: usize },
    /// Node plane and surface plane disagreed in orientation or distance.
    PlaneDisagreement { node: usize },
    /// `ModelComponent` header did not reference the model or did not carry version 1.
    UnsupportedComponentHeader,
    /// `ModelComponent` element count was zero or exceeded the model's polygon count.
    InvalidElementCount { count: u32 },
    /// `ModelComponent` element carried an unrecognized lighting block kind.
    UnsupportedLightingBlock { kind: u32 },
    /// `ModelComponent` element self-reference did not match the component's export index.
    ElementSelfReferenceMismatch { expected: i32, actual: i32 },
    /// `ModelComponent` element node list was empty, had duplicates, was out of range, or mismatched material.
    InvalidElementMembership,
    /// `ModelComponent` payload carried unexpected trailing bytes.
    ComponentTrailingBytes { remaining: usize },
    /// `ModelComponent` node list disagreed with the union of its element node lists.
    ComponentMembershipDisagreement,
    /// A model node's component ordinal or position did not match the component listing it.
    NodeBackreferenceMismatch { node: usize },
    /// Components did not cover `0..model.polygons.len()` exactly once, or repeated an ordinal.
    CoverageMismatch,
    /// UV texel scale was non-finite or not positive.
    InvalidTexelScale,
    /// Projected UV coordinate overflowed to non-finite.
    NonFiniteUv { node: usize },
    /// Surface batch vertex count exceeded `u32::MAX`.
    VertexIndexOverflow,
}

impl fmt::Display for BspError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BspError::Read(e) => e.fmt(f),
            BspError::Package(e) => e.fmt(f),
            BspError::Props(e) => e.fmt(f),
            BspError::NotPersistentLevelRoot { expected_class } => {
                write!(
                    f,
                    "BSP object is not a {expected_class} directly owned by TheWorld.PersistentLevel"
                )
            }
            BspError::TruncatedPayload { needed, remaining } => {
                write!(
                    f,
                    "truncated BSP payload: needed {needed} bytes, {remaining} remaining"
                )
            }
            BspError::UnsupportedPrefix => f.write_str("unsupported BSP Model prefix"),
            BspError::UnsupportedArrayStride { expected, actual } => {
                write!(
                    f,
                    "unsupported BSP array stride: expected {expected}, got {actual}"
                )
            }
            BspError::InvalidArrayCount { count } => {
                write!(f, "invalid BSP array count: {count}")
            }
            BspError::SelfReferenceMismatch { expected, actual } => {
                write!(
                    f,
                    "BSP Model self reference mismatch: expected {expected}, got {actual}"
                )
            }
            BspError::NonFiniteGeometry => f.write_str("non-finite BSP geometry"),
            BspError::InvalidPolygonRange { node } => {
                write!(f, "invalid BSP polygon vertex range or surface on node {node}")
            }
            BspError::InvalidNormalIndex { surface, index } => {
                write!(f, "invalid BSP surface normal index {index} on surface {surface}")
            }
            BspError::NormalDisagreement { surface } => {
                write!(f, "BSP surface normal vector and plane normal disagree on surface {surface}")
            }
            BspError::InvalidTextureAxisReference { surface } => {
                write!(f, "invalid BSP surface texture reference on surface {surface}")
            }
            BspError::InvalidPointReference { node, point } => {
                write!(f, "invalid BSP point reference {point} on node {node}")
            }
            BspError::DegeneratePolygon { node } => {
                write!(f, "degenerate BSP polygon on node {node}")
            }
            BspError::NonUnitPlane { node } => {
                write!(f, "non-unit BSP plane normal on node {node}")
            }
            BspError::PointOffPlane { node } => {
                write!(f, "BSP polygon point does not lie on its plane on node {node}")
            }
            BspError::ZeroLengthEdge { node } => {
                write!(f, "zero-length BSP polygon edge on node {node}")
            }
            BspError::NonConvexOrReversedPolygon { node } => {
                write!(f, "non-convex or reversed BSP polygon on node {node}")
            }
            BspError::ReversedFanTriangle { node } => {
                write!(f, "reversed BSP fan triangle on node {node}")
            }
            BspError::ZeroAreaPolygon { node } => {
                write!(f, "zero-area BSP polygon on node {node}")
            }
            BspError::PlaneDisagreement { node } => {
                write!(f, "BSP node and surface planes disagree on node {node}")
            }
            BspError::UnsupportedComponentHeader => {
                f.write_str("unsupported BSP ModelComponent header")
            }
            BspError::InvalidElementCount { count } => {
                write!(f, "invalid BSP ModelComponent element count: {count}")
            }
            BspError::UnsupportedLightingBlock { kind } => {
                write!(f, "unsupported BSP ModelComponent lighting block kind {kind}")
            }
            BspError::ElementSelfReferenceMismatch { expected, actual } => {
                write!(
                    f,
                    "BSP ModelComponent element self reference mismatch: expected {expected}, got {actual}"
                )
            }
            BspError::InvalidElementMembership => {
                f.write_str("invalid BSP ModelComponent element node membership or material")
            }
            BspError::ComponentTrailingBytes { remaining } => {
                write!(
                    f,
                    "unexpected trailing bytes in BSP ModelComponent: {remaining}"
                )
            }
            BspError::ComponentMembershipDisagreement => {
                f.write_str("BSP ModelComponent node list disagrees with element union")
            }
            BspError::NodeBackreferenceMismatch { node } => {
                write!(f, "BSP node {node} component backreference mismatch")
            }
            BspError::CoverageMismatch => {
                f.write_str("BSP components do not cover every Model node exactly once")
            }
            BspError::InvalidTexelScale => {
                f.write_str("BSP texel scale must be finite and positive")
            }
            BspError::NonFiniteUv { node } => {
                write!(f, "non-finite BSP UV coordinate on node {node}")
            }
            BspError::VertexIndexOverflow => {
                f.write_str("BSP surface batch vertex count exceeds u32::MAX")
            }
        }
    }
}

impl std::error::Error for BspError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            BspError::Read(e) => Some(e),
            BspError::Package(e) => e.source(),
            BspError::Props(e) => e.source(),
            _ => None,
        }
    }
}

impl From<ReadError> for BspError {
    fn from(e: ReadError) -> Self {
        BspError::Read(e)
    }
}

impl From<PackageError> for BspError {
    fn from(e: PackageError) -> Self {
        BspError::Package(e)
    }
}

impl From<PropError> for BspError {
    fn from(e: PropError) -> Self {
        BspError::Props(e)
    }
}

fn try_vec_with_capacity<T>(cap: usize) -> Result<Vec<T>, BspError> {
    let mut out = Vec::new();
    out.try_reserve_exact(cap).map_err(|_| BspError::InvalidArrayCount {
        count: u32::try_from(cap).unwrap_or(u32::MAX),
    })?;
    Ok(out)
}

/// Bounds-checked little-endian slice cursor matching `tools/bsp_decode.py` `Cursor`.
struct Cursor<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl<'a> Cursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, offset: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.offset)
    }

    fn take(&mut self, size: usize) -> Result<&'a [u8], BspError> {
        let remaining = self.remaining();
        if size > remaining {
            return Err(BspError::TruncatedPayload {
                needed: size,
                remaining,
            });
        }
        let start = self.offset;
        let end = start.checked_add(size).ok_or(BspError::TruncatedPayload {
            needed: size,
            remaining,
        })?;
        let slice = self.bytes.get(start..end).ok_or(BspError::TruncatedPayload {
            needed: size,
            remaining,
        })?;
        self.offset = end;
        Ok(slice)
    }

    fn read_u16(&mut self) -> Result<u16, BspError> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, BspError> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_i32(&mut self) -> Result<i32, BspError> {
        let b = self.take(4)?;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32, BspError> {
        let bits = self.read_u32()?;
        Ok(f32::from_bits(bits))
    }

    fn read_finite_f32(&mut self) -> Result<f32, BspError> {
        let value = self.read_f32()?;
        if !value.is_finite() {
            return Err(BspError::NonFiniteGeometry);
        }
        Ok(value)
    }

    /// Reads the framing header of a bulk (`bulk == true`) or plain (`bulk == false`) array
    /// and validates its count against `MAX_ITEMS` and the remaining payload bytes.
    fn array_count(&mut self, stride: u32, bulk: bool) -> Result<usize, BspError> {
        if bulk {
            let actual = self.read_u32()?;
            if actual != stride {
                return Err(BspError::UnsupportedArrayStride {
                    expected: stride,
                    actual,
                });
            }
        }
        let count = self.read_u32()?;
        let stride_usize = stride as usize;
        let max_by_remaining = self
            .remaining()
            .checked_div(stride_usize)
            .ok_or(BspError::InvalidArrayCount { count })?;
        if count > MAX_ITEMS || (count as usize) > max_by_remaining {
            return Err(BspError::InvalidArrayCount { count });
        }
        Ok(count as usize)
    }
}

fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn to_f64_3(v: [f32; 3]) -> [f64; 3] {
    [f64::from(v[0]), f64::from(v[1]), f64::from(v[2])]
}

fn is_finite_3(v: [f32; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn is_finite_4(v: [f32; 4]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite() && v[3].is_finite()
}

/// Validates a convex, planar, ordered BSP polygon and returns its fan triangle indices
/// `(0, i, i + 1)` in native plane-consistent order (`tools/bsp_decode.py` `polygon_triangles`).
///
/// Collinear boundary points are kept; zero-area fan triangles are omitted.
pub fn polygon_triangles(
    node: usize,
    points: &[[f32; 3]],
    plane: [f32; 4],
) -> Result<Vec<[usize; 3]>, BspError> {
    if points.len() < 3 {
        return Err(BspError::DegeneratePolygon { node });
    }
    if !is_finite_4(plane) {
        return Err(BspError::NonFiniteGeometry);
    }
    for &p in points {
        if !is_finite_3(p) {
            return Err(BspError::NonFiniteGeometry);
        }
    }
    // Reject duplicate points (value equality, matching Python's `len(set(points)) != len(points)`).
    for i in 0..points.len() {
        for j in (i + 1)..points.len() {
            if points[i] == points[j] {
                return Err(BspError::DegeneratePolygon { node });
            }
        }
    }

    let normal = [f64::from(plane[0]), f64::from(plane[1]), f64::from(plane[2])];
    let plane_w = f64::from(plane[3]);
    if (dot3(normal, normal) - 1.0).abs() > NORMAL_TOLERANCE {
        return Err(BspError::NonUnitPlane { node });
    }
    for &p in points {
        if (dot3(to_f64_3(p), normal) - plane_w).abs() > PLANE_TOLERANCE {
            return Err(BspError::PointOffPlane { node });
        }
    }

    // All points must lie on the inward side of every directed boundary edge.
    let count = points.len();
    for i in 0..count {
        let a = to_f64_3(points[i]);
        let b = to_f64_3(points[(i + 1) % count]);
        let edge = sub3(b, a);
        let length = sqrt_f64(dot3(edge, edge));
        if length < MIN_EDGE_LENGTH {
            return Err(BspError::ZeroLengthEdge { node });
        }
        let min_side = -PLANE_TOLERANCE * length;
        for &p in points {
            let side = dot3(cross3(edge, sub3(to_f64_3(p), a)), normal);
            if side < min_side {
                return Err(BspError::NonConvexOrReversedPolygon { node });
            }
        }
    }

    let p0 = to_f64_3(points[0]);
    let mut triangles = Vec::with_capacity(count - 2);
    for i in 1..(count - 1) {
        let edge = sub3(to_f64_3(points[i]), p0);
        let area2 = dot3(cross3(edge, sub3(to_f64_3(points[i + 1]), p0)), normal);
        // Bound collinearity in world units (cm), matching `tools/bsp_decode.py`.
        let tolerance = PLANE_TOLERANCE * sqrt_f64(dot3(edge, edge));
        if area2 > tolerance {
            triangles.push([0, i, i + 1]);
        } else if area2 < -tolerance {
            return Err(BspError::ReversedFanTriangle { node });
        }
    }
    if triangles.is_empty() {
        return Err(BspError::ZeroAreaPolygon { node });
    }
    Ok(triangles)
}

/// Raw decoded surface record from `Engine.Model`'s `Surfs` array.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BspSurface {
    /// Package object reference for the surface material (`0` = none).
    pub material: i32,
    /// Resolved material path, or `None` when `material == 0`.
    pub material_path: Option<String>,
    /// Raw surface `PolyFlags` word (`s[1]`). Flag semantics remain **UNVERIFIED** for BL2.
    pub poly_flags: u32,
    /// Point-pool index of the texture base point (`s[2]`).
    pub base_point_index: i32,
    /// Vector-pool index of the surface normal (`s[3]`).
    pub normal_vector_index: i32,
    /// Vector-pool index of the texture U axis (`s[4]`).
    pub texture_u_index: i32,
    /// Vector-pool index of the texture V axis (`s[5]`).
    pub texture_v_index: i32,
    /// Raw `iBrushPoly` slot (`s[6]`, **UNVERIFIED**).
    pub brush_poly: i32,
    /// Raw actor reference slot (`s[7]`, **UNVERIFIED**).
    pub actor: i32,
    /// Surface plane `(nx, ny, nz, w)`.
    pub plane: [f32; 4],
}

/// One validated convex polygon decoded from an `Engine.Model` node.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BspPolygon {
    /// Index in `Model.Nodes`.
    pub node: usize,
    /// Index in `Model.Surfs`.
    pub surface: usize,
    /// Package material reference (`0` = none).
    pub material: i32,
    /// Resolved material object path (`None` when `material == 0`).
    pub material_path: Option<String>,
    /// Surface `PolyFlags` (`s[1]`, **UNVERIFIED**).
    pub poly_flags: u32,
    /// Owning `ModelComponent` ordinal (`n[7] & 0xFFFF`).
    pub component_ordinal: u16,
    /// Position in owning `ModelComponent`'s node list (`(n[7] >> 16) & 0xFFFF`).
    pub component_node: u16,
    /// Ordered polygon vertices in world space (uu, Z-up).
    pub points: Vec<[f32; 3]>,
    /// Node plane `(nx, ny, nz, w)`.
    pub plane: [f32; 4],
    /// Fan triangle indices into `points`, ordered consistently with `plane` (native BSP order).
    pub triangles: Vec<[usize; 3]>,
    /// Surface texture base point in world/brush space.
    pub base: [f32; 3],
    /// Surface texture U axis vector.
    pub texture_u: [f32; 3],
    /// Surface texture V axis vector.
    pub texture_v: [f32; 3],
}

/// Decoded `Engine.Model` geometry and pools.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BspModel {
    /// Export index of this `Engine.Model`.
    pub export_index: i32,
    /// Object path of this `Engine.Model`.
    pub path: String,
    pub vectors: Vec<[f32; 3]>,
    pub points: Vec<[f32; 3]>,
    pub surfaces: Vec<BspSurface>,
    pub polygons: Vec<BspPolygon>,
    /// Optional `NumSharedSides` read from the first 4 bytes of the opaque remainder when present.
    /// **UNVERIFIED** in the running game.
    pub num_shared_sides: Option<i32>,
    /// Native bytes consumed by the validated prefix and pools.
    pub consumed_native_bytes: usize,
    /// Remaining unparsed native bytes after `Verts` (retained opaque, **UNVERIFIED**).
    pub remainder_bytes: usize,
}

/// One material element inside an `Engine.ModelComponent`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BspComponentElement {
    /// Package material reference shared by every node in `nodes`.
    pub material: i32,
    /// Indices into `BspModel::polygons`.
    pub nodes: Vec<u16>,
    /// Observed lighting block kind (`0` = none, `2` = opaque lighting block).
    pub lighting_kind: u32,
}

/// Decoded `Engine.ModelComponent` referencing a subset of a [`BspModel`]'s nodes.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BspComponent {
    pub export_index: i32,
    pub path: String,
    pub ordinal: u16,
    pub nodes: Vec<u16>,
    pub elements: Vec<BspComponentElement>,
}

/// Prefix policy for [`decode_model_native`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelPrefixPolicy {
    /// Require the 28-byte prefix to be all zero (root persistent-level Models, matching `bsp_decode.py`).
    RequireZero,
    /// Allow non-zero finite floats in the 28-byte bounding-box prefix (volume/brush Models; **UNVERIFIED**).
    FiniteBounds,
}

/// Checks that `index` is an export of `expected_class` directly owned by `TheWorld.PersistentLevel`
/// (`Engine.Level`), matching `tools/bsp_decode.py` `require_root`.
pub fn require_persistent_level_root(
    package: &Package,
    index: i32,
    expected_class: &'static str,
) -> Result<(), BspError> {
    let obj = package.object(index)?;
    let class = if obj.class != 0 {
        package.path_of(obj.class)?
    } else {
        String::new()
    };
    if class != expected_class || obj.outer <= 0 {
        return Err(BspError::NotPersistentLevelRoot { expected_class });
    }
    let owner = package.object(obj.outer)?;
    let owner_class = if owner.class != 0 {
        package.path_of(owner.class)?
    } else {
        String::new()
    };
    let owner_path = package.path_of(obj.outer)?;
    if owner_class != "Engine.Level" || owner_path != "TheWorld.PersistentLevel" {
        return Err(BspError::NotPersistentLevelRoot { expected_class });
    }
    Ok(())
}

/// Walks the tagged property stream of export `index` from `property_offset` and returns the
/// native payload slice after the `None` tag.
fn native_slice<'a>(
    package: &'a Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<&'a [u8], BspError> {
    let (_, object_end) = props::property_range(package, index, property_offset)?;
    let walked = props::read_tagged(package, index, property_offset, typer)?;
    let base = usize::try_from(package.object(index)?.offset).map_err(|_| {
        BspError::TruncatedPayload {
            needed: 0,
            remaining: 0,
        }
    })?;
    let start = base.checked_add(walked.end).ok_or(BspError::TruncatedPayload {
        needed: 0,
        remaining: 0,
    })?;
    if start > object_end || object_end > package.data.len() {
        return Err(BspError::TruncatedPayload {
            needed: start.saturating_sub(object_end),
            remaining: 0,
        });
    }
    Ok(&package.data[start..object_end])
}

/// Decodes a persistent-level root `Engine.Model` export from `package` (`property_offset` is
/// normally [`MODEL_PROPERTY_OFFSET`] = 4).
pub fn decode_model(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
) -> Result<BspModel, BspError> {
    require_persistent_level_root(package, index, "Engine.Model")?;
    let path = package.path_of(index)?;
    let native = native_slice(package, index, property_offset, typer)?;
    decode_model_native(
        native,
        index,
        path,
        ModelPrefixPolicy::RequireZero,
        &mut |mat_ref| {
            if mat_ref == 0 {
                Ok(None)
            } else {
                Ok(Some(package.path_of(mat_ref)?))
            }
        },
    )
}

/// Decodes an `Engine.Model` native byte stream (starting right after its `None` property tag).
///
/// Validates array framing, self-reference, surface/normal/texture-axis indices, plane agreement,
/// polygon convexity, and fan triangulation with zero unchecked indexing.
pub fn decode_model_native(
    native: &[u8],
    model_export_index: i32,
    path: String,
    prefix_policy: ModelPrefixPolicy,
    resolve_material: &mut dyn FnMut(i32) -> Result<Option<String>, BspError>,
) -> Result<BspModel, BspError> {
    let mut c = Cursor::new(native);
    let prefix = c.take(ROOT_PREFIX_BYTES)?;
    match prefix_policy {
        ModelPrefixPolicy::RequireZero => {
            if prefix.iter().any(|&b| b != 0) {
                return Err(BspError::UnsupportedPrefix);
            }
        }
        ModelPrefixPolicy::FiniteBounds => {
            for chunk in prefix.chunks_exact(4) {
                let v = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                if !v.is_finite() {
                    return Err(BspError::NonFiniteGeometry);
                }
            }
        }
    }

    let vector_count = c.array_count(VECTOR_STRIDE, true)?;
    let mut vectors = try_vec_with_capacity(vector_count)?;
    for _ in 0..vector_count {
        vectors.push([
            c.read_finite_f32()?,
            c.read_finite_f32()?,
            c.read_finite_f32()?,
        ]);
    }

    let point_count = c.array_count(POINT_STRIDE, true)?;
    let mut points = try_vec_with_capacity(point_count)?;
    for _ in 0..point_count {
        points.push([
            c.read_finite_f32()?,
            c.read_finite_f32()?,
            c.read_finite_f32()?,
        ]);
    }

    let node_count = c.array_count(NODE_STRIDE, true)?;
    let mut raw_nodes = try_vec_with_capacity(node_count)?;
    for _ in 0..node_count {
        let plane = [c.read_f32()?, c.read_f32()?, c.read_f32()?, c.read_f32()?];
        let mut ints = [0i32; 12];
        for slot in &mut ints {
            *slot = c.read_i32()?;
        }
        raw_nodes.push((plane, ints));
    }

    let self_ref = c.read_i32()?;
    if self_ref != model_export_index {
        return Err(BspError::SelfReferenceMismatch {
            expected: model_export_index,
            actual: self_ref,
        });
    }

    let surface_count = c.array_count(SURFACE_STRIDE, false)?;
    let mut raw_surfaces = try_vec_with_capacity(surface_count)?;
    for _ in 0..surface_count {
        let mut head = [0i32; 8];
        for slot in &mut head {
            *slot = c.read_i32()?;
        }
        let plane = [c.read_f32()?, c.read_f32()?, c.read_f32()?, c.read_f32()?];
        let _tail = [c.read_i32()?, c.read_i32()?, c.read_i32()?];
        raw_surfaces.push((head, plane));
    }

    let vertex_count = c.array_count(VERTEX_STRIDE, true)?;
    let mut vertex_points = try_vec_with_capacity(vertex_count)?;
    for _ in 0..vertex_count {
        let point_index = c.read_i32()?;
        let _side_index = c.read_i32()?;
        // Trailing 16 bytes (shadow/lightmap UVs) remain opaque, matching `tools/bsp_decode.py`.
        let _opaque = c.take(16)?;
        vertex_points.push(point_index);
    }

    let consumed_native_bytes = c.offset;
    let remainder_bytes = c.remaining();
    let num_shared_sides = consumed_native_bytes
        .checked_add(4)
        .and_then(|end| native.get(consumed_native_bytes..end))
        .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));

    let mut surfaces = try_vec_with_capacity(raw_surfaces.len())?;
    let mut surface_materials: Vec<Option<String>> = try_vec_with_capacity(raw_surfaces.len())?;
    for &(head, plane) in &raw_surfaces {
        let mat_path = resolve_material(head[0])?;
        surface_materials.push(mat_path.clone());
        surfaces.push(BspSurface {
            material: head[0],
            material_path: mat_path,
            poly_flags: head[1] as u32,
            base_point_index: head[2],
            normal_vector_index: head[3],
            texture_u_index: head[4],
            texture_v_index: head[5],
            brush_poly: head[6],
            actor: head[7],
            plane,
        });
    }

    let mut polygons = try_vec_with_capacity(raw_nodes.len())?;
    for (node_idx, &(node_plane, ints)) in raw_nodes.iter().enumerate() {
        let first = ints[0];
        let surface_i32 = ints[1];
        let vert_count = ((ints[9] as u32) >> 16) & 0xFF;
        let first_usize = usize::try_from(first).ok();
        let surface_usize = usize::try_from(surface_i32).ok();
        let vert_count_usize = vert_count as usize;
        let (Some(first_usize), Some(surface_usize)) = (first_usize, surface_usize) else {
            return Err(BspError::InvalidPolygonRange { node: node_idx });
        };
        let end_vert = first_usize
            .checked_add(vert_count_usize)
            .ok_or(BspError::InvalidPolygonRange { node: node_idx })?;
        if vert_count_usize < 3 || end_vert > vertex_points.len() || surface_usize >= raw_surfaces.len() {
            return Err(BspError::InvalidPolygonRange { node: node_idx });
        }

        let (s_head, s_plane) = raw_surfaces[surface_usize];
        let normal_index_i32 = s_head[3];
        let normal_index = usize::try_from(normal_index_i32)
            .ok()
            .filter(|&idx| idx < vectors.len())
            .ok_or(BspError::InvalidNormalIndex {
                surface: surface_usize,
                index: normal_index_i32,
            })?;
        if !is_finite_4(s_plane) {
            return Err(BspError::NonFiniteGeometry);
        }
        let stored_normal = vectors[normal_index];
        let max_diff = (f64::from(stored_normal[0]) - f64::from(s_plane[0]))
            .abs()
            .max((f64::from(stored_normal[1]) - f64::from(s_plane[1])).abs())
            .max((f64::from(stored_normal[2]) - f64::from(s_plane[2])).abs());
        if max_diff > NORMAL_TOLERANCE {
            return Err(BspError::NormalDisagreement {
                surface: surface_usize,
            });
        }

        let mut polygon_points = Vec::with_capacity(vert_count_usize);
        for &pt_i32 in &vertex_points[first_usize..end_vert] {
            let pt_idx = usize::try_from(pt_i32)
                .ok()
                .filter(|&idx| idx < points.len())
                .ok_or(BspError::InvalidPointReference {
                    node: node_idx,
                    point: pt_i32,
                })?;
            polygon_points.push(points[pt_idx]);
        }

        let triangles = polygon_triangles(node_idx, &polygon_points, node_plane)?;

        let node_n = [
            f64::from(node_plane[0]),
            f64::from(node_plane[1]),
            f64::from(node_plane[2]),
        ];
        let surf_n = [
            f64::from(s_plane[0]),
            f64::from(s_plane[1]),
            f64::from(s_plane[2]),
        ];
        let surf_w = f64::from(s_plane[3]);
        if dot3(node_n, surf_n) < PLANE_DOT_MIN
            || polygon_points
                .iter()
                .any(|&p| (dot3(to_f64_3(p), surf_n) - surf_w).abs() > PLANE_TOLERANCE)
        {
            return Err(BspError::PlaneDisagreement { node: node_idx });
        }

        let base_idx = usize::try_from(s_head[2])
            .ok()
            .filter(|&idx| idx < points.len())
            .ok_or(BspError::InvalidTextureAxisReference {
                surface: surface_usize,
            })?;
        let u_idx = usize::try_from(s_head[4])
            .ok()
            .filter(|&idx| idx < vectors.len())
            .ok_or(BspError::InvalidTextureAxisReference {
                surface: surface_usize,
            })?;
        let v_idx = usize::try_from(s_head[5])
            .ok()
            .filter(|&idx| idx < vectors.len())
            .ok_or(BspError::InvalidTextureAxisReference {
                surface: surface_usize,
            })?;

        let comp_packed = ints[3] as u32;
        let component_ordinal = (comp_packed & 0xFFFF) as u16;
        let component_node = ((comp_packed >> 16) & 0xFFFF) as u16;

        polygons.push(BspPolygon {
            node: node_idx,
            surface: surface_usize,
            material: s_head[0],
            material_path: surface_materials[surface_usize].clone(),
            poly_flags: s_head[1] as u32,
            component_ordinal,
            component_node,
            points: polygon_points,
            plane: node_plane,
            triangles,
            base: points[base_idx],
            texture_u: vectors[u_idx],
            texture_v: vectors[v_idx],
        });
    }

    Ok(BspModel {
        export_index: model_export_index,
        path,
        vectors,
        points,
        surfaces,
        polygons,
        num_shared_sides,
        consumed_native_bytes,
        remainder_bytes,
    })
}

/// Decodes a persistent-level root `Engine.ModelComponent` export from `package` (`property_offset`
/// is normally [`MODEL_COMPONENT_PROPERTY_OFFSET`] = 8) and cross-checks it against `model`.
pub fn decode_model_component(
    package: &Package,
    index: i32,
    property_offset: usize,
    typer: &dyn ArrayTyper,
    model: &BspModel,
) -> Result<BspComponent, BspError> {
    require_persistent_level_root(package, index, "Engine.ModelComponent")?;
    let path = package.path_of(index)?;
    let native = native_slice(package, index, property_offset, typer)?;
    decode_component_native(native, index, path, model)
}

/// Decodes an `Engine.ModelComponent` native byte stream (starting right after its `None` property
/// tag) and cross-checks every element and node back-reference against `model`.
pub fn decode_component_native(
    native: &[u8],
    component_export_index: i32,
    path: String,
    model: &BspModel,
) -> Result<BspComponent, BspError> {
    let mut c = Cursor::new(native);
    let model_ref = c.read_i32()?;
    let version = c.read_u32()?;
    if model_ref != model.export_index || version != 1 {
        return Err(BspError::UnsupportedComponentHeader);
    }
    let element_count = c.read_u32()?;
    if element_count == 0 || (element_count as usize) > model.polygons.len() {
        return Err(BspError::InvalidElementCount {
            count: element_count,
        });
    }

    let mut elements = try_vec_with_capacity(element_count as usize)?;
    let mut union_nodes: Vec<u16> = Vec::new();
    for _ in 0..element_count {
        let kind = c.read_u32()?;
        match kind {
            LIGHTING_BLOCK_KIND_NONE => {}
            LIGHTING_BLOCK_KIND_MAP => {
                let ids = c.array_count(16, false)?;
                let ids_bytes = ids.checked_mul(16).ok_or(BspError::InvalidArrayCount {
                    count: u32::try_from(ids).unwrap_or(u32::MAX),
                })?;
                c.take(ids_bytes)?;
                c.take(LIGHTING_BLOCK_FIXED_BYTES)?;
            }
            _ => return Err(BspError::UnsupportedLightingBlock { kind }),
        }
        let elem_self = c.read_i32()?;
        if elem_self != component_export_index {
            return Err(BspError::ElementSelfReferenceMismatch {
                expected: component_export_index,
                actual: elem_self,
            });
        }
        let material = c.read_i32()?;
        let node_count = c.array_count(2, false)?;
        let mut node_ids = try_vec_with_capacity(node_count)?;
        let mut seen = DetSet::new();
        for _ in 0..node_count {
            let id = c.read_u16()?;
            if !seen.insert(id) {
                return Err(BspError::InvalidElementMembership);
            }
            node_ids.push(id);
        }
        let aux_count = c.array_count(4, false)?;
        let aux_bytes = aux_count.checked_mul(4).ok_or(BspError::InvalidArrayCount {
            count: u32::try_from(aux_count).unwrap_or(u32::MAX),
        })?;
        c.take(aux_bytes)?;
        let ident_count = c.array_count(16, false)?;
        let ident_bytes = ident_count.checked_mul(16).ok_or(BspError::InvalidArrayCount {
            count: u32::try_from(ident_count).unwrap_or(u32::MAX),
        })?;
        c.take(ident_bytes)?;

        if node_ids.is_empty() {
            return Err(BspError::InvalidElementMembership);
        }
        for &id in &node_ids {
            let Some(poly) = model.polygons.get(usize::from(id)) else {
                return Err(BspError::InvalidElementMembership);
            };
            if poly.material != material {
                return Err(BspError::InvalidElementMembership);
            }
        }
        union_nodes.extend_from_slice(&node_ids);
        elements.push(BspComponentElement {
            material,
            nodes: node_ids,
            lighting_kind: kind,
        });
    }

    let ordinal = c.read_u16()?;
    let comp_node_count = c.array_count(2, false)?;
    let mut comp_nodes = try_vec_with_capacity(comp_node_count)?;
    let mut seen_comp = DetSet::new();
    for _ in 0..comp_node_count {
        let id = c.read_u16()?;
        if !seen_comp.insert(id) {
            return Err(BspError::ComponentMembershipDisagreement);
        }
        comp_nodes.push(id);
    }

    if c.remaining() != 0 {
        return Err(BspError::ComponentTrailingBytes {
            remaining: c.remaining(),
        });
    }

    let mut sorted_comp = comp_nodes.clone();
    sorted_comp.sort_unstable();
    union_nodes.sort_unstable();
    if sorted_comp != union_nodes {
        return Err(BspError::ComponentMembershipDisagreement);
    }

    for (position, &id) in comp_nodes.iter().enumerate() {
        let Some(poly) = model.polygons.get(usize::from(id)) else {
            return Err(BspError::NodeBackreferenceMismatch {
                node: usize::from(id),
            });
        };
        if poly.component_ordinal != ordinal || usize::from(poly.component_node) != position {
            return Err(BspError::NodeBackreferenceMismatch {
                node: usize::from(id),
            });
        }
    }

    Ok(BspComponent {
        export_index: component_export_index,
        path,
        ordinal,
        nodes: comp_nodes,
        elements,
    })
}

/// Validates that `components` carry unique ordinals and partition `0..model.polygons.len()`
/// exactly once (`tools/bsp_decode.py` `validate_coverage`).
pub fn validate_coverage(model: &BspModel, components: &[BspComponent]) -> Result<(), BspError> {
    let mut ordinals = DetSet::new();
    let mut covered: Vec<usize> = Vec::with_capacity(model.polygons.len());
    for comp in components {
        if !ordinals.insert(comp.ordinal) {
            return Err(BspError::CoverageMismatch);
        }
        for &id in &comp.nodes {
            covered.push(usize::from(id));
        }
    }
    if covered.len() != model.polygons.len() {
        return Err(BspError::CoverageMismatch);
    }
    covered.sort_unstable();
    for (expected, &actual) in covered.iter().enumerate() {
        if actual != expected {
            return Err(BspError::CoverageMismatch);
        }
    }
    Ok(())
}

/// How BSP vertex UVs are projected (`tools/prepare_bsp.py` `UV_POLICIES`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BspUvPolicy {
    /// Native surface `Base`, `TextureU`, and `TextureV` divided by `texel_scale`
    /// (`tools/prepare_bsp.py` `surface_axes`, corroborated by `tools/crosscheck_bsp_polys.py`;
    /// `texel_scale` remains **UNVERIFIED**).
    #[default]
    SurfaceAxes,
    /// Fallback 128 uu world-planar projection on the two non-dominant world axes
    /// (`tools/prepare_bsp.py` `planar`).
    Planar128,
}

/// V-axis orientation applied to projected BSP UVs (`tools/prepare_bsp.py` `V_ORIENTATIONS`).
/// **UNVERIFIED** in the running game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BspVOrientation {
    /// Keep V as projected (`v`), matching direct top-down wgpu / Direct3D texture sampling and
    /// `ow-host::draw`'s static mesh UVs.
    #[default]
    Same,
    /// Flip V (`1.0 - v`), matching `tools/prepare_bsp.py`'s Wavefront OBJ export.
    Flip,
}

/// Options controlling surface filtering, UV projection, and triangle winding when building
/// [`BspSurfaceBatch`]es.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspBatchOptions {
    pub uv_policy: BspUvPolicy,
    /// World units per texture repeat for [`BspUvPolicy::SurfaceAxes`]. Must be finite and positive.
    pub texel_scale: f32,
    pub v_orientation: BspVOrientation,
    /// Polygons whose `poly_flags & skip_poly_flags != 0` are omitted. Defaults to
    /// [`PF_NON_RENDERABLE_MASK`] (`PF_INVISIBLE | PF_FAKE_BACKDROP | PF_PORTAL`, **UNVERIFIED**).
    pub skip_poly_flags: u32,
    /// When `true` (default), emit each fan triangle as `(a, c, b)` so face cross products oppose
    /// the stored outward plane normal, matching UE3 static mesh index order and
    /// `ow_host::render::FRONT_FACE` (`wgpu::FrontFace::Ccw`).
    pub reverse_winding_for_ue3_front_face: bool,
}

impl Default for BspBatchOptions {
    fn default() -> Self {
        Self {
            uv_policy: BspUvPolicy::SurfaceAxes,
            texel_scale: DEFAULT_TEXEL_SCALE,
            v_orientation: BspVOrientation::Same,
            skip_poly_flags: PF_NON_RENDERABLE_MASK,
            reverse_winding_for_ue3_front_face: true,
        }
    }
}

/// Computes projected `(u, v)` for one point on `polygon` under `options`.
pub fn project_uv(
    polygon: &BspPolygon,
    point: [f32; 3],
    options: &BspBatchOptions,
) -> Result<[f32; 2], BspError> {
    if !options.texel_scale.is_finite() || options.texel_scale <= 0.0 {
        return Err(BspError::InvalidTexelScale);
    }
    let (u_f64, v_raw) = match options.uv_policy {
        BspUvPolicy::SurfaceAxes => {
            let d = sub3(to_f64_3(point), to_f64_3(polygon.base));
            let scale = f64::from(options.texel_scale);
            (
                dot3(d, to_f64_3(polygon.texture_u)) / scale,
                dot3(d, to_f64_3(polygon.texture_v)) / scale,
            )
        }
        BspUvPolicy::Planar128 => {
            let n = [
                f64::from(polygon.plane[0]).abs(),
                f64::from(polygon.plane[1]).abs(),
                f64::from(polygon.plane[2]).abs(),
            ];
            let dominant = if n[0] >= n[1] && n[0] >= n[2] {
                0
            } else if n[1] >= n[2] {
                1
            } else {
                2
            };
            let (a0, a1) = match dominant {
                0 => (1, 2),
                1 => (0, 2),
                _ => (0, 1),
            };
            (f64::from(point[a0]) / 128.0, f64::from(point[a1]) / 128.0)
        }
    };
    let v_f64 = match options.v_orientation {
        BspVOrientation::Same => v_raw,
        BspVOrientation::Flip => 1.0 - v_raw,
    };
    let u = u_f64 as f32;
    let v = v_f64 as f32;
    if !u.is_finite() || !v.is_finite() {
        return Err(BspError::NonFiniteUv { node: polygon.node });
    }
    Ok([u, v])
}

/// One triangulated BSP surface vertex in world space (uu, Z-up).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BspVertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
}

/// A material-grouped batch of triangulated BSP polygons ready for GPU upload.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BspSurfaceBatch {
    /// First-seen package material reference for this batch (`0` when untextured/fallback).
    pub material_ref: i32,
    /// Resolved material object path, or `None` when no material reference was set.
    pub material_path: Option<String>,
    /// Whether this batch's polygons carried [`PF_TWO_SIDED`] (**UNVERIFIED**).
    pub two_sided: bool,
    pub vertices: Vec<BspVertex>,
    pub indices: Vec<u32>,
    /// Model node indices included in this batch.
    pub node_indices: Vec<usize>,
}

/// Summary counts returned by [`build_surface_batches_with_stats`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BspBatchStats {
    pub total_polygons: usize,
    pub rendered_polygons: usize,
    pub skipped_poly_flags: usize,
    pub triangles: usize,
    pub batches: usize,
}

/// Triangulates `model`'s renderable polygons with projected UVs and groups them into
/// deterministic material-keyed [`BspSurfaceBatch`]es.
pub fn build_surface_batches(
    model: &BspModel,
    options: &BspBatchOptions,
) -> Result<Vec<BspSurfaceBatch>, BspError> {
    let (batches, _) = build_surface_batches_with_stats(model, options)?;
    Ok(batches)
}

/// Same as [`build_surface_batches`], also returning polygon and triangle counts.
pub fn build_surface_batches_with_stats(
    model: &BspModel,
    options: &BspBatchOptions,
) -> Result<(Vec<BspSurfaceBatch>, BspBatchStats), BspError> {
    if !options.texel_scale.is_finite() || options.texel_scale <= 0.0 {
        return Err(BspError::InvalidTexelScale);
    }
    let mut stats = BspBatchStats {
        total_polygons: model.polygons.len(),
        ..BspBatchStats::default()
    };

    // Deterministic first-seen grouping by (material_path, two_sided).
    let mut index_by_key: DetMap<(Option<String>, bool), usize> = DetMap::new();
    let mut batches: Vec<BspSurfaceBatch> = Vec::new();

    for poly in &model.polygons {
        if poly.poly_flags & options.skip_poly_flags != 0 {
            stats.skipped_poly_flags += 1;
            continue;
        }
        let two_sided = (poly.poly_flags & PF_TWO_SIDED) != 0;
        let key = (poly.material_path.clone(), two_sided);
        let batch_idx = if let Some(&idx) = index_by_key.get(&key) {
            idx
        } else {
            let idx = batches.len();
            index_by_key.insert(key, idx);
            batches.push(BspSurfaceBatch {
                material_ref: poly.material,
                material_path: poly.material_path.clone(),
                two_sided,
                vertices: Vec::new(),
                indices: Vec::new(),
                node_indices: Vec::new(),
            });
            idx
        };
        let batch = batches
            .get_mut(batch_idx)
            .ok_or(BspError::VertexIndexOverflow)?;

        let base_vertex =
            u32::try_from(batch.vertices.len()).map_err(|_| BspError::VertexIndexOverflow)?;
        let normal = [poly.plane[0], poly.plane[1], poly.plane[2]];
        let needed_verts = batch
            .vertices
            .len()
            .checked_add(poly.points.len())
            .ok_or(BspError::VertexIndexOverflow)?;
        if u32::try_from(needed_verts).is_err() {
            return Err(BspError::VertexIndexOverflow);
        }

        for &pos in &poly.points {
            let uv = project_uv(poly, pos, options)?;
            batch.vertices.push(BspVertex {
                position: pos,
                normal,
                uv,
            });
        }
        for &[a, b, c] in &poly.triangles {
            let a_u32 = u32::try_from(a).map_err(|_| BspError::VertexIndexOverflow)?;
            let b_u32 = u32::try_from(b).map_err(|_| BspError::VertexIndexOverflow)?;
            let c_u32 = u32::try_from(c).map_err(|_| BspError::VertexIndexOverflow)?;
            let ia = base_vertex
                .checked_add(a_u32)
                .ok_or(BspError::VertexIndexOverflow)?;
            let ib = base_vertex
                .checked_add(b_u32)
                .ok_or(BspError::VertexIndexOverflow)?;
            let ic = base_vertex
                .checked_add(c_u32)
                .ok_or(BspError::VertexIndexOverflow)?;
            if options.reverse_winding_for_ue3_front_face {
                batch.indices.extend_from_slice(&[ia, ic, ib]);
            } else {
                batch.indices.extend_from_slice(&[ia, ib, ic]);
            }
            stats.triangles = stats.triangles.saturating_add(1);
        }
        batch.node_indices.push(poly.node);
        stats.rendered_polygons = stats.rendered_polygons.saturating_add(1);
    }

    stats.batches = batches.len();
    Ok((batches, stats))
}

#[cfg(test)]
mod tests;
