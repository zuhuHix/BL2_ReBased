//! Owner: lane H4-MOVEMENT. The collision world: convex brushes (planes) and a swept-shape trace against them.
//!
//! AI-assisted (Claude Code). Decision: `docs/decisions/2026-11/2026-11-16-52-*`.
//!
//! **Our own code, a host stand-in.** How the game sweeps its pawn against a convex hull was not read (the walking
//! step and floor finding are "Not read yet" in `NATIVE_PLAYER_MOVEMENT.md`). This is the plane-shifting sweep of
//! the public Quake-family engines, written here from the idea, not from any code: a convex solid is the set of
//! points behind all of its planes; sweeping a convex shape against it is sweeping a point against the solid grown
//! by the shape, and the grown solid is approximated by moving every plane out by the shape's support distance along
//! its normal. The approximation is exact on faces and blocks a little early near edges and corners, by at most
//! `r (1 / cos(a / 2) - 1)` for a radius `r` at a corner of angle `a` between two faces' normals (17 uu at a right
//! angle for radius 42), less where an axis-aligned bevel plane bounds it: every brush also carries the six planes of
//! its bounding box. UNVERIFIED as the game's contact rule.
//!
//! A triangle is a brush too: a thin solid of two opposed face planes and three edge planes, so terrain, BSP and
//! triangle-mesh collision can enter the same world once they are decoded (none is in this lane).
//!
//! The trace stops [`SKIN`] uu short of the surface along its normal, so a resting shape never starts the next trace
//! inside the plane it rests on (a numeric margin, our choice, UNVERIFIED as any game value). A trace that starts
//! inside a brush and ends outside it ignores that brush (it may leave), and one that stays inside is blocked at
//! once; both report [`Hit::start_solid`].
//!
//! **Order and determinism.** Brushes keep the order they were added in; [`CollisionWorld::new`] packs every brush's
//! half-space planes contiguously into a single flat `Vec<Plane>` arena and builds an iterative 3D 8-bucket binned
//! SAH BVH (`Vec<BvhNode>`, **UNVERIFIED** host spatial index). [`CollisionWorld::trace`] traverses the BVH using a
//! fixed stack (`[(u32, f64); 64]`, zero heap allocations per trace), visiting the nearer child first and pruning
//! subtrees beyond the best hit while breaking exact ties and start-solid blocks by lowest original brush index. The
//! same brushes and the same trace give the exact same bits as an ascending-index brute-force scan.

use super::geom::{V3, add, cross, dot, floor_index, is_finite, normalize, scale, sub};
use std::io::{Read as _, Seek as _, SeekFrom};
use std::ops::{Deref, Index};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use ow_core::DetSet;
use ow_core::num::sqrt_f64;

/// How far short of a surface a trace stops, uu, along the surface normal (module documentation).
pub const SKIN: f64 = 0.03125;

/// Legacy 2D grid cell size constant (uu), retained for API backwards compatibility after the 3D SAH BVH switch.
pub const CELL: f64 = 512.0;

/// Legacy 2D grid cell cap constant, retained for API backwards compatibility after the 3D SAH BVH switch.
pub const MAX_CELLS: usize = 1 << 20;

/// Number of histogram buckets per axis evaluated by the 3D binned SAH BVH builder (**UNVERIFIED** host heuristic).
pub const SAH_BUCKETS: usize = 8;

/// Target maximum number of brushes per BVH leaf node (**UNVERIFIED** host heuristic).
pub const BVH_LEAF_MAX: usize = 6;

/// Upper bound on brushes in a leaf when SAH split cost does not beat leaf scan cost (**UNVERIFIED** host heuristic).
const BVH_MAX_UNSPLIT_LEAF: usize = 8;

/// Maximum BVH depth; strictly below [`BVH_STACK_CAP`] so iterative traversal never overflows the fixed stack.
pub const BVH_MAX_DEPTH: usize = 60;

/// Fixed stack capacity used during zero-allocation BVH traversal in [`CollisionWorld::trace`].
pub const BVH_STACK_CAP: usize = 64;

/// Relative SAH traversal cost per interior node step (**UNVERIFIED** host heuristic).
const SAH_TRAVERSAL_COST: f64 = 1.0;

/// Magic header for on-disk binary [`CollisionWorld`] SAH-BVH cache files.
pub const COLLISION_CACHE_MAGIC: [u8; 8] = *b"OWCBVH01";

/// Explicit binary layout version for on-disk [`CollisionWorld`] cache files.
pub const COLLISION_CACHE_FORMAT_VERSION: u32 = 1;

const fn mix_schema_u64(mut h: u64, v: u64) -> u64 {
    h ^= v;
    h = h.wrapping_mul(0x0100_0000_01b3);
    h
}

/// Build-schema hash tying cached SAH-BVH layouts to the exact builder and geometry constants.
pub const COLLISION_CACHE_SCHEMA_HASH: u64 = {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    h = mix_schema_u64(h, COLLISION_CACHE_FORMAT_VERSION as u64);
    h = mix_schema_u64(h, SAH_BUCKETS as u64);
    h = mix_schema_u64(h, BVH_LEAF_MAX as u64);
    h = mix_schema_u64(h, BVH_MAX_UNSPLIT_LEAF as u64);
    h = mix_schema_u64(h, BVH_MAX_DEPTH as u64);
    h = mix_schema_u64(h, WORLD_BOUND.to_bits());
    h = mix_schema_u64(h, SKIN.to_bits());
    h = mix_schema_u64(h, PLANE_TAG_FULL as u64);
    h
};

const COLLISION_CACHE_HEADER_BYTES: usize = 44;
const COLLISION_PLANE_CHUNKS: usize = 8;
const COLLISION_CACHE_COUNTS_BYTES: usize = 20 + COLLISION_PLANE_CHUNKS * 8;
const COLLISION_PARALLEL_FILE_LOAD_BYTES: usize = 128 * 1024;
const PACKED_BRUSH_WIRE_BYTES: usize = 59;
const BVH_NODE_WIRE_BYTES: usize = 56;
const U32_WIRE_BYTES: usize = 4;

const S_OCT_CANONICAL: f64 = std::f64::consts::FRAC_1_SQRT_2;
/// The 10 canonical bevel/octant unit normals shared by over half of all brush planes; matched by exact IEEE-754
/// bit equality so canonical plane encoding is 100% lossless (`-0.0` vs `+0.0` preserved).
const CANONICAL_PLANE_NORMALS: [V3; 10] = [
    [1.0, 0.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
    [S_OCT_CANONICAL, S_OCT_CANONICAL, 0.0],
    [S_OCT_CANONICAL, -S_OCT_CANONICAL, 0.0],
    [-S_OCT_CANONICAL, S_OCT_CANONICAL, 0.0],
    [-S_OCT_CANONICAL, -S_OCT_CANONICAL, 0.0],
];
/// Exact negated copy of the immediately preceding plane in the chunk (`(-prev.n, -prev.d)`, 0 float bytes).
const PLANE_TAG_NEG_PREV: u8 = 10;
/// Horizontal normal (`n[2].to_bits() == (+0.0f64).to_bits()`, 24 float bytes: `nx, ny, d`).
const PLANE_TAG_HORIZ_XY_POS0: u8 = 11;
/// Horizontal normal (`n[2].to_bits() == (-0.0f64).to_bits()`, 24 float bytes: `nx, ny, d`).
const PLANE_TAG_HORIZ_XY_NEG0: u8 = 12;
/// Arbitrary 3D plane (32 float bytes: `nx, ny, nz, d`).
const PLANE_TAG_FULL: u8 = 13;

/// Strict upper bounds guarding `Vec::with_capacity` when decoding untrusted/corrupt cache files.
const MAX_COLLISION_CACHE_FILE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_CACHED_BRUSHES: usize = 8_000_000;
const MAX_CACHED_PLANES: usize = 128_000_000;
const MAX_CACHED_BVH_NODES: usize = 16_000_000;
const MAX_CACHED_BVH_INDICES: usize = 8_000_000;
const MAX_CACHED_DISABLED_SOURCES: usize = 1_000_000;

/// Why a [`CollisionWorld`] binary disk cache could not be read or written.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CollisionCacheError {
    Io(String),
    BadMagic,
    VersionMismatch { found: u32, expected: u32 },
    SchemaMismatch { found: u64, expected: u64 },
    FingerprintMismatch { found: u64, expected: u64 },
    ChecksumMismatch { found: u64, expected: u64 },
    Truncated,
    TrailingBytes,
    CorruptData(String),
}

impl std::fmt::Display for CollisionCacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CollisionCacheError::Io(msg) => write!(f, "collision cache I/O error: {msg}"),
            CollisionCacheError::BadMagic => f.write_str("collision cache magic mismatch"),
            CollisionCacheError::VersionMismatch { found, expected } => {
                write!(f, "collision cache version mismatch (found {found}, expected {expected})")
            }
            CollisionCacheError::SchemaMismatch { found, expected } => {
                write!(f, "collision cache schema mismatch (found {found:016x}, expected {expected:016x})")
            }
            CollisionCacheError::FingerprintMismatch { found, expected } => {
                write!(
                    f,
                    "collision cache source fingerprint mismatch (found {found:016x}, expected {expected:016x})"
                )
            }
            CollisionCacheError::ChecksumMismatch { found, expected } => {
                write!(
                    f,
                    "collision cache payload checksum mismatch (found {found:016x}, expected {expected:016x})"
                )
            }
            CollisionCacheError::Truncated => f.write_str("collision cache is truncated"),
            CollisionCacheError::TrailingBytes => f.write_str("collision cache has unexpected trailing bytes"),
            CollisionCacheError::CorruptData(msg) => write!(f, "corrupt collision cache: {msg}"),
        }
    }
}

impl std::error::Error for CollisionCacheError {}

/// Vertical overlap band (uu) for horizontal pawn-pawn separation ([`resolve_pawn_separation`]; matches two standing
/// 80-uu half-height pawn cylinders; **UNVERIFIED** host heuristic).
pub const PAWN_SEPARATION_Z_BAND: f64 = 160.0;

/// How far from the origin, uu, a brush's points may lie on any axis (our bound, not a game value: Sanctuary's
/// farthest brush point is about 253,000 uu out). A hull or triangle beyond it is refused
/// ([`BrushError::OutOfBounds`]), and [`CollisionWorld::new`] leaves out of its BVH any brush built by hand beyond
/// it, so spatial bounds stay finite.
pub const WORLD_BOUND: f64 = 1_048_576.0;

/// True when every coordinate of `p` is finite and within [`WORLD_BOUND`].
fn in_bound(p: V3) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= WORLD_BOUND)
}

/// The shape that moves, centred on its location. Z is the vertical axis; neither shape turns.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Shape {
    /// A vertical cylinder of `radius` and `half_height` (the pawn's `CylinderComponent`: `CollisionRadius` and
    /// `CollisionHeight`, which is a half height).
    Cylinder { radius: f64, half_height: f64 },
    /// A vertical capsule of `radius` whose total half height, hemispheres included, is `half_height`.
    Capsule { radius: f64, half_height: f64 },
}

impl Shape {
    /// The support distance along unit normal `n`: how far the shape reaches from its centre in that direction.
    pub fn support(&self, n: V3) -> f64 {
        match *self {
            Shape::Cylinder { radius, half_height } => {
                radius * sqrt_f64(n[0] * n[0] + n[1] * n[1]) + half_height * n[2].abs()
            }
            Shape::Capsule { radius, half_height } => radius + (half_height - radius).max(0.0) * n[2].abs(),
        }
    }

    /// Half the shape's bounding box.
    pub fn extent(&self) -> V3 {
        match *self {
            Shape::Cylinder { radius, half_height } | Shape::Capsule { radius, half_height } => {
                [radius, radius, half_height]
            }
        }
    }

    pub fn half_height(&self) -> f64 {
        self.extent()[2]
    }
}

/// A plane: unit normal `n` and distance `d`; a point `p` is behind it (inside) when `n . p <= d`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub n: V3,
    pub d: f64,
}

/// A convex solid: the points behind every plane. `lo` and `hi` bound it. `source` is the caller's tag (the census
/// entry the brush came from).
#[derive(Debug, Clone, PartialEq)]
pub struct Brush {
    pub planes: Vec<Plane>,
    pub lo: V3,
    pub hi: V3,
    pub source: u32,
}

/// Why points did not make a brush.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BrushError {
    /// Fewer than four points, or a non-finite one.
    TooFewPoints,
    /// No face plane found: the points are flat or collinear.
    Flat,
    /// More points than the face search takes without triangles ([`MAX_SEARCH_POINTS`]).
    TooManyPointsWithoutFaces,
    /// A degenerate triangle (no area).
    DegenerateTriangle,
    /// A point beyond [`WORLD_BOUND`].
    OutOfBounds,
}

impl std::fmt::Display for BrushError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            BrushError::TooFewPoints => "fewer than four finite points",
            BrushError::Flat => "no face plane (flat or collinear points)",
            BrushError::TooManyPointsWithoutFaces => "too many points to search for faces without triangles",
            BrushError::DegenerateTriangle => "degenerate triangle",
            BrushError::OutOfBounds => "a point beyond the world bound",
        })
    }
}

/// Without triangles, the faces are searched over every point triple: at most this many points.
pub const MAX_SEARCH_POINTS: usize = 96;

fn bounds(points: &[V3]) -> (V3, V3) {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for p in points {
        for i in 0..3 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    (lo, hi)
}

/// Adds `p` unless a plane with the same normal and distance is there.
fn push_unique(planes: &mut Vec<Plane>, p: Plane, tolerance: f64) {
    if !planes
        .iter()
        .any(|q| dot(q.n, p.n) > 1.0 - 1e-9 && (q.d - p.d).abs() <= tolerance)
    {
        planes.push(p);
    }
}

/// The six planes of the box `lo`..`hi`.
fn bevels(planes: &mut Vec<Plane>, lo: V3, hi: V3, tolerance: f64) {
    for axis in 0..3 {
        let mut n = [0.0; 3];
        n[axis] = 1.0;
        push_unique(planes, Plane { n, d: hi[axis] }, tolerance);
        n[axis] = -1.0;
        push_unique(planes, Plane { n, d: -lo[axis] }, tolerance);
    }
}

impl Brush {
    /// The convex hull of `points` (world space). Its face planes come from `triangles` (vertex indices) when given,
    /// each kept only when every point is behind it; otherwise from every point triple whose plane has all points on
    /// one side. Normals point away from the points' centroid.
    pub fn from_hull(points: &[V3], triangles: &[[u32; 3]], source: u32) -> Result<Brush, BrushError> {
        if points.len() < 4 || points.iter().any(|p| !super::geom::is_finite(*p)) {
            return Err(BrushError::TooFewPoints);
        }
        if !points.iter().all(|p| in_bound(*p)) {
            return Err(BrushError::OutOfBounds);
        }
        let (lo, hi) = bounds(points);
        let size = (0..3).map(|i| hi[i] - lo[i]).fold(0.0, f64::max);
        let tolerance = 1e-4 * (1.0 + size);
        let count = points.len() as f64;
        let centroid = scale(points.iter().fold([0.0; 3], |a, p| add(a, *p)), 1.0 / count);
        let mut planes = Vec::new();
        let candidate = |a: V3, b: V3, c: V3, planes: &mut Vec<Plane>| {
            let Some(mut n) = normalize(cross(sub(b, a), sub(c, a))) else {
                return;
            };
            let mut d = dot(n, a);
            if dot(n, centroid) > d {
                n = scale(n, -1.0);
                d = -d;
            }
            if points.iter().all(|p| dot(n, *p) - d <= tolerance) {
                // The plane through the outermost point, so no point is left outside by the tolerance.
                let d = points.iter().map(|p| dot(n, *p)).fold(d, f64::max);
                push_unique(planes, Plane { n, d }, tolerance);
            }
        };
        let in_range = |t: &[u32; 3]| t.iter().all(|&i| (i as usize) < points.len());
        if !triangles.is_empty() && triangles.iter().all(in_range) {
            for t in triangles {
                candidate(points[t[0] as usize], points[t[1] as usize], points[t[2] as usize], &mut planes);
            }
        } else {
            if points.len() > MAX_SEARCH_POINTS {
                return Err(BrushError::TooManyPointsWithoutFaces);
            }
            for i in 0..points.len() {
                for j in i + 1..points.len() {
                    for k in j + 1..points.len() {
                        candidate(points[i], points[j], points[k], &mut planes);
                    }
                }
            }
        }
        // A hull's faces enclose it in every direction; fewer than four face planes is a flat set of points.
        if planes.len() < 4 {
            return Err(BrushError::Flat);
        }
        bevels(&mut planes, lo, hi, tolerance);
        Ok(Brush { planes, lo, hi, source })
    }

    /// A triangle as a thin solid: its plane both ways and the three planes through its edges.
    ///
    /// For non-vertical triangles (`|n.z| > 0.1`, i.e. terrain, floors, ramps, carpets, ceilings),
    /// the three edge boundary planes are built vertically (`cross(edge, +Z)`) rather than tilted
    /// perpendicular to `n`. Tilting edge planes perpendicular to a sloped floor normal gives the
    /// uphill edge a slightly negative `m.z`, creating an overhanging lip that causes upward `+Z`
    /// traces (`Mover::step_up`, jumping) to snag at `fraction = 0` on flat terrain seams
    /// (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** vs UE3's exact triangle collider).
    pub fn from_triangle(a: V3, b: V3, c: V3, source: u32) -> Result<Brush, BrushError> {
        if ![a, b, c].iter().all(|p| in_bound(*p)) {
            return Err(BrushError::OutOfBounds);
        }
        let Some(n) = normalize(cross(sub(b, a), sub(c, a))) else {
            return Err(BrushError::DegenerateTriangle);
        };
        let points = [a, b, c];
        let (lo, hi) = bounds(&points);
        let size = (0..3).map(|i| hi[i] - lo[i]).fold(0.0, f64::max);
        let tolerance = 1e-6 * (1.0 + size);
        let d = dot(n, a);
        let mut planes = vec![Plane { n, d }, Plane { n: scale(n, -1.0), d: -d }];
        let edge_axis = if n[2].abs() > 0.1 { [0.0, 0.0, 1.0] } else { n };
        let mut edge_ns = [[0.0; 3]; 3];
        for (i, (p, q, other)) in [(a, b, c), (b, c, a), (c, a, b)].into_iter().enumerate() {
            let edge = sub(q, p);
            let Some(mut m) = normalize(cross(edge, edge_axis))
                .or_else(|| normalize(cross(edge, n)))
            else {
                return Err(BrushError::DegenerateTriangle);
            };
            if dot(m, sub(other, p)) > 0.0 {
                m = scale(m, -1.0);
            }
            edge_ns[i] = m;
            push_unique(&mut planes, Plane { n: m, d: dot(m, p) }, tolerance);
        }
        bevels(&mut planes, lo, hi, tolerance);

        // Strictly-valid outer bounding half-spaces (`d = max_v dot(axis, v)` over `[a, b, c]`):
        // every triangle vertex satisfies `dot(axis, v) <= d`, so these planes cannot cause
        // penetration — they only trim phantom Minkowski miter spikes outside rotated corners and
        // acute sliver vertices (AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED vs UE3's
        // exact triangle collider).
        let push_outer_bevel = |planes: &mut Vec<Plane>, axis: V3| {
            let d = dot(axis, a).max(dot(axis, b)).max(dot(axis, c));
            push_unique(planes, Plane { n: axis, d }, tolerance);
        };

        // 1. Four horizontal 45-degree octant bevels (trims rotated-corner cylinder Minkowski
        //    overhang from ~17 uu down to ~3 uu for R = 42).
        const S: f64 = std::f64::consts::FRAC_1_SQRT_2;
        for axis in [
            [S, S, 0.0],
            [S, -S, 0.0],
            [-S, S, 0.0],
            [-S, -S, 0.0],
        ] {
            push_outer_bevel(&mut planes, axis);
        }

        // 2. Per-vertex outward bisector bevels (both 3D and horizontal XY) eliminating acute
        //    sliver vertex miter spikes on rotated doorway jambs.
        for (e_prev, e_next) in [
            (edge_ns[2], edge_ns[0]),
            (edge_ns[0], edge_ns[1]),
            (edge_ns[1], edge_ns[2]),
        ] {
            let sum = add(e_prev, e_next);
            if let Some(bisector_3d) = normalize(sum) {
                push_outer_bevel(&mut planes, bisector_3d);
            }
            if let Some(bisector_xy) = normalize([sum[0], sum[1], 0.0]) {
                push_outer_bevel(&mut planes, bisector_xy);
            }
        }

        Ok(Brush { planes, lo, hi, source })
    }
}

/// The result of a trace.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    /// How far along the move the shape got, 0 to 1 (1: no hit).
    pub fraction: f64,
    /// Where the shape's centre ends.
    pub end: V3,
    /// The normal of the plane hit (zero when nothing was hit).
    pub normal: V3,
    /// The index of the brush hit.
    pub brush: Option<u32>,
    /// The start was inside some brush (module documentation).
    pub start_solid: bool,
}

impl Hit {
    pub fn blocked(&self) -> bool {
        self.brush.is_some()
    }
}

/// Thread-safe, zero-overhead-when-empty dynamic set of disabled [`Brush::source`] tags.
struct DisabledSources {
    has_any: AtomicBool,
    set: Arc<RwLock<DetSet<u32>>>,
}

impl DisabledSources {
    fn new() -> Self {
        Self {
            has_any: AtomicBool::new(false),
            set: Arc::new(RwLock::new(DetSet::new())),
        }
    }

    fn set_enabled(&self, source: u32, enabled: bool) {
        if let Ok(mut guard) = self.set.write() {
            if enabled {
                guard.remove(&source);
            } else {
                guard.insert(source);
            }
            self.has_any.store(!guard.is_empty(), Ordering::Release);
        }
    }

    fn is_disabled(&self, source: u32) -> bool {
        if !self.has_any.load(Ordering::Acquire) {
            return false;
        }
        self.set.read().map(|g| g.contains(&source)).unwrap_or(false)
    }

    fn len(&self) -> usize {
        if !self.has_any.load(Ordering::Acquire) {
            return 0;
        }
        self.set.read().map(|g| g.len()).unwrap_or(0)
    }

    fn snapshot(&self) -> DetSet<u32> {
        if !self.has_any.load(Ordering::Acquire) {
            return DetSet::new();
        }
        self.set.read().map(|g| g.clone()).unwrap_or_default()
    }
}

impl std::fmt::Debug for DisabledSources {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.snapshot().iter()).finish()
    }
}

impl Clone for DisabledSources {
    fn clone(&self) -> Self {
        let copy = self.snapshot();
        Self {
            has_any: AtomicBool::new(!copy.is_empty()),
            set: Arc::new(RwLock::new(copy)),
        }
    }
}

impl PartialEq for DisabledSources {
    fn eq(&self, other: &Self) -> bool {
        self.snapshot() == other.snapshot()
    }
}

/// Compact packed brush entry referencing a contiguous plane slice inside [`CollisionWorld`]'s flat plane arena.
///
/// Storing planes in one contiguous `Vec<Plane>` eliminates per-brush heap allocations inside [`CollisionWorld`]
/// and keeps plane half-space checks L1-cache-hot during traces.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PackedBrush {
    pub lo: V3,
    pub hi: V3,
    pub source: u32,
    pub plane_start: u32,
    pub plane_len: u16,
    /// True when bounds are finite, ordered (`lo <= hi`), within [`WORLD_BOUND`], and planes fit the arena.
    in_bounds: bool,
}

impl PackedBrush {
    /// True when this brush is indexed in the world's BVH (finite, ordered, within [`WORLD_BOUND`]).
    pub fn is_indexed(&self) -> bool {
        self.in_bounds
    }
}

/// Zero-allocation read view over the packed brushes in a [`CollisionWorld`].
///
/// Supports slice-like metadata inspection (`len`, `is_empty`, `get`, `iter`, indexing, and `for b in world.brushes()`)
/// with zero heap allocations, while [`BrushesView::to_vec`] unpacks owned [`Brush`] values with their planes copied
/// back out of the flat plane arena for backwards compatibility with callers that clone and rebuild worlds.
#[derive(Debug, Clone, Copy)]
pub struct BrushesView<'a> {
    brushes: &'a [PackedBrush],
    planes: &'a [Plane],
}

impl<'a> BrushesView<'a> {
    pub fn len(&self) -> usize {
        self.brushes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.brushes.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&'a PackedBrush> {
        self.brushes.get(index)
    }

    pub fn iter(&self) -> std::slice::Iter<'a, PackedBrush> {
        self.brushes.iter()
    }

    /// Unpacks every brush into an owned `Vec<Brush>` with its planes copied from the flat arena.
    pub fn to_vec(&self) -> Vec<Brush> {
        let mut out = Vec::with_capacity(self.brushes.len());
        for b in self.brushes {
            let start = b.plane_start as usize;
            let end = start.saturating_add(b.plane_len as usize);
            let planes = self.planes.get(start..end).unwrap_or(&[]).to_vec();
            out.push(Brush {
                planes,
                lo: b.lo,
                hi: b.hi,
                source: b.source,
            });
        }
        out
    }
}

impl<'a> Deref for BrushesView<'a> {
    type Target = [PackedBrush];

    fn deref(&self) -> &Self::Target {
        self.brushes
    }
}

impl<'a> Index<usize> for BrushesView<'a> {
    type Output = PackedBrush;

    fn index(&self, index: usize) -> &Self::Output {
        &self.brushes[index]
    }
}

impl<'a> IntoIterator for BrushesView<'a> {
    type Item = &'a PackedBrush;
    type IntoIter = std::slice::Iter<'a, PackedBrush>;

    fn into_iter(self) -> Self::IntoIter {
        self.brushes.iter()
    }
}

impl<'a> IntoIterator for &BrushesView<'a> {
    type Item = &'a PackedBrush;
    type IntoIter = std::slice::Iter<'a, PackedBrush>;

    fn into_iter(self) -> Self::IntoIter {
        self.brushes.iter()
    }
}

impl PartialEq for BrushesView<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.brushes == other.brushes && self.planes == other.planes
    }
}

/// One node in the flattened preorder 3D SAH BVH (**UNVERIFIED** host spatial accelerator).
///
/// - Leaf node (`count > 0`): covers `bvh_indices[first_or_right .. first_or_right + count]`.
/// - Interior node (`count == 0`): left child is immediately `self_idx + 1`, right child is `first_or_right`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct BvhNode {
    lo: V3,
    hi: V3,
    first_or_right: u32,
    count: u32,
}

/// The packed brushes, contiguous flat plane arena, and 3D binned SAH BVH over them.
#[derive(Debug, Clone, PartialEq)]
pub struct CollisionWorld {
    brushes: Vec<PackedBrush>,
    /// Contiguous flat plane arena holding every brush's half-space planes back-to-back.
    planes: Vec<Plane>,
    /// Flattened preorder 3D SAH BVH nodes (`root == 0`, empty when no brush is indexed).
    bvh_nodes: Vec<BvhNode>,
    /// Original brush indices partitioned by BVH leaves (ascending within each leaf).
    bvh_indices: Vec<u32>,
    /// Optional set of disabled `Brush::source` tags (empty by default, leaving `--walk` bit-identical).
    disabled_sources: DisabledSources,
}

impl CollisionWorld {
    /// A world of `brushes`, in that order. Packs every brush's half-space planes contiguously into a single flat
    /// plane arena and builds an iterative 3D 8-bucket binned SAH BVH over all finite, ordered brushes within
    /// [`WORLD_BOUND`]. A brush whose bounds are not finite or lie beyond [`WORLD_BOUND`] is kept in
    /// [`CollisionWorld::brushes`] (preserving indices) but left out of the BVH, so no trace ever hits it.
    pub fn new(brushes: Vec<Brush>) -> CollisionWorld {
        let total_planes: usize = brushes.iter().fold(0usize, |acc, b| acc.saturating_add(b.planes.len()));
        let mut planes = Vec::with_capacity(total_planes);
        let mut packed = Vec::with_capacity(brushes.len());
        let mut bvh_indices = Vec::with_capacity(brushes.len());

        for (index, brush) in brushes.into_iter().enumerate() {
            let ordered = brush.lo[0] <= brush.hi[0]
                && brush.lo[1] <= brush.hi[1]
                && brush.lo[2] <= brush.hi[2];
            let bounded = in_bound(brush.lo) && in_bound(brush.hi) && ordered;

            let arena_start = planes.len();
            let plane_start_u32 = u32::try_from(arena_start).ok();
            let plane_len_u16 = u16::try_from(brush.planes.len()).ok();
            let arena_end_fits = plane_len_u16
                .and_then(|len| arena_start.checked_add(len as usize))
                .and_then(|end| u32::try_from(end).ok())
                .is_some();

            let (plane_start, plane_len, indexable) =
                if let (Some(ps), Some(pl), true) = (plane_start_u32, plane_len_u16, arena_end_fits) {
                    planes.extend_from_slice(&brush.planes);
                    (ps, pl, bounded)
                } else {
                    (0, 0, false)
                };

            packed.push(PackedBrush {
                lo: brush.lo,
                hi: brush.hi,
                source: brush.source,
                plane_start,
                plane_len,
                in_bounds: indexable,
            });
            if indexable && let Ok(i) = u32::try_from(index) {
                bvh_indices.push(i);
            }
        }

        let bvh_nodes = build_sah_bvh(&packed, &mut bvh_indices);
        CollisionWorld {
            brushes: packed,
            planes,
            bvh_nodes,
            bvh_indices,
            disabled_sources: DisabledSources::new(),
        }
    }

    /// Zero-allocation view of the packed brushes (with `.to_vec()` unpacking full [`Brush`] values).
    pub fn brushes(&self) -> BrushesView<'_> {
        BrushesView {
            brushes: &self.brushes,
            planes: &self.planes,
        }
    }

    /// Contiguous half-space plane slice for brush `index` directly inside the flat plane arena.
    pub fn brush_planes(&self, index: usize) -> Option<&[Plane]> {
        let b = self.brushes.get(index)?;
        let start = b.plane_start as usize;
        let end = start.saturating_add(b.plane_len as usize);
        self.planes.get(start..end)
    }

    /// The flat contiguous plane arena storing all brush half-space planes.
    pub fn plane_arena(&self) -> &[Plane] {
        &self.planes
    }

    /// Number of nodes in the flattened 3D SAH BVH (`0` when no brushes are indexed).
    pub fn bvh_node_count(&self) -> usize {
        self.bvh_nodes.len()
    }

    /// Enables or disables collision against all brushes whose [`Brush::source`] equals `source`.
    ///
    /// When no sources are disabled (the default), [`CollisionWorld::trace`] skips this check and stays
    /// bit-identical to a static world.
    pub fn set_source_enabled(&self, source: u32, enabled: bool) {
        self.disabled_sources.set_enabled(source, enabled);
    }

    /// True when brushes tagged with `source` participate in traces (default `true`).
    pub fn is_source_enabled(&self, source: u32) -> bool {
        !self.disabled_sources.is_disabled(source)
    }

    /// Count of currently disabled collision sources.
    pub fn disabled_source_count(&self) -> usize {
        self.disabled_sources.len()
    }

    /// Sweeps `shape` from `start` to `end` through the 3D SAH BVH using a zero-allocation fixed stack.
    pub fn trace(&self, shape: &Shape, start: V3, end: V3) -> Hit {
        let e = shape.extent();
        let pad = [e[0] + 1.0, e[1] + 1.0, e[2] + 1.0];
        let mut lo = [0.0; 3];
        let mut hi = [0.0; 3];
        for i in 0..3 {
            lo[i] = start[i].min(end[i]) - pad[i];
            hi[i] = start[i].max(end[i]) + pad[i];
        }
        let mut best = Hit { fraction: 1.0, end, normal: [0.0; 3], brush: None, start_solid: false };
        if self.bvh_nodes.is_empty() || !is_finite(pad) || !is_finite(start) || !is_finite(end) {
            return best;
        }

        // Precompute sweep direction and safe finite reciprocals once per trace.
        let dir = sub(end, start);
        let mut inv_dir = [0.0; 3];
        let mut has_dir = [false; 3];
        for i in 0..3 {
            if dir[i].is_finite() && dir[i] != 0.0 {
                let inv = 1.0 / dir[i];
                if inv.is_finite() {
                    inv_dir[i] = inv;
                    has_dir[i] = true;
                }
            }
        }

        let Some(root_entry) = segment_aabb_entry(
            start,
            end,
            &inv_dir,
            &has_dir,
            self.bvh_nodes[0].lo,
            self.bvh_nodes[0].hi,
            pad,
        ) else {
            return best;
        };

        // Fixed stack-allocated traversal buffer: zero heap allocations per trace.
        // Because `BVH_MAX_DEPTH == 60`, active stack height is bounded by 61 <= `BVH_STACK_CAP` (64).
        let mut node_stack = [0u32; BVH_STACK_CAP];
        let mut entry_stack = [0.0f64; BVH_STACK_CAP];
        let mut sp: usize = 1;
        node_stack[0] = 0;
        entry_stack[0] = root_entry;

        // Track the lowest original brush index returning `StartSolid { escapes: false }` so traversal order
        // always matches an ascending-index scan bit-for-bit.
        let mut solid_block_brush: Option<u32> = None;

        while sp > 0 {
            sp -= 1;
            let node_idx = node_stack[sp];
            let node_entry = entry_stack[sp];
            // Strict `>` pruning preserves exact `fraction` ties and `entry_t == 0.0` start-solid brushes
            // so the lowest original brush index always wins deterministically.
            if node_entry > best.fraction {
                continue;
            }
            let node = &self.bvh_nodes[node_idx as usize];
            if node.count > 0 {
                let first = node.first_or_right as usize;
                let last = first + node.count as usize;
                for &index in &self.bvh_indices[first..last] {
                    let brush = &self.brushes[index as usize];
                    if self.disabled_sources.is_disabled(brush.source) {
                        continue;
                    }
                    if (0..3).any(|i| brush.hi[i] < lo[i] || brush.lo[i] > hi[i]) {
                        continue;
                    }
                    let p_start = brush.plane_start as usize;
                    let p_end = p_start + brush.plane_len as usize;
                    let planes = &self.planes[p_start..p_end];
                    match clip_planes(planes, shape, start, end) {
                        Clip::Miss => {}
                        Clip::StartSolid { escapes } => {
                            best.start_solid = true;
                            if !escapes {
                                best.fraction = 0.0;
                                solid_block_brush = Some(match solid_block_brush {
                                    Some(prev) => prev.min(index),
                                    None => index,
                                });
                            }
                        }
                        Clip::Hit { fraction, normal } => {
                            if solid_block_brush.is_none()
                                && (fraction < best.fraction
                                    || (fraction == best.fraction
                                        && best.brush.map_or(true, |b| index < b)))
                            {
                                best.fraction = fraction;
                                best.normal = normal;
                                best.brush = Some(index);
                            }
                        }
                    }
                }
            } else {
                let left_idx = node_idx + 1;
                let right_idx = node.first_or_right;
                let left = &self.bvh_nodes[left_idx as usize];
                let right = &self.bvh_nodes[right_idx as usize];

                let hit_left =
                    segment_aabb_entry(start, end, &inv_dir, &has_dir, left.lo, left.hi, pad)
                        .filter(|&t| t <= best.fraction);
                let hit_right =
                    segment_aabb_entry(start, end, &inv_dir, &has_dir, right.lo, right.hi, pad)
                        .filter(|&t| t <= best.fraction);

                match (hit_left, hit_right) {
                    (Some(tl), Some(tr)) => {
                        debug_assert!(sp + 2 <= BVH_STACK_CAP);
                        // Push farther child first so the nearer child is popped and tested first.
                        if sp + 2 <= BVH_STACK_CAP {
                            if tl <= tr {
                                node_stack[sp] = right_idx;
                                entry_stack[sp] = tr;
                                node_stack[sp + 1] = left_idx;
                                entry_stack[sp + 1] = tl;
                            } else {
                                node_stack[sp] = left_idx;
                                entry_stack[sp] = tl;
                                node_stack[sp + 1] = right_idx;
                                entry_stack[sp + 1] = tr;
                            }
                            sp += 2;
                        }
                    }
                    (Some(tl), None) => {
                        debug_assert!(sp < BVH_STACK_CAP);
                        if sp < BVH_STACK_CAP {
                            node_stack[sp] = left_idx;
                            entry_stack[sp] = tl;
                            sp += 1;
                        }
                    }
                    (None, Some(tr)) => {
                        debug_assert!(sp < BVH_STACK_CAP);
                        if sp < BVH_STACK_CAP {
                            node_stack[sp] = right_idx;
                            entry_stack[sp] = tr;
                            sp += 1;
                        }
                    }
                    (None, None) => {}
                }
            }
        }

        if let Some(solid_idx) = solid_block_brush {
            return Hit {
                fraction: 0.0,
                end: start,
                normal: [0.0; 3],
                brush: Some(solid_idx),
                start_solid: true,
            };
        }
        if best.brush.is_some() {
            best.end = add(start, scale(sub(end, start), best.fraction));
        }
        best
    }

    /// Serializes this [`CollisionWorld`] (packed brushes, bit-exact canonical-normal-compacted plane arena split
    /// across 8 parallel chunks, pre-built 3D SAH BVH nodes and leaf indices, plus any disabled source tags) into a
    /// self-verifying little-endian binary blob tagged with `source_fingerprint`.
    pub fn serialize_binary(&self, source_fingerprint: u64) -> Vec<u8> {
        let disabled = self.disabled_sources.snapshot();
        let brush_bytes = self.brushes.len().saturating_mul(PACKED_BRUSH_WIRE_BYTES);
        let node_bytes = self.bvh_nodes.len().saturating_mul(BVH_NODE_WIRE_BYTES);
        let index_bytes = self.bvh_indices.len().saturating_mul(U32_WIRE_BYTES);
        let disabled_bytes = disabled.len().saturating_mul(U32_WIRE_BYTES);

        // Encode the plane arena across 8 deterministic chunks in parallel (lossless bit-exact normal packing).
        let total_planes = self.planes.len();
        let chunk_stride = total_planes.div_ceil(COLLISION_PLANE_CHUNKS).max(1);
        let mut chunk_ranges = [(0usize, 0usize); COLLISION_PLANE_CHUNKS];
        let mut start = 0usize;
        for slot in &mut chunk_ranges {
            let end = start.saturating_add(chunk_stride).min(total_planes);
            *slot = (start, end);
            start = end;
        }
        let encoded_plane_chunks: Vec<Vec<u8>> = if total_planes >= 8_192 {
            std::thread::scope(|scope| {
                let handles: Vec<_> = chunk_ranges
                    .iter()
                    .map(|&(lo, hi)| {
                        let slice = &self.planes[lo..hi];
                        scope.spawn(move || encode_plane_chunk(slice))
                    })
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
                    .collect()
            })
        } else {
            chunk_ranges
                .iter()
                .map(|&(lo, hi)| encode_plane_chunk(&self.planes[lo..hi]))
                .collect()
        };
        let plane_bytes: usize = encoded_plane_chunks.iter().map(Vec::len).sum();

        let payload_len = COLLISION_CACHE_COUNTS_BYTES
            .saturating_add(brush_bytes)
            .saturating_add(plane_bytes)
            .saturating_add(node_bytes)
            .saturating_add(index_bytes)
            .saturating_add(disabled_bytes);

        let mut out = Vec::with_capacity(COLLISION_CACHE_HEADER_BYTES.saturating_add(payload_len));
        // Reserve header; filled once payload checksum is computed.
        out.resize(COLLISION_CACHE_HEADER_BYTES, 0);

        out.extend_from_slice(&(self.brushes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.planes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.bvh_nodes.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.bvh_indices.len() as u32).to_le_bytes());
        out.extend_from_slice(&(disabled.len() as u32).to_le_bytes());
        for (i, &(lo, hi)) in chunk_ranges.iter().enumerate() {
            out.extend_from_slice(&((hi - lo) as u32).to_le_bytes());
            out.extend_from_slice(&(encoded_plane_chunks[i].len() as u32).to_le_bytes());
        }

        for b in &self.brushes {
            for &c in &b.lo {
                out.extend_from_slice(&c.to_bits().to_le_bytes());
            }
            for &c in &b.hi {
                out.extend_from_slice(&c.to_bits().to_le_bytes());
            }
            out.extend_from_slice(&b.source.to_le_bytes());
            out.extend_from_slice(&b.plane_start.to_le_bytes());
            out.extend_from_slice(&b.plane_len.to_le_bytes());
            out.push(u8::from(b.in_bounds));
        }

        for chunk in &encoded_plane_chunks {
            out.extend_from_slice(chunk);
        }

        for n in &self.bvh_nodes {
            for &c in &n.lo {
                out.extend_from_slice(&c.to_bits().to_le_bytes());
            }
            for &c in &n.hi {
                out.extend_from_slice(&c.to_bits().to_le_bytes());
            }
            out.extend_from_slice(&n.first_or_right.to_le_bytes());
            out.extend_from_slice(&n.count.to_le_bytes());
        }

        for &idx in &self.bvh_indices {
            out.extend_from_slice(&idx.to_le_bytes());
        }

        for &src in &disabled {
            out.extend_from_slice(&src.to_le_bytes());
        }

        let (actual_payload_len, checksum) = {
            let payload = &out[COLLISION_CACHE_HEADER_BYTES..];
            (payload.len() as u64, collision_checksum64(payload))
        };
        out[0..8].copy_from_slice(&COLLISION_CACHE_MAGIC);
        out[8..12].copy_from_slice(&COLLISION_CACHE_FORMAT_VERSION.to_le_bytes());
        out[12..20].copy_from_slice(&COLLISION_CACHE_SCHEMA_HASH.to_le_bytes());
        out[20..28].copy_from_slice(&source_fingerprint.to_le_bytes());
        out[28..36].copy_from_slice(&actual_payload_len.to_le_bytes());
        out[36..44].copy_from_slice(&checksum.to_le_bytes());
        out
    }

    /// Deserializes and strictly validates a [`CollisionWorld`] from a binary blob produced by
    /// [`CollisionWorld::serialize_binary`]. Verifies magic, format version, schema hash, optional
    /// `expected_fingerprint`, exact payload length, full 64-bit payload checksum, bounded allocation limits,
    /// plane-slice bounds, finite indexed planes, and acyclic BVH preorder + depth invariants before returning.
    pub fn deserialize_binary(
        bytes: &[u8],
        expected_fingerprint: Option<u64>,
    ) -> Result<CollisionWorld, CollisionCacheError> {
        let header = parse_collision_header(bytes, bytes.len(), expected_fingerprint)?;
        let payload = &bytes[COLLISION_CACHE_HEADER_BYTES..];
        let actual_checksum = collision_checksum64(payload);
        if actual_checksum != header.expected_checksum {
            return Err(CollisionCacheError::ChecksumMismatch {
                found: actual_checksum,
                expected: header.expected_checksum,
            });
        }
        let layout = parse_collision_section_layout(payload, header.payload_len)?;
        decode_validated_collision_payload(payload, &layout, None)
    }

    /// Writes this [`CollisionWorld`] atomically to `cache_path` (creating parent directories if needed) via a unique
    /// sibling `.tmp` file + rename so partial writes are never visible to readers.
    pub fn save_cache_file(
        &self,
        cache_path: &Path,
        source_fingerprint: u64,
    ) -> Result<(), CollisionCacheError> {
        let bytes = self.serialize_binary(source_fingerprint);
        write_file_atomic(cache_path, &bytes)
    }

    /// Loads and validates a [`CollisionWorld`] from `cache_path`.
    ///
    /// For large caches (`>= 128 KiB`), validates the 128-byte header + section bounds up front, then pipelines
    /// parallel 8-stripe file reads and 8-stripe checksumming alongside pre-allocating the flat plane arena and
    /// decoding/validating brushes and BVH nodes before decoding the 8 plane chunks in parallel.
    pub fn load_cache_file(
        cache_path: &Path,
        expected_fingerprint: Option<u64>,
    ) -> Result<CollisionWorld, CollisionCacheError> {
        let meta = std::fs::metadata(cache_path)
            .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
        if !meta.is_file() {
            return Err(CollisionCacheError::Io("cache path is not a regular file".into()));
        }
        if meta.len() > MAX_COLLISION_CACHE_FILE_BYTES {
            return Err(CollisionCacheError::CorruptData(format!(
                "cache file size {} exceeds cap {MAX_COLLISION_CACHE_FILE_BYTES}",
                meta.len()
            )));
        }
        let file_len = usize::try_from(meta.len())
            .map_err(|_| CollisionCacheError::CorruptData("cache file length overflows usize".into()))?;
        if file_len < COLLISION_PARALLEL_FILE_LOAD_BYTES {
            let mut file = std::fs::File::open(cache_path)
                .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(file_len)
                .map_err(|_| CollisionCacheError::CorruptData("cache file allocation failed".into()))?;
            bytes.resize(file_len, 0);
            file.read_exact(&mut bytes)
                .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
            return Self::deserialize_binary(&bytes, expected_fingerprint);
        }

        const PREFIX_BYTES: usize = COLLISION_CACHE_HEADER_BYTES + COLLISION_CACHE_COUNTS_BYTES;
        let mut prefix = [0u8; PREFIX_BYTES];
        {
            let mut file = std::fs::File::open(cache_path)
                .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
            file.read_exact(&mut prefix)
                .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
        }
        let header = parse_collision_header(&prefix[..COLLISION_CACHE_HEADER_BYTES], file_len, expected_fingerprint)?;
        let layout = parse_collision_section_layout(&prefix[COLLISION_CACHE_HEADER_BYTES..], header.payload_len)?;

        // Demand-zeroed buffer (instant on Windows/Linux via `alloc_zeroed`; pages faulted in parallel by workers).
        let mut payload = Vec::new();
        payload
            .try_reserve_exact(header.payload_len)
            .map_err(|_| CollisionCacheError::CorruptData("cache payload allocation failed".into()))?;
        payload.resize(header.payload_len, 0);
        let stripe_ranges = collision_stripe_ranges(header.payload_len);
        let plane_count = layout.plane_count;

        std::thread::scope(|outer| {
            // Overlap single-threaded `Plane` arena initialization with 8-way parallel file read + checksum +
            // brush/BVH decode + BVH validation.
            let planes_handle = outer.spawn(move || vec![Plane { n: [0.0; 3], d: 0.0 }; plane_count]);

            // Inner scope holds `&mut payload` strictly until all 8 parallel stripe readers + checksums finish.
            let stripe_hashes = std::thread::scope(
                |read_scope| -> Result<[u64; COLLISION_CHECKSUM_STRIPES], CollisionCacheError> {
                    let mut rest = payload.as_mut_slice();
                    let mut read_handles = Vec::with_capacity(COLLISION_CHECKSUM_STRIPES);
                    for &(lo, hi) in &stripe_ranges {
                        let len = hi.saturating_sub(lo);
                        let (dst, tail) = rest
                            .split_at_mut_checked(len)
                            .ok_or_else(|| CollisionCacheError::CorruptData("stripe range out of bounds".into()))?;
                        rest = tail;
                        let file_offset = (COLLISION_CACHE_HEADER_BYTES + lo) as u64;
                        read_handles.push(read_scope.spawn(move || -> Result<u64, CollisionCacheError> {
                            if !dst.is_empty() {
                                let mut f = std::fs::File::open(cache_path)
                                    .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
                                f.seek(SeekFrom::Start(file_offset))
                                    .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
                                f.read_exact(dst)
                                    .map_err(|e| CollisionCacheError::Io(e.to_string()))?;
                            }
                            Ok(collision_checksum64_stripe(dst))
                        }));
                    }
                    let mut out = [0u64; COLLISION_CHECKSUM_STRIPES];
                    for (slot, h) in out.iter_mut().zip(read_handles) {
                        *slot = h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))?;
                    }
                    Ok(out)
                },
            )?;

            let actual_checksum = combine_collision_checksum64(header.payload_len, stripe_hashes);
            if actual_checksum != header.expected_checksum {
                return Err(CollisionCacheError::ChecksumMismatch {
                    found: actual_checksum,
                    expected: header.expected_checksum,
                });
            }
            if payload[..COLLISION_CACHE_COUNTS_BYTES] != prefix[COLLISION_CACHE_HEADER_BYTES..] {
                return Err(CollisionCacheError::CorruptData(
                    "collision cache file changed while being read".into(),
                ));
            }

            let sections = layout.slices(&payload)?;
            let brush_slice = sections.brushes;
            let brush_count = layout.brush_count;
            let (brushes, bvh_nodes, bvh_indices) = std::thread::scope(|decode_scope| {
                let brush_handle =
                    decode_scope.spawn(move || decode_brushes_slice(brush_slice, brush_count, plane_count));
                let (bvh_nodes, bvh_indices) = decode_nodes_and_indices_slice(
                    sections.bvh_nodes,
                    sections.bvh_indices,
                    layout.bvh_node_count,
                    layout.bvh_index_count,
                );
                let brushes = brush_handle
                    .join()
                    .unwrap_or_else(|e| std::panic::resume_unwind(e))?;
                validate_cached_bvh(&brushes, &bvh_nodes, &bvh_indices)?;
                Ok::<_, CollisionCacheError>((brushes, bvh_nodes, bvh_indices))
            })?;

            let mut planes = planes_handle
                .join()
                .unwrap_or_else(|e| std::panic::resume_unwind(e));
            let all_planes_finite =
                decode_plane_chunks_parallel(&sections.plane_chunks, &layout.chunk_meta, &mut planes)?;
            finish_collision_world(
                brushes,
                planes,
                bvh_nodes,
                bvh_indices,
                sections.disabled,
                layout.disabled_count,
                all_planes_finite,
            )
        })
    }

    /// Loads a validated [`CollisionWorld`] from `cache_path` when `source_fingerprint` matches and
    /// `OPENWILLOW_DISABLE_DISK_CACHE` is not set; otherwise invokes `builder`, writes the cache atomically via
    /// sibling `.tmp` + rename (best-effort), and returns the freshly built world.
    pub fn load_or_build_cached<F>(
        cache_path: &Path,
        source_fingerprint: u64,
        builder: F,
    ) -> CollisionWorld
    where
        F: FnOnce() -> CollisionWorld,
    {
        Self::load_or_build_cached_with_status(cache_path, source_fingerprint, builder).0
    }

    /// Like [`CollisionWorld::load_or_build_cached`], also returning `true` on a validated disk-cache hit and `false`
    /// when `builder` ran.
    pub fn load_or_build_cached_with_status<F>(
        cache_path: &Path,
        source_fingerprint: u64,
        builder: F,
    ) -> (CollisionWorld, bool)
    where
        F: FnOnce() -> CollisionWorld,
    {
        if !collision_disk_cache_disabled_by_env()
            && let Ok(world) = Self::load_cache_file(cache_path, Some(source_fingerprint))
        {
            return (world, true);
        }
        let world = builder();
        if !collision_disk_cache_disabled_by_env() {
            let _ = world.save_cache_file(cache_path, source_fingerprint);
        }
        (world, false)
    }

    /// Resolves the default on-disk collision cache directory (`OPENWILLOW_CACHE_DIR/collision_v1`, else
    /// `<repo_root>/local/cache/collision_v1`, else OS local cache directory). Strictly returns `None` under
    /// `#[cfg(test)]` or when `OPENWILLOW_DISABLE_DISK_CACHE` is set so unit tests stay hermetic.
    pub fn default_cache_dir() -> Option<PathBuf> {
        if cfg!(test) || collision_disk_cache_disabled_by_env() {
            return None;
        }
        resolve_collision_cache_dir()
    }

    /// Computes a deterministic cache file path inside [`CollisionWorld::default_cache_dir`] for `map_name` and
    /// `source_fingerprint`.
    pub fn default_cache_path(map_name: &str, source_fingerprint: u64) -> Option<PathBuf> {
        let dir = Self::default_cache_dir()?;
        let stem: String = map_name
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c.to_ascii_lowercase() } else { '_' })
            .collect();
        let stem = if stem.is_empty() { "map".to_string() } else { stem };
        Some(dir.join(format!("{stem}_{source_fingerprint:016x}.owcbvh")))
    }
}

struct CollisionHeader {
    payload_len: usize,
    expected_checksum: u64,
}

struct CollisionSectionLayout {
    brush_count: usize,
    plane_count: usize,
    bvh_node_count: usize,
    bvh_index_count: usize,
    disabled_count: usize,
    chunk_meta: [(usize, usize); COLLISION_PLANE_CHUNKS],
    brush_bytes: usize,
    node_bytes: usize,
    index_bytes: usize,
    disabled_bytes: usize,
}

struct CollisionSectionSlices<'a> {
    brushes: &'a [u8],
    plane_chunks: [&'a [u8]; COLLISION_PLANE_CHUNKS],
    bvh_nodes: &'a [u8],
    bvh_indices: &'a [u8],
    disabled: &'a [u8],
}

impl CollisionSectionLayout {
    fn slices<'a>(&self, payload: &'a [u8]) -> Result<CollisionSectionSlices<'a>, CollisionCacheError> {
        let mut cursor = COLLISION_CACHE_COUNTS_BYTES;
        let brushes_end = cursor
            .checked_add(self.brush_bytes)
            .ok_or(CollisionCacheError::Truncated)?;
        let brushes = payload
            .get(cursor..brushes_end)
            .ok_or(CollisionCacheError::Truncated)?;
        cursor = brushes_end;
        let mut plane_chunks = [&[][..]; COLLISION_PLANE_CHUNKS];
        for (i, &(_, c_bytes)) in self.chunk_meta.iter().enumerate() {
            let chunk_end = cursor
                .checked_add(c_bytes)
                .ok_or(CollisionCacheError::Truncated)?;
            if let Some(slot) = plane_chunks.get_mut(i) {
                *slot = payload
                    .get(cursor..chunk_end)
                    .ok_or(CollisionCacheError::Truncated)?;
            }
            cursor = chunk_end;
        }
        let nodes_end = cursor
            .checked_add(self.node_bytes)
            .ok_or(CollisionCacheError::Truncated)?;
        let bvh_nodes = payload
            .get(cursor..nodes_end)
            .ok_or(CollisionCacheError::Truncated)?;
        cursor = nodes_end;
        let indices_end = cursor
            .checked_add(self.index_bytes)
            .ok_or(CollisionCacheError::Truncated)?;
        let bvh_indices = payload
            .get(cursor..indices_end)
            .ok_or(CollisionCacheError::Truncated)?;
        cursor = indices_end;
        let disabled_end = cursor
            .checked_add(self.disabled_bytes)
            .ok_or(CollisionCacheError::Truncated)?;
        let disabled = payload
            .get(cursor..disabled_end)
            .ok_or(CollisionCacheError::Truncated)?;
        Ok(CollisionSectionSlices {
            brushes,
            plane_chunks,
            bvh_nodes,
            bvh_indices,
            disabled,
        })
    }
}

fn parse_collision_header(
    header_bytes: &[u8],
    total_file_bytes: usize,
    expected_fingerprint: Option<u64>,
) -> Result<CollisionHeader, CollisionCacheError> {
    if header_bytes.len() < COLLISION_CACHE_HEADER_BYTES || total_file_bytes < COLLISION_CACHE_HEADER_BYTES {
        return Err(CollisionCacheError::Truncated);
    }
    if header_bytes[0..8] != COLLISION_CACHE_MAGIC {
        return Err(CollisionCacheError::BadMagic);
    }
    let version = u32::from_le_bytes([header_bytes[8], header_bytes[9], header_bytes[10], header_bytes[11]]);
    if version != COLLISION_CACHE_FORMAT_VERSION {
        return Err(CollisionCacheError::VersionMismatch {
            found: version,
            expected: COLLISION_CACHE_FORMAT_VERSION,
        });
    }
    let schema = u64::from_le_bytes([
        header_bytes[12],
        header_bytes[13],
        header_bytes[14],
        header_bytes[15],
        header_bytes[16],
        header_bytes[17],
        header_bytes[18],
        header_bytes[19],
    ]);
    if schema != COLLISION_CACHE_SCHEMA_HASH {
        return Err(CollisionCacheError::SchemaMismatch {
            found: schema,
            expected: COLLISION_CACHE_SCHEMA_HASH,
        });
    }
    let fingerprint = u64::from_le_bytes([
        header_bytes[20],
        header_bytes[21],
        header_bytes[22],
        header_bytes[23],
        header_bytes[24],
        header_bytes[25],
        header_bytes[26],
        header_bytes[27],
    ]);
    if let Some(expected) = expected_fingerprint
        && fingerprint != expected
    {
        return Err(CollisionCacheError::FingerprintMismatch {
            found: fingerprint,
            expected,
        });
    }
    let payload_len_u64 = u64::from_le_bytes([
        header_bytes[28],
        header_bytes[29],
        header_bytes[30],
        header_bytes[31],
        header_bytes[32],
        header_bytes[33],
        header_bytes[34],
        header_bytes[35],
    ]);
    let expected_checksum = u64::from_le_bytes([
        header_bytes[36],
        header_bytes[37],
        header_bytes[38],
        header_bytes[39],
        header_bytes[40],
        header_bytes[41],
        header_bytes[42],
        header_bytes[43],
    ]);
    let payload_len = usize::try_from(payload_len_u64).map_err(|_| CollisionCacheError::Truncated)?;
    let actual_payload_len = total_file_bytes - COLLISION_CACHE_HEADER_BYTES;
    if actual_payload_len < payload_len {
        return Err(CollisionCacheError::Truncated);
    }
    if actual_payload_len > payload_len {
        return Err(CollisionCacheError::TrailingBytes);
    }
    Ok(CollisionHeader {
        payload_len,
        expected_checksum,
    })
}

fn parse_collision_section_layout(
    counts_prefix: &[u8],
    payload_len: usize,
) -> Result<CollisionSectionLayout, CollisionCacheError> {
    if counts_prefix.len() < COLLISION_CACHE_COUNTS_BYTES || payload_len < COLLISION_CACHE_COUNTS_BYTES {
        return Err(CollisionCacheError::Truncated);
    }
    let brush_count = u32::from_le_bytes([counts_prefix[0], counts_prefix[1], counts_prefix[2], counts_prefix[3]]) as usize;
    let plane_count = u32::from_le_bytes([counts_prefix[4], counts_prefix[5], counts_prefix[6], counts_prefix[7]]) as usize;
    let bvh_node_count = u32::from_le_bytes([counts_prefix[8], counts_prefix[9], counts_prefix[10], counts_prefix[11]]) as usize;
    let bvh_index_count = u32::from_le_bytes([counts_prefix[12], counts_prefix[13], counts_prefix[14], counts_prefix[15]]) as usize;
    let disabled_count = u32::from_le_bytes([counts_prefix[16], counts_prefix[17], counts_prefix[18], counts_prefix[19]]) as usize;

    if brush_count > MAX_CACHED_BRUSHES {
        return Err(CollisionCacheError::CorruptData(format!(
            "brush count {brush_count} exceeds cap {MAX_CACHED_BRUSHES}"
        )));
    }
    if plane_count > MAX_CACHED_PLANES {
        return Err(CollisionCacheError::CorruptData(format!(
            "plane count {plane_count} exceeds cap {MAX_CACHED_PLANES}"
        )));
    }
    if bvh_node_count > MAX_CACHED_BVH_NODES {
        return Err(CollisionCacheError::CorruptData(format!(
            "BVH node count {bvh_node_count} exceeds cap {MAX_CACHED_BVH_NODES}"
        )));
    }
    if bvh_index_count > MAX_CACHED_BVH_INDICES {
        return Err(CollisionCacheError::CorruptData(format!(
            "BVH index count {bvh_index_count} exceeds cap {MAX_CACHED_BVH_INDICES}"
        )));
    }
    if disabled_count > MAX_CACHED_DISABLED_SOURCES {
        return Err(CollisionCacheError::CorruptData(format!(
            "disabled source count {disabled_count} exceeds cap {MAX_CACHED_DISABLED_SOURCES}"
        )));
    }

    let mut chunk_meta = [(0usize, 0usize); COLLISION_PLANE_CHUNKS];
    let mut sum_chunk_planes = 0usize;
    let mut plane_bytes = 0usize;
    for (i, slot) in chunk_meta.iter_mut().enumerate() {
        let base = 20 + i * 8;
        let c_planes = u32::from_le_bytes([
            counts_prefix[base],
            counts_prefix[base + 1],
            counts_prefix[base + 2],
            counts_prefix[base + 3],
        ]) as usize;
        let c_bytes = u32::from_le_bytes([
            counts_prefix[base + 4],
            counts_prefix[base + 5],
            counts_prefix[base + 6],
            counts_prefix[base + 7],
        ]) as usize;
        if c_bytes < c_planes {
            return Err(CollisionCacheError::CorruptData(format!(
                "plane chunk {i} byte length {c_bytes} too small for {c_planes} plane tags"
            )));
        }
        sum_chunk_planes = sum_chunk_planes
            .checked_add(c_planes)
            .ok_or_else(|| CollisionCacheError::CorruptData("plane count sum overflow".into()))?;
        plane_bytes = plane_bytes
            .checked_add(c_bytes)
            .ok_or_else(|| CollisionCacheError::CorruptData("plane byte sum overflow".into()))?;
        *slot = (c_planes, c_bytes);
    }
    if sum_chunk_planes != plane_count {
        return Err(CollisionCacheError::CorruptData(format!(
            "plane chunk count sum {sum_chunk_planes} != plane_count {plane_count}"
        )));
    }

    let brush_bytes = brush_count
        .checked_mul(PACKED_BRUSH_WIRE_BYTES)
        .ok_or_else(|| CollisionCacheError::CorruptData("brush byte size overflow".into()))?;
    let node_bytes = bvh_node_count
        .checked_mul(BVH_NODE_WIRE_BYTES)
        .ok_or_else(|| CollisionCacheError::CorruptData("BVH node byte size overflow".into()))?;
    let index_bytes = bvh_index_count
        .checked_mul(U32_WIRE_BYTES)
        .ok_or_else(|| CollisionCacheError::CorruptData("BVH index byte size overflow".into()))?;
    let disabled_bytes = disabled_count
        .checked_mul(U32_WIRE_BYTES)
        .ok_or_else(|| CollisionCacheError::CorruptData("disabled source byte size overflow".into()))?;

    let expected_payload = COLLISION_CACHE_COUNTS_BYTES
        .checked_add(brush_bytes)
        .and_then(|v| v.checked_add(plane_bytes))
        .and_then(|v| v.checked_add(node_bytes))
        .and_then(|v| v.checked_add(index_bytes))
        .and_then(|v| v.checked_add(disabled_bytes))
        .ok_or_else(|| CollisionCacheError::CorruptData("payload size overflow".into()))?;
    if expected_payload != payload_len {
        return Err(CollisionCacheError::CorruptData(format!(
            "section byte sum {expected_payload} does not match payload length {payload_len}"
        )));
    }

    Ok(CollisionSectionLayout {
        brush_count,
        plane_count,
        bvh_node_count,
        bvh_index_count,
        disabled_count,
        chunk_meta,
        brush_bytes,
        node_bytes,
        index_bytes,
        disabled_bytes,
    })
}

fn decode_brushes_slice(
    brush_slice: &[u8],
    brush_count: usize,
    plane_count: usize,
) -> Result<Vec<PackedBrush>, CollisionCacheError> {
    let mut brushes = Vec::with_capacity(brush_count);
    let (brush_chunks, brush_rem) = brush_slice.as_chunks::<PACKED_BRUSH_WIRE_BYTES>();
    debug_assert!(brush_rem.is_empty());
    for c in brush_chunks {
        let lo = [f64_le(&c[0..8]), f64_le(&c[8..16]), f64_le(&c[16..24])];
        let hi = [f64_le(&c[24..32]), f64_le(&c[32..40]), f64_le(&c[40..48])];
        let source = u32::from_le_bytes([c[48], c[49], c[50], c[51]]);
        let plane_start = u32::from_le_bytes([c[52], c[53], c[54], c[55]]);
        let plane_len = u16::from_le_bytes([c[56], c[57]]);
        let in_bounds = match c[58] {
            0 => false,
            1 => true,
            other => {
                return Err(CollisionCacheError::CorruptData(format!(
                    "invalid PackedBrush in_bounds tag {other}"
                )));
            }
        };
        let end_plane = (plane_start as usize)
            .checked_add(plane_len as usize)
            .ok_or_else(|| CollisionCacheError::CorruptData("brush plane range overflow".into()))?;
        if end_plane > plane_count {
            return Err(CollisionCacheError::CorruptData(format!(
                "brush plane range {plane_start}..{end_plane} exceeds plane count {plane_count}"
            )));
        }
        if in_bounds {
            let ordered = lo[0] <= hi[0] && lo[1] <= hi[1] && lo[2] <= hi[2];
            if !in_bound(lo) || !in_bound(hi) || !ordered {
                return Err(CollisionCacheError::CorruptData(
                    "indexed brush has out-of-bound or unordered AABB".into(),
                ));
            }
        }
        brushes.push(PackedBrush {
            lo,
            hi,
            source,
            plane_start,
            plane_len,
            in_bounds,
        });
    }
    Ok(brushes)
}

fn decode_nodes_and_indices_slice(
    node_slice: &[u8],
    index_slice: &[u8],
    bvh_node_count: usize,
    bvh_index_count: usize,
) -> (Vec<BvhNode>, Vec<u32>) {
    let mut bvh_nodes = Vec::with_capacity(bvh_node_count);
    let (node_chunks, node_rem) = node_slice.as_chunks::<BVH_NODE_WIRE_BYTES>();
    debug_assert!(node_rem.is_empty());
    for c in node_chunks {
        bvh_nodes.push(BvhNode {
            lo: [f64_le(&c[0..8]), f64_le(&c[8..16]), f64_le(&c[16..24])],
            hi: [f64_le(&c[24..32]), f64_le(&c[32..40]), f64_le(&c[40..48])],
            first_or_right: u32::from_le_bytes([c[48], c[49], c[50], c[51]]),
            count: u32::from_le_bytes([c[52], c[53], c[54], c[55]]),
        });
    }
    let mut bvh_indices = Vec::with_capacity(bvh_index_count);
    let (index_chunks, index_rem) = index_slice.as_chunks::<U32_WIRE_BYTES>();
    debug_assert!(index_rem.is_empty());
    for c in index_chunks {
        bvh_indices.push(u32::from_le_bytes(*c));
    }
    (bvh_nodes, bvh_indices)
}

fn decode_plane_chunks_parallel(
    plane_chunk_slices: &[&[u8]; COLLISION_PLANE_CHUNKS],
    chunk_meta: &[(usize, usize); COLLISION_PLANE_CHUNKS],
    planes: &mut [Plane],
) -> Result<bool, CollisionCacheError> {
    if planes.len() >= 8_192 {
        std::thread::scope(|scope| {
            let mut rest = planes;
            let mut handles = Vec::with_capacity(COLLISION_PLANE_CHUNKS);
            for i in 0..COLLISION_PLANE_CHUNKS {
                let (c_planes, _) = chunk_meta[i];
                let (dst, tail) = rest
                    .split_at_mut_checked(c_planes)
                    .ok_or_else(|| CollisionCacheError::CorruptData("plane chunk exceeds arena".into()))?;
                rest = tail;
                let src = plane_chunk_slices[i];
                if c_planes > 0 {
                    handles.push(scope.spawn(move || decode_plane_chunk_into(src, dst)));
                } else if !src.is_empty() {
                    return Err(CollisionCacheError::CorruptData(
                        "non-empty bytes for empty plane chunk".into(),
                    ));
                }
            }
            let mut all_finite = true;
            for h in handles {
                all_finite &= h
                    .join()
                    .map_err(|_| CollisionCacheError::CorruptData("plane decode worker panicked".into()))??;
            }
            Ok(all_finite)
        })
    } else {
        let mut rest = planes;
        let mut all_finite = true;
        for i in 0..COLLISION_PLANE_CHUNKS {
            let (c_planes, _) = chunk_meta[i];
            let (dst, tail) = rest
                .split_at_mut_checked(c_planes)
                .ok_or_else(|| CollisionCacheError::CorruptData("plane chunk exceeds arena".into()))?;
            rest = tail;
            all_finite &= decode_plane_chunk_into(plane_chunk_slices[i], dst)?;
        }
        Ok(all_finite)
    }
}

fn finish_collision_world(
    brushes: Vec<PackedBrush>,
    planes: Vec<Plane>,
    bvh_nodes: Vec<BvhNode>,
    bvh_indices: Vec<u32>,
    disabled_slice: &[u8],
    disabled_count: usize,
    all_planes_finite: bool,
) -> Result<CollisionWorld, CollisionCacheError> {
    // Only scan indexed brushes individually if any chunk observed a non-finite plane (e.g. an unindexed
    // hand-made out-of-bounds brush or a forged corrupt cache).
    if !all_planes_finite {
        for b in &brushes {
            if b.in_bounds {
                let s = b.plane_start as usize;
                let e = s
                    .checked_add(b.plane_len as usize)
                    .ok_or_else(|| CollisionCacheError::CorruptData("brush plane range overflow".into()))?;
                let slice = planes
                    .get(s..e)
                    .ok_or_else(|| CollisionCacheError::CorruptData("brush plane range out of bounds".into()))?;
                for p in slice {
                    if !is_finite(p.n) || !p.d.is_finite() {
                        return Err(CollisionCacheError::CorruptData(
                            "indexed brush contains non-finite plane".into(),
                        ));
                    }
                }
            }
        }
    }

    let disabled_sources = DisabledSources::new();
    if disabled_count > 0 {
        let (dis_chunks, dis_rem) = disabled_slice.as_chunks::<U32_WIRE_BYTES>();
        debug_assert!(dis_rem.is_empty());
        for c in dis_chunks {
            disabled_sources.set_enabled(u32::from_le_bytes(*c), false);
        }
    }

    Ok(CollisionWorld {
        brushes,
        planes,
        bvh_nodes,
        bvh_indices,
        disabled_sources,
    })
}

fn decode_validated_collision_payload(
    payload: &[u8],
    layout: &CollisionSectionLayout,
    preallocated_planes: Option<Vec<Plane>>,
) -> Result<CollisionWorld, CollisionCacheError> {
    let sections = layout.slices(payload)?;
    let mut planes = preallocated_planes
        .unwrap_or_else(|| vec![Plane { n: [0.0; 3], d: 0.0 }; layout.plane_count]);
    let (brushes, bvh_nodes, bvh_indices, all_planes_finite) = if layout.plane_count >= 8_192 {
        std::thread::scope(|scope| {
            let mut rest = planes.as_mut_slice();
            let mut plane_handles = Vec::with_capacity(COLLISION_PLANE_CHUNKS);
            for i in 0..COLLISION_PLANE_CHUNKS {
                let (c_planes, _) = layout.chunk_meta[i];
                let (dst, tail) = rest
                    .split_at_mut_checked(c_planes)
                    .ok_or_else(|| CollisionCacheError::CorruptData("plane chunk exceeds arena".into()))?;
                rest = tail;
                let src = sections.plane_chunks[i];
                if c_planes > 0 {
                    plane_handles.push(scope.spawn(move || decode_plane_chunk_into(src, dst)));
                } else if !src.is_empty() {
                    return Err(CollisionCacheError::CorruptData(
                        "non-empty bytes for empty plane chunk".into(),
                    ));
                }
            }
            let brush_slice = sections.brushes;
            let brush_count = layout.brush_count;
            let plane_count = layout.plane_count;
            let brush_handle = scope.spawn(move || decode_brushes_slice(brush_slice, brush_count, plane_count));
            let (bvh_nodes, bvh_indices) = decode_nodes_and_indices_slice(
                sections.bvh_nodes,
                sections.bvh_indices,
                layout.bvh_node_count,
                layout.bvh_index_count,
            );
            let brushes = brush_handle
                .join()
                .map_err(|_| CollisionCacheError::CorruptData("brush decode worker panicked".into()))??;
            validate_cached_bvh(&brushes, &bvh_nodes, &bvh_indices)?;
            let mut all_finite = true;
            for h in plane_handles {
                all_finite &= h
                    .join()
                    .map_err(|_| CollisionCacheError::CorruptData("plane decode worker panicked".into()))??;
            }
            Ok::<_, CollisionCacheError>((brushes, bvh_nodes, bvh_indices, all_finite))
        })?
    } else {
        let all_finite =
            decode_plane_chunks_parallel(&sections.plane_chunks, &layout.chunk_meta, &mut planes)?;
        let brushes = decode_brushes_slice(sections.brushes, layout.brush_count, layout.plane_count)?;
        let (bvh_nodes, bvh_indices) = decode_nodes_and_indices_slice(
            sections.bvh_nodes,
            sections.bvh_indices,
            layout.bvh_node_count,
            layout.bvh_index_count,
        );
        validate_cached_bvh(&brushes, &bvh_nodes, &bvh_indices)?;
        (brushes, bvh_nodes, bvh_indices, all_finite)
    };

    finish_collision_world(
        brushes,
        planes,
        bvh_nodes,
        bvh_indices,
        sections.disabled,
        layout.disabled_count,
        all_planes_finite,
    )
}

#[inline]
fn f64_le(bytes: &[u8]) -> f64 {
    f64::from_bits(u64::from_le_bytes([
        bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
    ]))
}

#[inline]
fn plane_wire_tag(p: Plane, prev: Option<Plane>) -> u8 {
    let b0 = p.n[0].to_bits();
    let b1 = p.n[1].to_bits();
    let b2 = p.n[2].to_bits();
    for (idx, c) in CANONICAL_PLANE_NORMALS.iter().enumerate() {
        if b0 == c[0].to_bits() && b1 == c[1].to_bits() && b2 == c[2].to_bits() {
            return idx as u8;
        }
    }
    if let Some(q) = prev
        && b0 == (-q.n[0]).to_bits()
        && b1 == (-q.n[1]).to_bits()
        && b2 == (-q.n[2]).to_bits()
        && p.d.to_bits() == (-q.d).to_bits()
    {
        return PLANE_TAG_NEG_PREV;
    }
    if b2 == 0.0f64.to_bits() {
        return PLANE_TAG_HORIZ_XY_POS0;
    }
    if b2 == (-0.0f64).to_bits() {
        return PLANE_TAG_HORIZ_XY_NEG0;
    }
    PLANE_TAG_FULL
}

fn encode_plane_chunk(planes: &[Plane]) -> Vec<u8> {
    if planes.is_empty() {
        return Vec::new();
    }
    let mut tags = Vec::with_capacity(planes.len());
    let mut float_bytes = 0usize;
    let mut prev: Option<Plane> = None;
    for &p in planes {
        let tag = plane_wire_tag(p, prev);
        tags.push(tag);
        float_bytes += match tag {
            0..=9 => 8,
            PLANE_TAG_NEG_PREV => 0,
            PLANE_TAG_HORIZ_XY_POS0 | PLANE_TAG_HORIZ_XY_NEG0 => 24,
            _ => 32,
        };
        prev = Some(p);
    }
    let mut out = Vec::with_capacity(planes.len().saturating_add(float_bytes));
    out.extend_from_slice(&tags);
    for (p, &tag) in planes.iter().zip(&tags) {
        match tag {
            0..=9 => {
                out.extend_from_slice(&p.d.to_bits().to_le_bytes());
            }
            PLANE_TAG_NEG_PREV => {}
            PLANE_TAG_HORIZ_XY_POS0 | PLANE_TAG_HORIZ_XY_NEG0 => {
                out.extend_from_slice(&p.n[0].to_bits().to_le_bytes());
                out.extend_from_slice(&p.n[1].to_bits().to_le_bytes());
                out.extend_from_slice(&p.d.to_bits().to_le_bytes());
            }
            _ => {
                out.extend_from_slice(&p.n[0].to_bits().to_le_bytes());
                out.extend_from_slice(&p.n[1].to_bits().to_le_bytes());
                out.extend_from_slice(&p.n[2].to_bits().to_le_bytes());
                out.extend_from_slice(&p.d.to_bits().to_le_bytes());
            }
        }
    }
    out
}

fn decode_plane_chunk_into(src: &[u8], dst: &mut [Plane]) -> Result<bool, CollisionCacheError> {
    if dst.is_empty() {
        if !src.is_empty() {
            return Err(CollisionCacheError::CorruptData(
                "non-empty bytes for empty plane chunk".into(),
            ));
        }
        return Ok(true);
    }
    if src.len() < dst.len() {
        return Err(CollisionCacheError::Truncated);
    }
    let (tags, mut data) = src
        .split_at_checked(dst.len())
        .ok_or(CollisionCacheError::Truncated)?;
    let mut prev: Option<Plane> = None;
    let mut all_finite = true;
    for (slot, &tag) in dst.iter_mut().zip(tags) {
        let plane = match tag {
            0..=9 => {
                if data.len() < 8 {
                    return Err(CollisionCacheError::Truncated);
                }
                let d = f64_le(&data[0..8]);
                data = &data[8..];
                all_finite &= d.is_finite();
                Plane {
                    n: CANONICAL_PLANE_NORMALS[usize::from(tag)],
                    d,
                }
            }
            PLANE_TAG_NEG_PREV => {
                let Some(q) = prev else {
                    return Err(CollisionCacheError::CorruptData(
                        "PLANE_TAG_NEG_PREV at index 0 of plane chunk".into(),
                    ));
                };
                Plane {
                    n: [-q.n[0], -q.n[1], -q.n[2]],
                    d: -q.d,
                }
            }
            PLANE_TAG_HORIZ_XY_POS0 | PLANE_TAG_HORIZ_XY_NEG0 => {
                if data.len() < 24 {
                    return Err(CollisionCacheError::Truncated);
                }
                let nx = f64_le(&data[0..8]);
                let ny = f64_le(&data[8..16]);
                let d = f64_le(&data[16..24]);
                data = &data[24..];
                all_finite &= nx.is_finite() & ny.is_finite() & d.is_finite();
                let nz = if tag == PLANE_TAG_HORIZ_XY_POS0 { 0.0 } else { -0.0 };
                Plane { n: [nx, ny, nz], d }
            }
            PLANE_TAG_FULL => {
                if data.len() < 32 {
                    return Err(CollisionCacheError::Truncated);
                }
                let nx = f64_le(&data[0..8]);
                let ny = f64_le(&data[8..16]);
                let nz = f64_le(&data[16..24]);
                let d = f64_le(&data[24..32]);
                data = &data[32..];
                all_finite &= nx.is_finite() & ny.is_finite() & nz.is_finite() & d.is_finite();
                Plane { n: [nx, ny, nz], d }
            }
            other => {
                return Err(CollisionCacheError::CorruptData(format!(
                    "invalid plane normal tag {other}"
                )));
            }
        };
        *slot = plane;
        prev = Some(plane);
    }
    if !data.is_empty() {
        return Err(CollisionCacheError::TrailingBytes);
    }
    Ok(all_finite)
}

const COLLISION_CHECKSUM_STRIPES: usize = 8;

#[inline]
fn collision_stripe_ranges(len: usize) -> [(usize, usize); COLLISION_CHECKSUM_STRIPES] {
    let stride = len.div_ceil(COLLISION_CHECKSUM_STRIPES).max(1);
    let mut ranges = [(0usize, 0usize); COLLISION_CHECKSUM_STRIPES];
    let mut start = 0usize;
    for slot in &mut ranges {
        let end = start.saturating_add(stride).min(len);
        *slot = (start, end);
        start = end;
    }
    ranges
}

#[inline]
fn combine_collision_checksum64(len: usize, stripe_hashes: [u64; COLLISION_CHECKSUM_STRIPES]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut acc = 0xcbf2_9ce4_8422_2325u64 ^ (len as u64);
    for h in stripe_hashes {
        acc = (acc ^ h).wrapping_mul(PRIME);
    }
    acc = (acc ^ (acc >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    acc = (acc ^ (acc >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    acc ^ (acc >> 31)
}

/// Fast 4-lane 64-bit FNV-1a / SplitMix64 kernel over one slice (zero unsafe, zero external crates).
fn collision_checksum64_stripe(bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut h0: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h1: u64 = 0x9e37_79b9_7f4a_7c15;
    let mut h2: u64 = 0xbf58_476d_1ce4_e5b9;
    let mut h3: u64 = 0x94d0_49bb_1331_11eb;

    let (blocks, rem) = bytes.as_chunks::<32>();
    for blk in blocks {
        let w0 = u64::from_le_bytes([blk[0], blk[1], blk[2], blk[3], blk[4], blk[5], blk[6], blk[7]]);
        let w1 = u64::from_le_bytes([blk[8], blk[9], blk[10], blk[11], blk[12], blk[13], blk[14], blk[15]]);
        let w2 = u64::from_le_bytes([blk[16], blk[17], blk[18], blk[19], blk[20], blk[21], blk[22], blk[23]]);
        let w3 = u64::from_le_bytes([blk[24], blk[25], blk[26], blk[27], blk[28], blk[29], blk[30], blk[31]]);
        h0 = (h0 ^ w0).wrapping_mul(PRIME);
        h1 = (h1 ^ w1).wrapping_mul(PRIME);
        h2 = (h2 ^ w2).wrapping_mul(PRIME);
        h3 = (h3 ^ w3).wrapping_mul(PRIME);
    }

    let mut acc = h0 ^ h1.rotate_left(13) ^ h2.rotate_left(29) ^ h3.rotate_left(47);
    for &b in rem {
        acc = (acc ^ u64::from(b)).wrapping_mul(PRIME);
    }
    acc ^= bytes.len() as u64;
    acc = (acc ^ (acc >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    acc = (acc ^ (acc >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    acc ^ (acc >> 31)
}

/// Deterministic 8-stripe 64-bit payload checksum (parallelized via `std::thread::scope` for payloads `>= 256 KiB`;
/// produces the exact same bits regardless of thread count).
fn collision_checksum64(bytes: &[u8]) -> u64 {
    let ranges = collision_stripe_ranges(bytes.len());
    let stripe_hashes: [u64; COLLISION_CHECKSUM_STRIPES] = if bytes.len() >= 256 * 1024 {
        let mut out = [0u64; COLLISION_CHECKSUM_STRIPES];
        std::thread::scope(|scope| {
            let handles: Vec<_> = ranges
                .iter()
                .map(|&(lo, hi)| {
                    let s = &bytes[lo..hi];
                    scope.spawn(move || collision_checksum64_stripe(s))
                })
                .collect();
            for (slot, h) in out.iter_mut().zip(handles) {
                *slot = h.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            }
        });
        out
    } else {
        let mut out = [0u64; COLLISION_CHECKSUM_STRIPES];
        for (i, &(lo, hi)) in ranges.iter().enumerate() {
            out[i] = collision_checksum64_stripe(&bytes[lo..hi]);
        }
        out
    };
    combine_collision_checksum64(bytes.len(), stripe_hashes)
}

/// Validates every BVH node, leaf range, brush index, preorder acyclicity, and stack depth bound `<= BVH_MAX_DEPTH`
/// in O(N) using a fixed stack (zero heap allocations).
fn validate_cached_bvh(
    brushes: &[PackedBrush],
    bvh_nodes: &[BvhNode],
    bvh_indices: &[u32],
) -> Result<(), CollisionCacheError> {
    if bvh_nodes.is_empty() {
        if !bvh_indices.is_empty() {
            return Err(CollisionCacheError::CorruptData(
                "empty BVH cannot have non-empty bvh_indices".into(),
            ));
        }
        return Ok(());
    }

    for &idx in bvh_indices {
        let Some(brush) = brushes.get(idx as usize) else {
            return Err(CollisionCacheError::CorruptData(format!(
                "bvh_indices entry {idx} out of range for {} brushes",
                brushes.len()
            )));
        };
        if !brush.in_bounds {
            return Err(CollisionCacheError::CorruptData(format!(
                "bvh_indices entry {idx} references an unindexed out-of-bounds brush"
            )));
        }
    }

    let mut stack = [(0usize, 0usize); BVH_STACK_CAP];
    let mut sp = 1usize;
    stack[0] = (0, 0);
    let mut visited = 0usize;

    while sp > 0 {
        sp -= 1;
        let (node_idx, depth) = stack[sp];
        if depth > BVH_MAX_DEPTH {
            return Err(CollisionCacheError::CorruptData(format!(
                "BVH depth {depth} exceeds BVH_MAX_DEPTH ({BVH_MAX_DEPTH})"
            )));
        }
        let node = &bvh_nodes[node_idx];
        let ordered = node.lo[0] <= node.hi[0] && node.lo[1] <= node.hi[1] && node.lo[2] <= node.hi[2];
        if !is_finite(node.lo) || !is_finite(node.hi) || !ordered {
            return Err(CollisionCacheError::CorruptData(format!(
                "BVH node {node_idx} has non-finite or unordered AABB"
            )));
        }
        visited += 1;
        if node.count > 0 {
            let first = node.first_or_right as usize;
            let last = first
                .checked_add(node.count as usize)
                .ok_or_else(|| CollisionCacheError::CorruptData("BVH leaf index range overflow".into()))?;
            if last > bvh_indices.len() {
                return Err(CollisionCacheError::CorruptData(format!(
                    "BVH leaf {node_idx} range {first}..{last} exceeds bvh_indices length {}",
                    bvh_indices.len()
                )));
            }
        } else {
            let left = node_idx + 1;
            let right = node.first_or_right as usize;
            if left >= bvh_nodes.len() || right <= left || right >= bvh_nodes.len() {
                return Err(CollisionCacheError::CorruptData(format!(
                    "BVH interior node {node_idx} has invalid children (left={left}, right={right}, len={})",
                    bvh_nodes.len()
                )));
            }
            if sp + 2 > BVH_STACK_CAP {
                return Err(CollisionCacheError::CorruptData(
                    "BVH traversal stack capacity exceeded during validation".into(),
                ));
            }
            stack[sp] = (right, depth + 1);
            stack[sp + 1] = (left, depth + 1);
            sp += 2;
        }
    }

    if visited != bvh_nodes.len() {
        return Err(CollisionCacheError::CorruptData(format!(
            "BVH has unreachable nodes (visited {visited} of {})",
            bvh_nodes.len()
        )));
    }
    Ok(())
}

fn collision_disk_cache_disabled_by_env() -> bool {
    let Some(val) = std::env::var_os("OPENWILLOW_DISABLE_DISK_CACHE") else {
        return false;
    };
    let s = val.to_string_lossy();
    let trimmed = s.trim();
    !trimmed.is_empty()
        && trimmed != "0"
        && !trimmed.eq_ignore_ascii_case("false")
        && !trimmed.eq_ignore_ascii_case("no")
}

fn find_repo_root_from(start: &Path) -> Option<PathBuf> {
    let mut cur = start;
    loop {
        if cur.join("Cargo.toml").is_file() && cur.join("AGENTS.md").is_file() {
            return Some(cur.to_path_buf());
        }
        cur = cur.parent()?;
    }
}

fn resolve_collision_cache_dir() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("OPENWILLOW_CACHE_DIR")
        && !env_dir.is_empty()
    {
        return Some(PathBuf::from(env_dir).join("collision_v1"));
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(root) = find_repo_root_from(&cwd)
    {
        return Some(root.join("local").join("cache").join("collision_v1"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
        && let Some(root) = find_repo_root_from(parent)
    {
        return Some(root.join("local").join("cache").join("collision_v1"));
    }
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("LOCALAPPDATA")
            && !base.is_empty()
        {
            return Some(PathBuf::from(base).join("OpenWillow").join("cache").join("collision_v1"));
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(base) = std::env::var_os("XDG_CACHE_HOME")
            && !base.is_empty()
        {
            return Some(PathBuf::from(base).join("openwillow").join("collision_v1"));
        }
        if let Some(base) = std::env::var_os("HOME")
            && !base.is_empty()
        {
            return Some(PathBuf::from(base).join(".cache").join("openwillow").join("collision_v1"));
        }
    }
    Some(std::env::temp_dir().join("openwillow-cache").join("collision_v1"))
}

fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), CollisionCacheError> {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| CollisionCacheError::Io(e.to_string()))?;
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "cache".to_string());
    let tmp_path = target.with_file_name(format!("{file_name}.tmp.{}.{seq}", std::process::id()));
    if let Err(e) = std::fs::write(&tmp_path, bytes) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CollisionCacheError::Io(e.to_string()));
    }
    if let Err(e) = std::fs::rename(&tmp_path, target) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(CollisionCacheError::Io(e.to_string()));
    }
    Ok(())
}

/// Half the surface area of an axis-aligned box (`dx*dy + dy*dz + dz*dx`), proportional to SAH area.
#[inline]
fn half_surface_area(lo: V3, hi: V3) -> f64 {
    let dx = (hi[0] - lo[0]).max(0.0);
    let dy = (hi[1] - lo[1]).max(0.0);
    let dz = (hi[2] - lo[2]).max(0.0);
    dx * dy + dy * dz + dz * dx
}

/// Slab intersection of the segment `start..end` (`t in [0, 1]`) against the box `[node_lo - pad, node_hi + pad]`.
/// Returns the conservative entry parameter `t_enter in [0, 1]` when the segment overlaps the padded box.
#[inline]
fn segment_aabb_entry(
    start: V3,
    end: V3,
    inv_dir: &V3,
    has_dir: &[bool; 3],
    node_lo: V3,
    node_hi: V3,
    pad: V3,
) -> Option<f64> {
    let mut t_enter = 0.0f64;
    let mut t_exit = 1.0f64;
    for i in 0..3 {
        let b_lo = node_lo[i] - pad[i];
        let b_hi = node_hi[i] + pad[i];
        if has_dir[i] {
            let inv = inv_dir[i];
            let t_a = (b_lo - start[i]) * inv;
            let t_b = (b_hi - start[i]) * inv;
            let (t0, t1) = if t_a <= t_b { (t_a, t_b) } else { (t_b, t_a) };
            if t0 > t_enter {
                t_enter = t0;
            }
            if t1 < t_exit {
                t_exit = t1;
            }
            if t_enter > t_exit {
                return None;
            }
        } else {
            let seg_lo = start[i].min(end[i]);
            let seg_hi = start[i].max(end[i]);
            if seg_hi < b_lo || seg_lo > b_hi {
                return None;
            }
        }
    }
    Some(t_enter)
}

/// Builds a flattened preorder 3D 8-bucket binned SAH BVH iteratively (zero recursion depth blowup).
///
/// **UNVERIFIED** host spatial accelerator: guarantees depth `<= BVH_MAX_DEPTH` and deterministic tie-breaking.
fn build_sah_bvh(brushes: &[PackedBrush], indices: &mut [u32]) -> Vec<BvhNode> {
    if indices.is_empty() {
        return Vec::new();
    }

    struct BuildTask {
        parent_for_right: Option<usize>,
        start: usize,
        end: usize,
        depth: usize,
    }

    let mut nodes: Vec<BvhNode> = Vec::with_capacity((indices.len() / 2).max(1));
    let mut build_stack = Vec::with_capacity(BVH_MAX_DEPTH + 2);
    build_stack.push(BuildTask {
        parent_for_right: None,
        start: 0,
        end: indices.len(),
        depth: 0,
    });

    while let Some(task) = build_stack.pop() {
        let node_idx = nodes.len();
        let Ok(node_idx_u32) = u32::try_from(node_idx) else {
            break;
        };
        if let Some(parent) = task.parent_for_right
            && let Some(parent_node) = nodes.get_mut(parent)
        {
            parent_node.first_or_right = node_idx_u32;
        }

        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut c_lo = [f64::INFINITY; 3];
        let mut c_hi = [f64::NEG_INFINITY; 3];
        for &idx in &indices[task.start..task.end] {
            let Some(b) = brushes.get(idx as usize) else {
                continue;
            };
            for axis in 0..3 {
                lo[axis] = lo[axis].min(b.lo[axis]);
                hi[axis] = hi[axis].max(b.hi[axis]);
                let c = 0.5 * (b.lo[axis] + b.hi[axis]);
                c_lo[axis] = c_lo[axis].min(c);
                c_hi[axis] = c_hi[axis].max(c);
            }
        }

        let count = task.end - task.start;
        if count <= BVH_LEAF_MAX || task.depth >= BVH_MAX_DEPTH || node_idx >= (u32::MAX as usize).saturating_sub(2) {
            indices[task.start..task.end].sort_unstable();
            nodes.push(BvhNode {
                lo,
                hi,
                first_or_right: task.start as u32,
                count: count as u32,
            });
            continue;
        }

        let parent_area = half_surface_area(lo, hi);
        let mut best_cost = f64::INFINITY;
        let mut best_axis: Option<usize> = None;
        let mut best_bucket: usize = 0;

        for axis in 0..3 {
            let extent = c_hi[axis] - c_lo[axis];
            if !extent.is_finite() || extent <= 1e-9 {
                continue;
            }
            let inv_extent = (SAH_BUCKETS as f64) / extent;
            let mut bucket_count = [0u32; SAH_BUCKETS];
            let mut bucket_lo = [[f64::INFINITY; 3]; SAH_BUCKETS];
            let mut bucket_hi = [[f64::NEG_INFINITY; 3]; SAH_BUCKETS];

            for &idx in &indices[task.start..task.end] {
                let b = &brushes[idx as usize];
                let c = 0.5 * (b.lo[axis] + b.hi[axis]);
                let bi = floor_index((c - c_lo[axis]) * inv_extent, SAH_BUCKETS - 1);
                bucket_count[bi] = bucket_count[bi].saturating_add(1);
                for k in 0..3 {
                    bucket_lo[bi][k] = bucket_lo[bi][k].min(b.lo[k]);
                    bucket_hi[bi][k] = bucket_hi[bi][k].max(b.hi[k]);
                }
            }

            let mut left_count = [0u32; SAH_BUCKETS - 1];
            let mut left_area = [0.0f64; SAH_BUCKETS - 1];
            let mut cur_lo = [f64::INFINITY; 3];
            let mut cur_hi = [f64::NEG_INFINITY; 3];
            let mut cur_count = 0u32;
            for s in 0..(SAH_BUCKETS - 1) {
                if bucket_count[s] > 0 {
                    cur_count = cur_count.saturating_add(bucket_count[s]);
                    for k in 0..3 {
                        cur_lo[k] = cur_lo[k].min(bucket_lo[s][k]);
                        cur_hi[k] = cur_hi[k].max(bucket_hi[s][k]);
                    }
                }
                left_count[s] = cur_count;
                left_area[s] = if cur_count > 0 {
                    half_surface_area(cur_lo, cur_hi)
                } else {
                    0.0
                };
            }

            let mut right_count = [0u32; SAH_BUCKETS - 1];
            let mut right_area = [0.0f64; SAH_BUCKETS - 1];
            let mut cur_lo = [f64::INFINITY; 3];
            let mut cur_hi = [f64::NEG_INFINITY; 3];
            let mut cur_count = 0u32;
            for s in (0..(SAH_BUCKETS - 1)).rev() {
                let rb = s + 1;
                if bucket_count[rb] > 0 {
                    cur_count = cur_count.saturating_add(bucket_count[rb]);
                    for k in 0..3 {
                        cur_lo[k] = cur_lo[k].min(bucket_lo[rb][k]);
                        cur_hi[k] = cur_hi[k].max(bucket_hi[rb][k]);
                    }
                }
                right_count[s] = cur_count;
                right_area[s] = if cur_count > 0 {
                    half_surface_area(cur_lo, cur_hi)
                } else {
                    0.0
                };
            }

            // Deterministic forward scan: strict `<` keeps lowest `(axis, bucket)` on exact cost ties.
            for s in 0..(SAH_BUCKETS - 1) {
                let lc = left_count[s];
                let rc = right_count[s];
                if lc == 0 || rc == 0 {
                    continue;
                }
                let cost = if parent_area > 0.0 {
                    SAH_TRAVERSAL_COST
                        + (left_area[s] * f64::from(lc) + right_area[s] * f64::from(rc)) / parent_area
                } else {
                    SAH_TRAVERSAL_COST + f64::from(lc.max(rc))
                };
                if cost < best_cost {
                    best_cost = cost;
                    best_axis = Some(axis);
                    best_bucket = s;
                }
            }
        }

        let leaf_cost = count as f64;
        let should_split = best_axis.is_some() && (best_cost < leaf_cost || count > BVH_MAX_UNSPLIT_LEAF);
        if let (true, Some(axis)) = (should_split, best_axis) {
            let extent = c_hi[axis] - c_lo[axis];
            let inv_extent = (SAH_BUCKETS as f64) / extent;
            let mut mid = task.start;
            for i in task.start..task.end {
                let b = &brushes[indices[i] as usize];
                let c = 0.5 * (b.lo[axis] + b.hi[axis]);
                let bi = floor_index((c - c_lo[axis]) * inv_extent, SAH_BUCKETS - 1);
                if bi <= best_bucket {
                    indices.swap(i, mid);
                    mid += 1;
                }
            }
            if mid > task.start && mid < task.end {
                nodes.push(BvhNode {
                    lo,
                    hi,
                    first_or_right: 0,
                    count: 0,
                });
                // Push right first so left is popped immediately next (preorder: left == node_idx + 1).
                build_stack.push(BuildTask {
                    parent_for_right: Some(node_idx),
                    start: mid,
                    end: task.end,
                    depth: task.depth + 1,
                });
                build_stack.push(BuildTask {
                    parent_for_right: None,
                    start: task.start,
                    end: mid,
                    depth: task.depth + 1,
                });
                continue;
            }
        }

        indices[task.start..task.end].sort_unstable();
        nodes.push(BvhNode {
            lo,
            hi,
            first_or_right: task.start as u32,
            count: count as u32,
        });
    }

    nodes
}

/// Deterministic horizontal cylinder-separation helper so overlapping pawns (players, NPCs, enemies) smoothly push
/// apart instead of stacking at the exact same location (**UNVERIFIED** host stand-in — not yet verified against
/// `Borderlands2.exe`'s pawn encroachment rule).
///
/// - Leaves `pos` bit-identically untouched when `others` are well-separated (`dist >= radius + other_radius`),
///   vertically separated by at least [`PAWN_SEPARATION_Z_BAND`] uu, or when inputs are non-finite / non-positive.
/// - Clamps the total horizontal displacement per call to `max_push_uu` and preserves `pos[2]`.
/// - Stays finite and deterministic on coincident centers (`dist <= 1e-9`), pushing along `+X`.
pub fn resolve_pawn_separation(
    pos: [f64; 3],
    radius: f64,
    others: &[([f64; 3], f64)],
    max_push_uu: f64,
) -> [f64; 3] {
    if !is_finite(pos)
        || !radius.is_finite()
        || radius < 0.0
        || !max_push_uu.is_finite()
        || max_push_uu <= 0.0
    {
        return pos;
    }

    let mut push_x = 0.0f64;
    let mut push_y = 0.0f64;
    let mut overlapped = false;

    for &(other_pos, other_radius) in others {
        if !is_finite(other_pos) || !other_radius.is_finite() || other_radius < 0.0 {
            continue;
        }
        if (pos[2] - other_pos[2]).abs() >= PAWN_SEPARATION_Z_BAND {
            continue;
        }
        let min_dist = radius + other_radius;
        if min_dist <= 0.0 {
            continue;
        }
        let dx = pos[0] - other_pos[0];
        let dy = pos[1] - other_pos[1];
        let dist_sq = dx * dx + dy * dy;
        if dist_sq >= min_dist * min_dist {
            continue;
        }
        overlapped = true;
        let dist = sqrt_f64(dist_sq);
        let penetration = min_dist - dist;
        if dist > 1e-9 {
            let inv = 1.0 / dist;
            push_x += dx * inv * penetration;
            push_y += dy * inv * penetration;
        } else {
            // Coincident centers: deterministic finite tie-break along +X.
            push_x += penetration;
        }
    }

    if !overlapped {
        return pos;
    }

    let push_sq = push_x * push_x + push_y * push_y;
    if !push_sq.is_finite() || push_sq <= 0.0 {
        return pos;
    }
    let push_len = sqrt_f64(push_sq);
    let factor = if push_len > max_push_uu {
        max_push_uu / push_len
    } else {
        1.0
    };
    let out = [pos[0] + push_x * factor, pos[1] + push_y * factor, pos[2]];
    if is_finite(out) { out } else { pos }
}

enum Clip {
    Miss,
    StartSolid { escapes: bool },
    Hit { fraction: f64, normal: V3 },
}

/// The segment `start`..`end` against a contiguous slice of brush `planes` grown by `shape` (module documentation).
fn clip_planes(planes: &[Plane], shape: &Shape, start: V3, end: V3) -> Clip {
    let mut enter = -1.0f64;
    let mut leave = 1.0f64;
    let mut normal = [0.0; 3];
    let mut starts_out = false;
    let mut ends_out = false;
    for p in planes {
        let d = p.d + shape.support(p.n);
        let d1 = dot(p.n, start) - d;
        let d2 = dot(p.n, end) - d;
        if d1 > 0.0 {
            starts_out = true;
        }
        if d2 > 0.0 {
            ends_out = true;
        }
        // Wholly in front of this plane: the segment cannot touch the solid. A move that keeps at least half the skin
        // away counts as in front, so a slide along a plane at the skin's distance (a ramp, a wall) is not taken
        // for an entry by the rounding of a parallel move.
        if d1 > 0.0 && (d2 >= 0.5 * SKIN || d2 >= d1) {
            return Clip::Miss;
        }
        if d1 <= 0.0 && d2 <= 0.0 {
            continue;
        }
        if d1 > d2 {
            // Clamped to 0 here, before the comparison: a start under the skin from the plane gives a negative
            // fraction, below -1 for a short move, which would otherwise read as no entry and let the move end inside
            // the brush (review r1 of PR #349).
            let f = ((d1 - SKIN) / (d1 - d2)).max(0.0);
            if f > enter {
                enter = f;
                normal = p.n;
            }
        } else {
            let f = (d1 + SKIN) / (d1 - d2);
            if f < leave {
                leave = f;
            }
        }
    }
    if !starts_out {
        return Clip::StartSolid { escapes: ends_out };
    }
    if enter < leave && enter >= 0.0 {
        return Clip::Hit { fraction: enter, normal };
    }
    Clip::Miss
}

#[cfg(test)]
mod tests {
    use super::*;
    use ow_core::num::{cos_f64, sin_f64};

    fn rotate_z(v: V3, yaw_rad: f64) -> V3 {
        let (s, c) = (sin_f64(yaw_rad), cos_f64(yaw_rad));
        [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]]
    }

    #[test]
    fn rotated_doorway_jamb_sliver_triangle_does_not_block_centerline() {
        // Synthetic rotated doorway jamb sliver (`Yaw = -23.7°`), closest vertex 46.3 uu from
        // centerline `dx = 0` — strictly outside the R = 42.0, HH = 80.0 player cylinder.
        let yaw_rad = -23.7_f64.to_radians();
        let local_a = [-63.6, -7.3, 22.8];
        let local_b = [-46.3, -6.4, 199.8];
        let local_c = [-52.7, -2.4, 200.4];

        let a = rotate_z(local_a, yaw_rad);
        let b = rotate_z(local_b, yaw_rad);
        let c = rotate_z(local_c, yaw_rad);

        let brush = Brush::from_triangle(a, b, c, 1).expect("sliver triangle brush");
        // Safety invariant: every plane keeps all 3 triangle vertices strictly behind or on it.
        for p in &brush.planes {
            for v in [a, b, c] {
                assert!(
                    dot(p.n, v) <= p.d + 1e-6,
                    "triangle vertex violates plane half-space: dot={} > d={}",
                    dot(p.n, v),
                    p.d
                );
            }
        }

        let world = CollisionWorld::new(vec![brush]);
        let pawn = Shape::Cylinder { radius: 42.0, half_height: 80.0 };

        // Sweep along doorway centerline `dx = 0` (`dy = -80 -> +80`, `dz = 115`): must pass cleanly.
        let start = rotate_z([0.0, -80.0, 115.0], yaw_rad);
        let end = rotate_z([0.0, 80.0, 115.0], yaw_rad);
        let center_hit = world.trace(&pawn, start, end);
        assert_eq!(
            center_hit.fraction, 1.0,
            "rotated doorway jamb sliver must not project a phantom miter spike across dx = 0: {center_hit:?}"
        );
        assert!(!center_hit.blocked());

        // Sweeping directly into the jamb (`dx = -40`, within radius 42 of `-46.3`) must still block.
        let jamb_start = rotate_z([-40.0, -80.0, 115.0], yaw_rad);
        let jamb_end = rotate_z([-40.0, 80.0, 115.0], yaw_rad);
        let jamb_hit = world.trace(&pawn, jamb_start, jamb_end);
        assert!(
            jamb_hit.blocked() && jamb_hit.fraction < 1.0,
            "solid jamb collision must remain intact: {jamb_hit:?}"
        );
    }

    /// Deterministic xorshift64 PRNG for synthetic geometry generation (zero external dependencies).
    struct Rng(u64);

    impl Rng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn f64_range(&mut self, lo: f64, hi: f64) -> f64 {
            let u = (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64);
            lo + (hi - lo) * u
        }
    }

    fn make_cuboid(lo: V3, hi: V3, source: u32) -> Brush {
        let mut pts = Vec::with_capacity(8);
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic cuboid brush")
    }

    fn make_rotated_box(center: V3, half: V3, yaw_rad: f64, source: u32) -> Brush {
        let mut pts = Vec::with_capacity(8);
        for i in 0..8 {
            let local = [
                if i & 4 == 0 { -half[0] } else { half[0] },
                if i & 2 == 0 { -half[1] } else { half[1] },
                if i & 1 == 0 { -half[2] } else { half[2] },
            ];
            pts.push(add(center, rotate_z(local, yaw_rad)));
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic rotated box")
    }

    fn make_wedge(origin: V3, run: f64, width: f64, rise: f64, source: u32) -> Brush {
        let pts = [
            [origin[0], origin[1], origin[2]],
            [origin[0], origin[1] + width, origin[2]],
            [origin[0] + run, origin[1], origin[2]],
            [origin[0] + run, origin[1] + width, origin[2]],
            [origin[0] + run, origin[1], origin[2] + rise],
            [origin[0] + run, origin[1] + width, origin[2] + rise],
        ];
        Brush::from_hull(&pts, &[], source).expect("synthetic slope wedge")
    }

    /// Reference ascending-index brute-force trace matching the original `CollisionWorld` contract.
    fn brute_force_trace(
        brushes: &[Brush],
        world: &CollisionWorld,
        shape: &Shape,
        start: V3,
        end: V3,
    ) -> Hit {
        let e = shape.extent();
        let mut lo = [0.0; 3];
        let mut hi = [0.0; 3];
        for i in 0..3 {
            lo[i] = start[i].min(end[i]) - e[i] - 1.0;
            hi[i] = start[i].max(end[i]) + e[i] + 1.0;
        }
        let mut best = Hit { fraction: 1.0, end, normal: [0.0; 3], brush: None, start_solid: false };
        for (idx, brush) in brushes.iter().enumerate() {
            if !in_bound(brush.lo)
                || !in_bound(brush.hi)
                || brush.lo[0] > brush.hi[0]
                || brush.lo[1] > brush.hi[1]
                || brush.lo[2] > brush.hi[2]
            {
                continue;
            }
            if !world.is_source_enabled(brush.source) {
                continue;
            }
            if (0..3).any(|i| brush.hi[i] < lo[i] || brush.lo[i] > hi[i]) {
                continue;
            }
            match clip_planes(&brush.planes, shape, start, end) {
                Clip::Miss => {}
                Clip::StartSolid { escapes } => {
                    best.start_solid = true;
                    if !escapes {
                        return Hit {
                            fraction: 0.0,
                            end: start,
                            normal: [0.0; 3],
                            brush: Some(idx as u32),
                            start_solid: true,
                        };
                    }
                }
                Clip::Hit { fraction, normal } => {
                    if fraction < best.fraction {
                        best.fraction = fraction;
                        best.normal = normal;
                        best.brush = Some(idx as u32);
                    }
                }
            }
        }
        if best.brush.is_some() {
            best.end = add(start, scale(sub(end, start), best.fraction));
        }
        best
    }

    fn assert_hit_bit_exact(bvh: Hit, brute: Hit, label: &str) {
        assert_eq!(bvh.brush, brute.brush, "{label}: brush mismatch: bvh={bvh:?} brute={brute:?}");
        assert_eq!(
            bvh.start_solid, brute.start_solid,
            "{label}: start_solid mismatch: bvh={bvh:?} brute={brute:?}"
        );
        assert_eq!(
            bvh.fraction.to_bits(),
            brute.fraction.to_bits(),
            "{label}: fraction bits mismatch: bvh={bvh:?} brute={brute:?}"
        );
        for k in 0..3 {
            assert_eq!(
                bvh.end[k].to_bits(),
                brute.end[k].to_bits(),
                "{label}: end[{k}] bits mismatch: bvh={bvh:?} brute={brute:?}"
            );
            assert_eq!(
                bvh.normal[k].to_bits(),
                brute.normal[k].to_bits(),
                "{label}: normal[{k}] bits mismatch: bvh={bvh:?} brute={brute:?}"
            );
        }
    }

    #[test]
    fn sah_bvh_and_flat_plane_arena_are_bit_exact_with_brute_force_over_550_brushes() {
        let mut rng = Rng(0x5EED_CAFE_BAAD_F00D);
        let mut brushes = Vec::with_capacity(560);

        // 1. Vertical walls (axis-aligned & rotated): 200 brushes across 3D extents.
        for i in 0..200u32 {
            let cx = rng.f64_range(-3000.0, 3000.0);
            let cy = rng.f64_range(-3000.0, 3000.0);
            let cz = rng.f64_range(-800.0, 1200.0);
            let hx = rng.f64_range(8.0, 90.0);
            let hy = rng.f64_range(40.0, 220.0);
            let hz = rng.f64_range(60.0, 260.0);
            let src = i % 16;
            if i % 2 == 0 {
                brushes.push(make_cuboid([cx - hx, cy - hy, cz - hz], [cx + hx, cy + hy, cz + hz], src));
            } else {
                let yaw = rng.f64_range(-std::f64::consts::PI, std::f64::consts::PI);
                brushes.push(make_rotated_box([cx, cy, cz], [hx, hy, hz], yaw, src));
            }
        }

        // 2. Slopes / ramps: 120 wedge brushes.
        for i in 0..120u32 {
            let ox = rng.f64_range(-2800.0, 2800.0);
            let oy = rng.f64_range(-2800.0, 2800.0);
            let oz = rng.f64_range(-600.0, 900.0);
            let run = rng.f64_range(120.0, 420.0);
            let width = rng.f64_range(120.0, 360.0);
            let rise = rng.f64_range(60.0, 280.0);
            brushes.push(make_wedge([ox, oy, oz], run, width, rise, 16 + (i % 8)));
        }

        // 3. Rotated doorway jamb sliver triangles: 120 triangle brushes.
        for i in 0..120u32 {
            let cx = rng.f64_range(-2500.0, 2500.0);
            let cy = rng.f64_range(-2500.0, 2500.0);
            let cz = rng.f64_range(-400.0, 800.0);
            let yaw = rng.f64_range(-std::f64::consts::PI, std::f64::consts::PI);
            let a = add([cx, cy, cz], rotate_z([-63.6, -7.3, 0.0], yaw));
            let b = add([cx, cy, cz], rotate_z([-46.3, -6.4, 180.0], yaw));
            let c = add([cx, cy, cz], rotate_z([-52.7, -2.4, 180.6], yaw));
            brushes.push(Brush::from_triangle(a, b, c, 24 + (i % 8)).expect("sliver tri"));
        }

        // 4. Overhanging ceilings and stacked multi-story slabs (stresses true 3D Z splits): 100 brushes.
        for i in 0..100u32 {
            let cx = rng.f64_range(-2500.0, 2500.0);
            let cy = rng.f64_range(-2500.0, 2500.0);
            let story = f64::from(i % 5) * 320.0 - 400.0;
            let hx = rng.f64_range(100.0, 320.0);
            let hy = rng.f64_range(100.0, 320.0);
            let thick = rng.f64_range(16.0, 48.0);
            brushes.push(make_cuboid(
                [cx - hx, cy - hy, story],
                [cx + hx, cy + hy, story + thick],
                32 + (i % 8),
            ));
        }

        // 5. Exact-tie duplicated pair + double-overlapping start-solid cluster at known coordinates.
        let tie_a = make_cuboid([100.0, -80.0, 0.0], [180.0, 80.0, 200.0], 40);
        let tie_b = make_cuboid([100.0, -80.0, 0.0], [180.0, 80.0, 200.0], 41);
        let overlap_a = make_cuboid([-500.0, -500.0, -200.0], [-200.0, -200.0, 200.0], 42);
        let overlap_b = make_cuboid([-450.0, -450.0, -150.0], [-250.0, -250.0, 150.0], 43);
        let escape_box = make_cuboid([400.0, 400.0, 0.0], [600.0, 600.0, 200.0], 44);
        brushes.extend([tie_a, tie_b, overlap_a, overlap_b, escape_box]);

        // 6. Out-of-bounds hand-made brush (must stay in `brushes()` without polluting BVH).
        brushes.push(Brush {
            planes: Vec::new(),
            lo: [-2_000_000.0; 3],
            hi: [2_000_000.0; 3],
            source: 99,
        });

        assert!(brushes.len() >= 546);
        let expected_planes: usize = brushes.iter().map(|b| b.planes.len()).sum();

        let world = CollisionWorld::new(brushes.clone());
        // Verify flat plane arena packing & lossless round-trip.
        assert_eq!(world.brushes().len(), brushes.len());
        assert_eq!(world.plane_arena().len(), expected_planes);
        assert!(world.bvh_node_count() > 20, "expected multi-level 3D BVH, got {}", world.bvh_node_count());
        for (i, orig) in brushes.iter().enumerate() {
            assert_eq!(world.brush_planes(i), Some(orig.planes.as_slice()));
            assert_eq!(world.brushes().get(i).map(|b| (b.lo, b.hi, b.source)), Some((orig.lo, orig.hi, orig.source)));
        }
        assert_eq!(world.brushes().to_vec(), brushes);

        let shapes = [
            Shape::Cylinder { radius: 42.0, half_height: 80.0 },
            Shape::Capsule { radius: 36.0, half_height: 78.0 },
            Shape::Cylinder { radius: 0.0, half_height: 0.0 },
        ];

        let mut hit_count = 0usize;
        let mut miss_count = 0usize;
        let mut start_solid_escape_count = 0usize;
        let mut start_solid_trapped_count = 0usize;

        // Deterministic targeted sweeps (exact tie, double start-solid trapped, start-solid escaping, misses, zero-len).
        let targeted: [(&str, usize, V3, V3); 8] = [
            ("exact_tie_prefers_lower_index", 0, [-100.0, 0.0, 100.0], [300.0, 0.0, 100.0]),
            ("double_start_solid_trapped", 0, [-350.0, -350.0, 0.0], [-340.0, -340.0, 5.0]),
            ("start_solid_escaping", 0, [500.0, 500.0, 100.0], [900.0, 500.0, 100.0]),
            ("far_outside_miss", 0, [9000.0, 9000.0, 5000.0], [9500.0, 9500.0, 5200.0]),
            ("zero_length_inside", 0, [-350.0, -350.0, 0.0], [-350.0, -350.0, 0.0]),
            ("zero_length_miss", 0, [9000.0, 9000.0, 5000.0], [9000.0, 9000.0, 5000.0]),
            ("vertical_ceiling_probe", 1, [0.0, 0.0, -1000.0], [0.0, 0.0, 2000.0]),
            ("point_ray_diagonal", 2, [-3500.0, -3500.0, -900.0], [3500.0, 3500.0, 1400.0]),
        ];

        for &(label, shape_idx, start, end) in &targeted {
            let shape = &shapes[shape_idx];
            let bvh_hit = world.trace(shape, start, end);
            let brute_hit = brute_force_trace(&brushes, &world, shape, start, end);
            assert_hit_bit_exact(bvh_hit, brute_hit, label);
            if bvh_hit.start_solid && bvh_hit.fraction == 0.0 && bvh_hit.blocked() {
                start_solid_trapped_count += 1;
            } else if bvh_hit.start_solid {
                start_solid_escape_count += 1;
            } else if bvh_hit.blocked() {
                hit_count += 1;
            } else {
                miss_count += 1;
            }
        }

        // 400 randomized 3D sweeps across all shapes (with dynamic source toggling halfway through).
        for step in 0..400usize {
            if step == 200 {
                world.set_source_enabled(0, false);
                world.set_source_enabled(16, false);
                world.set_source_enabled(40, false);
            }
            let shape = &shapes[step % shapes.len()];
            let start = [
                rng.f64_range(-3400.0, 3400.0),
                rng.f64_range(-3400.0, 3400.0),
                rng.f64_range(-1000.0, 1500.0),
            ];
            let end = [
                start[0] + rng.f64_range(-1200.0, 1200.0),
                start[1] + rng.f64_range(-1200.0, 1200.0),
                start[2] + rng.f64_range(-700.0, 700.0),
            ];
            let bvh_hit = world.trace(shape, start, end);
            let brute_hit = brute_force_trace(&brushes, &world, shape, start, end);
            assert_hit_bit_exact(bvh_hit, brute_hit, &format!("random_sweep_{step}"));
            if bvh_hit.start_solid && bvh_hit.fraction == 0.0 && bvh_hit.blocked() {
                start_solid_trapped_count += 1;
            } else if bvh_hit.start_solid {
                start_solid_escape_count += 1;
            } else if bvh_hit.blocked() {
                hit_count += 1;
            } else {
                miss_count += 1;
            }
        }

        assert!(hit_count > 50, "expected plentiful hits, got {hit_count}");
        assert!(miss_count > 10, "expected plentiful misses, got {miss_count}");
        assert!(start_solid_escape_count >= 1, "expected start-solid escape cases");
        assert!(start_solid_trapped_count >= 2, "expected start-solid trapped cases");
    }

    #[test]
    fn sah_bvh_handles_adversarial_depth_and_coincident_centroids_without_overflow() {
        let mut brushes = Vec::new();
        // 1. Exponentially decaying X positions (would produce depth 128 in a naive unbounded BVH).
        let mut x = 10000.0f64;
        for i in 0..128u32 {
            brushes.push(make_cuboid([x, -10.0, -10.0], [x + 5.0, 10.0, 10.0], i));
            x *= 0.5;
        }
        // 2. 64 brushes sharing the exact same centroid (cannot be split by centroid).
        for i in 0..64u32 {
            let pad = 20.0 + f64::from(i) * 0.5;
            brushes.push(make_cuboid(
                [500.0 - pad, 500.0 - pad, -pad],
                [500.0 + pad, 500.0 + pad, pad],
                200 + i,
            ));
        }

        let world = CollisionWorld::new(brushes.clone());
        let shape = Shape::Cylinder { radius: 20.0, half_height: 40.0 };
        for (start, end) in [
            ([-50.0, 0.0, 0.0], [12000.0, 0.0, 0.0]),
            ([12000.0, 0.0, 0.0], [-50.0, 0.0, 0.0]),
            ([300.0, 500.0, 0.0], [700.0, 500.0, 0.0]),
            ([500.0, 500.0, 0.0], [500.0, 500.0, 5.0]),
        ] {
            let bvh_hit = world.trace(&shape, start, end);
            let brute_hit = brute_force_trace(&brushes, &world, &shape, start, end);
            assert_hit_bit_exact(bvh_hit, brute_hit, "adversarial_bvh");
        }
    }

    #[test]
    fn resolve_pawn_separation_pushes_overlapping_leaves_separated_and_handles_coincident() {
        // 1. Overlapping horizontal cylinders push apart smoothly along separation axis, capped by max_push_uu.
        let pos = [100.0, 200.0, 50.0];
        let other = ([150.0, 200.0, 50.0], 42.0); // distance = 50, min_dist = 84, penetration = 34
        let capped = resolve_pawn_separation(pos, 42.0, &[other], 10.0);
        assert!(
            (capped[0] - 90.0).abs() < 1e-9 && (capped[1] - 200.0).abs() < 1e-9 && capped[2] == 50.0,
            "capped push must move smoothly by max_push_uu along -X while preserving Z: {capped:?}"
        );
        let full = resolve_pawn_separation(pos, 42.0, &[other], 100.0);
        assert!(
            (full[0] - 66.0).abs() < 1e-9 && (full[1] - 200.0).abs() < 1e-9 && full[2] == 50.0,
            "uncapped push must resolve exact 34 uu penetration without overshoot: {full:?}"
        );

        // 2. Well-separated cylinders stay bit-identically untouched.
        let far = ([250.0, 200.0, 50.0], 42.0); // distance = 150 >= 84
        assert_eq!(resolve_pawn_separation(pos, 42.0, &[far], 20.0), pos);
        let touching = ([184.0, 200.0, 50.0], 42.0); // exact boundary distance = 84
        assert_eq!(resolve_pawn_separation(pos, 42.0, &[touching], 20.0), pos);

        // 3. Pawns on different vertical levels (`|dz| >= PAWN_SEPARATION_Z_BAND`) do not push each other.
        let upstairs = ([100.0, 200.0, 50.0 + PAWN_SEPARATION_Z_BAND], 42.0);
        assert_eq!(resolve_pawn_separation(pos, 42.0, &[upstairs], 20.0), pos);

        // 4. Coincident centers stay finite, deterministic, and separate cleanly along +X.
        let same_a = resolve_pawn_separation(pos, 42.0, &[(pos, 42.0)], 12.0);
        let same_b = resolve_pawn_separation(pos, 42.0, &[(pos, 42.0)], 12.0);
        assert_eq!(same_a, same_b);
        assert!(is_finite(same_a));
        assert!(
            (same_a[0] - 112.0).abs() < 1e-9 && same_a[1] == pos[1] && same_a[2] == pos[2],
            "coincident centers must push finitely by min(min_dist, max_push_uu): {same_a:?}"
        );

        // 5. Multiple overlapping neighbors clamp total horizontal push magnitude to max_push_uu.
        let multi = resolve_pawn_separation(
            [0.0, 0.0, 10.0],
            40.0,
            &[([20.0, 0.0, 10.0], 40.0), ([0.0, 20.0, 10.0], 40.0)],
            15.0,
        );
        let disp = sqrt_f64(multi[0] * multi[0] + multi[1] * multi[1]);
        assert!(
            (disp - 15.0).abs() < 1e-9 && multi[0] < 0.0 && multi[1] < 0.0 && multi[2] == 10.0,
            "multi-pawn separation must push away diagonally clamped to 15 uu: {multi:?}"
        );

        // 6. Non-finite inputs and non-positive max_push leave pos safely untouched.
        assert_eq!(resolve_pawn_separation(pos, 42.0, &[other], 0.0), pos);
        assert_eq!(resolve_pawn_separation(pos, 42.0, &[other], -5.0), pos);
        assert_eq!(resolve_pawn_separation(pos, 42.0, &[([f64::NAN, 0.0, 0.0], 42.0)], 10.0), pos);
    }

    struct TempCacheDir(PathBuf);

    impl TempCacheDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "ow-collide-cache-{label}-{}-{seq}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempCacheDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn build_synthetic_rich_world() -> (CollisionWorld, Vec<Brush>) {
        let mut rng = Rng(0xC011_1DE0_CAFE_0001);
        let mut brushes = Vec::with_capacity(560);
        for i in 0..200u32 {
            let cx = rng.f64_range(-2500.0, 2500.0);
            let cy = rng.f64_range(-2500.0, 2500.0);
            let cz = rng.f64_range(-600.0, 1000.0);
            let hx = rng.f64_range(12.0, 100.0);
            let hy = rng.f64_range(40.0, 200.0);
            let hz = rng.f64_range(60.0, 240.0);
            let yaw = rng.f64_range(-std::f64::consts::PI, std::f64::consts::PI);
            brushes.push(make_rotated_box([cx, cy, cz], [hx, hy, hz], yaw, i % 24));
        }
        for i in 0..160u32 {
            let ox = rng.f64_range(-2200.0, 2200.0);
            let oy = rng.f64_range(-2200.0, 2200.0);
            let oz = rng.f64_range(-400.0, 800.0);
            brushes.push(make_wedge(
                [ox, oy, oz],
                rng.f64_range(100.0, 320.0),
                rng.f64_range(100.0, 320.0),
                rng.f64_range(40.0, 220.0),
                24 + (i % 12),
            ));
        }
        for i in 0..190u32 {
            let cx = rng.f64_range(-2400.0, 2400.0);
            let cy = rng.f64_range(-2400.0, 2400.0);
            let cz = rng.f64_range(-300.0, 700.0);
            let yaw = rng.f64_range(-std::f64::consts::PI, std::f64::consts::PI);
            let a = add([cx, cy, cz], rotate_z([-60.0, -8.0, 0.0], yaw));
            let b = add([cx, cy, cz], rotate_z([-44.0, -6.0, 180.0], yaw));
            let c = add([cx, cy, cz], rotate_z([-52.0, -2.0, 181.0], yaw));
            brushes.push(Brush::from_triangle(a, b, c, 36 + (i % 12)).expect("tri"));
        }
        // Include an out-of-bounds brush so unindexed brush preservation is tested too.
        brushes.push(Brush {
            planes: Vec::new(),
            lo: [-2_000_000.0; 3],
            hi: [2_000_000.0; 3],
            source: 999,
        });
        let world = CollisionWorld::new(brushes.clone());
        (world, brushes)
    }

    #[test]
    fn collision_world_binary_cache_roundtrip_is_bit_identical_and_matches_traces() {
        assert!(
            CollisionWorld::default_cache_dir().is_none(),
            "default auto-cache dir must be disabled under cfg(test)"
        );

        // 1. Empty world round-trip.
        let empty = CollisionWorld::new(Vec::new());
        let empty_bytes = empty.serialize_binary(0x1234_5678);
        let empty_reloaded =
            CollisionWorld::deserialize_binary(&empty_bytes, Some(0x1234_5678)).expect("empty decode");
        assert_eq!(empty_reloaded, empty);

        // 2. Rich 550+ brush world with disabled sources + 300 swept traces before/after disk reload.
        let (world, _brushes) = build_synthetic_rich_world();
        world.set_source_enabled(3, false);
        world.set_source_enabled(27, false);

        let dir = TempCacheDir::new("roundtrip");
        let cache_path = dir.0.join("nested").join("synth_world.owcbvh");
        let fp = 0xDEAD_BEEF_CAFE_0042u64;

        let mut build_calls = 0usize;
        let (cold_world, hit1) = CollisionWorld::load_or_build_cached_with_status(&cache_path, fp, || {
            build_calls += 1;
            world.clone()
        });
        assert!(!hit1, "first load must miss and populate cache");
        assert_eq!(build_calls, 1);
        assert!(cache_path.is_file(), "cache file must be created atomically");

        // Verify zero leftover `.tmp` files in the cache directory.
        let leftover_tmps: Vec<_> = std::fs::read_dir(cache_path.parent().unwrap())
            .expect("read cache dir")
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp."))
            .collect();
        assert!(leftover_tmps.is_empty(), "atomic save left temp files: {leftover_tmps:?}");

        let (warm_world, hit2) = CollisionWorld::load_or_build_cached_with_status(&cache_path, fp, || {
            build_calls += 1;
            panic!("builder must not run on warm cache hit");
        });
        assert!(hit2, "second load must hit validated disk cache");
        assert_eq!(build_calls, 1);
        assert_eq!(warm_world, cold_world);
        assert_eq!(warm_world.brushes().len(), cold_world.brushes().len());
        assert_eq!(warm_world.plane_arena().len(), cold_world.plane_arena().len());
        assert_eq!(warm_world.bvh_node_count(), cold_world.bvh_node_count());
        assert_eq!(warm_world.disabled_source_count(), 2);
        assert!(!warm_world.is_source_enabled(3));
        assert!(!warm_world.is_source_enabled(27));

        let mut rng = Rng(0xA11C_E001_BEEF_9999);
        let shapes = [
            Shape::Cylinder { radius: 42.0, half_height: 80.0 },
            Shape::Capsule { radius: 36.0, half_height: 78.0 },
            Shape::Cylinder { radius: 0.0, half_height: 0.0 },
        ];
        let mut hits = 0usize;
        for step in 0..300usize {
            let shape = &shapes[step % shapes.len()];
            let start = [
                rng.f64_range(-2800.0, 2800.0),
                rng.f64_range(-2800.0, 2800.0),
                rng.f64_range(-700.0, 1100.0),
            ];
            let end = [
                start[0] + rng.f64_range(-1000.0, 1000.0),
                start[1] + rng.f64_range(-1000.0, 1000.0),
                start[2] + rng.f64_range(-600.0, 600.0),
            ];
            let h_cold = cold_world.trace(shape, start, end);
            let h_warm = warm_world.trace(shape, start, end);
            assert_hit_bit_exact(h_warm, h_cold, &format!("cached_trace_{step}"));
            if h_warm.blocked() {
                hits += 1;
            }
        }
        assert!(hits > 30, "expected meaningful hit coverage in trace parity test, got {hits}");
    }

    #[test]
    fn collision_world_cache_invalidates_stale_fingerprint_and_recovers_from_corruption() {
        let dir = TempCacheDir::new("corrupt-stale");
        let cache_path = dir.0.join("world.owcbvh");
        let world_a = CollisionWorld::new(vec![
            make_cuboid([-100.0, -100.0, -10.0], [100.0, 100.0, 10.0], 1),
            make_cuboid([200.0, -50.0, 0.0], [260.0, 50.0, 120.0], 2),
        ]);
        let world_b = CollisionWorld::new(vec![
            make_cuboid([-500.0, -500.0, -20.0], [500.0, 500.0, 0.0], 7),
        ]);

        let bytes = world_a.serialize_binary(0x1111);
        assert_eq!(
            CollisionWorld::deserialize_binary(&bytes, Some(0x2222)),
            Err(CollisionCacheError::FingerprintMismatch {
                found: 0x1111,
                expected: 0x2222,
            })
        );

        // Bad magic
        let mut bad_magic = bytes.clone();
        bad_magic[0] ^= 0xFF;
        assert_eq!(
            CollisionWorld::deserialize_binary(&bad_magic, Some(0x1111)),
            Err(CollisionCacheError::BadMagic)
        );

        // Version mismatch
        let mut bad_ver = bytes.clone();
        bad_ver[8..12].copy_from_slice(&99u32.to_le_bytes());
        assert_eq!(
            CollisionWorld::deserialize_binary(&bad_ver, Some(0x1111)),
            Err(CollisionCacheError::VersionMismatch {
                found: 99,
                expected: COLLISION_CACHE_FORMAT_VERSION,
            })
        );

        // Schema mismatch
        let mut bad_schema = bytes.clone();
        bad_schema[12] ^= 0x01;
        assert!(matches!(
            CollisionWorld::deserialize_binary(&bad_schema, Some(0x1111)),
            Err(CollisionCacheError::SchemaMismatch { .. })
        ));

        // Truncated header & payload
        assert_eq!(
            CollisionWorld::deserialize_binary(&bytes[..16], Some(0x1111)),
            Err(CollisionCacheError::Truncated)
        );
        assert_eq!(
            CollisionWorld::deserialize_binary(&bytes[..bytes.len() - 1], Some(0x1111)),
            Err(CollisionCacheError::Truncated)
        );

        // Trailing bytes
        let mut trailing = bytes.clone();
        trailing.push(0xAA);
        assert_eq!(
            CollisionWorld::deserialize_binary(&trailing, Some(0x1111)),
            Err(CollisionCacheError::TrailingBytes)
        );

        // Single-bit flip in payload caught by checksum before parsing.
        let mut flipped = bytes.clone();
        let mid = COLLISION_CACHE_HEADER_BYTES + 12;
        flipped[mid] ^= 0x04;
        assert!(matches!(
            CollisionWorld::deserialize_binary(&flipped, Some(0x1111)),
            Err(CollisionCacheError::ChecksumMismatch { .. })
        ));

        // Forged checksum with absurd brush_count must hit bounded allocation guard without OOM/panic.
        let mut bogus_counts = vec![0u8; COLLISION_CACHE_HEADER_BYTES + COLLISION_CACHE_COUNTS_BYTES];
        bogus_counts[0..8].copy_from_slice(&COLLISION_CACHE_MAGIC);
        bogus_counts[8..12].copy_from_slice(&COLLISION_CACHE_FORMAT_VERSION.to_le_bytes());
        bogus_counts[12..20].copy_from_slice(&COLLISION_CACHE_SCHEMA_HASH.to_le_bytes());
        bogus_counts[20..28].copy_from_slice(&0x1111u64.to_le_bytes());
        bogus_counts[28..36].copy_from_slice(&(COLLISION_CACHE_COUNTS_BYTES as u64).to_le_bytes());
        bogus_counts[COLLISION_CACHE_HEADER_BYTES..COLLISION_CACHE_HEADER_BYTES + 4]
            .copy_from_slice(&u32::MAX.to_le_bytes());
        let forged_sum = collision_checksum64(&bogus_counts[COLLISION_CACHE_HEADER_BYTES..]);
        bogus_counts[36..44].copy_from_slice(&forged_sum.to_le_bytes());
        assert!(matches!(
            CollisionWorld::deserialize_binary(&bogus_counts, Some(0x1111)),
            Err(CollisionCacheError::CorruptData(_))
        ));

        // Forged checksum with cyclic BVH interior node (`right == 0`) must be rejected by validator.
        let mut cyclic_payload = Vec::new();
        cyclic_payload.extend_from_slice(&0u32.to_le_bytes()); // brushes
        cyclic_payload.extend_from_slice(&0u32.to_le_bytes()); // planes
        cyclic_payload.extend_from_slice(&2u32.to_le_bytes()); // bvh_nodes
        cyclic_payload.extend_from_slice(&0u32.to_le_bytes()); // bvh_indices
        cyclic_payload.extend_from_slice(&0u32.to_le_bytes()); // disabled
        cyclic_payload.resize(COLLISION_CACHE_COUNTS_BYTES, 0); // 8 empty plane chunks
        for _ in 0..2 {
            for c in [0.0f64, 0.0, 0.0, 1.0, 1.0, 1.0] {
                cyclic_payload.extend_from_slice(&c.to_bits().to_le_bytes());
            }
            cyclic_payload.extend_from_slice(&0u32.to_le_bytes()); // invalid right == 0
            cyclic_payload.extend_from_slice(&0u32.to_le_bytes()); // interior node
        }
        let mut cyclic_blob = vec![0u8; COLLISION_CACHE_HEADER_BYTES];
        cyclic_blob[0..8].copy_from_slice(&COLLISION_CACHE_MAGIC);
        cyclic_blob[8..12].copy_from_slice(&COLLISION_CACHE_FORMAT_VERSION.to_le_bytes());
        cyclic_blob[12..20].copy_from_slice(&COLLISION_CACHE_SCHEMA_HASH.to_le_bytes());
        cyclic_blob[20..28].copy_from_slice(&0x1111u64.to_le_bytes());
        cyclic_blob[28..36].copy_from_slice(&(cyclic_payload.len() as u64).to_le_bytes());
        let cyc_sum = collision_checksum64(&cyclic_payload);
        cyclic_blob[36..44].copy_from_slice(&cyc_sum.to_le_bytes());
        cyclic_blob.extend_from_slice(&cyclic_payload);
        assert!(matches!(
            CollisionWorld::deserialize_binary(&cyclic_blob, Some(0x1111)),
            Err(CollisionCacheError::CorruptData(_))
        ));

        // End-to-end recovery via `load_or_build_cached`:
        // 1) Write corrupt bytes to disk -> silently rebuilds and atomically overwrites with valid cache.
        std::fs::write(&cache_path, &flipped).expect("write corrupt cache");
        let (recovered, hit_corrupt) =
            CollisionWorld::load_or_build_cached_with_status(&cache_path, 0x1111, || world_a.clone());
        assert!(!hit_corrupt, "corrupt file must fall back to builder");
        assert_eq!(recovered, world_a);
        let (reloaded_a, hit_after_heal) =
            CollisionWorld::load_or_build_cached_with_status(&cache_path, 0x1111, || {
                panic!("healed cache must hit")
            });
        assert!(hit_after_heal);
        assert_eq!(reloaded_a, world_a);

        // 2) Stale fingerprint -> misses, rebuilds world_b, overwrites cache atomically, then hits on world_b.
        let (rebuilt_b, hit_stale) =
            CollisionWorld::load_or_build_cached_with_status(&cache_path, 0x2222, || world_b.clone());
        assert!(!hit_stale, "stale fingerprint must trigger rebuild");
        assert_eq!(rebuilt_b, world_b);
        let (reloaded_b, hit_b) =
            CollisionWorld::load_or_build_cached_with_status(&cache_path, 0x2222, || {
                panic!("updated cache must hit")
            });
        assert!(hit_b);
        assert_eq!(reloaded_b, world_b);

        // 3) Large-file (>= COLLISION_PARALLEL_FILE_LOAD_BYTES) parallel pipelined `load_cache_file` path:
        //    verify round-trip, stale fingerprint rejection, and payload bit-flip detection.
        let (rich_world, _) = build_synthetic_rich_world();
        let rich_path = dir.0.join("rich_world.owcbvh");
        let rich_fp = 0xCAFE_BABE_1234_5678u64;
        rich_world.save_cache_file(&rich_path, rich_fp).expect("save rich cache");
        let rich_len = std::fs::metadata(&rich_path).expect("rich metadata").len() as usize;
        assert!(
            rich_len >= COLLISION_PARALLEL_FILE_LOAD_BYTES,
            "synthetic rich world cache ({rich_len} B) must exercise parallel load_cache_file path"
        );
        let rich_loaded = CollisionWorld::load_cache_file(&rich_path, Some(rich_fp)).expect("parallel load");
        assert_eq!(rich_loaded, rich_world);
        assert_eq!(
            CollisionWorld::load_cache_file(&rich_path, Some(rich_fp ^ 1)),
            Err(CollisionCacheError::FingerprintMismatch {
                found: rich_fp,
                expected: rich_fp ^ 1,
            })
        );
        let mut rich_corrupt = std::fs::read(&rich_path).expect("read rich cache");
        let flip_at = rich_corrupt.len() / 2;
        rich_corrupt[flip_at] ^= 0x80;
        std::fs::write(&rich_path, &rich_corrupt).expect("write corrupt rich cache");
        assert!(matches!(
            CollisionWorld::load_cache_file(&rich_path, Some(rich_fp)),
            Err(CollisionCacheError::ChecksumMismatch { .. })
        ));
    }
}
