//! Owner: lane H-NAV. A **host stand-in** path query over the game's own navigation mesh (`ow_assets::navmesh`), and
//! the AI's movement seam answered with it (`ow_ai::awareness::actions::Locomotion`). It is not the game's
//! path-finder: `GBXNavMeshPathFinder.FindPathToLocation` and its path modifiers are natives whose rules are not read,
//! so every rule below is the host's own and **UNVERIFIED** as the game's. Parity needs a clean-room analyst lane.
//!
//! AI-assisted (Claude Code; completion: Codex / GPT-6.1 Sol). Decision: `docs/decisions/2026-11/2026-11-16-78-*`; format record
//! `docs/verification/NAVMESH_FORMAT.md`.
//!
//! **The query** ([`NavMap::find_path`]: a start, an end and a pawn radius, in uu, Z-up; no unit or axis change, the
//! mesh is in the game's frame like everything below `frame.rs`):
//! 1. *The run.* A mesh's triangles come in runs, one per path size (`StartIndex` to the next one's). The run used is
//!    the one with the smallest radius at or above the pawn's (it was built for a pawn that wide); none fits is
//!    [`NavError::NoRunFits`].
//! 2. *The triangles under the points* ([`NavMap::locate`]). The point's lookup cell (`Origin`, `CellSize`; the cell
//!    index is `y x XCells + x`, an oracle in decision 78), then the cell's triangles of the run whose plan (x, y)
//!    contains the point, then the highest floor at most [`STEP_UP`] above the point and at most the run's `Height`
//!    below it. A point on no triangle is [`NavError::OffMesh`]. Start and end on different meshes (levels) is
//!    `NotYet`: the cross-level links name meshes through `ConnectedMeshes`, which is not typed yet.
//! 3. *The search.* A* over the run's triangles, a triangle's neighbours being its `ConnectedPolys` inside the run
//!    (links into another run are not followed), step cost and estimate the distance between triangle centroids,
//!    ties broken by triangle index, so the same query gives the same path. No path is [`NavError::NoPath`].
//! 4. *The waypoints.* Start, triangle centroids, shared-edge midpoints, end. Each segment stays in one planar
//!    triangle; no planar shortcut across changing floor heights. Only neighbours sharing the slot's exact edge
//!    are followed. Unresolved geometric links and obstacle-bearing triangles are conservatively excluded.
//!    The query alone proves no collision clearance: call [`NavPath::check_collision`] before walking a route.
//!
//! **Movement seam** ([`NavLocomotion`]). The navigation handle declares no pawn, so the host registers each handle's
//! pawn and radius ([`NavLocomotion::register`]); an unregistered handle is `NotYet`. A path made is kept per pawn for
//! the host to follow ([`NavLocomotion::path_of`]); following it, and the latent natives, are the host AI lane's.

use std::cmp::{Ordering, Reverse};
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::f64::consts::{PI, TAU};
use std::fmt;
use std::rc::Rc;

use ow_ai::awareness::Vec3;
use ow_ai::awareness::actions::Locomotion;
use ow_assets::navmesh::{NONE, NavMesh};
use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64};
use ow_core::{DetMap, NotYet};
use ow_object::ids::ObjRef;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use crate::movement::geom::{V3, floor_index};

/// The record a `NotYet` of this module names.
pub const RECORD: &str =
    "docs/decisions/2026-11/2026-11-16-78-host-path-stand-in-over-the-navigation-mesh-h-nav.md";

/// How far above a point a floor may be and still count as under it, uu: the pawn's `MaxStepHeight` (35, read live,
/// `movement::mover::MovementParams::maya`). A host choice for the stand-in.
pub const STEP_UP: f64 = 35.0;

/// Maximum triangle expansions allowed in [`NavMap::find_path`] A* before aborting with
/// [`NavError::NoPath`] so malformed or huge meshes never stall or loop infinitely
/// (**UNVERIFIED** host safety bound; AI-assisted (Antigravity / Gemini 4 Neon Medium)).
pub const MAX_NAVMESH_ASTAR_EXPANSIONS: usize = 8192;

/// Which point a query could not place.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Start,
    End,
}

/// Why a query gave no path.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum NavError {
    /// Non-finite coordinates, or a non-positive/non-finite pawn dimension.
    InvalidInput,
    /// H4 cannot support the route: missing/mismatched floor or blocked pawn sweep.
    CollisionUnsupported(&'static str),
    /// No mesh has a run for a pawn this wide (the radius).
    NoRunFits(f64),
    /// The point is on no triangle of a fitting run.
    OffMesh(Which, V3),
    /// The two points are on the same mesh and run, but no chain of neighbours joins them.
    NoPath,
    /// What is not read or built yet (a path across meshes, an unregistered handle).
    NotYet(NotYet),
}

impl fmt::Display for NavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NavError::InvalidInput => f.write_str("invalid navigation input"),
            NavError::CollisionUnsupported(reason) => {
                write!(f, "route unsupported by H4 collision: {reason}")
            }
            NavError::NoRunFits(r) => write!(
                f,
                "no navigation mesh run fits a pawn of radius {}",
                ow_core::fmt::fmt_f(*r, 1)
            ),
            NavError::OffMesh(w, p) => write!(
                f,
                "the {} point ({} {} {}) is on no navigation triangle",
                if *w == Which::Start { "start" } else { "end" },
                ow_core::fmt::fmt_f(p[0], 1),
                ow_core::fmt::fmt_f(p[1], 1),
                ow_core::fmt::fmt_f(p[2], 1)
            ),
            NavError::NoPath => f.write_str("no path joins the two points on the navigation mesh"),
            NavError::NotYet(n) => write!(f, "{n}"),
        }
    }
}

impl std::error::Error for NavError {}

/// A path: the mesh and run it is on, the triangles it crosses and its waypoints on the floor.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct NavPath {
    /// Index of the mesh in the [`NavMap`].
    pub mesh: usize,
    /// The radius of the run used.
    pub run_radius: f64,
    pub triangles: Vec<u32>,
    /// From the start to the end, on the floor, uu.
    pub waypoints: Vec<V3>,
    /// The sum of the segments' lengths, uu.
    pub length: f64,
}

impl NavPath {
    /// Conservative headless H4 check, not a game-pathfinder or continuous floor proof. Samples floor support at
    /// most every 10 uu (within 1 uu in height, walkable normal Z >= 0.70), then sweeps the pawn just above it.
    /// Missing collision, start-solid and slopes needing a different cylinder lift are typed refusals.
    pub fn check_collision(
        &self,
        world: &crate::movement::CollisionWorld,
        radius: f64,
        half_height: f64,
    ) -> Result<(), NavError> {
        use crate::movement::collide::{SKIN, Shape};
        if !radius.is_finite()
            || radius <= 0.0
            || !half_height.is_finite()
            || half_height <= 0.0
            || radius > self.run_radius
            || self.waypoints.is_empty()
            || !self.waypoints.iter().flatten().all(|x| x.is_finite())
        {
            return Err(NavError::InvalidInput);
        }
        let ray = Shape::Cylinder {
            radius: 0.0,
            half_height: 0.0,
        };
        let pawn = Shape::Cylinder {
            radius,
            half_height,
        };
        let check_floor = |p: V3| {
            let hit = world.trace(&ray, [p[0], p[1], p[2] + 2.0], [p[0], p[1], p[2] - 2.0]);
            if !hit.blocked()
                || hit.start_solid
                || (hit.end[2] - p[2]).abs() > 1.0
                || hit.normal[2] < 0.70
            {
                Err(NavError::CollisionUnsupported(
                    "missing, non-walkable or mismatched floor",
                ))
            } else {
                Ok(())
            }
        };
        check_floor(self.waypoints[0])?;
        let first = self.waypoints[0];
        let standing = [first[0], first[1], first[2] + half_height + 2.0 * SKIN];
        let hit = world.trace(&pawn, standing, standing);
        if hit.blocked() || hit.start_solid {
            return Err(NavError::CollisionUnsupported(
                "blocked or start-solid pawn placement",
            ));
        }
        for w in self.waypoints.windows(2) {
            let steps = (dist(w[0], w[1]) / 10.0).ceil().max(1.0) as usize;
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                check_floor([
                    w[0][0] + (w[1][0] - w[0][0]) * t,
                    w[0][1] + (w[1][1] - w[0][1]) * t,
                    w[0][2] + (w[1][2] - w[0][2]) * t,
                ])?;
            }
            let lift = half_height + 2.0 * SKIN;
            let hit = world.trace(
                &pawn,
                [w[0][0], w[0][1], w[0][2] + lift],
                [w[1][0], w[1][1], w[1][2] + lift],
            );
            if hit.blocked() || hit.start_solid {
                return Err(NavError::CollisionUnsupported(
                    "blocked or start-solid pawn sweep",
                ));
            }
        }
        Ok(())
    }
}

/// A point placed on a mesh.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    pub mesh: usize,
    pub triangle: u32,
    /// The point at the triangle's floor height.
    pub on_floor: V3,
}

/// The meshes of a map (one per level that has one), each with a name for reports.
#[derive(Debug, Clone, PartialEq)]
pub struct NavMap {
    meshes: Vec<(String, NavMesh)>,
}

fn v(p: [f32; 3]) -> V3 {
    [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]
}

fn dist(a: V3, b: V3) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    sqrt_f64(d[0] * d[0] + d[1] * d[1] + d[2] * d[2])
}

/// The triangle's floor height under plan point (x, y), when the point is inside it (barycentric, a small tolerance).
fn floor_at(t: [V3; 3], x: f64, y: f64) -> Option<f64> {
    let [a, b, c] = t;
    let det = (b[1] - c[1]) * (a[0] - c[0]) + (c[0] - b[0]) * (a[1] - c[1]);
    if det.abs() < 1e-12 {
        return None;
    }
    let l1 = ((b[1] - c[1]) * (x - c[0]) + (c[0] - b[0]) * (y - c[1])) / det;
    let l2 = ((c[1] - a[1]) * (x - c[0]) + (a[0] - c[0]) * (y - c[1])) / det;
    let l3 = 1.0 - l1 - l2;
    let tol = -1e-6;
    (l1 >= tol && l2 >= tol && l3 >= tol).then(|| l1 * a[2] + l2 * b[2] + l3 * c[2])
}

/// An `f64` that orders with `total_cmp`, for the open set.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cost(f64);
impl Eq for Cost {}
impl PartialOrd for Cost {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Cost {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl NavMap {
    pub fn new(meshes: Vec<(String, NavMesh)>) -> NavMap {
        NavMap { meshes }
    }

    pub fn meshes(&self) -> &[(String, NavMesh)] {
        &self.meshes
    }

    /// The meshes of every level of `scene` (each `GBXNavMesh` export of each level, in level order then export
    /// order), read with `ow_assets::navmesh::read_navmesh` from the store the scene was loaded with. A mesh that does
    /// not read is left out and its error returned beside the map.
    pub fn from_scene(
        scene: &crate::scene::Scene,
        defs: &ow_defs::DefStore,
    ) -> (NavMap, Vec<String>) {
        let mut meshes = Vec::new();
        let mut problems = Vec::new();
        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            for index in 1..=i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX) {
                let is_mesh = pkg
                    .object(index)
                    .ok()
                    .filter(|o| o.class != 0)
                    .and_then(|o| pkg.object(o.class).ok())
                    .is_some_and(|c| c.name == "GBXNavMesh");
                if !is_mesh {
                    continue;
                }
                match ow_assets::navmesh::read_navmesh(pkg, index) {
                    Ok(m) => meshes.push((level.name.clone(), m)),
                    Err(e) => problems.push(format!("{} export {index}: {e}", level.name)),
                }
            }
        }
        (NavMap { meshes }, problems)
    }

    /// The triangle range and radius and height of the run of mesh `m` fit for `radius` (module documentation).
    fn run(&self, m: usize, radius: f64) -> Option<(usize, usize, f64, f64)> {
        let mesh = &self.meshes.get(m)?.1;
        let mut starts: Vec<(usize, f64, f64)> = mesh
            .path_sizes
            .iter()
            .filter_map(|s| {
                Some((
                    usize::try_from(s.start_index).ok()?,
                    f64::from(s.radius),
                    f64::from(s.height),
                ))
            })
            .collect();
        starts.sort_by(|a, b| a.0.cmp(&b.0));
        let mut best: Option<(usize, usize, f64, f64)> = None;
        for (i, &(start, r, h)) in starts.iter().enumerate() {
            let end = starts.get(i + 1).map_or(mesh.polys.len(), |n| n.0);
            if start < end
                && end <= mesh.polys.len()
                && r >= radius
                && h > 0.0
                && best.is_none_or(|b| r < b.2)
            {
                best = Some((start, end, r, h));
            }
        }
        best
    }

    fn corners(mesh: &NavMesh, t: usize) -> Option<[V3; 3]> {
        let p = mesh.polys.get(t)?;
        let mut out = [[0.0; 3]; 3];
        for (k, c) in out.iter_mut().enumerate() {
            *c = v(*mesh.vertices.get(usize::from(p.verts[k]))?);
        }
        Some(out)
    }

    /// Places `p` on the first mesh (in map order) with a fitting run and a triangle under it.
    pub fn locate(&self, p: V3, radius: f64) -> Option<Placed> {
        if !radius.is_finite() || radius <= 0.0 || !p.iter().all(|v| v.is_finite()) {
            return None;
        }
        (0..self.meshes.len()).find_map(|m| self.locate_on(m, p, radius))
    }

    fn locate_on(&self, m: usize, p: V3, radius: f64) -> Option<Placed> {
        let (lo, hi, _, height) = self.run(m, radius)?;
        let mesh = &self.meshes[m].1;
        let g = &mesh.lookup;
        let (x_cells, y_cells) = (
            usize::try_from(g.x_cells).ok()?,
            usize::try_from(g.y_cells).ok()?,
        );
        let cell_x = f64::from(g.cell_size[0]);
        let cell_y = f64::from(g.cell_size[1]);
        if !cell_x.is_finite() || cell_x <= 0.0 || !cell_y.is_finite() || cell_y <= 0.0 {
            return None;
        }
        let fx = (p[0] - f64::from(g.origin[0])) / cell_x;
        let fy = (p[1] - f64::from(g.origin[1])) / cell_y;
        if !(fx >= 0.0 && fy >= 0.0) || x_cells == 0 || y_cells == 0 {
            return None;
        }
        let (cx, cy) = (floor_index(fx, x_cells), floor_index(fy, y_cells));
        // A point exactly on the far edge belongs to the last cell; beyond it is off the grid.
        if fx > x_cells as f64 || fy > y_cells as f64 {
            return None;
        }
        let (cx, cy) = (cx.min(x_cells - 1), cy.min(y_cells - 1));
        let slot = *g
            .cell_indices
            .get(cy.checked_mul(x_cells)?.checked_add(cx)?)?;
        let cell = g.cells.get(usize::try_from(slot).ok()?)?;
        let mut best: Option<(f64, u32)> = None;
        for &t in cell {
            let ti = usize::from(t);
            if ti < lo || ti >= hi {
                continue;
            }
            let Some(z) = Self::corners(mesh, ti).and_then(|c| floor_at(c, p[0], p[1])) else {
                continue;
            };
            if z <= p[2] + STEP_UP && p[2] - z <= height && best.is_none_or(|b| z > b.0) {
                best = Some((z, u32::from(t)));
            }
        }
        best.map(|(z, t)| Placed {
            mesh: m,
            triangle: t,
            on_floor: [p[0], p[1], z],
        })
    }

    fn centroid(mesh: &NavMesh, t: usize) -> V3 {
        Self::corners(mesh, t).map_or([0.0; 3], |[a, b, c]| {
            [
                (a[0] + b[0] + c[0]) / 3.0,
                (a[1] + b[1] + c[1]) / 3.0,
                (a[2] + b[2] + c[2]) / 3.0,
            ]
        })
    }

    /// The portal from triangle `a` into its neighbour `b` (the shared edge's two vertices).
    fn portal(mesh: &NavMesh, a: usize, b: usize) -> Option<(V3, V3)> {
        let p = mesh.polys.get(a)?;
        let k = p
            .neighbours
            .iter()
            .position(|&n| usize::from(n) == b && n != NONE)?;
        let va = v(*mesh.vertices.get(usize::from(p.verts[k]))?);
        let vb = v(*mesh.vertices.get(usize::from(p.verts[(k + 1) % 3]))?);
        let other = mesh.polys.get(b)?;
        if p.verts[k] == p.verts[(k + 1) % 3]
            || !(0..3).any(|j| {
                let edge = [other.verts[j], other.verts[(j + 1) % 3]];
                edge == [p.verts[k], p.verts[(k + 1) % 3]]
                    || edge == [p.verts[(k + 1) % 3], p.verts[k]]
            })
        {
            return None;
        }
        Some((va, vb))
    }

    /// A path from `start` to `end` for a pawn of `radius` (module documentation).
    pub fn find_path(&self, start: V3, end: V3, radius: f64) -> Result<NavPath, NavError> {
        if !radius.is_finite()
            || radius <= 0.0
            || !start.iter().chain(end.iter()).all(|v| v.is_finite())
        {
            return Err(NavError::InvalidInput);
        }
        if (0..self.meshes.len()).all(|m| self.run(m, radius).is_none()) {
            return Err(NavError::NoRunFits(radius));
        }
        let s = self
            .locate(start, radius)
            .ok_or(NavError::OffMesh(Which::Start, start))?;
        let e = match self.locate_on(s.mesh, end, radius) {
            Some(e) => e,
            None => {
                return Err(match self.locate(end, radius) {
                    Some(_) => NavError::NotYet(NotYet::not_read(
                        "a path across navigation meshes (ConnectedMeshes is not typed)",
                        RECORD,
                    )),
                    None => NavError::OffMesh(Which::End, end),
                });
            }
        };
        let (lo, hi, run_radius, _) = self
            .run(s.mesh, radius)
            .ok_or(NavError::NoRunFits(radius))?;
        let mesh = &self.meshes[s.mesh].1;
        let triangles = Self::search(mesh, lo, hi, s.triangle as usize, e.triangle as usize)?;
        let waypoints = Self::floor_waypoints(mesh, &triangles, s.on_floor, e.on_floor)?;
        let length = waypoints.windows(2).map(|w| dist(w[0], w[1])).sum();
        Ok(NavPath {
            mesh: s.mesh,
            run_radius,
            triangles: triangles.iter().map(|&t| t as u32).collect(),
            waypoints,
            length,
        })
    }

    /// A* over the run's triangles (module documentation).
    fn search(
        mesh: &NavMesh,
        lo: usize,
        hi: usize,
        from: usize,
        to: usize,
    ) -> Result<Vec<usize>, NavError> {
        let usable = |t: usize| {
            let p = &mesh.polys[t];
            Self::corners(mesh, t).is_some_and(|c| {
                floor_at(c, Self::centroid(mesh, t)[0], Self::centroid(mesh, t)[1]).is_some()
            }) && (p.poly_data == NONE
                || mesh
                    .poly_data
                    .get(usize::from(p.poly_data))
                    .is_some_and(|d| d.obstacles.iter().all(|&o| o == NONE)))
        };
        if !usable(from) || !usable(to) {
            return Err(NavError::NotYet(NotYet::not_read(
                "degenerate or obstacle-bearing navigation triangle",
                RECORD,
            )));
        }
        let goal = Self::centroid(mesh, to);
        let n = hi - lo;
        let mut cost = vec![f64::INFINITY; n];
        let mut came = vec![usize::MAX; n];
        let mut closed = vec![false; n];
        let mut open = BinaryHeap::new();
        let mut expansions = 0usize;
        cost[from - lo] = 0.0;
        open.push(Reverse((
            Cost(dist(Self::centroid(mesh, from), goal)),
            from,
        )));
        while let Some(Reverse((_, t))) = open.pop() {
            if closed[t - lo] {
                continue;
            }
            closed[t - lo] = true;
            expansions += 1;
            if t == to {
                let mut path = vec![t];
                let mut at = t;
                let mut guard = 0usize;
                while at != from && guard < n {
                    let prev = came[at - lo];
                    if prev == usize::MAX || prev < lo || prev >= hi {
                        return Err(NavError::NoPath);
                    }
                    at = prev;
                    path.push(at);
                    guard += 1;
                }
                if at != from {
                    return Err(NavError::NoPath);
                }
                path.reverse();
                return Ok(path);
            }
            if expansions >= MAX_NAVMESH_ASTAR_EXPANSIONS {
                return Err(NavError::NoPath);
            }
            let here = Self::centroid(mesh, t);
            for &nb in &mesh.polys[t].neighbours {
                let u = usize::from(nb);
                if nb == NONE
                    || u < lo
                    || u >= hi
                    || closed[u - lo]
                    || !usable(u)
                    || Self::portal(mesh, t, u).is_none()
                {
                    continue;
                }
                let there = Self::centroid(mesh, u);
                let step_cost = dist(here, there);
                let h = dist(there, goal);
                if !step_cost.is_finite() || !h.is_finite() {
                    continue;
                }
                let c = cost[t - lo] + step_cost;
                let f = c + h;
                if c.is_finite() && f.is_finite() && c < cost[u - lo] {
                    cost[u - lo] = c;
                    came[u - lo] = t;
                    open.push(Reverse((Cost(f), u)));
                }
            }
        }
        Err(NavError::NoPath)
    }

    /// Each segment belongs to one triangle, including its floor height.
    fn floor_waypoints(
        mesh: &NavMesh,
        corridor: &[usize],
        start: V3,
        end: V3,
    ) -> Result<Vec<V3>, NavError> {
        let mut out = vec![start];
        for (i, &t) in corridor.iter().enumerate() {
            out.push(Self::centroid(mesh, t));
            if let Some(&next) = corridor.get(i + 1) {
                let (a, b) = Self::portal(mesh, t, next).ok_or_else(|| {
                    NavError::NotYet(NotYet::not_read(
                        "navigation link without a shared edge",
                        RECORD,
                    ))
                })?;
                out.push([
                    (a[0] + b[0]) / 2.0,
                    (a[1] + b[1]) / 2.0,
                    (a[2] + b[2]) / 2.0,
                ]);
            }
        }
        out.push(end);
        out.dedup();
        Ok(out)
    }
}

/// The AI's movement seam answered with [`NavMap`] (module documentation).
pub struct NavLocomotion {
    map: Rc<NavMap>,
    /// Handle to (pawn, radius), registered by the host.
    handles: DetMap<ObjRef, (ObjRef, f64)>,
    /// The pawn's last path, its destination, and the stance byte last asked for.
    paths: DetMap<ObjRef, NavPath>,
    speeds: DetMap<ObjRef, u8>,
    /// Monotonic per-pawn route revision counter, incremented whenever a pawn's path is set, replaced, or cleared.
    generations: DetMap<ObjRef, u64>,
}

/// How near the path's end the pawn must be to have arrived: within the run's radius in plan and the run's height
/// vertically. A host choice.
pub(crate) fn arrived(path: &NavPath, at: V3) -> bool {
    let Some(end) = path.waypoints.last() else {
        return false;
    };
    let (dx, dy) = (at[0] - end[0], at[1] - end[1]);
    let plan = sqrt_f64(dx * dx + dy * dy);
    plan <= path.run_radius && (at[2] - end[2]).abs() <= 220.0
}

impl NavLocomotion {
    pub fn new(map: Rc<NavMap>) -> NavLocomotion {
        NavLocomotion {
            map,
            handles: DetMap::new(),
            paths: DetMap::new(),
            speeds: DetMap::new(),
            generations: DetMap::new(),
        }
    }

    /// The navigation map backing this movement seam.
    pub fn nav_map(&self) -> &Rc<NavMap> {
        &self.map
    }

    /// Says that navigation handle `handle` moves `pawn`, a pawn of collision radius `radius` uu.
    pub fn register(&mut self, handle: ObjRef, pawn: ObjRef, radius: f64) {
        self.handles.insert(handle, (pawn, radius));
    }

    /// Removes `handle`'s registration. If no other handle maps to that pawn, its stored path and stance are cleared.
    pub fn unregister(&mut self, handle: ObjRef) -> Option<(ObjRef, f64)> {
        let removed = self.handles.remove(&handle)?;
        let (pawn, _) = removed;
        if !self.handles.values().any(|(p, _)| *p == pawn) {
            if self.paths.remove(&pawn).is_some() {
                self.bump_generation(pawn);
            }
            self.speeds.remove(&pawn);
        }
        Some(removed)
    }

    /// Removes every handle registered for `pawn`, along with its stored path and stance.
    pub fn unregister_pawn(&mut self, pawn: ObjRef) -> bool {
        let handles: Vec<ObjRef> = self
            .handles
            .iter()
            .filter_map(|(&h, &(p, _))| (p == pawn).then_some(h))
            .collect();
        let had_any = !handles.is_empty()
            || self.paths.contains_key(&pawn)
            || self.speeds.contains_key(&pawn);
        for h in handles {
            self.handles.remove(&h);
        }
        if self.paths.remove(&pawn).is_some() {
            self.bump_generation(pawn);
        }
        self.speeds.remove(&pawn);
        had_any
    }

    /// Unique registered `(pawn, radius)` pairs in deterministic `ObjRef` order.
    pub fn registered_pawns(&self) -> Vec<(ObjRef, f64)> {
        let mut by_pawn: DetMap<ObjRef, f64> = DetMap::new();
        for &(pawn, radius) in self.handles.values() {
            by_pawn.entry(pawn).or_insert(radius);
        }
        by_pawn.into_iter().collect()
    }

    /// Stores a host-computed path directly for `pawn` and bumps its route generation.
    pub fn set_path(&mut self, pawn: ObjRef, path: NavPath) {
        self.paths.insert(pawn, path);
        self.bump_generation(pawn);
    }

    /// Clears `pawn`'s active path (without requiring a navigation handle). Returns whether a path was present.
    pub fn clear_pawn_path(&mut self, pawn: ObjRef) -> bool {
        let removed = self.paths.remove(&pawn).is_some();
        if removed {
            self.bump_generation(pawn);
        }
        removed
    }

    /// Monotonic route revision counter for `pawn` (0 before any path was set or cleared).
    pub fn path_generation(&self, pawn: ObjRef) -> u64 {
        self.generations.get(&pawn).copied().unwrap_or(0)
    }

    fn bump_generation(&mut self, pawn: ObjRef) {
        let entry = self.generations.entry(pawn).or_insert(0);
        *entry = entry.wrapping_add(1);
    }

    /// The pawn's current path, for the host to follow.
    pub fn path_of(&self, pawn: ObjRef) -> Option<&NavPath> {
        self.paths.get(&pawn)
    }

    /// The stance byte last set for the pawn.
    pub fn speed_of(&self, pawn: ObjRef) -> Option<u8> {
        self.speeds.get(&pawn).copied()
    }

    fn radius_of(&self, pawn: ObjRef) -> Result<f64, VmError> {
        self.handles
            .values()
            .find(|(p, _)| *p == pawn)
            .map(|(_, r)| *r)
            .ok_or_else(|| {
                unregistered("the radius of a pawn no navigation handle was registered for")
            })
    }
}

fn unregistered(what: &'static str) -> VmError {
    NotYet::layer_absent(
        what,
        "the host's registration (nav::NavLocomotion::register)",
        RECORD,
    )
    .into()
}

/// The pawn's `Location`, from the VM's heap.
fn location(vm: &mut Vm, pawn: ObjRef) -> Result<V3, VmError> {
    use ow_combat::hit::access::{field, get, number};
    let missing = |what: String| VmError::Script {
        function: "nav".to_string(),
        message: what,
    };
    let loc = get(vm, pawn, "Location")?
        .ok_or_else(|| missing("the pawn declares no Location".to_string()))?;
    let mut out = [0.0; 3];
    for (slot, n) in out.iter_mut().zip(["X", "Y", "Z"]) {
        *slot = field(vm, &loc, n)
            .map(|x| number(&x))
            .ok_or_else(|| missing(format!("the pawn's Location has no {n}")))?;
    }
    Ok(out)
}

impl Locomotion for NavLocomotion {
    fn create_path(&mut self, vm: &mut Vm, handle: ObjRef, dest: Vec3) -> Result<bool, VmError> {
        host_only(vm)?;
        let &(pawn, radius) = self
            .handles
            .get(&handle)
            .ok_or_else(|| unregistered("the pawn of a navigation handle"))?;
        if self.paths.remove(&pawn).is_some() {
            self.bump_generation(pawn);
        }
        let from = location(vm, pawn)?;
        match self.map.find_path(from, v(dest), radius) {
            Ok(path) => {
                self.paths.insert(pawn, path);
                self.bump_generation(pawn);
                Ok(true)
            }
            Err(NavError::NotYet(n)) => Err(n.into()),
            Err(_) => {
                if self.paths.remove(&pawn).is_some() {
                    self.bump_generation(pawn);
                }
                Ok(false)
            }
        }
    }

    fn clear_path(&mut self, vm: &mut Vm, handle: ObjRef, _stop: bool) -> Result<bool, VmError> {
        host_only(vm)?;
        let &(pawn, _) = self
            .handles
            .get(&handle)
            .ok_or_else(|| unregistered("the pawn of a navigation handle"))?;
        let removed = self.paths.remove(&pawn).is_some();
        if removed {
            self.bump_generation(pawn);
        }
        Ok(removed)
    }

    fn path_is_valid(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<bool, VmError> {
        host_only(vm)?;
        Ok(self.paths.contains_key(&pawn))
    }

    fn invalidate_path(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<(), VmError> {
        host_only(vm)?;
        if self.paths.remove(&pawn).is_some() {
            self.bump_generation(pawn);
        }
        Ok(())
    }

    fn reached_destination(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<bool, VmError> {
        host_only(vm)?;
        let Some(path) = self.paths.get(&pawn) else {
            return Ok(false);
        };
        let at = location(vm, pawn)?;
        // The pawn's location is its centre; the path is on the floor: compare the pawn's floor point.
        let Some(placed) = self.map.locate_on(path.mesh, at, path.run_radius) else {
            return Ok(false);
        };
        Ok(arrived(path, placed.on_floor))
    }

    fn can_move_to(&mut self, vm: &mut Vm, pawn: ObjRef, goal: Vec3) -> Result<bool, VmError> {
        host_only(vm)?;
        let radius = self.radius_of(pawn)?;
        let from = location(vm, pawn)?;
        match self.map.find_path(from, v(goal), radius) {
            Ok(_) => Ok(true),
            Err(NavError::NotYet(n)) => Err(n.into()),
            Err(_) => Ok(false),
        }
    }

    fn set_movement_speed(&mut self, vm: &mut Vm, pawn: ObjRef, speed: u8) -> Result<(), VmError> {
        host_only(vm)?;
        self.speeds.insert(pawn, speed);
        Ok(())
    }

    fn nearest_on_navmesh(&mut self, vm: &mut Vm, pawn: ObjRef) -> Result<Option<Vec3>, VmError> {
        host_only(vm)?;
        let radius = self.radius_of(pawn)?;
        let at = location(vm, pawn)?;
        Ok(self.map.locate(at, radius).map(|p| {
            [
                p.on_floor[0] as f32,
                p.on_floor[1] as f32,
                p.on_floor[2] as f32,
            ]
        }))
    }
}

fn host_only(vm: &Vm) -> Result<(), VmError> {
    if vm.parity == ow_core::ParityMode::Reference {
        return Err(NotYet::not_read(
            "HOST STAND-IN navigation cannot answer Reference movement",
            RECORD,
        )
        .into());
    }
    Ok(())
}

// =================================================================================================
// Wave 3 (W3-NAV-STATS-VEHICLES): Sanctuary Citizen Patrol Loops & Enemy Pathing Smoothing
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// All stroll speeds, yaw turn rates, dwell clamps, stair/terrain Z-step bounds, and local
// separation margins below are clean-room host stand-ins awaiting live bl-sdk calibration.
// =================================================================================================

/// Maximum delta time (seconds) accepted by patrol and path-smoothing helpers so frame hitches
/// never teleport pawns or blow up steering math (`UNVERIFIED`).
pub const MAX_PATROL_DT_SEC: f64 = 0.25;

/// Default planar arrival radius (uu) around a patrol waypoint (`UNVERIFIED`).
pub const DEFAULT_PATROL_ARRIVAL_RADIUS_UU: f64 = 48.0;

/// Default citizen stroll speed in uu/s for Sanctuary patrol loops (`UNVERIFIED`).
pub const DEFAULT_PATROL_WALK_SPEED_UU: f64 = 165.0;

/// Default maximum smooth yaw turn rate in rad/s, preventing instant 180-degree snaps (`UNVERIFIED`).
pub const DEFAULT_PATROL_TURN_RATE_RAD_PER_SEC: f64 = 3.6;

/// Default bounded step-down distance (uu) for stairs and sloped snow ridges (`UNVERIFIED`).
pub const DEFAULT_MAX_STEP_DOWN_UU: f64 = 45.0;

/// Default maximum vertical Z smoothing speed in uu/s (`UNVERIFIED`).
pub const DEFAULT_MAX_Z_SPEED_UU: f64 = 180.0;

/// Upper bound (seconds) on per-node idle dwell duration (`UNVERIFIED`).
pub const MAX_PATROL_DWELL_SEC: f64 = 300.0;

/// Golden angle (radians) used as a deterministic zero-distance separation tie-breaker (`UNVERIFIED`).
const SEPARATION_TIE_BREAK_ANGLE_RAD: f64 = 2.399_963_229_728_653;

fn sanitize_patrol_dt(dt_sec: f64) -> f64 {
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        0.0
    } else {
        dt_sec.min(MAX_PATROL_DT_SEC)
    }
}

fn sanitize_v3(p: V3, fallback: V3) -> V3 {
    [
        if p[0].is_finite() { p[0] } else { fallback[0] },
        if p[1].is_finite() { p[1] } else { fallback[1] },
        if p[2].is_finite() { p[2] } else { fallback[2] },
    ]
}

fn sanitize_non_neg(v: f64, fallback: f64, max: f64) -> f64 {
    if v.is_finite() && v >= 0.0 {
        v.min(max)
    } else {
        fallback
    }
}

fn sanitize_pos(v: f64, fallback: f64, max: f64) -> f64 {
    if v.is_finite() && v > 0.0 {
        v.min(max)
    } else {
        fallback
    }
}

/// Wraps a finite yaw angle in radians into `(-PI, PI]`; non-finite inputs map to `0.0` (`UNVERIFIED`).
pub fn wrap_yaw_rad(rad: f64) -> f64 {
    if !rad.is_finite() {
        return 0.0;
    }
    let shifted = (rad + PI).rem_euclid(TAU) - PI;
    if shifted <= -PI {
        PI
    } else {
        shifted
    }
}

/// Returns the shortest signed yaw delta in `(-PI, PI]` from `from_yaw` to `to_yaw`.
/// Non-finite inputs return `0.0` (`UNVERIFIED`).
pub fn shortest_yaw_delta_rad(from_yaw: f64, to_yaw: f64) -> f64 {
    if !from_yaw.is_finite() || !to_yaw.is_finite() {
        return 0.0;
    }
    wrap_yaw_rad(wrap_yaw_rad(to_yaw) - wrap_yaw_rad(from_yaw))
}

/// Smoothly rotates `current_yaw` toward `target_yaw` at most `max_turn_rate_rad_per_sec * dt_sec`
/// radians, avoiding instant 180-degree snaps (`UNVERIFIED` host stand-in).
pub fn smooth_steer_yaw(
    current_yaw: f64,
    target_yaw: f64,
    max_turn_rate_rad_per_sec: f64,
    dt_sec: f64,
) -> f64 {
    let cur = wrap_yaw_rad(current_yaw);
    if !target_yaw.is_finite() {
        return cur;
    }
    let dt = sanitize_patrol_dt(dt_sec);
    if dt <= 0.0 || !max_turn_rate_rad_per_sec.is_finite() || max_turn_rate_rad_per_sec <= 0.0 {
        return cur;
    }
    let max_step = (max_turn_rate_rad_per_sec * dt).min(PI * 0.95);
    let delta = shortest_yaw_delta_rad(cur, target_yaw);
    let clamped = delta.clamp(-max_step, max_step);
    wrap_yaw_rad(cur + clamped)
}

/// Clamps a vertical terrain/stair Z transition from `current_z` toward `target_z` within bounded
/// step-up, step-down, and vertical rate limits (`UNVERIFIED` host stand-in).
///
/// Prevents pawns climbing Sanctuary stairs or Southern Shelf snow ridges from teleporting
/// vertically when floor probes jitter or encounter steep ledges.
pub fn clamp_terrain_z_step(
    current_z: f64,
    target_z: f64,
    max_step_up_uu: f64,
    max_step_down_uu: f64,
    max_z_speed_uu: f64,
    dt_sec: f64,
) -> f64 {
    let cur = if current_z.is_finite() {
        current_z
    } else if target_z.is_finite() {
        target_z
    } else {
        0.0
    };
    if !target_z.is_finite() {
        return cur;
    }
    let dt = sanitize_patrol_dt(dt_sec);
    if dt <= 0.0 {
        return cur;
    }
    let up_cap = sanitize_non_neg(max_step_up_uu, STEP_UP, 512.0);
    let down_cap = sanitize_non_neg(max_step_down_uu, DEFAULT_MAX_STEP_DOWN_UU, 512.0);
    let speed_cap = sanitize_non_neg(max_z_speed_uu, DEFAULT_MAX_Z_SPEED_UU, 2000.0);

    let desired_delta = (target_z - cur).clamp(-down_cap, up_cap);
    let rate_limit = speed_cap * dt;
    cur + desired_delta.clamp(-rate_limit, rate_limit)
}

/// Neighbor pawn descriptor for planar local separation (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeparationAgent {
    pub position: V3,
    pub radius_uu: f64,
}

impl SeparationAgent {
    pub fn new(position: V3, radius_uu: f64) -> Self {
        Self {
            position: sanitize_v3(position, [0.0; 3]),
            radius_uu: sanitize_pos(radius_uu, 24.0, 500.0),
        }
    }
}

/// Tuning parameters for planar local crowd separation (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeparationConfig {
    /// Extra planar buffer (uu) added beyond `self_radius + neighbor_radius`.
    pub personal_space_margin_uu: f64,
    /// Ignore neighbors separated vertically by more than this height (uu), e.g. different floors.
    pub max_vertical_delta_uu: f64,
    /// Repulsion velocity scale (uu/s) at full overlap.
    pub strength_uu_per_sec: f64,
    /// Hard cap (uu/s) on the total separation velocity impulse.
    pub max_impulse_uu_per_sec: f64,
}

impl Default for SeparationConfig {
    fn default() -> Self {
        Self {
            personal_space_margin_uu: 18.0,
            max_vertical_delta_uu: 110.0,
            strength_uu_per_sec: 260.0,
            max_impulse_uu_per_sec: 320.0,
        }
    }
}

/// Computes a bounded planar `(vx, vy)` local separation impulse (uu/s) pushing a pawn away from
/// overlapping nearby pawns (Bullymong packs, Marauders, or Sanctuary citizens) so they do not
/// stack on top of each other (`UNVERIFIED` host stand-in).
///
/// Non-finite inputs are ignored safely; exact zero-distance overlaps use a deterministic angular
/// tie-breaker rather than dividing by zero.
pub fn compute_local_separation_xy(
    self_pos: V3,
    self_radius_uu: f64,
    neighbors: &[SeparationAgent],
    cfg: &SeparationConfig,
) -> [f64; 2] {
    if !self_pos.iter().all(|v| v.is_finite()) {
        return [0.0, 0.0];
    }
    let self_r = sanitize_pos(self_radius_uu, 24.0, 500.0);
    let margin = sanitize_non_neg(cfg.personal_space_margin_uu, 18.0, 500.0);
    let max_dz = sanitize_pos(cfg.max_vertical_delta_uu, 110.0, 2000.0);
    let strength = sanitize_non_neg(cfg.strength_uu_per_sec, 260.0, 4000.0);
    let max_impulse = sanitize_non_neg(cfg.max_impulse_uu_per_sec, 320.0, 4000.0);
    if strength <= 0.0 || max_impulse <= 0.0 {
        return [0.0, 0.0];
    }

    let mut acc_x = 0.0;
    let mut acc_y = 0.0;

    for (idx, neighbor) in neighbors.iter().enumerate() {
        if !neighbor.position.iter().all(|v| v.is_finite()) {
            continue;
        }
        let dz = (self_pos[2] - neighbor.position[2]).abs();
        if dz > max_dz {
            continue;
        }
        let nb_r = sanitize_pos(neighbor.radius_uu, 24.0, 500.0);
        let min_sep = self_r + nb_r + margin;
        if min_sep <= 0.0 {
            continue;
        }
        let dx = self_pos[0] - neighbor.position[0];
        let dy = self_pos[1] - neighbor.position[1];
        let dist_sq = dx * dx + dy * dy;
        if !dist_sq.is_finite() || dist_sq >= min_sep * min_sep {
            continue;
        }
        if dist_sq <= 1e-10 {
            // Deterministic unit separation vector when two pawns share exact coordinates.
            let angle = (idx as f64 + 1.0) * SEPARATION_TIE_BREAK_ANGLE_RAD;
            acc_x += cos_f64(angle) * strength;
            acc_y += sin_f64(angle) * strength;
        } else {
            let d = sqrt_f64(dist_sq);
            let weight = (1.0 - d / min_sep).clamp(0.0, 1.0);
            acc_x += (dx / d) * weight * strength;
            acc_y += (dy / d) * weight * strength;
        }
    }

    let mag_sq = acc_x * acc_x + acc_y * acc_y;
    if !mag_sq.is_finite() || mag_sq <= 1e-12 {
        return [0.0, 0.0];
    }
    let mag = sqrt_f64(mag_sq);
    if mag > max_impulse {
        let scale = max_impulse / mag;
        [acc_x * scale, acc_y * scale]
    } else {
        [acc_x, acc_y]
    }
}

/// One node in a citizen or guard patrol route (e.g. Sanctuary `WillowAIMoveNode` loop; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatrolNode {
    pub position: V3,
    /// Idle pause duration at this node in seconds (`0.0` = pass straight through).
    pub dwell_sec: f64,
    /// Planar arrival tolerance in uu.
    pub arrival_radius_uu: f64,
}

impl PatrolNode {
    /// Creates a patrol node with sanitized coordinates and dwell time.
    pub fn new(position: V3, dwell_sec: f64) -> Self {
        Self {
            position: sanitize_v3(position, [0.0; 3]),
            dwell_sec: sanitize_non_neg(dwell_sec, 0.0, MAX_PATROL_DWELL_SEC),
            arrival_radius_uu: DEFAULT_PATROL_ARRIVAL_RADIUS_UU,
        }
    }

    /// Overrides the planar arrival radius (clamped to positive finite bounds).
    pub fn with_arrival_radius(mut self, radius_uu: f64) -> Self {
        self.arrival_radius_uu = sanitize_pos(radius_uu, DEFAULT_PATROL_ARRIVAL_RADIUS_UU, 512.0);
        self
    }
}

/// Configuration for [`PatrolLoopState::step`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatrolLoopConfig {
    /// Nominal horizontal walk speed in uu/s.
    pub walk_speed_uu: f64,
    /// Maximum yaw angular velocity in rad/s.
    pub max_turn_rate_rad_per_sec: f64,
    /// Maximum bounded stair/terrain step-up in uu.
    pub max_step_up_uu: f64,
    /// Maximum bounded stair/terrain step-down in uu.
    pub max_step_down_uu: f64,
    /// Maximum vertical Z smoothing speed in uu/s.
    pub max_z_speed_uu: f64,
    /// When `true`, wraps from the final node back to node `0` indefinitely.
    pub closed_loop: bool,
    /// Minimum forward speed multiplier (`0.0..=1.0`) while turning sharply toward the next node.
    pub min_speed_turn_scale: f64,
}

impl Default for PatrolLoopConfig {
    fn default() -> Self {
        Self {
            walk_speed_uu: DEFAULT_PATROL_WALK_SPEED_UU,
            max_turn_rate_rad_per_sec: DEFAULT_PATROL_TURN_RATE_RAD_PER_SEC,
            max_step_up_uu: STEP_UP,
            max_step_down_uu: DEFAULT_MAX_STEP_DOWN_UU,
            max_z_speed_uu: DEFAULT_MAX_Z_SPEED_UU,
            closed_loop: true,
            min_speed_turn_scale: 0.25,
        }
    }
}

/// Outcome of one [`PatrolLoopState::step`] tick (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatrolStepResult {
    pub position: V3,
    pub yaw_rad: f64,
    pub velocity_xy: [f64; 2],
    /// Index of the patrol node reached on this tick, if any.
    pub arrived_node: Option<usize>,
    /// Whether the pawn is currently pausing for an idle dwell at a node.
    pub is_dwelling: bool,
    /// Completed closed-loop laps so far.
    pub laps_completed: u64,
}

/// Stateful runner for closed (or open) waypoint patrol loops with idle node dwells, smooth yaw
/// steering, bounded terrain Z-step clamping, and local separation (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct PatrolLoopState {
    nodes: Vec<PatrolNode>,
    pub current_index: usize,
    pub position: V3,
    pub yaw_rad: f64,
    pub dwell_remaining_sec: f64,
    pub is_dwelling: bool,
    pub laps_completed: u64,
}

impl PatrolLoopState {
    /// Builds a patrol loop from `nodes`, discarding any node with non-finite coordinates and
    /// sanitizing initial pose.
    pub fn new(nodes: Vec<PatrolNode>, start_position: V3, start_yaw_rad: f64) -> Self {
        let clean_nodes: Vec<PatrolNode> = nodes
            .into_iter()
            .filter(|n| n.position.iter().all(|c| c.is_finite()))
            .map(|n| PatrolNode {
                position: n.position,
                dwell_sec: sanitize_non_neg(n.dwell_sec, 0.0, MAX_PATROL_DWELL_SEC),
                arrival_radius_uu: sanitize_pos(
                    n.arrival_radius_uu,
                    DEFAULT_PATROL_ARRIVAL_RADIUS_UU,
                    512.0,
                ),
            })
            .collect();
        let fallback_pos = clean_nodes.first().map_or([0.0; 3], |n| n.position);
        Self {
            nodes: clean_nodes,
            current_index: 0,
            position: sanitize_v3(start_position, fallback_pos),
            yaw_rad: wrap_yaw_rad(start_yaw_rad),
            dwell_remaining_sec: 0.0,
            is_dwelling: false,
            laps_completed: 0,
        }
    }

    /// Number of valid finite nodes in this patrol loop.
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    /// Returns the patrol node currently being approached or dwelt at.
    pub fn target_node(&self) -> Option<&PatrolNode> {
        self.nodes.get(self.current_index)
    }

    /// Advances the patrol pawn by `dt_sec`, applying smooth yaw steering, optional node dwell,
    /// planar separation impulse, and bounded Z-step clamping (`UNVERIFIED`).
    pub fn step(
        &mut self,
        cfg: &PatrolLoopConfig,
        target_ground_z: Option<f64>,
        separation_xy: [f64; 2],
        dt_sec: f64,
    ) -> PatrolStepResult {
        self.sanitize_state();
        let dt = sanitize_patrol_dt(dt_sec);
        let Some(&node) = self.nodes.get(self.current_index) else {
            return PatrolStepResult {
                position: self.position,
                yaw_rad: self.yaw_rad,
                velocity_xy: [0.0, 0.0],
                arrived_node: None,
                is_dwelling: false,
                laps_completed: self.laps_completed,
            };
        };

        let ground_z = target_ground_z
            .filter(|z| z.is_finite())
            .unwrap_or(node.position[2]);

        if dt <= 0.0 {
            return PatrolStepResult {
                position: self.position,
                yaw_rad: self.yaw_rad,
                velocity_xy: [0.0, 0.0],
                arrived_node: None,
                is_dwelling: self.is_dwelling,
                laps_completed: self.laps_completed,
            };
        }

        // Idle pause dwell at current patrol node.
        if self.is_dwelling {
            self.dwell_remaining_sec = (self.dwell_remaining_sec - dt).max(0.0);
            self.position[2] = clamp_terrain_z_step(
                self.position[2],
                ground_z,
                cfg.max_step_up_uu,
                cfg.max_step_down_uu,
                cfg.max_z_speed_uu,
                dt,
            );
            if self.dwell_remaining_sec <= 0.0 {
                self.is_dwelling = false;
                self.advance_node_index(cfg.closed_loop);
            }
            return PatrolStepResult {
                position: self.position,
                yaw_rad: self.yaw_rad,
                velocity_xy: [0.0, 0.0],
                arrived_node: None,
                is_dwelling: self.is_dwelling,
                laps_completed: self.laps_completed,
            };
        }

        let dx = node.position[0] - self.position[0];
        let dy = node.position[1] - self.position[1];
        let dist_sq = dx * dx + dy * dy;
        let planar_dist = if dist_sq.is_finite() && dist_sq > 0.0 {
            sqrt_f64(dist_sq)
        } else {
            0.0
        };

        let arrival_r = sanitize_pos(node.arrival_radius_uu, DEFAULT_PATROL_ARRIVAL_RADIUS_UU, 512.0);
        if planar_dist <= arrival_r {
            let reached = self.current_index;
            self.position[2] = clamp_terrain_z_step(
                self.position[2],
                ground_z,
                cfg.max_step_up_uu,
                cfg.max_step_down_uu,
                cfg.max_z_speed_uu,
                dt,
            );
            if node.dwell_sec > 0.0 {
                self.is_dwelling = true;
                self.dwell_remaining_sec = node.dwell_sec;
            } else {
                self.advance_node_index(cfg.closed_loop);
            }
            return PatrolStepResult {
                position: self.position,
                yaw_rad: self.yaw_rad,
                velocity_xy: [0.0, 0.0],
                arrived_node: Some(reached),
                is_dwelling: self.is_dwelling,
                laps_completed: self.laps_completed,
            };
        }

        let desired_yaw = atan2_f64(dy, dx);
        let turn_rate = sanitize_pos(
            cfg.max_turn_rate_rad_per_sec,
            DEFAULT_PATROL_TURN_RATE_RAD_PER_SEC,
            24.0,
        );
        self.yaw_rad = smooth_steer_yaw(self.yaw_rad, desired_yaw, turn_rate, dt);

        let walk_speed = sanitize_non_neg(cfg.walk_speed_uu, DEFAULT_PATROL_WALK_SPEED_UU, 2000.0);
        let min_turn_scale = sanitize_non_neg(cfg.min_speed_turn_scale, 0.25, 1.0);
        let heading_err = shortest_yaw_delta_rad(self.yaw_rad, desired_yaw).abs();
        let alignment = (1.0 - heading_err / PI).clamp(min_turn_scale, 1.0);
        let eff_speed = (walk_speed * alignment).min(planar_dist / dt);

        let sep_x = if separation_xy[0].is_finite() {
            separation_xy[0].clamp(-2000.0, 2000.0)
        } else {
            0.0
        };
        let sep_y = if separation_xy[1].is_finite() {
            separation_xy[1].clamp(-2000.0, 2000.0)
        } else {
            0.0
        };

        let vx = cos_f64(self.yaw_rad) * eff_speed + sep_x;
        let vy = sin_f64(self.yaw_rad) * eff_speed + sep_y;

        self.position[0] += vx * dt;
        self.position[1] += vy * dt;
        self.position[2] = clamp_terrain_z_step(
            self.position[2],
            ground_z,
            cfg.max_step_up_uu,
            cfg.max_step_down_uu,
            cfg.max_z_speed_uu,
            dt,
        );

        PatrolStepResult {
            position: self.position,
            yaw_rad: self.yaw_rad,
            velocity_xy: [vx, vy],
            arrived_node: None,
            is_dwelling: false,
            laps_completed: self.laps_completed,
        }
    }

    fn advance_node_index(&mut self, closed_loop: bool) {
        if self.nodes.is_empty() {
            self.current_index = 0;
            return;
        }
        let next = self.current_index + 1;
        if next >= self.nodes.len() {
            if closed_loop {
                self.current_index = 0;
                self.laps_completed = self.laps_completed.saturating_add(1);
            } else {
                self.current_index = self.nodes.len() - 1;
            }
        } else {
            self.current_index = next;
        }
    }

    fn sanitize_state(&mut self) {
        let fallback = self.nodes.first().map_or([0.0; 3], |n| n.position);
        self.position = sanitize_v3(self.position, fallback);
        self.yaw_rad = wrap_yaw_rad(self.yaw_rad);
        self.dwell_remaining_sec = sanitize_non_neg(
            self.dwell_remaining_sec,
            0.0,
            MAX_PATROL_DWELL_SEC,
        );
        if self.nodes.is_empty() {
            self.current_index = 0;
            self.is_dwelling = false;
        } else if self.current_index >= self.nodes.len() {
            self.current_index %= self.nodes.len();
        }
    }
}

/// Inputs for one smoothed enemy pathing tick (e.g. Southern Shelf Bullymongs and Marauders
/// navigating uneven snow/ice terrain without stacking or snapping; `UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmoothedPathStepInput<'a> {
    pub position: V3,
    pub yaw_rad: f64,
    pub target_waypoint: V3,
    pub target_ground_z: Option<f64>,
    pub move_speed_uu: f64,
    pub max_turn_rate_rad_per_sec: f64,
    pub max_step_up_uu: f64,
    pub max_step_down_uu: f64,
    pub max_z_speed_uu: f64,
    pub self_radius_uu: f64,
    pub neighbors: &'a [SeparationAgent],
    pub separation_cfg: SeparationConfig,
    pub dt_sec: f64,
}

/// Output pose and planar velocity produced by [`step_smoothed_path_motion`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SmoothedPathStepOutput {
    pub position: V3,
    pub yaw_rad: f64,
    pub velocity_xy: [f64; 2],
    pub separation_xy: [f64; 2],
    pub planar_distance_remaining: f64,
}

/// Advances an enemy pawn one step toward `target_waypoint` with smooth yaw steering, local
/// crowd separation impulse, and bounded terrain/stair Z-step clamping (`UNVERIFIED` host stand-in).
pub fn step_smoothed_path_motion(input: &SmoothedPathStepInput<'_>) -> SmoothedPathStepOutput {
    let pos = sanitize_v3(input.position, [0.0; 3]);
    let target = sanitize_v3(input.target_waypoint, pos);
    let yaw = wrap_yaw_rad(input.yaw_rad);
    let dt = sanitize_patrol_dt(input.dt_sec);

    let dx = target[0] - pos[0];
    let dy = target[1] - pos[1];
    let dist_sq = dx * dx + dy * dy;
    let planar_dist = if dist_sq.is_finite() && dist_sq > 0.0 {
        sqrt_f64(dist_sq)
    } else {
        0.0
    };

    let sep = compute_local_separation_xy(
        pos,
        input.self_radius_uu,
        input.neighbors,
        &input.separation_cfg,
    );

    if dt <= 0.0 {
        return SmoothedPathStepOutput {
            position: pos,
            yaw_rad: yaw,
            velocity_xy: [0.0, 0.0],
            separation_xy: sep,
            planar_distance_remaining: planar_dist,
        };
    }

    let speed = sanitize_non_neg(input.move_speed_uu, DEFAULT_PATROL_WALK_SPEED_UU, 3000.0);
    let turn_rate = sanitize_pos(
        input.max_turn_rate_rad_per_sec,
        DEFAULT_PATROL_TURN_RATE_RAD_PER_SEC,
        24.0,
    );

    let (next_yaw, fwd_vx, fwd_vy) = if planar_dist > 1e-4 {
        let desired_yaw = atan2_f64(dy, dx);
        let steered = smooth_steer_yaw(yaw, desired_yaw, turn_rate, dt);
        let heading_err = shortest_yaw_delta_rad(steered, desired_yaw).abs();
        let alignment = (1.0 - heading_err / PI).clamp(0.30, 1.0);
        let eff_speed = (speed * alignment).min(planar_dist / dt);
        (steered, cos_f64(steered) * eff_speed, sin_f64(steered) * eff_speed)
    } else {
        (yaw, 0.0, 0.0)
    };

    let vx = fwd_vx + sep[0];
    let vy = fwd_vy + sep[1];
    let next_x = pos[0] + vx * dt;
    let next_y = pos[1] + vy * dt;
    let target_z = input
        .target_ground_z
        .filter(|z| z.is_finite())
        .unwrap_or(target[2]);
    let next_z = clamp_terrain_z_step(
        pos[2],
        target_z,
        input.max_step_up_uu,
        input.max_step_down_uu,
        input.max_z_speed_uu,
        dt,
    );

    let rem_dx = target[0] - next_x;
    let rem_dy = target[1] - next_y;
    let rem_sq = rem_dx * rem_dx + rem_dy * rem_dy;
    let remaining = if rem_sq.is_finite() && rem_sq > 0.0 {
        sqrt_f64(rem_sq)
    } else {
        0.0
    };

    SmoothedPathStepOutput {
        position: [next_x, next_y, next_z],
        yaw_rad: next_yaw,
        velocity_xy: [vx, vy],
        separation_xy: sep,
        planar_distance_remaining: remaining,
    }
}

// =================================================================================================
// Wave E (WE-8): WillowAIMoveNode Bounded A* Pathfinding & Look-Ahead Wall-Clearance Steering
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// Steep-climb threshold (120 uu), climb penalty weights, look-ahead radius (48 uu), and lateral
// wall-clearance repulsion bounds are deterministic clean-room host stand-ins.
// =================================================================================================

/// Upward Z delta (uu) above which a `WillowAIMoveNode` edge is penalized as a steep climb so
/// NPCs prefer stairs/ramps over teleporting up cliffs (`UNVERIFIED` host stand-in).
pub const DEFAULT_STEEP_CLIMB_THRESHOLD_UU: f64 = 120.0;

/// Flat path-cost penalty (uu) added when an edge climbs steeper than
/// [`DEFAULT_STEEP_CLIMB_THRESHOLD_UU`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_STEEP_CLIMB_FLAT_PENALTY_UU: f64 = 600.0;

/// Additional penalty multiplier per uu of upward climb excess above
/// [`DEFAULT_STEEP_CLIMB_THRESHOLD_UU`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_STEEP_CLIMB_PENALTY_MULTIPLIER: f64 = 8.0;

/// Default bounded node-expansion budget for [`find_path_astar`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_ASTAR_MAX_EXPANSIONS: usize = 4096;

/// Default corner-cutting look-ahead distance (uu) for [`steer_along_path`] (`UNVERIFIED`).
pub const DEFAULT_STEER_LOOKAHEAD_UU: f64 = 48.0;

/// Default lateral wall-clearance margin (uu) for [`compute_wall_clearance_xy`] (`UNVERIFIED`).
pub const DEFAULT_WALL_CLEARANCE_UU: f64 = 36.0;

/// Default maximum lateral wall-avoidance push speed (uu/s; `UNVERIFIED` host stand-in).
pub const DEFAULT_MAX_WALL_PUSH_UU_PER_SEC: f64 = 140.0;

fn is_finite_v3(p: V3) -> bool {
    p[0].is_finite() && p[1].is_finite() && p[2].is_finite()
}

fn dist_xy(a: V3, b: V3) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let d2 = dx * dx + dy * dy;
    if d2.is_finite() && d2 > 0.0 {
        sqrt_f64(d2)
    } else {
        0.0
    }
}

/// One node in a `WillowAIMoveNode` navigation graph (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct AiMoveNode {
    /// World-space position `[x, y, z]` in uu (Z-up).
    pub position: V3,
    /// Outgoing directed neighbor indices into [`AiMoveNodeGraph::nodes`].
    pub neighbors: Vec<usize>,
    /// Optional lateral wall-clearance margin at this node in uu (`0.0` = unknown / unmeasured).
    pub wall_clearance_uu: f64,
}

impl AiMoveNode {
    /// Creates an [`AiMoveNode`] at `position` with directed outgoing `neighbors`.
    pub fn new(position: V3, neighbors: Vec<usize>) -> Self {
        Self {
            position,
            neighbors,
            wall_clearance_uu: 0.0,
        }
    }

    /// Attaches a measured lateral wall clearance in uu (non-finite or negative maps to `0.0`).
    pub fn with_wall_clearance(mut self, clearance_uu: f64) -> Self {
        self.wall_clearance_uu = sanitize_non_neg(clearance_uu, 0.0, 2000.0);
        self
    }

    /// Convenience constructor from `f32` coordinates (e.g. `CookedAiMoveNode::location_uu`).
    pub fn from_f32(position: [f32; 3], neighbors: impl IntoIterator<Item = usize>) -> Self {
        Self::new(v(position), neighbors.into_iter().collect())
    }
}

/// Deterministic directed navigation graph over `WillowAIMoveNode` waypoints (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AiMoveNodeGraph {
    nodes: Vec<AiMoveNode>,
}

impl AiMoveNodeGraph {
    /// Builds a graph while preserving node indices, sorting and deduplicating valid in-bounds
    /// outgoing neighbor indices for 100% deterministic traversal.
    pub fn new(mut nodes: Vec<AiMoveNode>) -> Self {
        let len = nodes.len();
        for (idx, node) in nodes.iter_mut().enumerate() {
            node.neighbors.retain(|&nb| nb < len && nb != idx);
            node.neighbors.sort_unstable();
            node.neighbors.dedup();
            node.wall_clearance_uu = sanitize_non_neg(node.wall_clearance_uu, 0.0, 2000.0);
        }
        Self { nodes }
    }

    /// Builds an [`AiMoveNodeGraph`] from `positions` and index `edges` (`(from, to)`), optionally
    /// mirroring every edge in both directions.
    pub fn from_edges(positions: &[V3], edges: &[(usize, usize)], bidirectional: bool) -> Self {
        let len = positions.len();
        let mut nodes: Vec<AiMoveNode> = positions
            .iter()
            .map(|&pos| AiMoveNode::new(pos, Vec::new()))
            .collect();
        for &(from, to) in edges {
            if from < len && to < len && from != to {
                nodes[from].neighbors.push(to);
                if bidirectional {
                    nodes[to].neighbors.push(from);
                }
            }
        }
        Self::new(nodes)
    }

    /// All nodes in index order.
    pub fn nodes(&self) -> &[AiMoveNode] {
        &self.nodes
    }

    /// Number of nodes in the graph.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True when the graph holds no nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Returns the index of the finite node closest (3D Euclidean) to `position`, breaking exact
    /// ties deterministically by lowest node index.
    pub fn nearest_node(&self, position: V3) -> Option<usize> {
        if !is_finite_v3(position) {
            return None;
        }
        let mut best: Option<(usize, f64)> = None;
        for (idx, node) in self.nodes.iter().enumerate() {
            if !is_finite_v3(node.position) {
                continue;
            }
            let d = dist(position, node.position);
            if d.is_finite() && best.is_none_or(|(_, bd)| d < bd) {
                best = Some((idx, d));
            }
        }
        best.map(|(idx, _)| idx)
    }

    /// Runs bounded deterministic A* from `start_node` to `goal_node` using [`BTreeMap`],
    /// [`BTreeSet`], and [`BinaryHeap`] (`ow_core::num::sqrt_f64` 3D Euclidean heuristic,
    /// `dz > 120 uu` steep-climb penalty, and closest-reachable-node fallback on disconnected
    /// graphs; `UNVERIFIED` host stand-in).
    pub fn find_path_astar(
        &self,
        start_node: usize,
        goal_node: usize,
        cfg: &AStarConfig,
    ) -> AStarPathResult {
        find_path_astar(self, start_node, goal_node, cfg)
    }
}

/// Configuration for [`find_path_astar`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AStarConfig {
    /// Maximum closed-set node expansions before returning the closest reachable fallback path.
    pub max_expansions: usize,
    /// Upward `dz` threshold (uu) above which steep-climb penalties apply (default `120.0 uu`).
    pub steep_climb_threshold_uu: f64,
    /// Flat cost penalty (uu) added to edges exceeding `steep_climb_threshold_uu`.
    pub steep_climb_flat_penalty_uu: f64,
    /// Linear cost multiplier applied to `(dz - steep_climb_threshold_uu)`.
    pub steep_climb_penalty_multiplier: f64,
    /// When `true`, edges with `dz > steep_climb_threshold_uu` are refused entirely.
    pub forbid_steep_climbs: bool,
    /// Optional desired wall clearance (uu); when `> 0.0`, nodes reporting measured
    /// `0 < wall_clearance_uu < desired_wall_clearance_uu` incur a clearance penalty.
    pub desired_wall_clearance_uu: f64,
    /// Cost weight per uu of missing wall clearance.
    pub wall_clearance_penalty_weight: f64,
    /// Optional upper bound on accumulated path cost (`f64::INFINITY` = unbounded).
    pub max_path_cost_uu: f64,
}

impl Default for AStarConfig {
    fn default() -> Self {
        Self {
            max_expansions: DEFAULT_ASTAR_MAX_EXPANSIONS,
            steep_climb_threshold_uu: DEFAULT_STEEP_CLIMB_THRESHOLD_UU,
            steep_climb_flat_penalty_uu: DEFAULT_STEEP_CLIMB_FLAT_PENALTY_UU,
            steep_climb_penalty_multiplier: DEFAULT_STEEP_CLIMB_PENALTY_MULTIPLIER,
            forbid_steep_climbs: false,
            desired_wall_clearance_uu: 0.0,
            wall_clearance_penalty_weight: 4.0,
            max_path_cost_uu: f64::INFINITY,
        }
    }
}

/// Output of [`find_path_astar`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AStarPathResult {
    /// True when the exact `goal_node` was reached.
    pub reached_goal: bool,
    /// True when `goal_node` was unreachable (disconnected component or expansion cap) and
    /// `node_indices` / `waypoints` hold the optimal path to the closest reachable node instead.
    pub partial_fallback: bool,
    /// Ordered sequence of visited `AiMoveNodeGraph` indices from `start_node` to the terminal node.
    pub node_indices: Vec<usize>,
    /// World-space `[x, y, z]` waypoints corresponding to [`Self::node_indices`].
    pub waypoints: Vec<V3>,
    /// Total penalized path cost in uu along [`Self::node_indices`].
    pub total_cost_uu: f64,
    /// Number of distinct nodes expanded during search.
    pub expanded_nodes: usize,
}

fn reconstruct_astar_chain(
    graph: &AiMoveNodeGraph,
    came_from: &BTreeMap<usize, usize>,
    start_node: usize,
    end_node: usize,
) -> (Vec<usize>, Vec<V3>) {
    let mut indices = vec![end_node];
    let mut cur = end_node;
    let mut guard = 0usize;
    let max_steps = graph.len();
    while cur != start_node && guard < max_steps {
        let Some(&prev) = came_from.get(&cur) else {
            break;
        };
        indices.push(prev);
        cur = prev;
        guard += 1;
    }
    indices.reverse();
    let waypoints = indices
        .iter()
        .filter_map(|&idx| graph.nodes.get(idx).map(|n| n.position))
        .collect();
    (indices, waypoints)
}

/// Deterministic bounded A* shortest-path search over an [`AiMoveNodeGraph`] (`WillowAIMoveNode`
/// network; `UNVERIFIED` host stand-in).
///
/// - Uses only [`BTreeMap`], [`BTreeSet`], and [`BinaryHeap`] with `f64::total_cmp` and index
///   tie-breaking for 100% deterministic results.
/// - Uses an admissible 3D Euclidean heuristic via `ow_core::num::sqrt_f64`.
/// - Applies a steep-climb penalty when `dz > steep_climb_threshold_uu` (`120 uu` default) so NPCs
///   prefer stairs and ramps over steep vertical jumps.
/// - When `goal_node` lies in a disconnected component (or `max_expansions` is exhausted), returns
///   `reached_goal = false`, `partial_fallback = true`, and the optimal route to the reachable node
///   closest in 3D Euclidean distance to `goal_node`.
pub fn find_path_astar(
    graph: &AiMoveNodeGraph,
    start_node: usize,
    goal_node: usize,
    cfg: &AStarConfig,
) -> AStarPathResult {
    let (Some(start), Some(goal)) = (graph.nodes.get(start_node), graph.nodes.get(goal_node))
    else {
        return AStarPathResult::default();
    };
    if !is_finite_v3(start.position) || !is_finite_v3(goal.position) {
        return AStarPathResult::default();
    }
    if start_node == goal_node {
        return AStarPathResult {
            reached_goal: true,
            partial_fallback: false,
            node_indices: vec![start_node],
            waypoints: vec![start.position],
            total_cost_uu: 0.0,
            expanded_nodes: 1,
        };
    }

    let max_expansions = cfg.max_expansions.max(1);
    let steep_threshold = sanitize_non_neg(
        cfg.steep_climb_threshold_uu,
        DEFAULT_STEEP_CLIMB_THRESHOLD_UU,
        10_000.0,
    );
    let steep_flat = sanitize_non_neg(
        cfg.steep_climb_flat_penalty_uu,
        DEFAULT_STEEP_CLIMB_FLAT_PENALTY_UU,
        1_000_000.0,
    );
    let steep_mult = sanitize_non_neg(
        cfg.steep_climb_penalty_multiplier,
        DEFAULT_STEEP_CLIMB_PENALTY_MULTIPLIER,
        1_000.0,
    );
    let desired_clearance = sanitize_non_neg(cfg.desired_wall_clearance_uu, 0.0, 2000.0);
    let clearance_weight = sanitize_non_neg(cfg.wall_clearance_penalty_weight, 4.0, 1000.0);
    let max_path_cost = if cfg.max_path_cost_uu.is_finite() && cfg.max_path_cost_uu > 0.0 {
        cfg.max_path_cost_uu
    } else {
        f64::INFINITY
    };

    let goal_pos = goal.position;
    let mut g_score: BTreeMap<usize, f64> = BTreeMap::new();
    let mut came_from: BTreeMap<usize, usize> = BTreeMap::new();
    let mut closed: BTreeSet<usize> = BTreeSet::new();
    let mut open: BinaryHeap<Reverse<(Cost, usize)>> = BinaryHeap::new();

    g_score.insert(start_node, 0.0);
    let start_h = dist(start.position, goal_pos);
    open.push(Reverse((Cost(start_h), start_node)));

    // Tracks (node_id, 3D dist to goal, g_cost) for deterministic disconnected fallback.
    let mut best_reachable: (usize, f64, f64) = (start_node, start_h, 0.0);
    let mut expanded_nodes = 0usize;

    while let Some(Reverse((_, u))) = open.pop() {
        if !closed.insert(u) {
            continue;
        }
        expanded_nodes += 1;
        let u_pos = graph.nodes[u].position;
        let u_g = g_score.get(&u).copied().unwrap_or(f64::INFINITY);
        let d_goal = dist(u_pos, goal_pos);
        if d_goal.is_finite() {
            let (best_u, best_d, best_g) = best_reachable;
            let better = if d_goal < best_d - 1e-9 {
                true
            } else if (d_goal - best_d).abs() <= 1e-9 {
                u_g < best_g - 1e-9 || ((u_g - best_g).abs() <= 1e-9 && u < best_u)
            } else {
                false
            };
            if better {
                best_reachable = (u, d_goal, u_g);
            }
        }

        if u == goal_node {
            let (node_indices, waypoints) =
                reconstruct_astar_chain(graph, &came_from, start_node, goal_node);
            return AStarPathResult {
                reached_goal: true,
                partial_fallback: false,
                node_indices,
                waypoints,
                total_cost_uu: u_g,
                expanded_nodes,
            };
        }

        if expanded_nodes >= max_expansions {
            break;
        }

        for &nb in &graph.nodes[u].neighbors {
            if nb >= graph.nodes.len() || nb == u || closed.contains(&nb) {
                continue;
            }
            let nb_node = &graph.nodes[nb];
            if !is_finite_v3(nb_node.position) {
                continue;
            }
            let base_step = dist(u_pos, nb_node.position);
            if !base_step.is_finite() {
                continue;
            }
            let dz = nb_node.position[2] - u_pos[2];
            let climb_penalty = if dz > steep_threshold {
                if cfg.forbid_steep_climbs {
                    continue;
                }
                steep_flat + (dz - steep_threshold) * steep_mult
            } else {
                0.0
            };
            let clearance_penalty = if desired_clearance > 0.0
                && nb_node.wall_clearance_uu > 0.0
                && nb_node.wall_clearance_uu < desired_clearance
            {
                (desired_clearance - nb_node.wall_clearance_uu) * clearance_weight
            } else {
                0.0
            };

            let cand_g = u_g + base_step + climb_penalty + clearance_penalty;
            if !cand_g.is_finite() || cand_g > max_path_cost {
                continue;
            }
            let prev_g = g_score.get(&nb).copied().unwrap_or(f64::INFINITY);
            if cand_g < prev_g - 1e-12 {
                g_score.insert(nb, cand_g);
                came_from.insert(nb, u);
                let h = dist(nb_node.position, goal_pos);
                let f = cand_g + h;
                if f.is_finite() {
                    open.push(Reverse((Cost(f), nb)));
                }
            }
        }
    }

    let (fallback_node, _, fallback_cost) = best_reachable;
    let (node_indices, waypoints) =
        reconstruct_astar_chain(graph, &came_from, start_node, fallback_node);
    AStarPathResult {
        reached_goal: false,
        partial_fallback: true,
        node_indices,
        waypoints,
        total_cost_uu: fallback_cost,
        expanded_nodes,
    }
}

/// Cursor tracking continuous pawn progress along a waypoint list or closed patrol loop
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PatrolCursor {
    /// Index of the active waypoint currently targeted.
    pub waypoint_index: usize,
    /// Completed full laps around a closed patrol loop.
    pub laps_completed: u64,
    /// True once an open (`closed_loop = false`) route reaches its final waypoint.
    pub completed: bool,
}

impl PatrolCursor {
    /// Starts a fresh cursor targeting `waypoint_index`.
    pub fn new(waypoint_index: usize) -> Self {
        Self {
            waypoint_index,
            laps_completed: 0,
            completed: false,
        }
    }
}

/// Advances `cursor` smoothly along `waypoints` when `position` enters `advance_radius_uu`
/// (planar XY) of the current waypoint, wrapping cleanly on closed loops (`closed_loop = true`)
/// and capping cleanly at the final waypoint on open paths (`UNVERIFIED` host stand-in).
///
/// Bounded to at most one lap / `waypoints.len()` steps per call so degenerate or dense
/// waypoints can never loop indefinitely.
pub fn advance_patrol_cursor(
    waypoints: &[V3],
    cursor: PatrolCursor,
    position: V3,
    advance_radius_uu: f64,
    closed_loop: bool,
) -> PatrolCursor {
    let len = waypoints.len();
    if len == 0 {
        return PatrolCursor {
            waypoint_index: 0,
            laps_completed: cursor.laps_completed,
            completed: !closed_loop,
        };
    }
    let radius = sanitize_pos(advance_radius_uu, DEFAULT_STEER_LOOKAHEAD_UU, 512.0);
    let mut idx = if closed_loop {
        cursor.waypoint_index % len
    } else {
        cursor.waypoint_index.min(len - 1)
    };
    let mut laps = cursor.laps_completed;
    let mut completed = !closed_loop && cursor.completed;

    if !is_finite_v3(position) || completed {
        return PatrolCursor {
            waypoint_index: idx,
            laps_completed: laps,
            completed,
        };
    }

    if len == 1 {
        let wp = waypoints[0];
        if !closed_loop && (!is_finite_v3(wp) || dist_xy(position, wp) <= radius) {
            completed = true;
        }
        return PatrolCursor {
            waypoint_index: 0,
            laps_completed: laps,
            completed,
        };
    }

    let max_advances = if closed_loop { len - 1 } else { len };
    let mut wrapped_this_call = false;
    for _ in 0..max_advances {
        let wp = waypoints[idx];
        let reached = !is_finite_v3(wp) || dist_xy(position, wp) <= radius;
        if !reached {
            break;
        }
        if idx + 1 < len {
            idx += 1;
        } else if closed_loop {
            if wrapped_this_call {
                break;
            }
            idx = 0;
            laps = laps.saturating_add(1);
            wrapped_this_call = true;
        } else {
            completed = true;
            break;
        }
    }

    PatrolCursor {
        waypoint_index: idx,
        laps_completed: laps,
        completed,
    }
}

/// Samples a corner-cutting look-ahead target point `lookahead_uu` ahead along `waypoints`
/// starting from `position` toward `waypoints[cursor_index]` and continuing onto subsequent
/// segments so pawns curve naturally around corners (`UNVERIFIED` host stand-in).
pub fn sample_path_lookahead(
    waypoints: &[V3],
    cursor_index: usize,
    position: V3,
    lookahead_uu: f64,
    closed_loop: bool,
) -> V3 {
    let pos = sanitize_v3(position, [0.0; 3]);
    let len = waypoints.len();
    if len == 0 {
        return pos;
    }
    let idx = if closed_loop {
        cursor_index % len
    } else {
        cursor_index.min(len - 1)
    };
    let first = sanitize_v3(waypoints[idx], pos);
    let lookahead = sanitize_pos(lookahead_uu, DEFAULT_STEER_LOOKAHEAD_UU, 1024.0);
    let d0 = dist_xy(pos, first);
    if d0 >= lookahead || len == 1 {
        return first;
    }

    let mut remaining = lookahead - d0;
    let mut prev_idx = idx;
    let mut prev_pt = first;

    for _ in 0..len {
        let next_idx = if prev_idx + 1 < len {
            prev_idx + 1
        } else if closed_loop {
            0
        } else {
            break;
        };
        let next_pt = sanitize_v3(waypoints[next_idx], prev_pt);
        let seg_len = dist_xy(prev_pt, next_pt);
        if seg_len >= remaining && seg_len > 1e-6 {
            let t = (remaining / seg_len).clamp(0.0, 1.0);
            return [
                prev_pt[0] + (next_pt[0] - prev_pt[0]) * t,
                prev_pt[1] + (next_pt[1] - prev_pt[1]) * t,
                prev_pt[2] + (next_pt[2] - prev_pt[2]) * t,
            ];
        }
        remaining = (remaining - seg_len).max(0.0);
        prev_idx = next_idx;
        prev_pt = next_pt;
        if remaining <= 1e-6 {
            return prev_pt;
        }
    }
    prev_pt
}

/// Nearby wall surface hint for lateral wall-clearance steering (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WallClearanceHint {
    /// Outward planar wall normal `[nx, ny]` pointing away from the wall into walkable space.
    pub normal_xy: [f64; 2],
    /// Distance from the pawn surface to the wall in uu (`>= 0.0`).
    pub distance_uu: f64,
}

impl WallClearanceHint {
    /// Creates a wall-clearance hint with sanitized non-negative distance.
    pub fn new(normal_xy: [f64; 2], distance_uu: f64) -> Self {
        Self {
            normal_xy,
            distance_uu: sanitize_non_neg(distance_uu, 0.0, 2000.0),
        }
    }
}

/// Computes a bounded planar lateral wall-avoidance velocity `[wx, wy]` (uu/s) pushing a pawn
/// away from nearby walls within `desired_clearance_uu` (`UNVERIFIED` host stand-in).
pub fn compute_wall_clearance_xy(
    wall_hints: &[WallClearanceHint],
    desired_clearance_uu: f64,
    max_push_uu_per_sec: f64,
) -> [f64; 2] {
    let desired = sanitize_non_neg(desired_clearance_uu, DEFAULT_WALL_CLEARANCE_UU, 512.0);
    let max_push = sanitize_non_neg(
        max_push_uu_per_sec,
        DEFAULT_MAX_WALL_PUSH_UU_PER_SEC,
        2000.0,
    );
    if desired <= 0.0 || max_push <= 0.0 || wall_hints.is_empty() {
        return [0.0, 0.0];
    }

    let mut acc_x = 0.0;
    let mut acc_y = 0.0;
    for hint in wall_hints {
        if !hint.normal_xy[0].is_finite()
            || !hint.normal_xy[1].is_finite()
            || !hint.distance_uu.is_finite()
        {
            continue;
        }
        let d = hint.distance_uu.max(0.0);
        if d >= desired {
            continue;
        }
        let n_sq = hint.normal_xy[0] * hint.normal_xy[0] + hint.normal_xy[1] * hint.normal_xy[1];
        if !n_sq.is_finite() || n_sq <= 1e-12 {
            continue;
        }
        let inv_n = 1.0 / sqrt_f64(n_sq);
        let weight = (1.0 - d / desired).clamp(0.0, 1.0);
        acc_x += hint.normal_xy[0] * inv_n * weight * max_push;
        acc_y += hint.normal_xy[1] * inv_n * weight * max_push;
    }

    let mag_sq = acc_x * acc_x + acc_y * acc_y;
    if !mag_sq.is_finite() || mag_sq <= 1e-12 {
        return [0.0, 0.0];
    }
    let mag = sqrt_f64(mag_sq);
    if mag > max_push {
        let scale = max_push / mag;
        [acc_x * scale, acc_y * scale]
    } else {
        [acc_x, acc_y]
    }
}

/// Tuning parameters for [`steer_along_path`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathSteeringConfig {
    /// Corner-cutting look-ahead distance along the polyline in uu (default `48.0 uu`).
    pub lookahead_uu: f64,
    /// Planar cursor advance / endpoint arrival radius in uu (default `48.0 uu`).
    pub arrival_radius_uu: f64,
    /// Nominal horizontal travel speed in uu/s.
    pub move_speed_uu: f64,
    /// Maximum smooth yaw turn rate in rad/s.
    pub max_turn_rate_rad_per_sec: f64,
    /// Minimum forward speed multiplier (`0.0..=1.0`) while rounding sharp bends.
    pub min_turn_speed_scale: f64,
    /// Desired lateral clearance from nearby walls in uu (`36.0 uu` default).
    pub desired_wall_clearance_uu: f64,
    /// Maximum lateral wall-clearance push velocity in uu/s (`140.0 uu/s` default).
    pub max_wall_push_uu_per_sec: f64,
    /// Bounded stair/terrain Z step-up, step-down, and vertical speed limits.
    pub max_step_up_uu: f64,
    pub max_step_down_uu: f64,
    pub max_z_speed_uu: f64,
    /// When `true`, wraps seamlessly from the final waypoint back to index `0`.
    pub closed_loop: bool,
}

impl Default for PathSteeringConfig {
    fn default() -> Self {
        Self {
            lookahead_uu: DEFAULT_STEER_LOOKAHEAD_UU,
            arrival_radius_uu: DEFAULT_STEER_LOOKAHEAD_UU,
            move_speed_uu: DEFAULT_PATROL_WALK_SPEED_UU,
            max_turn_rate_rad_per_sec: DEFAULT_PATROL_TURN_RATE_RAD_PER_SEC,
            min_turn_speed_scale: 0.35,
            desired_wall_clearance_uu: DEFAULT_WALL_CLEARANCE_UU,
            max_wall_push_uu_per_sec: DEFAULT_MAX_WALL_PUSH_UU_PER_SEC,
            max_step_up_uu: STEP_UP,
            max_step_down_uu: DEFAULT_MAX_STEP_DOWN_UU,
            max_z_speed_uu: DEFAULT_MAX_Z_SPEED_UU,
            closed_loop: false,
        }
    }
}

/// Output pose, velocity, look-ahead carrot, and cursor produced by [`steer_along_path`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathSteeringOutput {
    pub position: V3,
    pub yaw_rad: f64,
    pub velocity_xy: [f64; 2],
    pub cursor: PatrolCursor,
    pub lookahead_point: V3,
    pub wall_clearance_xy: [f64; 2],
    pub is_moving: bool,
}

/// Steers an NPC or enemy smoothly along `waypoints` with corner-cutting look-ahead (`~48 uu`),
/// seamless patrol loop wrapping, smooth yaw turning, lateral wall-clearance avoidance, crowd
/// separation, and bounded terrain Z-step clamping (`UNVERIFIED` host stand-in).
///
/// Unlike point-to-point braking, intermediate waypoints advance continuously so Sanctuary patrol
/// guards and Claptrap flow smoothly around curves without stopping dead at every waypoint.
#[allow(clippy::too_many_arguments)]
pub fn steer_along_path(
    waypoints: &[V3],
    cursor: PatrolCursor,
    position: V3,
    yaw_rad: f64,
    target_ground_z: Option<f64>,
    wall_hints: &[WallClearanceHint],
    separation_xy: [f64; 2],
    cfg: &PathSteeringConfig,
    dt_sec: f64,
) -> PathSteeringOutput {
    let fallback_pos = waypoints
        .iter()
        .copied()
        .find(|&p| is_finite_v3(p))
        .unwrap_or([0.0; 3]);
    let pos = sanitize_v3(position, fallback_pos);
    let yaw = wrap_yaw_rad(yaw_rad);
    let dt = sanitize_patrol_dt(dt_sec);

    let next_cursor = advance_patrol_cursor(
        waypoints,
        cursor,
        pos,
        cfg.arrival_radius_uu,
        cfg.closed_loop,
    );
    let wall_xy = compute_wall_clearance_xy(
        wall_hints,
        cfg.desired_wall_clearance_uu,
        cfg.max_wall_push_uu_per_sec,
    );

    if waypoints.is_empty() || (!cfg.closed_loop && next_cursor.completed) {
        let end_pt = waypoints
            .last()
            .copied()
            .filter(|&p| is_finite_v3(p))
            .unwrap_or(pos);
        let next_z = if dt > 0.0 {
            let gz = target_ground_z
                .filter(|z| z.is_finite())
                .unwrap_or(end_pt[2]);
            clamp_terrain_z_step(
                pos[2],
                gz,
                cfg.max_step_up_uu,
                cfg.max_step_down_uu,
                cfg.max_z_speed_uu,
                dt,
            )
        } else {
            pos[2]
        };
        return PathSteeringOutput {
            position: [pos[0], pos[1], next_z],
            yaw_rad: yaw,
            velocity_xy: [0.0, 0.0],
            cursor: next_cursor,
            lookahead_point: end_pt,
            wall_clearance_xy: wall_xy,
            is_moving: false,
        };
    }

    let lookahead_point = sample_path_lookahead(
        waypoints,
        next_cursor.waypoint_index,
        pos,
        cfg.lookahead_uu,
        cfg.closed_loop,
    );

    if dt <= 0.0 {
        return PathSteeringOutput {
            position: pos,
            yaw_rad: yaw,
            velocity_xy: [0.0, 0.0],
            cursor: next_cursor,
            lookahead_point,
            wall_clearance_xy: wall_xy,
            is_moving: false,
        };
    }

    let dx = lookahead_point[0] - pos[0];
    let dy = lookahead_point[1] - pos[1];
    let dist_sq = dx * dx + dy * dy;
    let look_dist = if dist_sq.is_finite() && dist_sq > 0.0 {
        sqrt_f64(dist_sq)
    } else {
        0.0
    };

    let speed = sanitize_non_neg(cfg.move_speed_uu, DEFAULT_PATROL_WALK_SPEED_UU, 3000.0);
    let turn_rate = sanitize_pos(
        cfg.max_turn_rate_rad_per_sec,
        DEFAULT_PATROL_TURN_RATE_RAD_PER_SEC,
        24.0,
    );
    let min_turn_scale = sanitize_non_neg(cfg.min_turn_speed_scale, 0.35, 1.0);

    let on_final_open_leg = !cfg.closed_loop && next_cursor.waypoint_index + 1 >= waypoints.len();
    let (next_yaw, mut fwd_vx, mut fwd_vy) = if look_dist > 1e-4 && speed > 0.0 {
        let desired_yaw = atan2_f64(dy, dx);
        let steered = smooth_steer_yaw(yaw, desired_yaw, turn_rate, dt);
        let heading_err = shortest_yaw_delta_rad(steered, desired_yaw).abs();
        let alignment = (1.0 - heading_err / PI).clamp(min_turn_scale, 1.0);
        let mut eff_speed = speed * alignment;
        if on_final_open_leg {
            eff_speed = eff_speed.min(look_dist / dt);
        }
        (
            steered,
            cos_f64(steered) * eff_speed,
            sin_f64(steered) * eff_speed,
        )
    } else {
        (yaw, 0.0, 0.0)
    };

    // Strip forward component pushing directly into a zero-clearance wall so pawns glide smoothly.
    for hint in wall_hints {
        if !hint.normal_xy[0].is_finite()
            || !hint.normal_xy[1].is_finite()
            || !hint.distance_uu.is_finite()
            || hint.distance_uu > 1e-3
        {
            continue;
        }
        let n_sq = hint.normal_xy[0] * hint.normal_xy[0] + hint.normal_xy[1] * hint.normal_xy[1];
        if !n_sq.is_finite() || n_sq <= 1e-12 {
            continue;
        }
        let inv_n = 1.0 / sqrt_f64(n_sq);
        let nx = hint.normal_xy[0] * inv_n;
        let ny = hint.normal_xy[1] * inv_n;
        let into = fwd_vx * nx + fwd_vy * ny;
        if into < 0.0 {
            fwd_vx -= nx * into;
            fwd_vy -= ny * into;
        }
    }

    let sep_x = if separation_xy[0].is_finite() {
        separation_xy[0].clamp(-2000.0, 2000.0)
    } else {
        0.0
    };
    let sep_y = if separation_xy[1].is_finite() {
        separation_xy[1].clamp(-2000.0, 2000.0)
    } else {
        0.0
    };

    let vx = fwd_vx + wall_xy[0] + sep_x;
    let vy = fwd_vy + wall_xy[1] + sep_y;
    let next_x = pos[0] + vx * dt;
    let next_y = pos[1] + vy * dt;
    let ground_z = target_ground_z
        .filter(|z| z.is_finite())
        .unwrap_or(lookahead_point[2]);
    let next_z = clamp_terrain_z_step(
        pos[2],
        ground_z,
        cfg.max_step_up_uu,
        cfg.max_step_down_uu,
        cfg.max_z_speed_uu,
        dt,
    );

    let speed_sq = vx * vx + vy * vy;
    let is_moving = speed_sq.is_finite() && speed_sq > 1e-6;

    PathSteeringOutput {
        position: [next_x, next_y, next_z],
        yaw_rad: next_yaw,
        velocity_xy: [vx, vy],
        cursor: next_cursor,
        lookahead_point,
        wall_clearance_xy: wall_xy,
        is_moving,
    }
}

impl PatrolLoopState {
    /// Like [`Self::step`], but applies smooth corner-cutting look-ahead (`~48 uu`) on
    /// pass-through patrol nodes (`dwell_sec == 0.0`) plus optional lateral wall-clearance
    /// repulsion while still honoring idle dwells (`dwell_sec > 0.0`; `UNVERIFIED` host stand-in).
    pub fn step_with_lookahead(
        &mut self,
        cfg: &PatrolLoopConfig,
        lookahead_uu: f64,
        target_ground_z: Option<f64>,
        wall_hints: &[WallClearanceHint],
        separation_xy: [f64; 2],
        dt_sec: f64,
    ) -> PatrolStepResult {
        self.sanitize_state();
        if self.is_dwelling {
            return self.step(cfg, target_ground_z, separation_xy, dt_sec);
        }
        let Some(&node) = self.nodes.get(self.current_index) else {
            return self.step(cfg, target_ground_z, separation_xy, dt_sec);
        };
        if node.dwell_sec > 0.0 {
            return self.step(cfg, target_ground_z, separation_xy, dt_sec);
        }

        let waypoints: Vec<V3> = self.nodes.iter().map(|n| n.position).collect();
        let prev_idx = self.current_index;
        let steer_cfg = PathSteeringConfig {
            lookahead_uu,
            arrival_radius_uu: node.arrival_radius_uu,
            move_speed_uu: cfg.walk_speed_uu,
            max_turn_rate_rad_per_sec: cfg.max_turn_rate_rad_per_sec,
            min_turn_speed_scale: cfg.min_speed_turn_scale,
            max_step_up_uu: cfg.max_step_up_uu,
            max_step_down_uu: cfg.max_step_down_uu,
            max_z_speed_uu: cfg.max_z_speed_uu,
            closed_loop: cfg.closed_loop,
            ..PathSteeringConfig::default()
        };
        let cursor = PatrolCursor {
            waypoint_index: self.current_index,
            laps_completed: self.laps_completed,
            completed: false,
        };
        let out = steer_along_path(
            &waypoints,
            cursor,
            self.position,
            self.yaw_rad,
            target_ground_z,
            wall_hints,
            separation_xy,
            &steer_cfg,
            dt_sec,
        );
        self.position = out.position;
        self.yaw_rad = out.yaw_rad;
        self.current_index = out.cursor.waypoint_index;
        self.laps_completed = out.cursor.laps_completed;
        let arrived_node = if out.cursor.waypoint_index != prev_idx || out.cursor.completed {
            Some(prev_idx)
        } else {
            None
        };
        PatrolStepResult {
            position: self.position,
            yaw_rad: self.yaw_rad,
            velocity_xy: out.velocity_xy,
            arrived_node,
            is_dwelling: false,
            laps_completed: self.laps_completed,
        }
    }
}

// =================================================================================================
// Wave 3 (w3-movement-nav-feel): Deterministic Stuck Detection & Recovery Nudge
// AI-assisted (Antigravity / Gemini 4 Neon Medium).
//
// Status: UNVERIFIED in the running game (AGENTS.md rules 4 & 7).
// Stuck progress window, lateral recovery nudge velocity, and bounded repath/abort escalation
// are deterministic clean-room host stand-ins preventing Claptrap and enemies from wedging on
// Liar's Berg stairs, Flynt's ship ramps, or Three Horns rocks.
// =================================================================================================

/// Default observation window (seconds) before flagging a non-advancing pawn as stuck (**UNVERIFIED**).
pub const DEFAULT_STUCK_WINDOW_SEC: f64 = 0.75;

/// Minimum planar progress (uu) expected within [`DEFAULT_STUCK_WINDOW_SEC`] (**UNVERIFIED**).
pub const DEFAULT_STUCK_MIN_PROGRESS_UU: f64 = 18.0;

/// Default lateral recovery nudge speed (uu/s) applied perpendicular to desired travel (**UNVERIFIED**).
pub const DEFAULT_STUCK_NUDGE_SPEED_UU_S: f64 = 140.0;

/// Maximum consecutive lateral nudges before escalating to a repath request (**UNVERIFIED**).
pub const DEFAULT_STUCK_MAX_NUDGES: u32 = 3;

/// Configuration for [`NavStuckDetector`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StuckRecoveryConfig {
    pub stuck_window_sec: f64,
    pub min_progress_uu: f64,
    pub nudge_speed_uu_s: f64,
    pub max_nudges: u32,
}

impl Default for StuckRecoveryConfig {
    fn default() -> Self {
        Self {
            stuck_window_sec: DEFAULT_STUCK_WINDOW_SEC,
            min_progress_uu: DEFAULT_STUCK_MIN_PROGRESS_UU,
            nudge_speed_uu_s: DEFAULT_STUCK_NUDGE_SPEED_UU_S,
            max_nudges: DEFAULT_STUCK_MAX_NUDGES,
        }
    }
}

/// Recovery action emitted by [`NavStuckDetector::update`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum StuckRecoveryAction {
    /// Pawn is advancing normally (or not attempting to move).
    Clear,
    /// Pawn stalled; apply bounded perpendicular recovery nudge velocity `[vx, vy]` (uu/s).
    Nudge { velocity_xy: [f64; 2], attempt: u32 },
    /// Nudges exhausted once; caller should recompute the path around the obstacle.
    RepathRequested,
    /// Target remains unreachable after repath + nudges; abort cleanly without looping infinitely.
    UnreachableAbort,
}

/// Deterministic stuck-detection and recovery-nudge controller for companions (Claptrap) and
/// enemies traversing stairs, ship ramps, and uneven terrain (**UNVERIFIED** host stand-in;
/// AI-assisted (Antigravity / Gemini 4 Neon Medium)).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NavStuckDetector {
    anchor_pos: Option<V3>,
    elapsed_sec: f64,
    nudge_attempts: u32,
    repath_attempts: u32,
    last_side_sign: f64,
}

impl Default for NavStuckDetector {
    fn default() -> Self {
        Self::new()
    }
}

impl NavStuckDetector {
    /// Creates an idle stuck detector with zero accumulated stall time.
    pub fn new() -> Self {
        Self {
            anchor_pos: None,
            elapsed_sec: 0.0,
            nudge_attempts: 0,
            repath_attempts: 0,
            last_side_sign: -1.0,
        }
    }

    /// Resets anchor position, stall timer, and nudge/repath counters cleanly (e.g. on new goal).
    pub fn reset(&mut self) {
        self.anchor_pos = None;
        self.elapsed_sec = 0.0;
        self.nudge_attempts = 0;
        self.repath_attempts = 0;
        self.last_side_sign = -1.0;
    }

    /// Number of lateral recovery nudges emitted since the last progress or reset.
    pub fn nudge_attempts(&self) -> u32 {
        self.nudge_attempts
    }

    /// Number of repath escalations emitted since the last progress or reset.
    pub fn repath_attempts(&self) -> u32 {
        self.repath_attempts
    }

    /// True if the detector has emitted at least one recovery nudge or repath escalation since
    /// the last progress or reset (**UNVERIFIED** host stand-in).
    pub fn is_stalled(&self) -> bool {
        self.nudge_attempts > 0 || self.repath_attempts > 0
    }

    /// Advances stuck detection by `dt_sec` and returns a deterministic [`StuckRecoveryAction`].
    /// Non-finite coordinates, direction vectors, or `dt_sec <= 0.0` are safely ignored.
    pub fn update(
        &mut self,
        current_pos: V3,
        desired_dir_xy: [f64; 2],
        is_attempting_move: bool,
        cfg: &StuckRecoveryConfig,
        dt_sec: f64,
    ) -> StuckRecoveryAction {
        if !is_attempting_move || !is_finite_v3(current_pos) {
            self.anchor_pos = if is_finite_v3(current_pos) {
                Some(current_pos)
            } else {
                None
            };
            self.elapsed_sec = 0.0;
            return StuckRecoveryAction::Clear;
        }

        let dt = sanitize_patrol_dt(dt_sec);
        if dt <= 0.0 {
            return StuckRecoveryAction::Clear;
        }

        let window = sanitize_pos(cfg.stuck_window_sec, DEFAULT_STUCK_WINDOW_SEC, 30.0);
        let min_progress = sanitize_pos(cfg.min_progress_uu, DEFAULT_STUCK_MIN_PROGRESS_UU, 512.0);
        let nudge_speed = sanitize_pos(cfg.nudge_speed_uu_s, DEFAULT_STUCK_NUDGE_SPEED_UU_S, 1000.0);

        let Some(anchor) = self.anchor_pos else {
            self.anchor_pos = Some(current_pos);
            self.elapsed_sec = 0.0;
            return StuckRecoveryAction::Clear;
        };

        if dist_xy(anchor, current_pos) >= min_progress {
            self.anchor_pos = Some(current_pos);
            self.elapsed_sec = 0.0;
            self.nudge_attempts = 0;
            self.repath_attempts = 0;
            return StuckRecoveryAction::Clear;
        }

        self.elapsed_sec += dt;
        if self.elapsed_sec < window {
            return StuckRecoveryAction::Clear;
        }

        // Stall window expired without sufficient planar progress.
        self.elapsed_sec = 0.0;
        self.anchor_pos = Some(current_pos);

        if self.nudge_attempts < cfg.max_nudges {
            self.nudge_attempts = self.nudge_attempts.saturating_add(1);
            self.last_side_sign = -self.last_side_sign;
            let (ux, uy) = if desired_dir_xy[0].is_finite() && desired_dir_xy[1].is_finite() {
                let len_sq =
                    desired_dir_xy[0] * desired_dir_xy[0] + desired_dir_xy[1] * desired_dir_xy[1];
                if len_sq.is_finite() && len_sq > 1e-10 {
                    let inv = 1.0 / sqrt_f64(len_sq);
                    (desired_dir_xy[0] * inv, desired_dir_xy[1] * inv)
                } else {
                    (1.0, 0.0)
                }
            } else {
                (1.0, 0.0)
            };
            // Perpendicular lateral nudge alternating left/right.
            let vx = -uy * self.last_side_sign * nudge_speed;
            let vy = ux * self.last_side_sign * nudge_speed;
            return StuckRecoveryAction::Nudge {
                velocity_xy: [vx, vy],
                attempt: self.nudge_attempts,
            };
        }

        if self.repath_attempts == 0 {
            self.repath_attempts = 1;
            self.nudge_attempts = 0;
            StuckRecoveryAction::RepathRequested
        } else {
            StuckRecoveryAction::UnreachableAbort
        }
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod patrol_smoothing_tests {
    use super::*;

    #[test]
    fn smooth_yaw_steering_avoids_instant_180_snap_and_wraps_cleanly() {
        // Opposite direction (+PI): must rotate gradually, never snap 180 deg in one tick.
        let dt = 1.0 / 60.0;
        let turn_rate = 3.0; // rad/s -> ~0.05 rad per 60 Hz tick
        let mut yaw = 0.0;
        for _ in 0..10 {
            let next = smooth_steer_yaw(yaw, PI, turn_rate, dt);
            let step = shortest_yaw_delta_rad(yaw, next).abs();
            assert!(
                step <= turn_rate * dt + 1e-9,
                "yaw jumped too fast: step={step}"
            );
            yaw = next;
        }
        assert!(
            shortest_yaw_delta_rad(yaw, PI).abs() > 1.5,
            "should still be turning after 10 ticks, not snapped to PI: yaw={yaw}"
        );

        // Continue until converged near PI.
        for _ in 0..120 {
            yaw = smooth_steer_yaw(yaw, PI, turn_rate, dt);
        }
        assert!(
            shortest_yaw_delta_rad(yaw, PI).abs() < 1e-4,
            "should converge smoothly to PI: yaw={yaw}"
        );

        // Crossing the -PI/+PI seam takes the short arc (0.2 rad, not ~6.08 rad).
        let seam_next = smooth_steer_yaw(PI - 0.1, -PI + 0.1, 10.0, 0.05);
        let seam_delta = shortest_yaw_delta_rad(PI - 0.1, seam_next);
        assert!(seam_delta > 0.0 && seam_delta <= 0.2 + 1e-9);
    }

    #[test]
    fn closed_patrol_loop_handles_dwells_wraps_laps_and_sanitizes_nan() {
        let sanitized_node = PatrolNode::new([f64::NAN, 50.0, 0.0], f64::INFINITY);
        assert!(sanitized_node.position.iter().all(|c| c.is_finite()));
        assert_eq!(sanitized_node.dwell_sec, 0.0);

        let nodes = vec![
            PatrolNode::new([0.0, 0.0, 10.0], 0.5).with_arrival_radius(20.0),
            PatrolNode::new([120.0, 0.0, 18.0], 0.25).with_arrival_radius(20.0),
            PatrolNode::new([120.0, 120.0, 12.0], 0.0).with_arrival_radius(20.0),
            // Raw non-finite node struct must be filtered out on PatrolLoopState::new.
            PatrolNode {
                position: [f64::NAN, 50.0, 0.0],
                dwell_sec: f64::INFINITY,
                arrival_radius_uu: f64::NAN,
            },
        ];
        let mut patrol = PatrolLoopState::new(nodes, [0.0, 0.0, 10.0], 0.0);
        assert_eq!(patrol.node_count(), 3);

        let cfg = PatrolLoopConfig {
            walk_speed_uu: 200.0,
            max_turn_rate_rad_per_sec: 6.0,
            closed_loop: true,
            ..PatrolLoopConfig::default()
        };

        // Tick 1: starts right on node 0 -> triggers dwell (0.5 s).
        let r0 = patrol.step(&cfg, Some(10.0), [0.0, 0.0], 0.1);
        assert_eq!(r0.arrived_node, Some(0));
        assert!(r0.is_dwelling);

        // Remain dwelling for 0.4 s, then exit dwell on 0.2 s step.
        let r1 = patrol.step(&cfg, Some(10.0), [0.0, 0.0], 0.2);
        assert!(r1.is_dwelling);
        let r2 = patrol.step(&cfg, Some(10.0), [0.0, 0.0], 0.2);
        assert!(r2.is_dwelling);
        let r3 = patrol.step(&cfg, Some(10.0), [0.0, 0.0], 0.2);
        assert!(!r3.is_dwelling);
        assert_eq!(patrol.current_index, 1);

        // Step through full closed loop until at least 1 lap completes.
        for _ in 0..400 {
            let res = patrol.step(&cfg, None, [0.0, 0.0], 1.0 / 30.0);
            assert!(res.position.iter().all(|c| c.is_finite()));
            assert!(res.yaw_rad.is_finite());
        }
        assert!(
            patrol.laps_completed >= 1,
            "closed loop should wrap and count completed laps: {}",
            patrol.laps_completed
        );

        // Toxic NaN/Inf inputs never corrupt state.
        let bad = patrol.step(
            &cfg,
            Some(f64::NAN),
            [f64::INFINITY, f64::NEG_INFINITY],
            f64::NAN,
        );
        assert!(bad.position.iter().all(|c| c.is_finite()));
        assert!(bad.yaw_rad.is_finite());
    }

    #[test]
    fn terrain_z_step_clamping_bounds_stair_and_ledge_jumps() {
        // Large sudden jump upward (+200 uu) is bounded by max_step_up and z speed.
        let stepped_up = clamp_terrain_z_step(100.0, 300.0, 35.0, 45.0, 180.0, 0.1);
        // Rate limit = 180 * 0.1 = 18 uu (smaller than step_up 35 uu).
        assert!((stepped_up - 118.0).abs() < 1e-6, "stepped_up={stepped_up}");

        // Even with high z speed, single step cannot exceed max_step_up (35 uu).
        let capped_up = clamp_terrain_z_step(100.0, 300.0, 35.0, 45.0, 2000.0, 0.25);
        assert!((capped_up - 135.0).abs() < 1e-6, "capped_up={capped_up}");

        // Large drop (-300 uu) is bounded by max_step_down (45 uu).
        let capped_down = clamp_terrain_z_step(100.0, -200.0, 35.0, 45.0, 2000.0, 0.25);
        assert!((capped_down - 55.0).abs() < 1e-6, "capped_down={capped_down}");

        // Non-finite target keeps current_z unchanged.
        assert_eq!(
            clamp_terrain_z_step(42.0, f64::NAN, 35.0, 45.0, 180.0, 0.1),
            42.0
        );
    }

    #[test]
    fn local_separation_pushes_clustered_and_stacked_pawns_apart_by_floor() {
        let cfg = SeparationConfig::default();

        // Two overlapping Bullymongs at same Z: self at (0,0,0), neighbor at (20,0,0).
        let nearby = [SeparationAgent::new([20.0, 0.0, 0.0], 30.0)];
        let imp = compute_local_separation_xy([0.0, 0.0, 0.0], 30.0, &nearby, &cfg);
        assert!(imp[0] < -50.0, "should push away along -X: {:?}", imp);
        assert!(imp[1].abs() < 1e-6);

        // Neighbor on a balcony 200 uu higher is ignored.
        let upstairs = [SeparationAgent::new([5.0, 0.0, 200.0], 30.0)];
        let imp_up = compute_local_separation_xy([0.0, 0.0, 0.0], 30.0, &upstairs, &cfg);
        assert_eq!(imp_up, [0.0, 0.0]);

        // Exact zero-distance stack gets deterministic finite non-zero repulsion.
        let stacked = [SeparationAgent::new([10.0, 10.0, 0.0], 28.0)];
        let imp_stack = compute_local_separation_xy([10.0, 10.0, 0.0], 28.0, &stacked, &cfg);
        let mag = sqrt_f64(imp_stack[0] * imp_stack[0] + imp_stack[1] * imp_stack[1]);
        assert!(mag > 100.0 && mag <= cfg.max_impulse_uu_per_sec + 1e-6);

        // Many stacked neighbors stay clamped to max_impulse_uu_per_sec.
        let crowd = vec![SeparationAgent::new([1.0, 0.0, 0.0], 35.0); 12];
        let imp_crowd = compute_local_separation_xy([0.0, 0.0, 0.0], 35.0, &crowd, &cfg);
        let crowd_mag = sqrt_f64(imp_crowd[0] * imp_crowd[0] + imp_crowd[1] * imp_crowd[1]);
        assert!(crowd_mag <= cfg.max_impulse_uu_per_sec + 1e-6);
    }

    #[test]
    fn smoothed_enemy_path_motion_separates_pair_approaching_same_waypoint() {
        let mut a_pos = [0.0, 0.0, 0.0];
        let mut a_yaw = 0.0;
        let mut b_pos = [4.0, 2.0, 0.0];
        let mut b_yaw = 0.0;
        let goal = [400.0, 0.0, 20.0];
        let sep_cfg = SeparationConfig::default();

        for _ in 0..45 {
            let nb_for_a = [SeparationAgent::new(b_pos, 32.0)];
            let nb_for_b = [SeparationAgent::new(a_pos, 32.0)];
            let out_a = step_smoothed_path_motion(&SmoothedPathStepInput {
                position: a_pos,
                yaw_rad: a_yaw,
                target_waypoint: goal,
                target_ground_z: Some(20.0),
                move_speed_uu: 260.0,
                max_turn_rate_rad_per_sec: 4.5,
                max_step_up_uu: STEP_UP,
                max_step_down_uu: DEFAULT_MAX_STEP_DOWN_UU,
                max_z_speed_uu: DEFAULT_MAX_Z_SPEED_UU,
                self_radius_uu: 32.0,
                neighbors: &nb_for_a,
                separation_cfg: sep_cfg,
                dt_sec: 1.0 / 30.0,
            });
            let out_b = step_smoothed_path_motion(&SmoothedPathStepInput {
                position: b_pos,
                yaw_rad: b_yaw,
                target_waypoint: goal,
                target_ground_z: Some(20.0),
                move_speed_uu: 260.0,
                max_turn_rate_rad_per_sec: 4.5,
                max_step_up_uu: STEP_UP,
                max_step_down_uu: DEFAULT_MAX_STEP_DOWN_UU,
                max_z_speed_uu: DEFAULT_MAX_Z_SPEED_UU,
                self_radius_uu: 32.0,
                neighbors: &nb_for_b,
                separation_cfg: sep_cfg,
                dt_sec: 1.0 / 30.0,
            });
            a_pos = out_a.position;
            a_yaw = out_a.yaw_rad;
            b_pos = out_b.position;
            b_yaw = out_b.yaw_rad;
        }

        let pair_sep = sqrt_f64(
            (a_pos[0] - b_pos[0]) * (a_pos[0] - b_pos[0])
                + (a_pos[1] - b_pos[1]) * (a_pos[1] - b_pos[1]),
        );
        assert!(
            pair_sep > 45.0,
            "pair should separate cleanly rather than stack: pair_sep={pair_sep}"
        );
        assert!(a_pos[0] > 150.0 && b_pos[0] > 150.0);
        assert!((a_pos[2] - 20.0).abs() < 1e-3);
    }
}
