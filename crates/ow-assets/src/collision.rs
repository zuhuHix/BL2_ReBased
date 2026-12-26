//! Owner: lane H4-MOVEMENT (ow-assets addition granted by the hub, 2026-11-16). A static mesh's simple collision: the
//! convex and box elements of an `RB_BodySetup` export's tagged `AggGeom` (a `KAggregateGeom`), in the mesh's local
//! space and units (uu). The port of `tools/collision_geometry.py` `hulls()`, the reader `tools/prepare_level.py`
//! used for every Sanctuary mesh body (decision 2026-09-14-04, and 2026-10-21-02 for the sphere and capsule split).
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-52-*`.
//!
//! **What is read, and how.** The export's tags are walked from 4 bytes in (an ordinary object's prefix, as the tool
//! reads `Engine.RB_BodySetup` through `--scene-records`), with the array element types of [`COLLISION_ARRAYS`]: the
//! collision lines of `tools/level-arrays.schema`, the schema the tool passed. No offset is new: the tag walker and
//! the fixed `Vector`, `Box`, `Plane` and `Matrix` layouts are `ow_package::props`'s (the C++ reader's, observed on
//! Ash's bodies, decision 2026-09-14-04). Arrays the schema does not type (`EdgeDirections`, `FaceNormalDirections`,
//! `FacePlaneData`) stay raw and are not used, as in the tool.
//!
//! - `ConvexElems`: each element's `VertexData` (vertices) and `FaceTriData` (triangle indices, optional), checked
//!   against its `ElemBox` when one is tagged (valid, ordered, every vertex inside it within 0.1 uu).
//! - `BoxElems`: the eight corners of the box `X`, `Y`, `Z` (full sizes) placed by its `TM` (rows X, Y, Z axes, W the
//!   origin; the W column must be 0, 0, 0, 1 within 1e-5).
//! - `SphereElems` and `SphylElems` are refused, as `hulls()` refuses them: the tool decodes them only for blocking
//!   volumes, and the capsule's axis convention is UNVERIFIED (decision 2026-10-21-02).
//! - An element with `bNoRBCollision` or `bPerPolyShape` set, an untyped aggregate field, a hull without volume, a
//!   non-finite value or more than 4,096 hulls refuses the whole body, never part of it.
//!
//! **Stricter than `hulls()`, on purpose** (each refuses the body where the tool reads on):
//! - a field tagged twice in one struct is refused; the tool's `fields()` keeps the last one;
//! - an `ElemBox` that is tagged but has no `Min`/`Max` is refused; the tool skips an empty (falsy) `ElemBox`;
//! - an `AggGeom` tag that did not decode as a struct is refused; the tool sees only decoded tags, so for it the body
//!   simply has no aggregate and no hulls;
//!
//! **Different from `hulls()` both ways:** an aggregate field outside the four shape lists is accepted only when it is
//! `false`, `0` or byte `0`. The tool's `shapes()` iterates every aggregate field, so it accepts an empty string or
//! list (refused here) and raises an uncaught `TypeError` on `0`, `0.0`, `False` or `None` (accepted here for the
//! first three).
//!
//! None of these four cases occurs on Sanctuary (no body was refused there).
//!
//! Which of these shapes the game's pawn movement tests against is UNVERIFIED in general. One live observation
//! supports it for Sanctuary's stair ramps: the pawn's floor normal there equals the ramp hull's
//! (`COLLISION_WALKING_VERIFICATION.md`, 2026-10-21). The cooked PhysX data and the per-polygon (kDOP) collision of a
//! mesh with no body are not read.

use std::fmt;

use crate::movement::collide::{Brush, Plane, WORLD_BOUND};
use crate::placement::Affine;
use ow_core::num::sqrt_f64;
use ow_package::package::{Package, PackageError};
use ow_package::props::{self, PropEntry, PropError, PropValue};
use ow_package::schema::SchemaTyper;

/// The array element types the body is walked with: the collision lines of `tools/level-arrays.schema`.
pub const COLLISION_ARRAYS: &str = "ConvexElems=StructProperty:KConvexElem\n\
                                    BoxElems=StructProperty:KBoxElem\n\
                                    SphereElems=StructProperty:KSphereElem\n\
                                    SphylElems=StructProperty:KSphylElem\n\
                                    VertexData=StructProperty:Vector\n\
                                    FaceTriData=IntProperty\n";

/// Where a body's tags start: an ordinary object's prefix (`--scene-records` reads `RB_BodySetup` from 4).
pub const BODY_PROPERTY_OFFSET: usize = 4;

/// The most vertices one convex element may have, and the most hulls one body may have (`collision_geometry.py`).
pub const MAX_HULL_VERTICES: usize = 4096;
pub const MAX_BODY_HULLS: usize = 4096;

/// One convex hull in the mesh's local space (uu): its vertices and, when the element tagged `FaceTriData`, its
/// triangles as vertex indices. Box elements give eight corners and no triangles.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ConvexHull {
    pub vertices: Vec<[f64; 3]>,
    pub triangles: Vec<[u32; 3]>,
}

/// One sphere element (`KSphereElem`) in the mesh's local space (uu).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SphereElem {
    pub center: [f64; 3],
    pub radius: f64,
}

/// One capsule element (`KSphylElem`) in the mesh's local space (uu).
///
/// `axes` are the `TM`'s orthonormal X, Y, Z rows; the capsule's long axis is taken as `axes[2]` with `length`
/// between the two hemisphere centers (`tools/collision_geometry.py`, decision `2026-10-21-02`; **UNVERIFIED**
/// against the running game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SphylElem {
    pub center: [f64; 3],
    pub axes: [[f64; 3]; 3],
    pub radius: f64,
    pub length: f64,
}

/// What a mesh body holds: its hulls in element order (every `ConvexElems` entry, then every `BoxElems` entry, and
/// when decoded via [`read_body_setup_all_shapes`], conservative convex polyhedral hulls for every `SphereElems` and
/// `SphylElems` entry, in the order the aggregate serialized them), plus structured `spheres` and `capsules`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct BodyCollision {
    /// The body's object path.
    pub path: String,
    pub hulls: Vec<ConvexHull>,
    pub spheres: Vec<SphereElem>,
    pub capsules: Vec<SphylElem>,
}

/// Why a body could not be read. The texts are `collision_geometry.py`'s where it has the case.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollisionError {
    Package(PackageError),
    Props(PropError),
    /// The export is not an `RB_BodySetup` (its class name).
    NotBodySetup(String),
    /// "Undecoded aggregate collision field: <name>"
    UndecodedField(String),
    /// "Unsupported collision shape: <kind>"
    UnsupportedShape(String),
    /// "Unsupported collision shape flags" (H4 `read_body_setup` compatibility error)
    UnsupportedFlags,
    /// Element explicitly disables rigid-body collision (`bNoRBCollision = true`).
    NoRBCollision,
    /// Element requests per-polygon collision (`bPerPolyShape = true`).
    PerPolyShape,
    /// "Nonfinite collision vertex"
    NonFinite,
    /// "Invalid collision triangle indices"
    TriangleIndices,
    /// "Invalid collision bounds"
    Bounds,
    /// "Collision vertices outside source bounds"
    OutsideBounds,
    /// "Invalid collision box dimensions"
    BoxDimensions,
    /// "Invalid collision radius or length"
    InvalidRadius,
    /// "Non-affine collision transform"
    NonAffine,
    /// "Scaled or sheared sphere/capsule transform"
    NonRigidTransform,
    /// "Invalid convex vertex count"
    VertexCount,
    /// "Degenerate collision hull"
    Degenerate,
    /// "Too many collision hulls"
    TooManyHulls,
    /// A field has the wrong shape (the field and what was expected).
    Malformed(String),
}

impl fmt::Display for CollisionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            CollisionError::Package(e) => write!(f, "{e}"),
            CollisionError::Props(e) => write!(f, "{e}"),
            CollisionError::NotBodySetup(c) => write!(f, "export is {c}, not RB_BodySetup"),
            CollisionError::UndecodedField(n) => write!(f, "Undecoded aggregate collision field: {n}"),
            CollisionError::UnsupportedShape(k) => write!(f, "Unsupported collision shape: {k}"),
            CollisionError::UnsupportedFlags => f.write_str("Unsupported collision shape flags"),
            CollisionError::NoRBCollision => f.write_str("Collision shape disabled (bNoRBCollision)"),
            CollisionError::PerPolyShape => f.write_str("Per-poly collision shape (bPerPolyShape)"),
            CollisionError::NonFinite => f.write_str("Nonfinite collision vertex"),
            CollisionError::TriangleIndices => f.write_str("Invalid collision triangle indices"),
            CollisionError::Bounds => f.write_str("Invalid collision bounds"),
            CollisionError::OutsideBounds => f.write_str("Collision vertices outside source bounds"),
            CollisionError::BoxDimensions => f.write_str("Invalid collision box dimensions"),
            CollisionError::InvalidRadius => f.write_str("Invalid collision radius or length"),
            CollisionError::NonAffine => f.write_str("Non-affine collision transform"),
            CollisionError::NonRigidTransform => f.write_str("Scaled or sheared sphere/capsule transform"),
            CollisionError::VertexCount => f.write_str("Invalid convex vertex count"),
            CollisionError::Degenerate => f.write_str("Degenerate collision hull"),
            CollisionError::TooManyHulls => f.write_str("Too many collision hulls"),
            CollisionError::Malformed(what) => write!(f, "malformed collision field: {what}"),
        }
    }
}

impl std::error::Error for CollisionError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            CollisionError::Package(e) => Some(e),
            CollisionError::Props(e) => Some(e),
            _ => None,
        }
    }
}

impl From<PackageError> for CollisionError {
    fn from(e: PackageError) -> Self {
        CollisionError::Package(e)
    }
}

impl From<PropError> for CollisionError {
    fn from(e: PropError) -> Self {
        CollisionError::Props(e)
    }
}

/// Reads body export `index` of `package` (`ConvexElems` and `BoxElems` only, matching `collision_geometry.py`
/// `hulls()` and preserving the H4 `--walk` refusal contract for `SphereElems`/`SphylElems`).
pub fn read_body_setup(package: &Package, index: i32) -> Result<BodyCollision, CollisionError> {
    read_body_setup_inner(package, index, false)
}

/// Reads body export `index` of `package` including `ConvexElems`, `BoxElems`, `SphereElems`, and `SphylElems`
/// (`tools/collision_geometry.py` `shapes()`, with strict rigid-transform and positive-radius checks).
///
/// Each decoded `SphereElem` and `SphylElem` is recorded in `BodyCollision::spheres` / `BodyCollision::capsules` AND
/// also converted into a conservative convex polyhedral [`ConvexHull`] in `BodyCollision::hulls` so the swept-brush
/// collision world can collide against it immediately. Capsule Z-axis convention (`axes[2]`, `length` between
/// hemisphere centers) is **UNVERIFIED** against the running game (decision `2026-10-21-02`).
pub fn read_body_setup_all_shapes(package: &Package, index: i32) -> Result<BodyCollision, CollisionError> {
    read_body_setup_inner(package, index, true)
}

fn read_body_setup_inner(
    package: &Package,
    index: i32,
    allow_spheres_and_capsules: bool,
) -> Result<BodyCollision, CollisionError> {
    let object = package.object(index)?;
    let class = if object.class == 0 {
        String::new()
    } else {
        package.object(object.class)?.name.clone()
    };
    if class != "RB_BodySetup" {
        return Err(CollisionError::NotBodySetup(class));
    }
    let mut typer = SchemaTyper::new_empty();
    typer
        .add_text(COLLISION_ARRAYS)
        .map_err(|e| CollisionError::Malformed(format!("schema: {e}")))?;
    let tagged = props::read_tagged(package, index, BODY_PROPERTY_OFFSET, &typer)?;
    let (hulls, spheres, capsules) = match tagged.entries.iter().find(|e| e.name == "AggGeom") {
        None => (Vec::new(), Vec::new(), Vec::new()),
        Some(entry) => aggregate_inner(&entry.value, allow_spheres_and_capsules).map_err(|e| {
            if !allow_spheres_and_capsules
                && matches!(e, CollisionError::NoRBCollision | CollisionError::PerPolyShape)
            {
                CollisionError::UnsupportedFlags
            } else {
                e
            }
        })?,
    };
    Ok(BodyCollision {
        path: package.path_of(index)?,
        hulls,
        spheres,
        capsules,
    })
}

/// Decodes a `KAggregateGeom` property (`RB_BodySetup.AggGeom` or `BrushComponent.BrushAggGeom`) supporting all
/// four UE3 aggregate shape lists (`ConvexElems`, `BoxElems`, `SphereElems`, `SphylElems`) with strict bounds
/// validation.
pub fn decode_aggregate_all_shapes(
    value: &PropValue,
) -> Result<(Vec<ConvexHull>, Vec<SphereElem>, Vec<SphylElem>), CollisionError> {
    aggregate_inner(value, true)
}

/// The fields of a struct value, or an error naming `what`.
fn fields<'v>(value: &'v PropValue, what: &str) -> Result<&'v [PropEntry], CollisionError> {
    match value {
        PropValue::Struct { fields, .. } => Ok(fields),
        _ => Err(CollisionError::Malformed(format!("{what} is not a struct"))),
    }
}

/// Field `name` of `entries`, the first one tagged (the tool's `fields()` keeps the last of a repeated name; no
/// collision struct repeats one, and a repeat is refused here rather than resolved).
fn field<'v>(entries: &'v [PropEntry], name: &str) -> Result<Option<&'v PropValue>, CollisionError> {
    let mut found = entries.iter().filter(|e| e.name == name);
    let first = found.next().map(|e| &e.value);
    if found.next().is_some() {
        return Err(CollisionError::Malformed(format!("{name} tagged twice")));
    }
    Ok(first)
}

fn float(value: &PropValue, what: &str) -> Result<f64, CollisionError> {
    match value {
        PropValue::Float(v) if v.is_finite() => Ok(f64::from(*v)),
        PropValue::Float(_) => Err(CollisionError::NonFinite),
        _ => Err(CollisionError::Malformed(format!("{what} is not a float"))),
    }
}

fn flag(entries: &[PropEntry], name: &str) -> Result<bool, CollisionError> {
    match field(entries, name)? {
        None => Ok(false),
        Some(PropValue::Bool(b)) => Ok(*b),
        Some(_) => Err(CollisionError::Malformed(format!("{name} is not a bool"))),
    }
}

/// A `Vector` (or a `Plane`'s X, Y, Z) as a point.
fn point(value: &PropValue, what: &str) -> Result<[f64; 3], CollisionError> {
    let entries = fields(value, what)?;
    let mut out = [0.0; 3];
    for (slot, axis) in out.iter_mut().zip(["X", "Y", "Z"]) {
        let v = field(entries, axis)?.ok_or_else(|| CollisionError::Malformed(format!("{what}.{axis} missing")))?;
        *slot = float(v, what)?;
    }
    Ok(out)
}

/// A `Matrix`'s X, Y, Z axis rows and its origin row, refused when the W column is not (0, 0, 0, 1) within 1e-5
/// (`collision_geometry.py` `affine_rows`).
fn affine_rows(value: &PropValue) -> Result<[[f64; 3]; 4], CollisionError> {
    let entries = fields(value, "TM")?;
    let mut rows = [[0.0; 3]; 4];
    for (i, plane) in ["XPlane", "YPlane", "ZPlane", "WPlane"].into_iter().enumerate() {
        let p = field(entries, plane)?.ok_or_else(|| CollisionError::Malformed(format!("TM.{plane} missing")))?;
        rows[i] = point(p, plane)?;
        let w = field(fields(p, plane)?, "W")?
            .ok_or_else(|| CollisionError::Malformed(format!("TM.{plane}.W missing")))?;
        let w = float(w, plane)?;
        let expected = if i == 3 { 1.0 } else { 0.0 };
        if !w.is_finite() || (w - expected).abs() > 1e-5 {
            return Err(CollisionError::NonAffine);
        }
    }
    Ok(rows)
}

/// Affine rows whose 3x3 axes are orthonormal (spheres and capsules carry no scale/shear;
/// `tools/collision_geometry.py` `rigid_rows`).
fn rigid_rows(value: &PropValue) -> Result<[[f64; 3]; 4], CollisionError> {
    let rows = affine_rows(value)?;
    for i in 0..3 {
        for j in 0..3 {
            let d = rows[i][0] * rows[j][0] + rows[i][1] * rows[j][1] + rows[i][2] * rows[j][2];
            let expected = if i == j { 1.0 } else { 0.0 };
            if !d.is_finite() || (d - expected).abs() > 1e-3 {
                return Err(CollisionError::NonRigidTransform);
            }
        }
    }
    Ok(rows)
}

fn positive_radius(value: &PropValue, allow_zero: bool) -> Result<f64, CollisionError> {
    let r = float(value, "Radius").map_err(|_| CollisionError::InvalidRadius)?;
    if r < 0.0 || (r == 0.0 && !allow_zero) {
        return Err(CollisionError::InvalidRadius);
    }
    Ok(r)
}

/// Decodes a `KAggregateGeom` struct (`ConvexElems`, `BoxElems`, and optionally `SphereElems`/`SphylElems`).
fn aggregate_inner(
    value: &PropValue,
    allow_spheres_and_capsules: bool,
) -> Result<(Vec<ConvexHull>, Vec<SphereElem>, Vec<SphylElem>), CollisionError> {
    let entries = fields(value, "AggGeom")?;
    let mut hulls = Vec::new();
    let mut spheres = Vec::new();
    let mut capsules = Vec::new();
    for entry in entries {
        if matches!(entry.value, PropValue::Raw(_)) {
            return Err(CollisionError::UndecodedField(entry.name.clone()));
        }
    }
    for entry in entries {
        let kind = entry.name.as_str();
        let elements: &[PropValue] = match &entry.value {
            PropValue::Array(items) => items,
            // The tool skips a field that is not one of the four shape lists only when it is empty (falsy).
            PropValue::Bool(false) | PropValue::Int(0) | PropValue::Byte(0) => &[],
            _ => return Err(CollisionError::UnsupportedShape(kind.to_string())),
        };
        if elements.is_empty() {
            continue;
        }
        match kind {
            "ConvexElems" => {
                for e in elements {
                    if hulls.len() >= MAX_BODY_HULLS {
                        return Err(CollisionError::TooManyHulls);
                    }
                    hulls.push(convex(e)?);
                }
            }
            "BoxElems" => {
                for e in elements {
                    if hulls.len() >= MAX_BODY_HULLS {
                        return Err(CollisionError::TooManyHulls);
                    }
                    hulls.push(box_element(e)?);
                }
            }
            "SphereElems" if allow_spheres_and_capsules => {
                for e in elements {
                    if hulls.len() >= MAX_BODY_HULLS {
                        return Err(CollisionError::TooManyHulls);
                    }
                    let s = sphere_element(e)?;
                    hulls.push(sphere_to_convex_hull(&s)?);
                    spheres.push(s);
                }
            }
            "SphylElems" if allow_spheres_and_capsules => {
                for e in elements {
                    if hulls.len() >= MAX_BODY_HULLS {
                        return Err(CollisionError::TooManyHulls);
                    }
                    let c = sphyl_element(e)?;
                    hulls.push(capsule_to_convex_hull(&c)?);
                    capsules.push(c);
                }
            }
            _ => return Err(CollisionError::UnsupportedShape(kind.to_string())),
        }
    }
    Ok((hulls, spheres, capsules))
}

fn sphere_element(value: &PropValue) -> Result<SphereElem, CollisionError> {
    let entries = fields(value, "KSphereElem")?;
    shape_flags(entries)?;
    let radius_val = field(entries, "Radius")?.ok_or(CollisionError::InvalidRadius)?;
    let radius = positive_radius(radius_val, false)?;
    let center = if let Some(tm) = field(entries, "TM")? {
        rigid_rows(tm)?[3]
    } else if let Some(c) = field(entries, "Center")? {
        point(c, "KSphereElem.Center")?
    } else {
        return Err(CollisionError::Malformed("KSphereElem.TM missing".into()));
    };
    Ok(SphereElem { center, radius })
}

fn sphyl_element(value: &PropValue) -> Result<SphylElem, CollisionError> {
    let entries = fields(value, "KSphylElem")?;
    shape_flags(entries)?;
    let radius_val = field(entries, "Radius")?.ok_or(CollisionError::InvalidRadius)?;
    let radius = positive_radius(radius_val, false)?;
    let length = match field(entries, "Length")? {
        None => 0.0,
        Some(v) => positive_radius(v, true)?,
    };
    let tm = field(entries, "TM")?.ok_or_else(|| CollisionError::Malformed("KSphylElem.TM missing".into()))?;
    let rows = rigid_rows(tm)?;
    Ok(SphylElem {
        center: rows[3],
        axes: [rows[0], rows[1], rows[2]],
        radius,
        length,
    })
}

/// Converts a [`SphereElem`] into a strictly convex 26-vertex / 48-triangle polyhedral [`ConvexHull`] (2 poles +
/// 3 octagonal latitude rings at `-45`, `0`, `+45` degrees) whose cardinal vertices lie exactly on `center ± radius`
/// and whose surface lies within `>= cos(22.5 deg) ≈ 0.924 * radius` (**UNVERIFIED** polyhedral stand-in).
pub fn sphere_to_convex_hull(sphere: &SphereElem) -> Result<ConvexHull, CollisionError> {
    if !sphere.radius.is_finite() || sphere.radius <= 0.0 || !sphere.center.iter().all(|v| v.is_finite()) {
        return Err(CollisionError::InvalidRadius);
    }
    let r = sphere.radius;
    let c = sphere.center;
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let ring_dirs: [[f64; 2]; 8] = [
        [1.0, 0.0],
        [s, s],
        [0.0, 1.0],
        [-s, s],
        [-1.0, 0.0],
        [-s, -s],
        [0.0, -1.0],
        [s, -s],
    ];
    let mut vertices = Vec::with_capacity(26);
    // 0: north pole
    vertices.push([c[0], c[1], c[2] + r]);
    // 1..=8: +45 deg ring
    for [dx, dy] in ring_dirs {
        vertices.push([c[0] + dx * r * s, c[1] + dy * r * s, c[2] + r * s]);
    }
    // 9..=16: equator ring
    for [dx, dy] in ring_dirs {
        vertices.push([c[0] + dx * r, c[1] + dy * r, c[2]]);
    }
    // 17..=24: -45 deg ring
    for [dx, dy] in ring_dirs {
        vertices.push([c[0] + dx * r * s, c[1] + dy * r * s, c[2] - r * s]);
    }
    // 25: south pole
    vertices.push([c[0], c[1], c[2] - r]);

    let mut triangles = Vec::with_capacity(48);
    for i in 0..8u32 {
        let next = (i + 1) % 8;
        // North cap
        triangles.push([0, 1 + i, 1 + next]);
        // Upper band (+45 to equator)
        triangles.push([1 + i, 9 + i, 9 + next]);
        triangles.push([1 + i, 9 + next, 1 + next]);
        // Lower band (equator to -45)
        triangles.push([9 + i, 17 + i, 17 + next]);
        triangles.push([9 + i, 17 + next, 9 + next]);
        // South cap
        triangles.push([25, 17 + next, 17 + i]);
    }
    volume_check(&vertices)?;
    Ok(ConvexHull { vertices, triangles })
}

/// Converts a [`SphylElem`] capsule into a strictly convex polyhedral [`ConvexHull`] along `axes[2]` with `length`
/// between the two hemisphere centers (falls back to [`sphere_to_convex_hull`] when `length == 0.0`; **UNVERIFIED**
/// capsule axis convention, decision `2026-10-21-02`).
pub fn capsule_to_convex_hull(capsule: &SphylElem) -> Result<ConvexHull, CollisionError> {
    if !capsule.radius.is_finite()
        || capsule.radius <= 0.0
        || !capsule.length.is_finite()
        || capsule.length < 0.0
        || !capsule.center.iter().all(|v| v.is_finite())
        || !capsule.axes.iter().flatten().all(|v| v.is_finite())
    {
        return Err(CollisionError::InvalidRadius);
    }
    if capsule.length <= 1e-6 {
        return sphere_to_convex_hull(&SphereElem {
            center: capsule.center,
            radius: capsule.radius,
        });
    }
    let r = capsule.radius;
    let h = capsule.length * 0.5;
    let c = capsule.center;
    let [ax, ay, az] = capsule.axes;
    let pt = |x: f64, y: f64, z: f64| -> [f64; 3] {
        [
            c[0] + x * ax[0] + y * ay[0] + z * az[0],
            c[1] + x * ax[1] + y * ay[1] + z * az[1],
            c[2] + x * ax[2] + y * ay[2] + z * az[2],
        ]
    };
    let s = std::f64::consts::FRAC_1_SQRT_2;
    let ring_dirs: [[f64; 2]; 8] = [
        [1.0, 0.0],
        [s, s],
        [0.0, 1.0],
        [-s, s],
        [-1.0, 0.0],
        [-s, -s],
        [0.0, -1.0],
        [s, -s],
    ];
    let mut vertices = Vec::with_capacity(34);
    // 0: top pole
    vertices.push(pt(0.0, 0.0, h + r));
    // 1..=8: top +45 deg ring
    for [dx, dy] in ring_dirs {
        vertices.push(pt(dx * r * s, dy * r * s, h + r * s));
    }
    // 9..=16: top equator ring
    for [dx, dy] in ring_dirs {
        vertices.push(pt(dx * r, dy * r, h));
    }
    // 17..=24: bottom equator ring
    for [dx, dy] in ring_dirs {
        vertices.push(pt(dx * r, dy * r, -h));
    }
    // 25..=32: bottom -45 deg ring
    for [dx, dy] in ring_dirs {
        vertices.push(pt(dx * r * s, dy * r * s, -h - r * s));
    }
    // 33: bottom pole
    vertices.push(pt(0.0, 0.0, -h - r));

    let mut triangles = Vec::with_capacity(64);
    for i in 0..8u32 {
        let next = (i + 1) % 8;
        triangles.push([0, 1 + i, 1 + next]);
        triangles.push([1 + i, 9 + i, 9 + next]);
        triangles.push([1 + i, 9 + next, 1 + next]);
        triangles.push([9 + i, 17 + i, 17 + next]);
        triangles.push([9 + i, 17 + next, 9 + next]);
        triangles.push([17 + i, 25 + i, 25 + next]);
        triangles.push([17 + i, 25 + next, 17 + next]);
        triangles.push([33, 25 + next, 25 + i]);
    }
    volume_check(&vertices)?;
    Ok(ConvexHull { vertices, triangles })
}

/// Applies an invertible rigid or affine transform (`p' = p * transform.rows + transform.translation`) to a convex
/// [`Brush`], transforming every half-space plane via the exact inverse-transpose `(M^{-1})^T` and recomputing its
/// conservative world AABB (`lo`, `hi`) plus axis-aligned bevel planes.
///
/// Returns `None` if `transform` is non-finite, singular (`|det| <= 1e-12`), or moves the brush beyond
/// [`WORLD_BOUND`].
pub fn transform_brush(brush: &Brush, transform: &Affine) -> Option<Brush> {
    if !transform.is_finite() {
        return None;
    }
    let det = transform.determinant();
    if !det.is_finite() || det.abs() <= 1e-12 {
        return None;
    }
    // In row-vector convention `p' = p * R + t`:
    //   p = (p' - t) * R^{-1}
    //   n . p <= d  <=>  (n * (R^{-1})^T) . (p' - t) <= d
    //   Let m = cof(R) / det = (R^{-1})^T (rows of `m` are rows of `(R^{-1})^T`).
    //   For row vector `n`, `n_raw = n * m` (or equivalently column-vector `R^{-T} * n` in column convention:
    //   check `(p' - t) * R^{-1} . n = sum_j ((p' - t)_i * (R^{-1})_{i,j}) * n_j = (p' - t) . (R^{-1} * n)`!
    //   So `n_raw[i] = sum_j (R^{-1})_{i,j} * n[j]`!)
    let [r0, r1, r2] = transform.rows;
    let inv_det = 1.0 / det;
    // Standard 3x3 inverse `inv = adj(R) / det` where `(R * inv) = I`:
    let inv = [
        [
            (r1[1] * r2[2] - r1[2] * r2[1]) * inv_det,
            (r0[2] * r2[1] - r0[1] * r2[2]) * inv_det,
            (r0[1] * r1[2] - r0[2] * r1[1]) * inv_det,
        ],
        [
            (r1[2] * r2[0] - r1[0] * r2[2]) * inv_det,
            (r0[0] * r2[2] - r0[2] * r2[0]) * inv_det,
            (r0[2] * r1[0] - r0[0] * r1[2]) * inv_det,
        ],
        [
            (r1[0] * r2[1] - r1[1] * r2[0]) * inv_det,
            (r0[1] * r2[0] - r0[0] * r2[1]) * inv_det,
            (r0[0] * r1[1] - r0[1] * r1[0]) * inv_det,
        ],
    ];

    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for corner in 0..8u32 {
        let p = [
            if corner & 4 == 0 { brush.lo[0] } else { brush.hi[0] },
            if corner & 2 == 0 { brush.lo[1] } else { brush.hi[1] },
            if corner & 1 == 0 { brush.lo[2] } else { brush.hi[2] },
        ];
        let tp = transform.point(p);
        for axis in 0..3 {
            if !tp[axis].is_finite() || tp[axis].abs() > WORLD_BOUND {
                return None;
            }
            lo[axis] = lo[axis].min(tp[axis]);
            hi[axis] = hi[axis].max(tp[axis]);
        }
    }

    let t = transform.translation;
    let mut planes = Vec::with_capacity(brush.planes.len() + 6);
    for plane in &brush.planes {
        let n_raw = [
            inv[0][0] * plane.n[0] + inv[0][1] * plane.n[1] + inv[0][2] * plane.n[2],
            inv[1][0] * plane.n[0] + inv[1][1] * plane.n[1] + inv[1][2] * plane.n[2],
            inv[2][0] * plane.n[0] + inv[2][1] * plane.n[1] + inv[2][2] * plane.n[2],
        ];
        let len = sqrt_f64(n_raw[0] * n_raw[0] + n_raw[1] * n_raw[1] + n_raw[2] * n_raw[2]);
        if !len.is_finite() || len <= 1e-12 {
            return None;
        }
        let n = [n_raw[0] / len, n_raw[1] / len, n_raw[2] / len];
        let d = plane.d / len + (n[0] * t[0] + n[1] * t[1] + n[2] * t[2]);
        if !d.is_finite() {
            return None;
        }
        if !planes.iter().any(|q: &Plane| {
            let dp = q.n[0] * n[0] + q.n[1] * n[1] + q.n[2] * n[2];
            dp > 1.0 - 1e-9 && (q.d - d).abs() <= 1e-5
        }) {
            planes.push(Plane { n, d });
        }
    }

    // Add axis-aligned bevel planes for the transformed AABB so corner sweeps remain tight.
    for axis in 0..3 {
        let mut n = [0.0; 3];
        n[axis] = 1.0;
        let p_hi = Plane { n, d: hi[axis] };
        if !planes.iter().any(|q| {
            let dp = q.n[0] * p_hi.n[0] + q.n[1] * p_hi.n[1] + q.n[2] * p_hi.n[2];
            dp > 1.0 - 1e-9 && (q.d - p_hi.d).abs() <= 1e-5
        }) {
            planes.push(p_hi);
        }
        n[axis] = -1.0;
        let p_lo = Plane { n, d: -lo[axis] };
        if !planes.iter().any(|q| {
            let dp = q.n[0] * p_lo.n[0] + q.n[1] * p_lo.n[1] + q.n[2] * p_lo.n[2];
            dp > 1.0 - 1e-9 && (q.d - p_lo.d).abs() <= 1e-5
        }) {
            planes.push(p_lo);
        }
    }

    Some(Brush {
        planes,
        lo,
        hi,
        source: brush.source,
    })
}

fn shape_flags(entries: &[PropEntry]) -> Result<(), CollisionError> {
    if flag(entries, "bNoRBCollision")? {
        return Err(CollisionError::NoRBCollision);
    }
    if flag(entries, "bPerPolyShape")? {
        return Err(CollisionError::PerPolyShape);
    }
    Ok(())
}

fn convex(value: &PropValue) -> Result<ConvexHull, CollisionError> {
    let entries = fields(value, "KConvexElem")?;
    shape_flags(entries)?;
    let mut vertices = Vec::new();
    match field(entries, "VertexData")? {
        None => {}
        Some(PropValue::Array(items)) => {
            for v in items {
                vertices.push(point(v, "VertexData")?);
            }
        }
        Some(_) => return Err(CollisionError::Malformed("VertexData is not a vector array".into())),
    }
    let mut indices = Vec::new();
    match field(entries, "FaceTriData")? {
        None => {}
        Some(PropValue::Array(items)) => {
            for i in items {
                match i {
                    PropValue::Int(n) => indices.push(*n),
                    _ => return Err(CollisionError::TriangleIndices),
                }
            }
        }
        Some(_) => return Err(CollisionError::TriangleIndices),
    }
    let count = vertices.len();
    if indices.len() % 3 != 0 || indices.iter().any(|&i| usize::try_from(i).map_or(true, |i| i >= count)) {
        return Err(CollisionError::TriangleIndices);
    }
    if let Some(bounds) = field(entries, "ElemBox")? {
        let b = fields(bounds, "ElemBox")?;
        let lo = point(field(b, "Min")?.ok_or(CollisionError::Bounds)?, "ElemBox.Min")?;
        let hi = point(field(b, "Max")?.ok_or(CollisionError::Bounds)?, "ElemBox.Max")?;
        let valid = matches!(field(b, "IsValid")?, Some(PropValue::Byte(1)));
        if !valid || (0..3).any(|i| lo[i] > hi[i]) {
            return Err(CollisionError::Bounds);
        }
        if vertices.iter().any(|v| (0..3).any(|i| v[i] < lo[i] - 0.1 || v[i] > hi[i] + 0.1)) {
            return Err(CollisionError::OutsideBounds);
        }
    }
    volume_check(&vertices)?;
    // Every index was checked to be at least 0 and below the vertex count (at most 4,096), so each fits a u32.
    let index = |i: i32| u32::try_from(i).map_err(|_| CollisionError::TriangleIndices);
    let mut triangles = Vec::new();
    triangles
        .try_reserve_exact(indices.len() / 3)
        .map_err(|_| CollisionError::TooManyHulls)?;
    for t in indices.chunks_exact(3) {
        triangles.push([index(t[0])?, index(t[1])?, index(t[2])?]);
    }
    Ok(ConvexHull { vertices, triangles })
}

fn box_element(value: &PropValue) -> Result<ConvexHull, CollisionError> {
    let entries = fields(value, "KBoxElem")?;
    shape_flags(entries)?;
    let mut sizes = [0.0; 3];
    for (slot, axis) in sizes.iter_mut().zip(["X", "Y", "Z"]) {
        let v = field(entries, axis)?.ok_or(CollisionError::BoxDimensions)?;
        let v = float(v, axis).map_err(|_| CollisionError::BoxDimensions)?;
        if v <= 0.0 {
            return Err(CollisionError::BoxDimensions);
        }
        *slot = v;
    }
    let tm = field(entries, "TM")?.ok_or_else(|| CollisionError::Malformed("KBoxElem.TM missing".into()))?;
    let rows = affine_rows(tm)?;
    // itertools.product((-1, 1), repeat=3): the last axis changes fastest.
    let mut vertices = Vec::with_capacity(8);
    for corner in 0..8u32 {
        let signs = [
            if corner & 4 == 0 { -1.0 } else { 1.0 },
            if corner & 2 == 0 { -1.0 } else { 1.0 },
            if corner & 1 == 0 { -1.0 } else { 1.0 },
        ];
        let mut v = rows[3];
        for (i, cell) in v.iter_mut().enumerate() {
            for j in 0..3 {
                *cell += signs[j] * sizes[j] * 0.5 * rows[j][i];
            }
        }
        if !v.iter().all(|c| c.is_finite()) {
            return Err(CollisionError::NonFinite);
        }
        vertices.push(v);
    }
    volume_check(&vertices)?;
    Ok(ConvexHull {
        vertices,
        triangles: Vec::new(),
    })
}

/// `collision_geometry.py` `convex_volume_check`: 4 to 4,096 vertices that are not all on one plane. The roots of
/// the tool's normalisation are avoided: the test "some edge leaves the plane by more than 1e-5" is made on the
/// unnormalised normal, scaled by its length, which is the same comparison.
fn volume_check(vertices: &[[f64; 3]]) -> Result<(), CollisionError> {
    if !(4..=MAX_HULL_VERTICES).contains(&vertices.len()) {
        return Err(CollisionError::VertexCount);
    }
    if !vertices.iter().flatten().all(|v| v.is_finite()) {
        return Err(CollisionError::NonFinite);
    }
    let base = vertices[0];
    let edges: Vec<[f64; 3]> = vertices[1..]
        .iter()
        .map(|v| [v[0] - base[0], v[1] - base[1], v[2] - base[2]])
        .collect();
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let Some(edge) = edges.iter().copied().find(|e| dot(*e, *e) > 1e-12) else {
        return Err(CollisionError::Degenerate);
    };
    for e in &edges {
        let n = [
            edge[1] * e[2] - edge[2] * e[1],
            edge[2] * e[0] - edge[0] * e[2],
            edge[0] * e[1] - edge[1] * e[0],
        ];
        let squared = dot(n, n);
        // |n| > 1e-8, compared squared.
        if squared > 1e-16 {
            // |n . x| / |n| > 1e-5  <=>  (n . x)^2 > 1e-10 |n|^2.
            if edges.iter().any(|x| {
                let d = dot(n, *x);
                d * d > 1e-10 * squared
            }) {
                return Ok(());
            }
            return Err(CollisionError::Degenerate);
        }
    }
    Err(CollisionError::Degenerate)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod extended_tests {
    use super::*;
    use crate::movement::collide::{CollisionWorld, Shape};
    use ow_package::testkit::PackageBuilder;

    fn f32s(values: &[f32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn plane(p: [f32; 4]) -> Vec<u8> {
        f32s(&[p[3], p[0], p[1], p[2]])
    }

    const IDENTITY: [[f32; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    fn make_pkg(aggregate: &[u8], b: &mut PackageBuilder) -> Package {
        let mut payload = 0i32.to_le_bytes().to_vec();
        payload.extend(b.struct_tag("AggGeom", "KAggregateGeom", aggregate));
        payload.extend(b.none());
        let cls = b.add_import("Core", "Class", 0, "RB_BodySetup");
        b.add_export(cls, "Body", payload);
        Package::from_decoded(Default::default(), "probe_shapes".into(), b.build()).unwrap()
    }

    #[test]
    fn sphere_and_sphyl_elems_decode_strictly_into_convex_hulls() {
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);

        let mut sphere_tm = IDENTITY;
        sphere_tm[3] = [100.0, 0.0, 50.0, 1.0];
        let mut sph_el = Vec::new();
        let mut m = Vec::new();
        for row in sphere_tm {
            m.extend(plane(row));
        }
        sph_el.extend(b.struct_tag("TM", "Matrix", &m));
        sph_el.extend(b.float_tag("Radius", 30.0));
        sph_el.extend(b.none());

        let mut cap_tm = IDENTITY;
        cap_tm[3] = [0.0, 200.0, 100.0, 1.0];
        let mut cap_el = Vec::new();
        let mut cm = Vec::new();
        for row in cap_tm {
            cm.extend(plane(row));
        }
        cap_el.extend(b.struct_tag("TM", "Matrix", &cm));
        cap_el.extend(b.float_tag("Radius", 20.0));
        cap_el.extend(b.float_tag("Length", 80.0));
        cap_el.extend(b.none());

        let mut agg = Vec::new();
        agg.extend(b.array_tag("SphereElems", 1, &sph_el));
        agg.extend(b.array_tag("SphylElems", 1, &cap_el));
        agg.extend(b.none());

        let pkg = make_pkg(&agg, &mut b);
        // Existing H4 contract stays untouched:
        assert_eq!(
            read_body_setup(&pkg, 1),
            Err(CollisionError::UnsupportedShape("SphereElems".into()))
        );
        // Full-shape reader decodes both sphere and capsule into convex hulls!
        let body = read_body_setup_all_shapes(&pkg, 1).expect("read_body_setup_all_shapes");
        assert_eq!(body.spheres.len(), 1);
        assert_eq!(body.spheres[0], SphereElem { center: [100.0, 0.0, 50.0], radius: 30.0 });
        assert_eq!(body.capsules.len(), 1);
        assert_eq!(body.capsules[0].center, [0.0, 200.0, 100.0]);
        assert_eq!(body.capsules[0].radius, 20.0);
        assert_eq!(body.capsules[0].length, 80.0);
        assert_eq!(body.hulls.len(), 2);

        // Build brushes from both hulls and verify swept cylinder traces hit them!
        let brushes: Vec<Brush> = body
            .hulls
            .iter()
            .enumerate()
            .map(|(i, h)| Brush::from_hull(&h.vertices, &h.triangles, i as u32).expect("brush from shape hull"))
            .collect();
        let world = CollisionWorld::new(brushes);
        let probe = Shape::Cylinder { radius: 10.0, half_height: 10.0 };
        let hit_sphere = world.trace(&probe, [0.0, 0.0, 50.0], [200.0, 0.0, 50.0]);
        assert!(hit_sphere.blocked(), "sphere hull must block sweep");
        assert_eq!(hit_sphere.brush, Some(0));
        let hit_capsule = world.trace(&probe, [-100.0, 200.0, 140.0], [100.0, 200.0, 140.0]);
        assert!(hit_capsule.blocked(), "capsule hull must block sweep along upper hemisphere");
        assert_eq!(hit_capsule.brush, Some(1));
    }

    #[test]
    fn sphere_and_sphyl_reject_invalid_radius_and_scaled_tm() {
        // Non-rigid (scaled) TM on sphere must fail with NonRigidTransform.
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let mut scaled_tm = IDENTITY;
        scaled_tm[0][0] = 2.0;
        let mut sph_el = Vec::new();
        let mut m = Vec::new();
        for row in scaled_tm {
            m.extend(plane(row));
        }
        sph_el.extend(b.struct_tag("TM", "Matrix", &m));
        sph_el.extend(b.float_tag("Radius", 10.0));
        sph_el.extend(b.none());
        let mut agg = Vec::new();
        agg.extend(b.array_tag("SphereElems", 1, &sph_el));
        agg.extend(b.none());
        let pkg = make_pkg(&agg, &mut b);
        assert_eq!(read_body_setup_all_shapes(&pkg, 1), Err(CollisionError::NonRigidTransform));

        // Zero radius on capsule must fail with InvalidRadius.
        let mut b2 = PackageBuilder::new_empty();
        b2.names(["None"]);
        let mut cap_el = Vec::new();
        let mut m2 = Vec::new();
        for row in IDENTITY {
            m2.extend(plane(row));
        }
        cap_el.extend(b2.struct_tag("TM", "Matrix", &m2));
        cap_el.extend(b2.float_tag("Radius", 0.0));
        cap_el.extend(b2.float_tag("Length", 10.0));
        cap_el.extend(b2.none());
        let mut agg2 = Vec::new();
        agg2.extend(b2.array_tag("SphylElems", 1, &cap_el));
        agg2.extend(b2.none());
        let pkg2 = make_pkg(&agg2, &mut b2);
        assert_eq!(read_body_setup_all_shapes(&pkg2, 1), Err(CollisionError::InvalidRadius));
    }

    #[test]
    fn transform_brush_translates_and_rotates_exact_half_spaces() {
        let corners = [
            [-10.0, -50.0, 0.0],
            [10.0, -50.0, 0.0],
            [-10.0, 50.0, 0.0],
            [10.0, 50.0, 0.0],
            [-10.0, -50.0, 100.0],
            [10.0, -50.0, 100.0],
            [-10.0, 50.0, 100.0],
            [10.0, 50.0, 100.0],
        ];
        let box_brush = Brush::from_hull(&corners, &[], 7).unwrap();
        // Rotate 90 deg around Z (X->Y, Y->-X) and translate by (+200, +300, 0).
        let xform = Affine {
            rows: [[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [200.0, 300.0, 0.0],
        };
        let moved = transform_brush(&box_brush, &xform).expect("rigid transform brush");
        assert_eq!(moved.source, 7);
        assert!((moved.lo[0] - 150.0).abs() < 1e-6 && (moved.hi[0] - 250.0).abs() < 1e-6);
        assert!((moved.lo[1] - 290.0).abs() < 1e-6 && (moved.hi[1] - 310.0).abs() < 1e-6);

        let world = CollisionWorld::new(vec![moved]);
        let probe = Shape::Cylinder { radius: 5.0, half_height: 5.0 };
        // Old origin is clear:
        assert!(!world.trace(&probe, [-50.0, 0.0, 50.0], [50.0, 0.0, 50.0]).blocked());
        // New rotated bar spans X in [150, 250], Y in [290, 310] -> sweep along Y hits at Y ~ 285:
        let hit = world.trace(&probe, [200.0, 200.0, 50.0], [200.0, 400.0, 50.0]);
        assert!(hit.blocked(), "transformed brush must block at rotated world position");
        assert!((hit.normal[1] + 1.0).abs() < 1e-6, "normal must point -Y, got {:?}", hit.normal);

        // Singular matrix must be refused cleanly:
        let singular = Affine {
            rows: [[0.0; 3]; 3],
            translation: [0.0; 3],
        };
        assert!(transform_brush(&box_brush, &singular).is_none());
    }

    #[test]
    fn distinguishes_no_rb_collision_from_per_poly_shape_and_enforces_max_body_hulls_early() {
        let make_flagged_convex = |flag_name: &str| {
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let verts = [
                0.0f32, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0,
            ];
            let mut el = b.array_tag("VertexData", 4, &f32s(&verts));
            el.extend(b.bool_tag(flag_name, true));
            el.extend(b.none());
            let mut agg = b.array_tag("ConvexElems", 1, &el);
            agg.extend(b.none());
            make_pkg(&agg, &mut b)
        };

        let no_rb_pkg = make_flagged_convex("bNoRBCollision");
        assert_eq!(read_body_setup(&no_rb_pkg, 1), Err(CollisionError::UnsupportedFlags));
        assert_eq!(read_body_setup_all_shapes(&no_rb_pkg, 1), Err(CollisionError::NoRBCollision));

        let per_poly_pkg = make_flagged_convex("bPerPolyShape");
        assert_eq!(read_body_setup(&per_poly_pkg, 1), Err(CollisionError::UnsupportedFlags));
        assert_eq!(read_body_setup_all_shapes(&per_poly_pkg, 1), Err(CollisionError::PerPolyShape));

        // Early abort at MAX_BODY_HULLS before constructing hull #4097 (adversarial count with invalid trailing entry).
        let mut b = PackageBuilder::new_empty();
        b.names(["None"]);
        let mut m = Vec::new();
        for row in IDENTITY {
            m.extend(plane(row));
        }
        let mut one_sphere = b.struct_tag("TM", "Matrix", &m);
        one_sphere.extend(b.float_tag("Radius", 5.0));
        one_sphere.extend(b.none());

        let mut spheres_bytes = Vec::with_capacity(one_sphere.len() * (MAX_BODY_HULLS + 1));
        for _ in 0..MAX_BODY_HULLS {
            spheres_bytes.extend_from_slice(&one_sphere);
        }
        // Element #4097 intentionally has Radius = 0.0 (would fail InvalidRadius if parsed before cap check).
        spheres_bytes.extend(b.struct_tag("TM", "Matrix", &m));
        spheres_bytes.extend(b.float_tag("Radius", 0.0));
        spheres_bytes.extend(b.none());

        let mut agg = b.array_tag("SphereElems", (MAX_BODY_HULLS + 1) as i32, &spheres_bytes);
        agg.extend(b.none());
        let cap_pkg = make_pkg(&agg, &mut b);
        assert_eq!(read_body_setup_all_shapes(&cap_pkg, 1), Err(CollisionError::TooManyHulls));
    }
}
