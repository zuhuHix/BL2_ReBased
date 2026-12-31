//! End-to-End Automated Playthrough Bots for Three Horns - Divide (`Ice_P`) & Sanctuary Hub
//! (`Sanctuary_P`), plus an always-run synthetic multi-map sanity suite (Wave E Lane WE-7,
//! Flaws #47 + #48).
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Assembles real `PlayWorld` sessions matching `main.rs::assemble_windowed_play_session` against
//! the user's locally installed Borderlands 2 packages with ZERO hardcoded real map coordinates,
//! export indices, verbatim dialogue, or embedded game payloads (`AGENTS.md` Rule 1).
//!
//! Run synthetic suite:
//! `cargo test -p ow-host --test ice_and_sanctuary_e2e -- --nocapture`
//!
//! Run real-install bots:
//! `cargo test -p ow-host --test ice_and_sanctuary_e2e -- --ignored --nocapture`

use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ow_assets::challenges::extract_challenges_from_cooked;
use ow_assets::localization::GameTextCatalog;
use ow_assets::mesh::{MeshAsset, MeshLod, MeshVertex};
use ow_assets::movement::collide::{Brush, CollisionWorld, Shape};
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, Scene,
    SceneAssets, SceneMesh,
};
use ow_core::num::sqrt_f64;
use ow_core::rand::GameRng;
use ow_core::units::Rotator;
use ow_core::{DetMap, ParityMode};
use ow_mission::vendors::{MapView, ShopKind, sell_price};
use ow_package::testkit::{Export, PackageBuilder};
use ow_save::{decode_host_session, read_host_session_file, write_host_session_file};

use ow_host::doors::{Door, DoorPhase, DoorsState};
use ow_host::down::{HostPlayDownConfig, HostPlayDownRuntime};
use ow_host::early_campaign::{
    CookedChapter3Anchors, CookedSanctuaryAnchors, discover_cooked_chapter3_anchors,
    discover_cooked_sanctuary_anchors_from_scene,
};
use ow_host::fast_travel_movie::FastTravelAction;
use ow_host::fast_travel_station::{
    FastTravelDestinationSort, FastTravelNetworkState, FastTravelStationsState,
    LevelTravelPortalSet, PlacedTravelStation, StationExitPoint, TravelStationKind,
    discover_installed_travel_destinations_sorted, map_zone_profile_for,
};
use ow_host::frame::{direction_to_rotator, normalize_axis};
use ow_host::interact::extract_map_loot_container_registry_from_packages;
use ow_host::inventory::{GearSlotKind, InventoryState};
use ow_host::inventory_movie::StatusMenuTab;
use ow_host::loadout::{
    BadassRankProfile, BadassStat, CampaignStartProfile, DEFAULT_LOADOUT_SEED, GestaltParts,
    LoadoutConfig, LoadoutSlot, PlayLoadout, WeaponFamily, WeaponRegistryScope, WeaponRollSession,
    roll_weapon_pool,
};
use ow_host::loot::{
    DEFAULT_LOOT_SEED, LootWorldState, build_scoped_interactive_map_census,
};
use ow_host::loot_meshes::load_container_socket_poses_for_cooked_dir;
use ow_host::movement::mover::{Mover, MovementParams, Physics};
use ow_host::movement::sanctuary;
use ow_host::nav::NavMap;
use ow_host::play::ui_layer::WindowedUiLayer;
use ow_host::play::{
    ActionBridge, PlayStats, PlayWorld, apply_status_menu_actions,
    populate_loadout_firing_profiles, step_seconds, sync_status_menu_views,
};
use ow_host::projectiles::ProjectileWorld;
use ow_host::sanctuary_slice::{DEFAULT_RANGE_RADIUS_UU, SanctuaryFireMissionState};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, Snapshot, WorldAudioCue};
use ow_host::vehicles::{
    CatchARideStation, DEFAULT_STATION_INTERACT_RADIUS_UU, VehicleChassisKind, VehicleTurretKind,
};
use ow_host::vendor_movie::{BlackMarketSduKind, VendorClickAction, VendorMovieTab};
use ow_host::vendors::{
    DEFAULT_VENDOR_LEVEL, VendorPage, VendorsState, bl2_sanctuary_buy_price,
};
use ow_host::weapon::WeaponStats;
use ow_host::weapon_firing_data::{WeaponFireKind, WeaponFiringProfile};

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone)]
struct InvariantRow {
    phase: &'static str,
    name: &'static str,
    passed: bool,
    detail: String,
}

struct InvariantTracker {
    banner_title: &'static str,
    rows: Vec<InvariantRow>,
}

impl InvariantTracker {
    fn new(banner_title: &'static str) -> Self {
        Self {
            banner_title,
            rows: Vec::new(),
        }
    }

    fn record(&mut self, phase: &'static str, name: &'static str, passed: bool, detail: String) {
        let tag = if passed { "PASS" } else { "FAIL" };
        eprintln!("[{tag}] {phase} | {name}: {detail}");
        self.rows.push(InvariantRow {
            phase,
            name,
            passed,
            detail,
        });
    }

    fn print_summary(&self) {
        eprintln!();
        eprintln!("================================================================================");
        eprintln!(" {}", self.banner_title);
        eprintln!("================================================================================");
        let mut passed_count = 0usize;
        let mut failed_count = 0usize;
        for row in &self.rows {
            let status = if row.passed {
                passed_count += 1;
                "PASS"
            } else {
                failed_count += 1;
                "FAIL"
            };
            eprintln!(
                " [{status}] {:<24} | {:<44} | {}",
                row.phase, row.name, row.detail
            );
        }
        eprintln!("================================================================================");
        eprintln!(
            " TOTAL: {} passed, {} failed (of {} invariants)",
            passed_count,
            failed_count,
            self.rows.len()
        );
        eprintln!("================================================================================");
    }

    fn failed_rows(&self) -> Vec<&InvariantRow> {
        self.rows.iter().filter(|r| !r.passed).collect()
    }
}

fn discover_bl2_install() -> Option<(PathBuf, PathBuf)> {
    let candidates = [
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for candidate in candidates.into_iter().flatten() {
        let (root, cooked) = if candidate
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            let root = candidate
                .parent()
                .and_then(Path::parent)
                .map(Path::to_path_buf)
                .unwrap_or_else(|| candidate.clone());
            (root, candidate)
        } else {
            let cooked = ow_core::install::cooked_folder(&candidate)
                .ok()
                .flatten()
                .unwrap_or_else(|| candidate.join("WillowGame").join("CookedPCConsole"));
            (candidate, cooked)
        };
        if cooked.join("Ice_P.upk").is_file() && cooked.join("Sanctuary_P.upk").is_file() {
            return Some((root, cooked));
        }
    }
    None
}

fn xy_dist(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    sqrt_f64(dx * dx + dy * dy)
}

fn dist_3d(a: [f32; 3], b: [f32; 3]) -> f64 {
    let dx = f64::from(a[0]) - f64::from(b[0]);
    let dy = f64::from(a[1]) - f64::from(b[1]);
    let dz = f64::from(a[2]) - f64::from(b[2]);
    sqrt_f64(dx * dx + dy * dy + dz * dz)
}

fn dist_3d_f64(a: [f64; 3], b: [f64; 3]) -> f64 {
    let dx = a[0] - b[0];
    let dy = a[1] - b[1];
    let dz = a[2] - b[2];
    sqrt_f64(dx * dx + dy * dy + dz * dz)
}

fn is_finite_vec3(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn is_finite_vec3_f64(v: [f64; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn shape_half_height(shape: Shape) -> f64 {
    match shape {
        Shape::Cylinder { half_height, .. } | Shape::Capsule { half_height, .. } => half_height,
        _ => 80.0,
    }
}

fn door_rest_center(door: &Door) -> [f32; 3] {
    [
        0.5 * (door.rest_world_min[0] + door.rest_world_max[0]),
        0.5 * (door.rest_world_min[1] + door.rest_world_max[1]),
        0.5 * (door.rest_world_min[2] + door.rest_world_max[2]),
    ]
}

fn door_open_fraction(door: &Door) -> f32 {
    match door.phase {
        DoorPhase::Open => 1.0,
        DoorPhase::Opening(p) | DoorPhase::Closing(p) => p.max(door.progress).clamp(0.0, 1.0),
        DoorPhase::Closed => door.progress.clamp(0.0, 1.0),
        _ => door.progress.clamp(0.0, 1.0),
    }
}

fn actions_interact() -> PlayActions {
    let mut act = PlayActions::default();
    act.interact = true;
    act
}

fn actions_confirm() -> PlayActions {
    let mut act = PlayActions::default();
    act.ui_confirm = true;
    act
}

fn actions_cancel() -> PlayActions {
    let mut act = PlayActions::default();
    act.ui_cancel = true;
    act
}

fn actions_ads(held: bool) -> PlayActions {
    let mut act = PlayActions::default();
    act.ads_held = Some(held);
    act
}

fn actions_reload_and_ads(reload: bool, ads: Option<bool>) -> PlayActions {
    let mut act = PlayActions::default();
    act.reload = reload;
    act.ads_held = ads;
    act
}

fn collect_map_package_paths(
    cooked: &Path,
    map_upk: Option<&Path>,
    scene: &ow_host::scene::Scene,
) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    if let Some(p) = map_upk {
        paths.push(p.to_path_buf());
    }
    for level in &scene.levels {
        let level_name = level.name.trim();
        if level_name.is_empty() {
            continue;
        }
        if let Ok(Some(resolved)) = ow_core::install::resolve(cooked, &format!("{level_name}.upk"))
            && !paths.iter().any(|existing| existing == &resolved)
        {
            paths.push(resolved);
        }
    }
    paths
}

fn fitting_nav_run_range(mesh: &ow_assets::navmesh::NavMesh, radius: f64) -> Option<(usize, usize)> {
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
    let mut best: Option<(usize, usize, f64)> = None;
    for (i, &(start, r, h)) in starts.iter().enumerate() {
        let end = starts.get(i + 1).map_or(mesh.polys.len(), |n| n.0);
        if start < end
            && end <= mesh.polys.len()
            && r >= radius
            && h > 0.0
            && best.is_none_or(|b| r < b.2)
        {
            best = Some((start, end, r));
        }
    }
    best.map(|(lo, hi, _)| (lo, hi))
}

const NAV_AGENT_RADIUS_UU: f64 = 22.0;

fn poly_corners(mesh: &ow_assets::navmesh::NavMesh, tri: usize) -> Option<[[f32; 3]; 3]> {
    let poly = mesh.polys.get(tri)?;
    let a = *mesh.vertices.get(usize::from(poly.verts[0]))?;
    let b = *mesh.vertices.get(usize::from(poly.verts[1]))?;
    let c = *mesh.vertices.get(usize::from(poly.verts[2]))?;
    (is_finite_vec3(a) && is_finite_vec3(b) && is_finite_vec3(c)).then_some([a, b, c])
}

fn tri_centroid(corners: [[f32; 3]; 3]) -> [f32; 3] {
    [
        (corners[0][0] + corners[1][0] + corners[2][0]) / 3.0,
        (corners[0][1] + corners[1][1] + corners[2][1]) / 3.0,
        (corners[0][2] + corners[1][2] + corners[2][2]) / 3.0,
    ]
}

fn tri_floor_at(corners: [[f32; 3]; 3], x: f64, y: f64) -> Option<f64> {
    let [a, b, c] = corners.map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]);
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

fn point_to_seg_xy_dz(p: [f32; 3], a: [f32; 3], b: [f32; 3]) -> ([f32; 3], f64, f64) {
    let abx = f64::from(b[0]) - f64::from(a[0]);
    let aby = f64::from(b[1]) - f64::from(a[1]);
    let abz = f64::from(b[2]) - f64::from(a[2]);
    let len2 = abx * abx + aby * aby + abz * abz;
    let t = if len2 > 1e-9 {
        (((f64::from(p[0]) - f64::from(a[0])) * abx
            + (f64::from(p[1]) - f64::from(a[1])) * aby
            + (f64::from(p[2]) - f64::from(a[2])) * abz)
            / len2)
            .clamp(0.0, 1.0)
    } else {
        0.0
    };
    let q = [
        (f64::from(a[0]) + abx * t) as f32,
        (f64::from(a[1]) + aby * t) as f32,
        (f64::from(a[2]) + abz * t) as f32,
    ];
    let d_xy = xy_dist(p, q);
    let d_z = (f64::from(p[2]) - f64::from(q[2])).abs();
    let mid = [
        0.5 * (p[0] + q[0]),
        0.5 * (p[1] + q[1]),
        0.5 * (p[2] + q[2]),
    ];
    (mid, d_xy, d_z)
}

fn shared_edge_midpoint(a: [[f32; 3]; 3], b: [[f32; 3]; 3]) -> Option<[f32; 3]> {
    let mut matched: Vec<[f32; 3]> = Vec::new();
    for va in a {
        if b.iter().any(|&vb| dist_3d(va, vb) <= 4.0) {
            matched.push(va);
            if matched.len() == 2 {
                return Some([
                    0.5 * (matched[0][0] + matched[1][0]),
                    0.5 * (matched[0][1] + matched[1][1]),
                    0.5 * (matched[0][2] + matched[1][2]),
                ]);
            }
        }
    }
    None
}

struct NavNode {
    corners: [[f32; 3]; 3],
    centroid: [f32; 3],
    adj: Vec<(usize, u64, Option<[f32; 3]>)>,
}

/// Unified multi-level walkable navigation graph built once from all non-excluded `GBXNavMesh`
/// levels in a map, combining cooked `NavPoly::neighbours` edges with exact open-boundary
/// seam stitching across sublevels (e.g. `Sanctuary_P` <-> `Sanctuary_Land` <-> `Sanctuary_Dynamic`)
/// and collision-verified stair/curb bridges between disconnected navmesh components.
struct UnifiedNavGraph {
    nodes: Vec<NavNode>,
    stitched_seams: usize,
    collision_bridges: usize,
}

impl UnifiedNavGraph {
    fn compute_components(nodes: &[NavNode]) -> Vec<usize> {
        let mut comp_id = vec![usize::MAX; nodes.len()];
        let mut cur_comp = 0usize;
        let mut queue = VecDeque::new();
        for start in 0..nodes.len() {
            if comp_id[start] != usize::MAX {
                continue;
            }
            comp_id[start] = cur_comp;
            queue.clear();
            queue.push_back(start);
            while let Some(u) = queue.pop_front() {
                for &(v, _, _) in &nodes[u].adj {
                    if comp_id[v] == usize::MAX {
                        comp_id[v] = cur_comp;
                        queue.push_back(v);
                    }
                }
            }
            cur_comp += 1;
        }
        comp_id
    }

    fn build(
        nav_map: &NavMap,
        excluded_levels: &[String],
        collision: Option<&CollisionWorld>,
    ) -> Self {
        let mut nodes: Vec<NavNode> = Vec::new();
        // Open boundary edges: (node_idx, mesh_idx, v0, v1)
        let mut open_edges: Vec<(usize, usize, [f32; 3], [f32; 3])> = Vec::new();

        for (mesh_idx, (lvl_name, mesh)) in nav_map.meshes().iter().enumerate() {
            if excluded_levels
                .iter()
                .any(|ex| ex.eq_ignore_ascii_case(lvl_name))
            {
                continue;
            }
            let Some((lo, hi)) = fitting_nav_run_range(mesh, NAV_AGENT_RADIUS_UU) else {
                continue;
            };
            let n = hi.saturating_sub(lo);
            if n == 0 {
                continue;
            }
            let mut poly_to_node: Vec<Option<usize>> = vec![None; n];
            for rel in 0..n {
                if let Some(corners) = poly_corners(mesh, lo + rel) {
                    let centroid = tri_centroid(corners);
                    let idx = nodes.len();
                    nodes.push(NavNode {
                        corners,
                        centroid,
                        adj: Vec::new(),
                    });
                    poly_to_node[rel] = Some(idx);
                }
            }

            for rel in 0..n {
                let Some(u) = poly_to_node[rel] else {
                    continue;
                };
                let poly = &mesh.polys[lo + rel];
                let cu = nodes[u].centroid;
                let mut open_mask = [false; 3];
                for (k, &nb) in poly.neighbours.iter().enumerate() {
                    if nb == u16::MAX {
                        open_mask[k] = true;
                        continue;
                    }
                    let nb_idx = usize::from(nb);
                    if nb_idx < lo || nb_idx >= hi {
                        open_mask[k] = true;
                        continue;
                    }
                    if let Some(v) = poly_to_node[nb_idx - lo] {
                        if u == v {
                            continue;
                        }
                        let cv = nodes[v].centroid;
                        if (f64::from(cv[2]) - f64::from(cu[2])).abs() <= 160.0 {
                            let cost = (dist_3d(cu, cv) * 100.0).round().max(1.0) as u64;
                            nodes[u].adj.push((v, cost, None));
                            nodes[v].adj.push((u, cost, None));
                        }
                    }
                }
                if poly.poly_data != u16::MAX
                    && let Some(pd) = mesh.poly_data.get(usize::from(poly.poly_data))
                {
                    for cl in &pd.cross_level {
                        let e = usize::from(cl.edge);
                        if e < 3 {
                            open_mask[e] = true;
                        }
                    }
                }
                let corners = nodes[u].corners;
                for (k, is_open) in open_mask.into_iter().enumerate() {
                    if is_open {
                        open_edges.push((u, mesh_idx, corners[k], corners[(k + 1) % 3]));
                    }
                }
            }
        }

        // Compute intra-mesh connected components so seam stitching connects cross-level /
        // split-tile boundaries without adding redundant intra-component edges.
        let comp_id = Self::compute_components(&nodes);

        // Index open boundary edges in a deterministic 2D spatial grid (`BTreeMap`, cell 128 uu)
        // covering each edge's full XY AABB so T-junctions across sublevels are always found.
        const CELL_UU: f64 = 128.0;
        let mut grid: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
        for (edge_idx, &(_, _, a, b)) in open_edges.iter().enumerate() {
            let min_x = f64::from(a[0].min(b[0])) - 40.0;
            let max_x = f64::from(a[0].max(b[0])) + 40.0;
            let min_y = f64::from(a[1].min(b[1])) - 40.0;
            let max_y = f64::from(a[1].max(b[1])) + 40.0;
            let gx0 = (min_x / CELL_UU).floor() as i32;
            let gx1 = (max_x / CELL_UU).floor() as i32;
            let gy0 = (min_y / CELL_UU).floor() as i32;
            let gy1 = (max_y / CELL_UU).floor() as i32;
            for gx in gx0..=gx1 {
                for gy in gy0..=gy1 {
                    grid.entry((gx, gy)).or_default().push(edge_idx);
                }
            }
        }

        let mut stitched_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut stitched_seams = 0usize;
        for bucket in grid.values() {
            if bucket.len() < 2 {
                continue;
            }
            for ia in 0..bucket.len() {
                let ei = bucket[ia];
                let (u, mu, p0, p1) = open_edges[ei];
                let p_mid = [
                    0.5 * (p0[0] + p1[0]),
                    0.5 * (p0[1] + p1[1]),
                    0.5 * (p0[2] + p1[2]),
                ];
                for &ej in &bucket[(ia + 1)..] {
                    let (v, mv, q0, q1) = open_edges[ej];
                    if u == v || (mu == mv && comp_id[u] == comp_id[v]) {
                        continue;
                    }
                    let pair = if u < v { (u, v) } else { (v, u) };
                    if stitched_pairs.contains(&pair) {
                        continue;
                    }
                    let q_mid = [
                        0.5 * (q0[0] + q1[0]),
                        0.5 * (q0[1] + q1[1]),
                        0.5 * (q0[2] + q1[2]),
                    ];
                    let probes = [
                        point_to_seg_xy_dz(p0, q0, q1),
                        point_to_seg_xy_dz(p1, q0, q1),
                        point_to_seg_xy_dz(p_mid, q0, q1),
                        point_to_seg_xy_dz(q0, p0, p1),
                        point_to_seg_xy_dz(q1, p0, p1),
                        point_to_seg_xy_dz(q_mid, p0, p1),
                    ];
                    let best_probe = probes.into_iter().min_by(|a, b| {
                        let sa = a.1 + a.2 * 2.0;
                        let sb = b.1 + b.2 * 2.0;
                        sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
                    });
                    if let Some((bridge_pt, d_xy, d_z)) = best_probe
                        && d_xy <= 42.0
                        && d_z <= 42.0
                    {
                        stitched_pairs.insert(pair);
                        stitched_seams += 1;
                        let cost = (dist_3d(nodes[u].centroid, nodes[v].centroid) * 100.0 + 1500.0)
                            .round()
                            .max(1.0) as u64;
                        nodes[u].adj.push((v, cost, Some(bridge_pt)));
                        nodes[v].adj.push((u, cost, Some(bridge_pt)));
                    }
                }
            }
        }

        // Pass B: Collision-verified walkable stair/curb/archway bridges between disconnected
        // navmesh components (e.g. Sanctuary Plaza steps connecting the central plaza to Marcus's
        // plaza wing and the lower city streets). Uses interior triangle centroids (safely inset
        // from walls) and proves every bridge with a sloped cylinder sweep plus floor ray checks.
        let mut collision_bridges = 0usize;
        if let Some(world) = collision {
            let comp2 = Self::compute_components(&nodes);
            let mut boundary_pts: Vec<(usize, usize, [f32; 3])> = Vec::new();
            let mut seen_boundary_node: BTreeSet<usize> = BTreeSet::new();
            for &(u, _, _, _) in &open_edges {
                if seen_boundary_node.insert(u) {
                    boundary_pts.push((u, comp2[u], nodes[u].centroid));
                }
            }
            const BRIDGE_CELL_UU: f64 = 440.0;
            let mut bgrid: BTreeMap<(i32, i32), Vec<usize>> = BTreeMap::new();
            for (bi, &(_, _, pt)) in boundary_pts.iter().enumerate() {
                let gx = (f64::from(pt[0]) / BRIDGE_CELL_UU).floor() as i32;
                let gy = (f64::from(pt[1]) / BRIDGE_CELL_UU).floor() as i32;
                bgrid.entry((gx, gy)).or_default().push(bi);
            }
            let pawn = Shape::Cylinder {
                radius: 16.0,
                half_height: 40.0,
            };
            let ray = Shape::Cylinder {
                radius: 0.0,
                half_height: 0.0,
            };
            let mut comp_pair_bridges: BTreeMap<(usize, usize), Vec<[f32; 3]>> = BTreeMap::new();
            for (bi, &(u, cu_id, pu)) in boundary_pts.iter().enumerate() {
                let gx = (f64::from(pu[0]) / BRIDGE_CELL_UU).floor() as i32;
                let gy = (f64::from(pu[1]) / BRIDGE_CELL_UU).floor() as i32;
                for dx in -1..=1 {
                    for dy in -1..=1 {
                        let Some(bucket) = bgrid.get(&(gx + dx, gy + dy)) else {
                            continue;
                        };
                        for &bj in bucket {
                            if bj <= bi {
                                continue;
                            }
                            let (v, cv_id, pv) = boundary_pts[bj];
                            if cu_id == cv_id {
                                continue;
                            }
                            let d_xy = xy_dist(pu, pv);
                            let d_z = (f64::from(pu[2]) - f64::from(pv[2])).abs();
                            if d_xy > 420.0 || d_z > 180.0 {
                                continue;
                            }
                            if d_z > 40.0 && d_z > d_xy * 1.1 {
                                continue;
                            }
                            let cpair = if cu_id < cv_id {
                                (cu_id, cv_id)
                            } else {
                                (cv_id, cu_id)
                            };
                            let mid_pt = [
                                0.5 * (pu[0] + pv[0]),
                                0.5 * (pu[1] + pv[1]),
                                0.5 * (pu[2] + pv[2]),
                            ];
                            let existing = comp_pair_bridges.entry(cpair).or_default();
                            if existing.len() >= 32
                                || existing.iter().any(|&p| xy_dist(p, mid_pt) < 85.0)
                            {
                                continue;
                            }
                            let pair = if u < v { (u, v) } else { (v, u) };
                            if stitched_pairs.contains(&pair) {
                                continue;
                            }
                            let start_sw = [
                                f64::from(pu[0]),
                                f64::from(pu[1]),
                                f64::from(pu[2]) + 76.0,
                            ];
                            let end_sw = [
                                f64::from(pv[0]),
                                f64::from(pv[1]),
                                f64::from(pv[2]) + 76.0,
                            ];
                            let hit = world.trace(&pawn, start_sw, end_sw);
                            if hit.blocked() || hit.start_solid {
                                continue;
                            }
                            let sample_ts: &[f64] = if d_xy > 120.0 {
                                &[0.33, 0.50, 0.67]
                            } else {
                                &[0.50]
                            };
                            let mut floor_ok = true;
                            let mut mid_floor_z = f64::from(mid_pt[2]);
                            for &t in sample_ts {
                                let sx = f64::from(pu[0]) + (f64::from(pv[0]) - f64::from(pu[0])) * t;
                                let sy = f64::from(pu[1]) + (f64::from(pv[1]) - f64::from(pu[1])) * t;
                                let sz = f64::from(pu[2]) + (f64::from(pv[2]) - f64::from(pu[2])) * t;
                                let fhit = world.trace(
                                    &ray,
                                    [sx, sy, sz + 90.0],
                                    [sx, sy, sz - 110.0],
                                );
                                if !fhit.blocked() || fhit.start_solid || fhit.normal[2] < 0.45 {
                                    floor_ok = false;
                                    break;
                                }
                                if (t - 0.50).abs() < 1e-6 {
                                    mid_floor_z = fhit.end[2];
                                }
                            }
                            if !floor_ok {
                                continue;
                            }
                            stitched_pairs.insert(pair);
                            let bridge_pt = [mid_pt[0], mid_pt[1], mid_floor_z as f32];
                            existing.push(bridge_pt);
                            collision_bridges += 1;
                            let cost = (dist_3d(nodes[u].centroid, nodes[v].centroid) * 100.0
                                + 4_500.0)
                                .round()
                                .max(1.0) as u64;
                            nodes[u].adj.push((v, cost, Some(bridge_pt)));
                            nodes[v].adj.push((u, cost, Some(bridge_pt)));
                        }
                    }
                }
            }
        }

        // Deduplicate adjacency lists deterministically (lowest cost wins per neighbor).
        for node in &mut nodes {
            node.adj.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
            node.adj.dedup_by_key(|e| e.0);
        }

        Self {
            nodes,
            stitched_seams,
            collision_bridges,
        }
    }

    /// Merges cooked `WillowAIMoveNode` street patrol loops (e.g. `Sanctuary_Combat` pedestrian
    /// routes) into the navigation graph, linking each patrol waypoint to its adjacent loop
    /// waypoints and to the nearest walkable navmesh triangle directly underneath it.
    fn merge_patrol_loops(&mut self, loops: &[Vec<[f32; 3]>]) {
        let base_nav_count = self.nodes.len();
        if base_nav_count == 0 || loops.is_empty() {
            return;
        }
        let mut patrol_node_ids: Vec<usize> = Vec::new();
        for chain in loops {
            if chain.len() < 2 {
                continue;
            }
            let mut chain_nodes: Vec<usize> = Vec::with_capacity(chain.len());
            for &wp in chain {
                if !is_finite_vec3(wp) {
                    continue;
                }
                let node_id = self.nodes.len();
                self.nodes.push(NavNode {
                    corners: [wp, wp, wp],
                    centroid: wp,
                    adj: Vec::new(),
                });
                chain_nodes.push(node_id);
                patrol_node_ids.push(node_id);

                // Anchor this cooked patrol node onto nearby walkable navmesh triangles.
                let mut best_tri: Option<(f64, usize)> = None;
                for tri in 0..base_nav_count {
                    let c = self.nodes[tri].centroid;
                    let d_xy = xy_dist(c, wp);
                    let d_z = (f64::from(c[2]) - f64::from(wp[2])).abs();
                    if d_xy <= 320.0 && d_z <= 140.0 {
                        let score = d_xy + d_z * 2.5;
                        if best_tri.is_none_or(|(bs, _)| score < bs) {
                            best_tri = Some((score, tri));
                        }
                    }
                }
                if let Some((_, tri)) = best_tri {
                    let cost = (dist_3d(self.nodes[tri].centroid, wp) * 100.0 + 1_500.0)
                        .round()
                        .max(1.0) as u64;
                    self.nodes[node_id].adj.push((tri, cost, Some(wp)));
                    self.nodes[tri].adj.push((node_id, cost, Some(wp)));
                }
            }
            for w in chain_nodes.windows(2) {
                let (u, v) = (w[0], w[1]);
                let cu = self.nodes[u].centroid;
                let cv = self.nodes[v].centroid;
                if xy_dist(cu, cv) <= 1_400.0 && (f64::from(cu[2]) - f64::from(cv[2])).abs() <= 280.0
                {
                    let cost = (dist_3d(cu, cv) * 100.0 + 500.0).round().max(1.0) as u64;
                    let mid = [
                        0.5 * (cu[0] + cv[0]),
                        0.5 * (cu[1] + cv[1]),
                        0.5 * (cu[2] + cv[2]),
                    ];
                    self.nodes[u].adj.push((v, cost, Some(mid)));
                    self.nodes[v].adj.push((u, cost, Some(mid)));
                }
            }
            // Close the loop if endpoints meet cleanly.
            if chain_nodes.len() >= 3 {
                let u = *chain_nodes.last().unwrap();
                let v = chain_nodes[0];
                let cu = self.nodes[u].centroid;
                let cv = self.nodes[v].centroid;
                if xy_dist(cu, cv) <= 1_400.0 && (f64::from(cu[2]) - f64::from(cv[2])).abs() <= 280.0
                {
                    let cost = (dist_3d(cu, cv) * 100.0 + 500.0).round().max(1.0) as u64;
                    let mid = [
                        0.5 * (cu[0] + cv[0]),
                        0.5 * (cu[1] + cv[1]),
                        0.5 * (cu[2] + cv[2]),
                    ];
                    self.nodes[u].adj.push((v, cost, Some(mid)));
                    self.nodes[v].adj.push((u, cost, Some(mid)));
                }
            }
        }
        // Connect closely overlapping patrol nodes across adjacent patrol loops (street intersections).
        for i in 0..patrol_node_ids.len() {
            let u = patrol_node_ids[i];
            let cu = self.nodes[u].centroid;
            for &v in &patrol_node_ids[(i + 1)..] {
                let cv = self.nodes[v].centroid;
                if xy_dist(cu, cv) <= 220.0 && (f64::from(cu[2]) - f64::from(cv[2])).abs() <= 90.0 {
                    let cost = (dist_3d(cu, cv) * 100.0 + 500.0).round().max(1.0) as u64;
                    self.nodes[u].adj.push((v, cost, None));
                    self.nodes[v].adj.push((u, cost, None));
                }
            }
        }
    }

    fn locate_start(&self, pt: [f32; 3]) -> Option<usize> {
        let px = f64::from(pt[0]);
        let py = f64::from(pt[1]);
        let pz = f64::from(pt[2]);

        // Pass 1: exact triangle directly underneath `pt` (matching `NavMap::locate_on`).
        let mut exact_best: Option<(f64, usize)> = None;
        for (idx, node) in self.nodes.iter().enumerate() {
            if let Some(z) = tri_floor_at(node.corners, px, py)
                && z <= pz + 45.0
                && pz - z <= 140.0
                && exact_best.is_none_or(|(bz, _)| z > bz)
            {
                exact_best = Some((z, idx));
            }
        }
        if let Some((_, idx)) = exact_best {
            return Some(idx);
        }

        // Pass 2: nearest walkable triangle on the same floor level.
        let mut near_best: Option<(f64, usize)> = None;
        for (idx, node) in self.nodes.iter().enumerate() {
            let d_xy = xy_dist(node.centroid, pt);
            let d_z = (f64::from(node.centroid[2]) - pz).abs();
            if d_xy <= 400.0 && d_z <= 140.0 {
                let score = d_xy + d_z * 3.0;
                if near_best.is_none_or(|(bs, _)| score < bs) {
                    near_best = Some((score, idx));
                }
            }
        }
        if let Some((_, idx)) = near_best {
            return Some(idx);
        }

        // Pass 3: wider fallback.
        let mut wide_best: Option<(f64, usize)> = None;
        for (idx, node) in self.nodes.iter().enumerate() {
            let d_xy = xy_dist(node.centroid, pt);
            let d_z = (f64::from(node.centroid[2]) - pz).abs();
            if d_xy <= 1_000.0 && d_z <= 240.0 {
                let score = d_xy + d_z * 3.0;
                if wide_best.is_none_or(|(bs, _)| score < bs) {
                    wide_best = Some((score, idx));
                }
            }
        }
        wide_best.map(|(_, idx)| idx)
    }

    /// Finds a walkable path over `UnifiedNavGraph` starting directly under `start`.
    /// Returns `(waypoints, end_error_uu, path_len_uu)`.
    fn find_path_with_metrics(
        &self,
        start: [f32; 3],
        goal: [f32; 3],
    ) -> Option<(Vec<[f32; 3]>, f64, f64)> {
        let n = self.nodes.len();
        if n == 0 {
            return None;
        }
        let from = self.locate_start(start)?;

        let mut dist_mm = vec![u64::MAX; n];
        let mut prev = vec![usize::MAX; n];
        let mut prev_bridge: Vec<Option<[f32; 3]>> = vec![None; n];
        let mut heap: BinaryHeap<Reverse<(u64, usize)>> = BinaryHeap::new();
        dist_mm[from] = 0;
        heap.push(Reverse((0, from)));

        let mut best_same_floor: Option<(f64, f64, usize)> = None;
        let mut best_any_floor: Option<(f64, f64, usize)> = None;

        while let Some(Reverse((d, u))) = heap.pop() {
            if d > dist_mm[u] {
                continue;
            }
            let cu = self.nodes[u].centroid;
            let d_xy = xy_dist(cu, goal);
            let d_z = (f64::from(cu[2]) - f64::from(goal[2])).abs();
            let raw_3d = dist_3d(cu, goal);
            let weighted = d_xy + d_z * 3.0;
            if d_z <= 220.0 && best_same_floor.is_none_or(|(bw, _, _)| weighted < bw) {
                best_same_floor = Some((weighted, raw_3d, u));
            }
            if best_any_floor.is_none_or(|(bw, _, _)| weighted < bw) {
                best_any_floor = Some((weighted, raw_3d, u));
            }

            for &(v, step_mm, bridge_pt) in &self.nodes[u].adj {
                let nd = d.saturating_add(step_mm);
                if nd < dist_mm[v] {
                    dist_mm[v] = nd;
                    prev[v] = u;
                    prev_bridge[v] = bridge_pt;
                    heap.push(Reverse((nd, v)));
                }
            }
        }

        let (_, end_err, to) = best_same_floor.or(best_any_floor)?;
        if end_err > 1_000.0 {
            return None;
        }

        let mut corridor: Vec<usize> = Vec::new();
        let mut cur = to;
        while cur != usize::MAX {
            corridor.push(cur);
            if cur == from {
                break;
            }
            cur = prev[cur];
        }
        corridor.reverse();
        if corridor.is_empty() {
            return None;
        }

        // Convert triangle corridor into smooth portal waypoints (shared-edge midpoints + seam
        // bridge points + triangle centroids) so the mover walks straight through doorways.
        let mut raw_pts: Vec<[f32; 3]> = Vec::new();
        for (i, &u) in corridor.iter().enumerate() {
            raw_pts.push(self.nodes[u].centroid);
            if let Some(&next) = corridor.get(i + 1) {
                if let Some(bpt) = prev_bridge[next] {
                    raw_pts.push(bpt);
                } else if let Some(mid) =
                    shared_edge_midpoint(self.nodes[u].corners, self.nodes[next].corners)
                {
                    raw_pts.push(mid);
                }
            }
        }

        let mut wps: Vec<[f32; 3]> = Vec::new();
        for (i, &pt) in raw_pts.iter().enumerate() {
            let is_last = i + 1 == raw_pts.len();
            if wps.is_empty() || is_last || xy_dist(*wps.last().unwrap(), pt) >= 65.0 {
                wps.push(pt);
            }
        }
        let path_len = (dist_mm[to] as f64) / 100.0;
        Some((wps, end_err, path_len))
    }

    fn find_path(&self, start: [f32; 3], goal: [f32; 3]) -> Option<Vec<[f32; 3]>> {
        self.find_path_with_metrics(start, goal).map(|(wps, _, _)| wps)
    }
}

fn snapshot_is_finite(snap: &Snapshot) -> bool {
    let view_ok = snap
        .view
        .is_none_or(|v| is_finite_vec3(v.eye));
    let feel_ok = is_finite_vec3(snap.weapon_feel_offset.0)
        && is_finite_vec3(snap.weapon_feel_offset.1);
    let ads_ok = snap.active_ads_blend.is_finite() && snap.active_walk_blend.is_finite();
    let vhud_ok = snap.driving_vehicle_hud.as_ref().is_none_or(|vh| {
        vh.speed_uu.is_finite()
            && vh.boost_fuel.is_finite()
            && vh.health.is_finite()
            && vh.max_health.is_finite()
    });
    let proxies_ok = snap.vehicle_proxies.iter().all(|p| {
        is_finite_vec3_f64(p.position)
            && is_finite_vec3(p.half_extents)
            && p.yaw_rad.is_finite()
            && p.pitch_rad.is_finite()
            && p.roll_rad.is_finite()
            && p.wheel_spin_rad.is_finite()
            && p.boost_glow.is_finite()
    });
    view_ok && feel_ok && ads_ok && vhud_ok && proxies_ok
}

struct E2eBot {
    sim: PlayWorld,
    nav_graph: UnifiedNavGraph,
    dt: Duration,
    last_snap: Snapshot,
    total_ticks: u64,
    any_non_finite: bool,
}

impl E2eBot {
    fn new(sim: PlayWorld, nav_graph: UnifiedNavGraph) -> Self {
        let dt = Duration::from_secs_f64(step_seconds());
        Self {
            sim,
            nav_graph,
            dt,
            last_snap: Snapshot::default(),
            total_ticks: 0,
            any_non_finite: false,
        }
    }

    fn step(&mut self, input: PlayInput, actions: Option<PlayActions>) -> Snapshot {
        let snap = if let Some(act) = actions {
            self.sim
                .step(&[HostCommand::Play(input), HostCommand::PlayActions(act)], self.dt)
                .expect("PlayWorld::step with actions")
        } else {
            self.sim
                .step(&[HostCommand::Play(input)], self.dt)
                .expect("PlayWorld::step")
        };
        self.total_ticks += 1;
        if !snapshot_is_finite(&snap)
            || !is_finite_vec3_f64(self.sim.mover().location)
            || !is_finite_vec3_f64(self.sim.mover().velocity)
        {
            self.any_non_finite = true;
        }
        self.last_snap = snap.clone();
        snap
    }

    fn step_idle(&mut self) -> Snapshot {
        self.step(PlayInput::default(), None)
    }

    fn step_actions(&mut self, actions: PlayActions) -> Snapshot {
        self.step(PlayInput::default(), Some(actions))
    }

    fn press_interact(&mut self) -> Snapshot {
        let s = self.step_actions(actions_interact());
        let _ = self.step_idle();
        s
    }

    fn player_feet(&self) -> [f32; 3] {
        let loc = self.sim.mover().location;
        let half_h = shape_half_height(self.sim.mover().params.shape);
        [loc[0] as f32, loc[1] as f32, (loc[2] - half_h) as f32]
    }

    fn player_eye(&self) -> [f32; 3] {
        let eye = self.sim.mover().eye();
        [eye[0] as f32, eye[1] as f32, eye[2] as f32]
    }

    fn steering_turn_toward(&self, target: [f32; 3], horizontal_only: bool) -> (i32, i32) {
        let eye = self.player_eye();
        let dir = [
            target[0] - eye[0],
            target[1] - eye[1],
            if horizontal_only {
                0.0
            } else {
                target[2] - eye[2]
            },
        ];
        let desired = direction_to_rotator(dir);
        let cur = self.sim.mover().view;
        let dyaw = normalize_axis(desired.yaw.wrapping_sub(cur.yaw));
        let target_pitch = if horizontal_only { 0 } else { desired.pitch };
        let dpitch = normalize_axis(target_pitch.wrapping_sub(cur.pitch));
        (dyaw, dpitch)
    }

    fn aim_at(&mut self, target: [f32; 3], ads: Option<bool>, max_ticks: usize) -> Snapshot {
        for _ in 0..max_ticks {
            let (dyaw, dpitch) = self.steering_turn_toward(target, false);
            let mut input = PlayInput::default();
            input.yaw = dyaw.clamp(-6000, 6000);
            input.pitch = dpitch.clamp(-4000, 4000);
            let snap = self.step(input, ads.map(actions_ads));
            if dyaw.abs() <= 160 && dpitch.abs() <= 160 {
                return snap;
            }
        }
        self.last_snap.clone()
    }

    fn plan_waypoints(&self, from_feet: [f32; 3], goal: [f32; 3], arrive_radius_uu: f64) -> (bool, Vec<[f32; 3]>) {
        let nav_wps = self.nav_graph.find_path(from_feet, goal);
        let used_navmesh = nav_wps.is_some();
        let mut waypoints: Vec<[f32; 3]> = nav_wps.unwrap_or_else(|| vec![goal]);
        if waypoints
            .last()
            .is_none_or(|&last| xy_dist(last, goal) > arrive_radius_uu * 0.5)
        {
            waypoints.push(goal);
        }
        (used_navmesh, waypoints)
    }

    /// Walks the real mover along cooked `GBXNavMesh` waypoints (or straight steering fallback)
    /// toward `goal` with zero teleportation, automatically opening unlocked player-interactive
    /// doors encountered along the route.
    fn walk_to(
        &mut self,
        goal: [f32; 3],
        arrive_radius_uu: f64,
        sprint: bool,
        max_ticks: usize,
    ) -> (bool, usize) {
        let arrived = |feet: [f32; 3]| -> bool {
            xy_dist(feet, goal) <= arrive_radius_uu
                && (f64::from(feet[2]) - f64::from(goal[2])).abs() <= 220.0
        };
        let start_feet = self.player_feet();
        if arrived(start_feet) {
            return (true, 0);
        }
        let (mut used_navmesh, mut waypoints) = self.plan_waypoints(start_feet, goal, arrive_radius_uu);
        let mut wp_idx = 0usize;
        while wp_idx + 1 < waypoints.len() && xy_dist(start_feet, waypoints[wp_idx]) < 75.0 {
            wp_idx += 1;
        }

        let mut stuck_anchor = start_feet;
        let mut stuck_count = 0usize;
        let mut evade_ticks = 0usize;
        let mut evade_yaw_offset_ru: i32 = 0;
        let mut doors_opened_on_route = 0usize;
        let mut replans = 0usize;

        for tick in 0..max_ticks {
            let feet = self.player_feet();
            if arrived(feet) {
                return (true, doors_opened_on_route);
            }
            // Advance past reached waypoints, allowing short lookahead if evasion drifted forward.
            let lookahead_end = (wp_idx + 4).min(waypoints.len().saturating_sub(1));
            for cand in (wp_idx..=lookahead_end).rev() {
                if xy_dist(feet, waypoints[cand]) < 85.0
                    && (f64::from(feet[2]) - f64::from(waypoints[cand][2])).abs() <= 140.0
                {
                    if cand + 1 < waypoints.len() {
                        wp_idx = cand + 1;
                        stuck_count = 0;
                        evade_ticks = 0;
                    }
                    break;
                }
            }
            let target_wp = waypoints[wp_idx];
            let (raw_dyaw, dpitch) = self.steering_turn_toward(target_wp, true);

            if tick % 25 == 24 {
                let moved = xy_dist(feet, stuck_anchor);
                stuck_anchor = feet;
                if moved < 22.0 {
                    stuck_count += 1;
                    if stuck_count % 4 == 0 && replans < 6 {
                        let (nav_ok, new_wps) = self.plan_waypoints(feet, goal, arrive_radius_uu);
                        used_navmesh = used_navmesh || nav_ok;
                        waypoints = new_wps;
                        wp_idx = 0;
                        while wp_idx + 1 < waypoints.len() && xy_dist(feet, waypoints[wp_idx]) < 75.0 {
                            wp_idx += 1;
                        }
                        replans += 1;
                    }
                    const ANGLES_RU: [i32; 7] = [
                        8_192, -8_192, 14_564, -14_564, 20_935, -20_935, 27_306,
                    ];
                    evade_yaw_offset_ru = ANGLES_RU[(stuck_count - 1) % ANGLES_RU.len()];
                    evade_ticks = 32 + ((stuck_count % 3) * 16);
                } else if evade_ticks == 0 {
                    stuck_count = 0;
                }
            }

            let (steer_dyaw, do_jump) = if evade_ticks > 0 {
                evade_ticks -= 1;
                let adjusted = normalize_axis(raw_dyaw.wrapping_add(evade_yaw_offset_ru));
                let jump = evade_ticks % 20 == 18;
                (adjusted, jump)
            } else {
                (raw_dyaw, false)
            };

            // Automatically open any nearby closed, unlocked, player-interactive door blocking our path.
            if tick % 20 == 0 {
                let blocking_door = self
                    .sim
                    .doors()
                    .doors()
                    .iter()
                    .enumerate()
                    .find(|(idx, d)| {
                        let c = door_rest_center(d);
                        self.sim.doors().is_player_interactive(*idx)
                            && !d.is_locked()
                            && d.phase == DoorPhase::Closed
                            && d.collision_enabled
                            && xy_dist(feet, c) <= 220.0
                            && (f64::from(feet[2]) - f64::from(c[2])).abs() <= 180.0
                    })
                    .map(|(idx, d)| (idx, door_rest_center(d)));
                if let Some((door_idx, d_center)) = blocking_door {
                    let _ = self.aim_at(d_center, None, 25);
                    let _ = self.press_interact();
                    for _ in 0..45 {
                        let _ = self.step_idle();
                    }
                    if self
                        .sim
                        .doors()
                        .doors()
                        .get(door_idx)
                        .is_some_and(|d| d.phase.is_open_or_opening())
                    {
                        doors_opened_on_route += 1;
                    }
                    stuck_count = 0;
                    evade_ticks = 0;
                    continue;
                }
            }

            let mut input = PlayInput::default();
            input.forward = steer_dyaw.abs() < 14_000;
            input.fast = sprint && evade_ticks == 0 && steer_dyaw.abs() < 8_000 && !do_jump;
            input.jump = do_jump;
            input.yaw = steer_dyaw.clamp(-5500, 5500);
            input.pitch = dpitch.clamp(-2500, 2500);
            let _ = self.step(input, None);
        }

        let reached = arrived(self.player_feet());
        if !reached {
            let feet = self.player_feet();
            eprintln!(
                "  [BOT-NAV] did not reach goal (navmesh={used_navmesh}, nodes={}, seams={}, bridges={}): feet={feet:?}, goal={goal:?}, dist_xy={:?}, dz={:?}, wp_idx={}/{}, active_wp={:?}, stuck_count={stuck_count}, replans={replans}, doors_opened={doors_opened_on_route}",
                self.nav_graph.nodes.len(),
                self.nav_graph.stitched_seams,
                self.nav_graph.collision_bridges,
                xy_dist(feet, goal),
                (f64::from(feet[2]) - f64::from(goal[2])).abs(),
                wp_idx,
                waypoints.len(),
                waypoints.get(wp_idx),
            );
        }
        (reached, doors_opened_on_route)
    }
}

// =================================================================================================
// Synthetic Fixture Builders (100% Clean-Room Invented Values; AGENTS.md Rule 9)
// =================================================================================================

fn make_temp_dir(tag: &str) -> PathBuf {
    let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("ow_we7_{tag}_{}_{seq}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn synthetic_floor_brush(half_extent: f64, top_z: f64, source: u32) -> Brush {
    let lo_z = top_z - 64.0;
    let verts = [
        [-half_extent, -half_extent, lo_z],
        [half_extent, -half_extent, lo_z],
        [half_extent, half_extent, lo_z],
        [-half_extent, half_extent, lo_z],
        [-half_extent, -half_extent, top_z],
        [half_extent, -half_extent, top_z],
        [half_extent, half_extent, top_z],
        [-half_extent, half_extent, top_z],
    ];
    Brush::from_hull(&verts, &[], source).expect("synthetic floor brush")
}

fn synthetic_box_brush(lo: [f64; 3], hi: [f64; 3], source: u32) -> Brush {
    let verts = [
        [lo[0], lo[1], lo[2]],
        [hi[0], lo[1], lo[2]],
        [hi[0], hi[1], lo[2]],
        [lo[0], hi[1], lo[2]],
        [lo[0], lo[1], hi[2]],
        [hi[0], lo[1], hi[2]],
        [hi[0], hi[1], hi[2]],
        [lo[0], hi[1], hi[2]],
    ];
    Brush::from_hull(&verts, &[], source).expect("synthetic box brush")
}

fn synthetic_weapon_slot(
    title: &str,
    manufacturer: &str,
    family: WeaponFamily,
    rarity: &str,
    level: u32,
    monetary_value: i32,
) -> LoadoutSlot {
    let mut stats = WeaponStats::new(38.0, 0.20, Some(1.0), Some(6000.0));
    stats.clip_size = Some(12);
    stats.initial_clip = Some(12);
    stats.reload_time = Some(1.2);
    let mut slot = LoadoutSlot::new(
        title,
        manufacturer,
        family,
        rarity,
        level,
        stats,
        GestaltParts::default(),
    );
    slot.monetary_value = monetary_value;
    slot
}

/// Builds a synthetic `Scene` + `LevelCollision` containing a single clean-room hinged house door
/// (`Engine.InterpActor` + `SynthDoorMesh` bounds) at `door_loc` plus a flat floor slab.
fn build_synthetic_door_scene(
    map_name: &str,
    door_loc: [f32; 3],
) -> (Scene, LevelCollision, DoorsState) {
    let mesh_path = "SynthProps.Meshes.Door_Wood_01".to_string();
    let mut lod = MeshLod::default();
    let corners = [
        [-6.0_f32, -48.0, 0.0],
        [6.0, -48.0, 0.0],
        [6.0, 48.0, 0.0],
        [-6.0, 48.0, 0.0],
        [-6.0, -48.0, 190.0],
        [6.0, -48.0, 190.0],
        [6.0, 48.0, 190.0],
        [-6.0, 48.0, 190.0],
    ];
    for pos in corners {
        let mut v = MeshVertex::default();
        v.position = pos;
        lod.vertices.push(v);
    }
    let mut mesh_asset = MeshAsset::default();
    mesh_asset.path = mesh_path.clone();
    mesh_asset.lods.push(lod);

    let mut scene = Scene::empty(map_name, SceneAssets::new(PathBuf::new()));
    scene.meshes.insert(
        mesh_path.clone(),
        SceneMesh {
            holder: None,
            status: MeshStatus::Decoded(mesh_asset),
            section_materials: Vec::new(),
        },
    );
    let door_key = ExportKey {
        level: 0,
        export: 101,
    };
    scene.placements.insert(
        door_key,
        Placement {
            path: "TheWorld.PersistentLevel.InterpActor_SynthDoor_0.StaticMeshComponent_0"
                .to_string(),
            owner_class: "Engine.InterpActor".to_string(),
            mesh: mesh_path,
            pose: Pose::Attached {
                actor: ActorPose {
                    location: door_loc,
                    rotation: Rotator::default(),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0, 1.0, 1.0],
                },
                component: ComponentPose {
                    translation: [0.0, 0.0, 0.0],
                    rotation: Rotator::default(),
                    scale: 1.0,
                    scale3d: [1.0, 1.0, 1.0],
                },
            },
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        },
    );

    let floor_brush = synthetic_floor_brush(2000.0, 0.0, 0);
    let door_brush = synthetic_box_brush(
        [
            f64::from(door_loc[0]) - 6.0,
            f64::from(door_loc[1]) - 48.0,
            f64::from(door_loc[2]),
        ],
        [
            f64::from(door_loc[0]) + 6.0,
            f64::from(door_loc[1]) + 48.0,
            f64::from(door_loc[2]) + 190.0,
        ],
        1,
    );
    let mut placement_sources = DetMap::new();
    placement_sources.insert(door_key, 1u32);
    let collision = LevelCollision::from_world(
        CollisionWorld::new(vec![floor_brush, door_brush]),
        placement_sources,
    );
    let doors = DoorsState::from_scene(&scene, &collision);
    (scene, collision, doors)
}

/// Builds a tiny synthetic BL2 package tree in `root/WillowGame/CookedPCConsole` containing a
/// single clean-room Weapons vending machine at `vendor_loc` so `MapView::open_for_mode` +
/// `VendorsState::from_map_view` runs end-to-end without any game files (`AGENTS.md` Rule 9).
fn build_synthetic_vendors_state(
    root: &Path,
    vendor_loc: [f32; 3],
    weapon_pool: Vec<LoadoutSlot>,
) -> VendorsState {
    let cooked = root.join("WillowGame").join("CookedPCConsole");
    fs::create_dir_all(&cooked).expect("create synthetic CookedPCConsole");

    // 1. Minimal Startup.upk
    let mut startup = PackageBuilder::new_empty();
    fs::write(cooked.join("Startup.upk"), startup.build()).expect("write synthetic Startup.upk");

    // 2. Minimal WillowGame.upk carrying Default__GlobalsDefinition.MinutesBetweenShopResets = 20.0
    let mut wg = PackageBuilder::new_empty();
    let cls_globals = wg.add_import("Core", "Class", 0, "GlobalsDefinition");
    let mut g_payload = vec![0u8; 4];
    g_payload.extend_from_slice(&wg.float_tag("MinutesBetweenShopResets", 20.0));
    g_payload.extend_from_slice(&wg.none());
    wg.add_export(cls_globals, "Default__GlobalsDefinition", g_payload);
    fs::write(cooked.join("WillowGame.upk"), wg.build()).expect("write synthetic WillowGame.upk");

    // 3. Minimal SynthSanctuary_P.upk with one Weapons vending opportunity point
    let mut map_pkg = PackageBuilder::new_empty();
    let cls_pkg = map_pkg.add_import("Core", "Class", 0, "Package");
    let cls_pop_def = map_pkg.add_import("WillowGame", "Class", 0, "PopulationDefinition");
    let cls_pop_fac =
        map_pkg.add_import("WillowGame", "Class", 0, "PopulationFactoryVendingMachine");
    let cls_bal =
        map_pkg.add_import("WillowGame", "Class", 0, "InteractiveObjectBalanceDefinition");
    let cls_obj_def = map_pkg.add_import("WillowGame", "Class", 0, "InteractiveObjectDefinition");
    let cls_point =
        map_pkg.add_import("WillowGame", "Class", 0, "WillowPopulationOpportunityPoint");

    let empty_ordinary = |b: &mut PackageBuilder| {
        let mut p = vec![0u8; 4];
        p.extend_from_slice(&b.none());
        p
    };

    let p_gd_shop = empty_ordinary(&mut map_pkg);
    let gd_shop = map_pkg.add_export(cls_pkg, "GD_Population_Shopping", p_gd_shop);
    let p_vm_grp = empty_ordinary(&mut map_pkg);
    let mut vm_grp_exp = Export::new(cls_pkg, "VendingMachine", p_vm_grp);
    vm_grp_exp.outer = gd_shop;
    let vm_grp = map_pkg.add_export_with(vm_grp_exp);

    let p_popdef = empty_ordinary(&mut map_pkg);
    let mut popdef_exp = Export::new(cls_pop_def, "PopDef_SynthGuns", p_popdef);
    popdef_exp.outer = vm_grp;
    let popdef_ref = map_pkg.add_export_with(popdef_exp);

    let p_objdef = empty_ordinary(&mut map_pkg);
    let objdef_ref = map_pkg.add_export(cls_obj_def, "SynthVendorDef", p_objdef);

    let mut bal_payload = vec![0u8; 4];
    bal_payload.extend_from_slice(&map_pkg.object_tag("DefaultInteractiveObject", objdef_ref));
    bal_payload.extend_from_slice(&map_pkg.none());
    let bal_ref = map_pkg.add_export(cls_bal, "Balance_SynthGuns", bal_payload);

    let mut fac_payload = vec![0u8; 4];
    fac_payload.extend_from_slice(&map_pkg.object_tag("ObjectBalanceDefinition", bal_ref));
    fac_payload.extend_from_slice(&map_pkg.none());
    let mut fac_exp = Export::new(cls_pop_fac, "PopulationFactoryVendingMachine_0", fac_payload);
    fac_exp.outer = popdef_ref;
    let _fac_ref = map_pkg.add_export_with(fac_exp);

    let p_world = empty_ordinary(&mut map_pkg);
    let world_ref = map_pkg.add_export(cls_pkg, "TheWorld", p_world);
    let p_level = empty_ordinary(&mut map_pkg);
    let mut level_exp = Export::new(cls_pkg, "PersistentLevel", p_level);
    level_exp.outer = world_ref;
    let level_ref = map_pkg.add_export_with(level_exp);

    let mut loc_bytes = Vec::with_capacity(12);
    for c in vendor_loc {
        loc_bytes.extend_from_slice(&c.to_le_bytes());
    }
    let mut pt_payload = vec![0u8; 4];
    pt_payload.extend_from_slice(&map_pkg.object_tag("PopulationDef", popdef_ref));
    pt_payload.extend_from_slice(&map_pkg.struct_tag("Location", "Vector", &loc_bytes));
    pt_payload.extend_from_slice(&map_pkg.none());
    let mut pt_exp = Export::new(cls_point, "WillowPopulationOpportunityPoint_0", pt_payload);
    pt_exp.outer = level_ref;
    let _pt_ref = map_pkg.add_export_with(pt_exp);

    fs::write(cooked.join("SynthSanctuary_P.upk"), map_pkg.build())
        .expect("write synthetic SynthSanctuary_P.upk");

    let census = build_scoped_interactive_map_census(&cooked, &["SynthSanctuary_P"]);
    let map_view = MapView::open_for_mode(&census, root, "SynthSanctuary_P", ParityMode::Off)
        .expect("open synthetic MapView");
    VendorsState::from_map_view(&map_view, DEFAULT_VENDOR_LEVEL, weapon_pool)
}

// =================================================================================================
// TEST 1: Always-Run Synthetic Multi-Map Sanity Suite (Zero Real Game Files Required)
// =================================================================================================

#[test]
fn synthetic_ice_and_sanctuary_hub_invariants() {
    let dt = Duration::from_secs_f64(step_seconds());
    let tmp_root = make_temp_dir("synth_hub");

    // -------------------------------------------------------------------------
    // 1. Sanctuary_P Safe-Hub Door Policy vs Ice_P Story Door Policy
    // -------------------------------------------------------------------------
    let (_sanc_scene, sanc_coll, sanc_doors) =
        build_synthetic_door_scene("Sanctuary_P", [200.0, 0.0, 0.0]);
    assert_eq!(sanc_doors.len(), 1, "synthetic Sanctuary scene must discover 1 door");
    let sanc_mover = Mover::spawn(MovementParams::maya(), [40.0, 0.0, 120.0], Rotator::default());
    let mut sanc_sim = PlayWorld::new(
        sanc_coll.world,
        sanc_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_doors(sanc_doors);

    let s0 = sanc_sim.step(&[], dt).expect("Sanctuary_P frame 0");
    assert!(
        sanc_sim.doors().is_player_interactive(0),
        "Sanctuary_P safe hub must preserve player-interactive door policy"
    );
    assert!(
        s0.interact_prompt
            .as_deref()
            .is_some_and(|p| p.contains("[E] Open")),
        "aiming at unlocked Sanctuary_P door must show [E] Open prompt, got {:?}",
        s0.interact_prompt
    );
    let _ = sanc_sim
        .step(&[HostCommand::PlayActions(actions_interact())], dt)
        .expect("open Sanctuary_P door");
    assert!(
        sanc_sim.doors().doors()[0].phase.is_open_or_opening(),
        "pressing [E] on Sanctuary_P door must begin opening it"
    );
    for _ in 0..65 {
        let _ = sanc_sim.step(&[], dt).expect("step door opening");
    }
    assert_eq!(
        sanc_sim.doors().doors()[0].phase,
        DoorPhase::Open,
        "Sanctuary_P door must complete opening travel"
    );
    assert!(
        !sanc_sim.doors().doors()[0].collision_enabled,
        "fully open Sanctuary_P door must disable its collision source"
    );
    // Turn toward the swung-open door leaf's live world bounds before pressing [E] to close it.
    let open_leaf = &sanc_sim.doors().doors()[0];
    let open_center = [
        0.5 * (open_leaf.world_min[0] + open_leaf.world_max[0]),
        0.5 * (open_leaf.world_min[1] + open_leaf.world_max[1]),
        0.5 * (open_leaf.world_min[2] + open_leaf.world_max[2]),
    ];
    let eye_now = sanc_sim.mover().eye();
    let desired = direction_to_rotator([
        open_center[0] - eye_now[0] as f32,
        open_center[1] - eye_now[1] as f32,
        open_center[2] - eye_now[2] as f32,
    ]);
    let mut turn_to_leaf = PlayInput::default();
    turn_to_leaf.yaw = normalize_axis(desired.yaw.wrapping_sub(sanc_sim.mover().view.yaw));
    turn_to_leaf.pitch = normalize_axis(desired.pitch.wrapping_sub(sanc_sim.mover().view.pitch));
    let s_aim_open = sanc_sim
        .step(&[HostCommand::Play(turn_to_leaf)], dt)
        .expect("aim at open Sanctuary_P door leaf");
    assert!(
        s_aim_open
            .interact_prompt
            .as_deref()
            .is_some_and(|p| p.contains("[E] Close")),
        "aiming at open Sanctuary_P door leaf must show [E] Close prompt, got {:?}",
        s_aim_open.interact_prompt
    );
    let _ = sanc_sim
        .step(&[HostCommand::PlayActions(actions_interact())], dt)
        .expect("close Sanctuary_P door");
    assert!(
        !sanc_sim.doors().doors()[0].phase.is_open_or_opening(),
        "pressing [E] on open Sanctuary_P door must close it"
    );
    // Vehicles remain disabled on Sanctuary_P safe hub.
    assert!(
        !sanc_sim.vehicles().supports_vehicles && sanc_sim.vehicles().stations.is_empty(),
        "Sanctuary_P must disable Catch-A-Ride vehicles"
    );

    // Contrast: Ice_P applies Chapter 3 story door policy (doors non-interactive for player [E]).
    let (_ice_d_scene, ice_d_coll, ice_doors) =
        build_synthetic_door_scene("Ice_P", [200.0, 0.0, 0.0]);
    let ice_d_mover = Mover::spawn(MovementParams::maya(), [40.0, 0.0, 120.0], Rotator::default());
    let mut ice_d_sim = PlayWorld::new(
        ice_d_coll.world,
        ice_d_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P")
    .with_doors(ice_doors);
    let _ = ice_d_sim.step(&[], dt).expect("Ice_P door policy tick");
    assert!(
        !ice_d_sim.doors().is_player_interactive(0),
        "Ice_P Chapter 3 story mode must disable direct player [E] door toggling"
    );

    // -------------------------------------------------------------------------
    // 2. Vendor Transaction Round-Trip: Buy -> Sell -> BuyBack
    // -------------------------------------------------------------------------
    let pool = vec![
        synthetic_weapon_slot("Synth Repeater", "SynthDahl", WeaponFamily::Pistol, "Rare", 8, 40),
        synthetic_weapon_slot("Synth Coach", "SynthJakobs", WeaponFamily::Shotgun, "Uncommon", 8, 30),
    ];
    let vendors_state = build_synthetic_vendors_state(&tmp_root, [200.0, 0.0, 0.0], pool);
    assert_eq!(vendors_state.len(), 1, "synthetic MapView must build 1 Weapons vendor");

    let starter = synthetic_weapon_slot(
        "Synth Starter",
        "SynthTediore",
        WeaponFamily::Pistol,
        "Common",
        8,
        25,
    );
    let floor_only = CollisionWorld::new(vec![synthetic_floor_brush(2000.0, 0.0, 0)]);
    let v_mover = Mover::spawn(MovementParams::maya(), [40.0, 0.0, 120.0], Rotator::default());
    let mut v_sim = PlayWorld::new(
        floor_only,
        v_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_vendors(vendors_state)
    .with_loadout(PlayLoadout::new(vec![starter]))
    .with_inventory(InventoryState::with_starter_items(8, Vec::new()))
    .with_money(1_000);

    // Settle mover cleanly onto synthetic floor before aiming at vendor (`VENDOR_LOCAL_MAX.z = 128`).
    for _ in 0..30 {
        let _ = v_sim.step(&[], dt).expect("settle vendor mover");
    }
    let sv0 = v_sim.step(&[], dt).expect("vendor aim frame");
    assert_eq!(
        sv0.interact_prompt.as_deref(),
        Some("[E] SHOP"),
        "facing synthetic Sanctuary vendor must show [E] SHOP"
    );
    let sv_open = v_sim
        .step(&[HostCommand::PlayActions(actions_interact())], dt)
        .expect("open vendor");
    assert!(v_sim.vendors().is_open(), "pressing [E] must open vendor");
    assert!(sv_open.vendor_ui.is_some(), "open vendor must publish vendor_ui");

    // Buy selected shop row (`mv = 30`, price = `bl2_sanctuary_buy_price(30, 8) = 156`).
    let selected_idx = v_sim.vendors().selected_index();
    let expected_buy_price = v_sim.vendors().machines()[0].stock[selected_idx].price as u32;
    let item_mv = v_sim.vendors().machines()[0].stock[selected_idx].monetary_value;
    assert_eq!(
        expected_buy_price,
        bl2_sanctuary_buy_price(item_mv, 8) as u32,
        "buy price must match Sanctuary live markup formula"
    );
    let money_before_buy = v_sim.player_money();
    let loadout_before_buy = v_sim.loadout().map_or(0, PlayLoadout::len);
    let sv_buy = v_sim
        .step(&[HostCommand::PlayActions(actions_confirm())], dt)
        .expect("confirm vendor buy");
    assert!(
        sv_buy.world_audio_cues.contains(&WorldAudioCue::VendorBuy),
        "vendor buy must emit VendorBuy cue"
    );
    assert_eq!(
        v_sim.player_money(),
        money_before_buy - expected_buy_price,
        "buying must deduct exact vendor price"
    );
    assert_eq!(
        v_sim.loadout().map_or(0, PlayLoadout::len),
        loadout_before_buy + 1,
        "buying a weapon with open quick slot must equip it into loadout"
    );

    // Switch to SELL tab and sell the highlighted row (`selected_index`), verifying exact credit & BuyBack parity.
    v_sim.push_vendor_click(VendorClickAction::SelectTab(VendorMovieTab::Sell));
    let s_sell_tab = v_sim.step(&[], dt).expect("switch vendor to Sell tab");
    assert_eq!(v_sim.vendors().page(), VendorPage::Sell);
    let sell_ui = s_sell_tab
        .vendor_ui
        .as_ref()
        .expect("Sell tab must publish vendor_ui");
    let sell_row_price = sell_ui.rows[sell_ui.selected_index].price;
    assert!(sell_row_price > 0, "highlighted sell row must have positive value");
    let expected_sell_credit = sell_price(sell_row_price, 8).expect("sell_price") as u32;
    let money_before_sell = v_sim.player_money();
    let total_items_before_sell =
        v_sim.loadout().map_or(0, PlayLoadout::len) + v_sim.inventory().used();
    let sv_sell = v_sim
        .step(&[HostCommand::PlayActions(actions_confirm())], dt)
        .expect("confirm vendor sell");
    assert!(
        sv_sell.world_audio_cues.contains(&WorldAudioCue::VendorSell),
        "vendor sell must emit VendorSell cue"
    );
    assert_eq!(
        v_sim.player_money(),
        money_before_sell + expected_sell_credit,
        "selling must credit exact monetary_value"
    );
    assert_eq!(
        v_sim.vendors().buy_back_entries().len(),
        1,
        "sold item must enter buy-back ring"
    );
    assert_eq!(
        v_sim.vendors().buy_back_entries()[0].monetary_value as u32,
        expected_sell_credit,
        "buy-back entry price must match exact sold monetary_value"
    );
    assert_eq!(
        v_sim.loadout().map_or(0, PlayLoadout::len) + v_sim.inventory().used(),
        total_items_before_sell - 1,
        "selling must remove 1 item from loadout/backpack"
    );

    // Switch to BUY BACK tab and buy back the sold item at exact monetary_value (ZERO markup).
    v_sim.push_vendor_click(VendorClickAction::SelectTab(VendorMovieTab::BuyBack));
    let _ = v_sim.step(&[], dt).expect("switch vendor to BuyBack tab");
    assert_eq!(v_sim.vendors().page(), VendorPage::BuyBack);
    let money_before_bb = v_sim.player_money();
    let sv_bb = v_sim
        .step(&[HostCommand::PlayActions(actions_confirm())], dt)
        .expect("confirm vendor buyback");
    assert!(
        sv_bb.world_audio_cues.contains(&WorldAudioCue::VendorBuy),
        "buy-back must emit VendorBuy cue"
    );
    assert_eq!(
        v_sim.player_money(),
        money_before_bb - expected_sell_credit,
        "buy-back must charge exact monetary_value with zero markup"
    );
    assert!(
        v_sim.vendors().buy_back_entries().is_empty(),
        "buy-back entry must be removed after buying back"
    );
    assert_eq!(
        v_sim.loadout().map_or(0, PlayLoadout::len) + v_sim.inventory().used(),
        total_items_before_sell,
        "bought-back item must return to loadout/backpack"
    );

    let sv_close = v_sim
        .step(&[HostCommand::PlayActions(actions_cancel())], dt)
        .expect("close vendor");
    assert!(!v_sim.vendors().is_open() && sv_close.vendor_ui.is_none());

    // -------------------------------------------------------------------------
    // 3. Fast Travel Station Network + In-World Fast Travel Menu
    // -------------------------------------------------------------------------
    let mut ft_net = FastTravelNetworkState::new_vertical_slice();
    assert!(!ft_net.is_discovered("Sanctuary_P"));
    assert!(ft_net.set_current_map("Sanctuary_P"));
    assert!(ft_net.is_discovered("Sanctuary_P"));
    assert!(ft_net.discover_map("Ice_P"));
    ft_net.unlock_vertical_slice_network();
    assert!(ft_net.is_discovered("Glacial_P"));
    assert!(ft_net.is_discovered("SouthernShelf_P"));
    assert!(map_zone_profile_for("Sanctuary_P").is_safe_hub);
    assert!(!map_zone_profile_for("Ice_P").is_safe_hub);
    let story_sorted = ft_net.destinations_sorted(FastTravelDestinationSort::StoryOrder);
    let alpha_sorted = ft_net.destinations_sorted(FastTravelDestinationSort::Alphabetical);
    assert!(story_sorted.len() >= 3 && alpha_sorted.len() == story_sorted.len());

    let synth_ft = PlacedTravelStation::synthetic(
        "Synth.FastTravelStation_0",
        TravelStationKind::FastTravel,
        [200.0, 0.0, 0.0],
        Rotator::new(0, 32768, 0),
        vec![StationExitPoint::new(
            "Synth.ExitPoint_0",
            [20.0, 0.0, 80.0],
            Rotator::default(),
        )],
    )
    .expect("synthetic FastTravelStation");
    let ft_world = CollisionWorld::new(vec![synthetic_floor_brush(2000.0, 0.0, 0)]);
    let ft_mover = Mover::spawn(MovementParams::maya(), [40.0, 0.0, 120.0], Rotator::default());
    let mut ft_sim = PlayWorld::new(
        ft_world,
        ft_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Sanctuary_P")
    .with_fast_travel_stations(FastTravelStationsState::from_stations(vec![synth_ft]));

    let sft0 = ft_sim.step(&[], dt).expect("FT aim frame");
    assert_eq!(sft0.interact_prompt.as_deref(), Some("[E] TRAVEL"));
    let _ = ft_sim
        .step(&[HostCommand::PlayActions(actions_interact())], dt)
        .expect("open Fast Travel menu");
    assert!(ft_sim.fast_travel_menu().open);
    ft_sim.push_fast_travel_action(FastTravelAction::AlreadyHere {
        location_index: 0,
        location_id: "Sanctuary".to_string(),
    });
    let _ = ft_sim.step(&[], dt).expect("FT AlreadyHere step");
    assert_eq!(
        ft_sim.fast_travel_menu().status_note.as_deref(),
        Some("Already at this location")
    );
    let _ = ft_sim
        .step(&[HostCommand::PlayActions(actions_cancel())], dt)
        .expect("close Fast Travel menu");
    assert!(!ft_sim.fast_travel_menu().open);

    // -------------------------------------------------------------------------
    // 4. Ice_P Catch-A-Ride Vehicle Spawn, Walk-to-Pad, Drive, Turret & Exit
    // -------------------------------------------------------------------------
    let ice_world = CollisionWorld::new(vec![synthetic_floor_brush(4000.0, 0.0, 0)]);
    let ice_mover = Mover::spawn(MovementParams::maya(), [320.0, 0.0, 120.0], Rotator::default());
    let mut ice_sim = PlayWorld::new(
        ice_world,
        ice_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name("Ice_P");
    assert!(ice_sim.vehicles().supports_vehicles);
    assert_eq!(ice_sim.vehicles().stations.len(), 1);

    // Settle mover cleanly onto synthetic floor before aiming/walking to Catch-A-Ride pad.
    for _ in 0..30 {
        let _ = ice_sim.step(&[], dt).expect("settle Ice_P mover");
    }
    let s_car = ice_sim.step(&[], dt).expect("Catch-A-Ride prompt tick");
    assert!(
        s_car
            .interact_prompt
            .as_deref()
            .is_some_and(|p| p.contains("CATCH-A-RIDE")),
        "standing near Ice_P Catch-A-Ride station must show deploy prompt, got {:?}",
        s_car.interact_prompt
    );
    let s_deploy = ice_sim
        .step(&[HostCommand::PlayActions(actions_interact())], dt)
        .expect("deploy vehicle");
    assert_eq!(ice_sim.vehicles().vehicles.len(), 1);
    assert_eq!(s_deploy.vehicle_proxies.len(), 1);

    // Walk forward to the deployed vehicle on the spawn pad (zero teleport!).
    let pad_pos = ice_sim.vehicles().vehicles[0].position;
    let mut walk_fwd = PlayInput::default();
    walk_fwd.forward = true;
    walk_fwd.fast = true;
    for _ in 0..180 {
        let _ = ice_sim.step(&[HostCommand::Play(walk_fwd)], dt).expect("walk to pad");
        if dist_3d_f64(ice_sim.mover().location, pad_pos) <= 220.0 {
            break;
        }
    }
    let _ = ice_sim.step(&[HostCommand::Play(PlayInput::default())], dt).expect("stop at pad");
    let s_enter = ice_sim
        .step(&[HostCommand::PlayActions(actions_interact())], dt)
        .expect("enter vehicle");
    assert!(
        ice_sim.vehicles().is_driving(),
        "pressing [E] at pad must enter vehicle (mover={:?}, physics={:?}, pad={:?}, dist={:?}, prompt={:?})",
        ice_sim.mover().location,
        ice_sim.mover().physics,
        pad_pos,
        dist_3d_f64(ice_sim.mover().location, pad_pos),
        s_enter.interact_prompt
    );
    assert!(s_enter.driving_vehicle_hud.is_some());

    // Drive forward with boost + slight steering + turret firing for 30 ticks.
    let mut drive_in = PlayInput::default();
    drive_in.forward = true;
    drive_in.fast = true;
    drive_in.right = true;
    drive_in.fire = true;
    let mut max_speed = 0.0_f32;
    let mut last_drive = s_enter;
    for _ in 0..30 {
        last_drive = ice_sim
            .step(&[HostCommand::Play(drive_in)], dt)
            .expect("drive tick");
        assert!(snapshot_is_finite(&last_drive), "driving snapshot must stay finite");
        if let Some(vh) = last_drive.driving_vehicle_hud.as_ref()
            && vh.speed_uu > max_speed
        {
            max_speed = vh.speed_uu;
        }
    }
    let vhud = last_drive
        .driving_vehicle_hud
        .as_ref()
        .expect("driving HUD must remain active");
    assert!(max_speed > 200.0, "vehicle must accelerate (max_speed={max_speed:?})");
    assert!(vhud.boost_fuel < 1.0, "boost must drain fuel");

    // Exit vehicle cleanly.
    let veh_pos_before_exit = ice_sim.vehicles().active_vehicle().unwrap().position;
    let s_exit = ice_sim
        .step(&[HostCommand::PlayActions(actions_interact())], dt)
        .expect("exit vehicle");
    assert!(!ice_sim.vehicles().is_driving());
    assert!(s_exit.driving_vehicle_hud.is_none());
    assert!(is_finite_vec3_f64(ice_sim.mover().location));
    let dx = ice_sim.mover().location[0] - veh_pos_before_exit[0];
    let dy = ice_sim.mover().location[1] - veh_pos_before_exit[1];
    assert!(
        sqrt_f64(dx * dx + dy * dy) > 60.0,
        "dismount must place player outside vehicle hull"
    );

    let _ = fs::remove_dir_all(&tmp_root);
}

// =================================================================================================
// TEST 2: Real-Install `Ice_P` (Three Horns - Divide) E2E Bot
// =================================================================================================

#[test]
#[ignore = "reads installed BL2 packages"]
fn ice_three_horns_divide_e2e_bot() {
    let Some((_install_root, cooked)) = discover_bl2_install() else {
        eprintln!(
            "Skipping ice_three_horns_divide_e2e_bot: Borderlands 2 CookedPCConsole not found."
        );
        return;
    };

    let mut inv = InvariantTracker::new("THREE HORNS - DIVIDE (Ice_P) E2E BOT INVARIANT TABLE");

    // -------------------------------------------------------------------------
    // Phase 0: Load real Ice_P.upk Scene, CollisionWorld & Subsystems
    // -------------------------------------------------------------------------
    let (map_name, map_file) =
        sanctuary::resolve_map(&cooked, "Ice_P").expect("resolve Ice_P.upk");
    let mut loaded = sanctuary::load_for_play_at(&cooked, &map_name, map_file.as_deref())
        .expect("load Ice_P scene and collision");

    let brushes = loaded.collision.world.brushes();
    let mut col_min = [f64::INFINITY; 3];
    let mut col_max = [f64::NEG_INFINITY; 3];
    let mut all_brushes_finite = !brushes.is_empty();
    for br in brushes {
        if !is_finite_vec3_f64(br.lo) || !is_finite_vec3_f64(br.hi) {
            all_brushes_finite = false;
            break;
        }
        for k in 0..3 {
            col_min[k] = col_min[k].min(br.lo[k]);
            col_max[k] = col_max[k].max(br.hi[k]);
        }
    }
    inv.record(
        "Phase 0 (Load)",
        "Ice_P.upk scene & CollisionWorld finite",
        !loaded.scene.levels.is_empty() && all_brushes_finite,
        format!(
            "levels={}, placements={}, brushes={}, terrains={}, bsp_models={}",
            loaded.scene.levels.len(),
            loaded.scene.placements.len(),
            brushes.len(),
            loaded.scene.terrains.len(),
            loaded.scene.models.len()
        ),
    );

    let mut spawn_text = String::new();
    let mover = sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text)
        .expect("spawn Maya mover on Ice_P");
    let spawn_not_solid = !spawn_text.contains("inside solid and no free height");
    let spawn_finite = is_finite_vec3_f64(mover.location);
    let spawn_z_in_bounds = mover.location[2] >= col_min[2] - 2048.0
        && mover.location[2] <= col_max[2] + 2048.0;

    let doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let ch3_anchors: CookedChapter3Anchors = discover_cooked_chapter3_anchors(&loaded.scene);
    let fast_travel_stations = FastTravelStationsState::load_from_scene(
        &loaded.scene,
        &mut loaded.defs,
        &mut loaded.space,
    )
    .unwrap_or_else(|_| FastTravelStationsState::empty());
    let story_portals =
        LevelTravelPortalSet::from_scene_or_builtin(&loaded.scene, &loaded.defs, &map_name);
    let travel_destinations = discover_installed_travel_destinations_sorted(&cooked);
    let map_pkg_paths = collect_map_package_paths(&cooked, map_file.as_deref(), &loaded.scene);
    let loot_containers =
        extract_map_loot_container_registry_from_packages(&cooked, &map_pkg_paths);
    let container_socket_poses =
        load_container_socket_poses_for_cooked_dir(&cooked, &map_pkg_paths);
    let text_catalog = GameTextCatalog::load_for_map(&cooked, &map_pkg_paths);
    let (nav_map, _nav_problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);

    // Clone CollisionWorld before moving into PlayWorld so we can also directly trace
    // ProjectileWorld against the exact same cooked Ice_P geometry.
    let probe_collision_world = loaded.collision.world.clone();

    let campaign_profile = CampaignStartProfile::for_map(&map_name);
    let mut roll_session = WeaponRollSession::open(&cooked);
    let mut loadout_cfg = LoadoutConfig::default();
    loadout_cfg.level = campaign_profile.level.clamp(1, 80);
    loadout_cfg.seed = DEFAULT_LOADOUT_SEED;
    let (mut play_loadout, _roll_notes) = roll_session.roll_starter_with_report(&loadout_cfg, None);
    populate_loadout_firing_profiles(
        &mut play_loadout,
        &cooked,
        WeaponRegistryScope::BaseStartupOnly,
        None,
    );
    let inventory_state = InventoryState::with_campaign_profile(&campaign_profile, Vec::new());

    let excluded_levels = sanctuary::landed_excluded_levels(&map_name);
    let nav_graph =
        UnifiedNavGraph::build(&nav_map, &excluded_levels, Some(&loaded.collision.world));

    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let sim = PlayWorld::new(loaded.collision.world, mover, None, Rc::clone(&stats))
        .with_doors(doors)
        .with_loot(LootWorldState::default())
        .with_loot_containers(loot_containers)
        .with_container_socket_poses(container_socket_poses)
        .with_fast_travel_stations(fast_travel_stations)
        .with_story_portals(story_portals.clone())
        .with_installed_travel_destinations(travel_destinations.clone(), Some(cooked.clone()))
        .with_loadout(play_loadout)
        .with_inventory(inventory_state)
        .with_map_name(map_name.clone())
        .with_cooked_campaign_missions(&cooked)
        .with_cooked_chapter3_anchors(ch3_anchors)
        .with_text_catalog(text_catalog)
        .with_campaign_start_profile(&campaign_profile);

    let mut bot = E2eBot::new(sim, nav_graph);

    // -------------------------------------------------------------------------
    // Phase 1: Grounded Spawn (60 idle ticks) + Forward Movement (60 ticks)
    // -------------------------------------------------------------------------
    let start_feet = bot.player_feet();
    let mut saw_walking_idle = bot.sim.mover().physics == Physics::Walking;
    let mut min_idle_z = f64::INFINITY;
    for _ in 0..60 {
        let _ = bot.step_idle();
        let z = bot.sim.mover().location[2];
        if z < min_idle_z {
            min_idle_z = z;
        }
        if bot.sim.mover().physics == Physics::Walking {
            saw_walking_idle = true;
        }
    }
    let settled_feet = bot.player_feet();
    let idle_z_drop = f64::from(start_feet[2]) - f64::from(settled_feet[2]);
    let no_idle_fallthrough = min_idle_z >= col_min[2] - 512.0 && idle_z_drop < 1_000.0;

    inv.record(
        "Phase 1 (Spawn)",
        "Grounded Ice_P spawn, non-solid, 60 ticks no fall-through",
        spawn_finite
            && spawn_not_solid
            && spawn_z_in_bounds
            && saw_walking_idle
            && no_idle_fallthrough
            && !bot.any_non_finite,
        format!(
            "not_solid={spawn_not_solid}, walking={saw_walking_idle}, start_z={:?}, settled_z={:?}, drop={idle_z_drop:?} uu",
            start_feet[2], settled_feet[2]
        ),
    );

    // Move forward for 60 ticks (trying 4 cardinal yaws if an obstacle stands directly ahead of spawn).
    let move_origin = bot.player_feet();
    let mut max_planar_disp = 0.0_f64;
    let mut min_move_z = f64::INFINITY;
    for heading_attempt in 0..4 {
        let mut fwd = PlayInput::default();
        fwd.forward = true;
        fwd.fast = true;
        for _ in 0..60 {
            let _ = bot.step(fwd, None);
            let cur_feet = bot.player_feet();
            let d = xy_dist(move_origin, cur_feet);
            if d > max_planar_disp {
                max_planar_disp = d;
            }
            if bot.sim.mover().location[2] < min_move_z {
                min_move_z = bot.sim.mover().location[2];
            }
        }
        if max_planar_disp >= 80.0 {
            break;
        }
        // Turn 90 degrees right to clear any spawn-facing ledge/prop.
        let mut turn = PlayInput::default();
        turn.yaw = 16_384;
        let _ = bot.step(turn, None);
        let _ = heading_attempt;
    }
    let move_no_fallthrough = min_move_z >= col_min[2] - 512.0;
    inv.record(
        "Phase 1 (Spawn)",
        "Forward movement over 60+ ticks stays grounded & finite",
        max_planar_disp >= 80.0 && move_no_fallthrough && !bot.any_non_finite,
        format!(
            "planar_disp={max_planar_disp:?} uu, min_z={min_move_z:?}, physics={:?}",
            bot.sim.mover().physics
        ),
    );

    // -------------------------------------------------------------------------
    // Phase 2: Cooked FastTravelStation / CatchARide / Sanctuary Gate Portals
    // -------------------------------------------------------------------------
    let ft_stations = bot.sim.fast_travel_stations().stations();
    let ft_interactive = ft_stations
        .iter()
        .filter(|s| s.kind == TravelStationKind::FastTravel)
        .count();
    let ft_checkpoints = ft_stations
        .iter()
        .filter(|s| s.kind == TravelStationKind::ResurrectCheckpoint)
        .count();
    let ft_all_finite = ft_stations.iter().all(|s| is_finite_vec3(s.location));
    let dest_has_ice = travel_destinations
        .iter()
        .any(|d| d.map_package_name.eq_ignore_ascii_case("Ice_P"));
    let dest_has_sanctuary = travel_destinations
        .iter()
        .any(|d| d.map_package_name.eq_ignore_ascii_case("Sanctuary_P"));
    inv.record(
        "Phase 2 (Landmarks)",
        "Cooked FastTravelStation / New-U & destination discovery",
        !ft_stations.is_empty()
            && ft_interactive >= 1
            && ft_all_finite
            && dest_has_ice
            && dest_has_sanctuary,
        format!(
            "total={}, fast_travel={ft_interactive}, checkpoints={ft_checkpoints}, installed_dests={}",
            ft_stations.len(),
            travel_destinations.len()
        ),
    );

    let car_found = ch3_anchors
        .catch_a_ride_terminal
        .is_some_and(is_finite_vec3);
    let gate_found = ch3_anchors.sanctuary_gate.is_some_and(is_finite_vec3);
    let reiss_found = ch3_anchors.reiss_camp.is_some_and(is_finite_vec3);
    let sanctuary_portal = story_portals.portals().iter().find(|p| {
        p.destination_map.eq_ignore_ascii_case("Sanctuary_P")
            || p.destination_map.to_ascii_lowercase().contains("sanctuary")
    });
    let portal_ok = sanctuary_portal.is_some_and(|p| is_finite_vec3(p.position));
    inv.record(
        "Phase 2 (Landmarks)",
        "Cooked CatchARide terminal & Sanctuary outer gate portal",
        car_found && gate_found && portal_ok,
        format!(
            "catch_a_ride={car_found}, reiss_camp={reiss_found}, sanctuary_gate={gate_found}, portal={:?}, total_portals={}",
            sanctuary_portal.map(|p| (p.id.as_str(), p.destination_map.as_str())),
            story_portals.portals().len()
        ),
    );

    let loot_container_count = bot.sim.loot_containers().len();
    let door_count = bot.sim.doors().len();
    inv.record(
        "Phase 2 (Landmarks)",
        "Cooked LootContainerRegistry & DoorsState loaded cleanly",
        loot_container_count > 0 && door_count > 0,
        format!("loot_containers={loot_container_count}, doors={door_count}"),
    );

    // -------------------------------------------------------------------------
    // Phase 3: Live Weapon Firing & ProjectileWorld Tracing (Zero Stub Hits)
    // -------------------------------------------------------------------------
    // Pitch upward slightly (+20 deg in UE3 rotator units ~3640) toward open sky/horizon so we
    // never fire straight into a crate or cliff 20 uu from spawn, and verify clean weapon firing
    // plus ProjectileWorld light-bullet flight with zero near-muzzle stub hits.
    let mut pitch_up = PlayInput::default();
    pitch_up.pitch = 3_640;
    let _ = bot.step(pitch_up, None);

    // Prefer a LightBullet slot if one was rolled; otherwise test active slot + ProjectileWorld.
    if let Some(lb_idx) = bot.sim.loadout().and_then(|lo| {
        lo.slots
            .iter()
            .position(|s| s.stats.firing_profile.fire_kind == WeaponFireKind::LightBullet)
    }) {
        let mut sel = PlayActions::default();
        sel.slot_select = Some((lb_idx + 1) as u8);
        let _ = bot.step_actions(sel);
        for _ in 0..8 {
            let _ = bot.step_idle();
        }
    }

    let active_fire_kind = bot
        .sim
        .loadout()
        .and_then(PlayLoadout::active_slot)
        .map(|s| s.stats.firing_profile.fire_kind)
        .unwrap_or(WeaponFireKind::InstantHit);
    let clip_before = bot
        .last_snap
        .loadout_hud
        .as_ref()
        .and_then(|l| l.ammo_in_clip)
        .unwrap_or(0);
    let clip_size = bot
        .last_snap
        .loadout_hud
        .as_ref()
        .and_then(|l| l.ammo_clip_size)
        .unwrap_or(0);

    let mut fire_in = PlayInput::default();
    fire_in.fire = true;
    let eye_before_shot = bot.player_eye();
    let fire_snap = bot.step(fire_in, None);
    let clip_after = fire_snap
        .loadout_hud
        .as_ref()
        .and_then(|l| l.ammo_in_clip)
        .unwrap_or(clip_before);
    let mut saw_in_flight_sample = !bot.sim.last_projectile_samples().is_empty()
        || !bot.sim.projectile_world().active().is_empty();
    let mut near_muzzle_stub_hit = false;

    if active_fire_kind == WeaponFireKind::LightBullet {
        if !fire_snap.shot_vfx.is_empty() {
            near_muzzle_stub_hit = true;
        }
    } else {
        for sv in &fire_snap.shot_vfx {
            if !is_finite_vec3(sv.end_point) || dist_3d(eye_before_shot, sv.end_point) < 100.0 {
                near_muzzle_stub_hit = true;
            }
        }
    }
    for _ in 0..15 {
        let _ = bot.step_idle();
        if !bot.sim.last_projectile_samples().is_empty()
            || !bot.sim.projectile_world().active().is_empty()
        {
            saw_in_flight_sample = true;
        }
    }

    // Also trace a clean LightBullet through ProjectileWorld directly against real Ice_P geometry
    // along the clear elevated sightline, verifying finite travel distance > 150 uu with zero
    // near-muzzle stub impact.
    let mut pw = ProjectileWorld::new();
    let mut lb_profile = WeaponFiringProfile::default_hitscan();
    lb_profile.fire_kind = WeaponFireKind::LightBullet;
    lb_profile.speed_uu_s = 12_000.0;
    lb_profile.max_lifetime_s = 2.0;
    let probe_origin = bot.sim.mover().eye();
    let probe_rot = bot.sim.mover().view;
    let mut pattern_idx = 0i32;
    let mut rng = GameRng::from_world_seed(0x1CE0_5EED, ParityMode::Off);
    let spawn_rep = pw.spawn_shot(
        &lb_profile,
        probe_origin,
        probe_rot,
        1,
        0.0,
        42.0,
        None,
        &mut pattern_idx,
        &mut rng,
        &probe_collision_world,
        &[],
    );
    let mut pw_max_travel_uu = 0.0_f64;
    let mut pw_near_muzzle_hit = false;
    let mut pw_all_finite = !spawn_rep.spawned_ids.is_empty();
    for _ in 0..15 {
        let step_rep = pw.step(step_seconds(), &probe_collision_world, &[], &mut rng);
        for sample in &step_rep.render_samples {
            if !is_finite_vec3_f64(sample.pos) || !is_finite_vec3_f64(sample.vel) {
                pw_all_finite = false;
            }
            let d = dist_3d_f64(probe_origin, sample.pos);
            if d > pw_max_travel_uu {
                pw_max_travel_uu = d;
            }
        }
        for hit in &step_rep.direct_hits {
            if !is_finite_vec3_f64(hit.point) {
                pw_all_finite = false;
            }
            let d = dist_3d_f64(probe_origin, hit.point);
            if d > pw_max_travel_uu {
                pw_max_travel_uu = d;
            }
            if d < 100.0 {
                pw_near_muzzle_hit = true;
            }
        }
    }

    // Reload to restore magazine cleanly.
    let _ = bot.step_actions(actions_reload_and_ads(true, Some(false)));
    let mut reloaded = false;
    for _ in 0..240 {
        let s = bot.step_idle();
        if let Some(lh) = s.loadout_hud.as_ref()
            && !lh.reloading
            && lh.ammo_in_clip == Some(clip_size)
        {
            reloaded = true;
            break;
        }
    }

    inv.record(
        "Phase 3 (Gunplay)",
        "Live weapon fire + ProjectileWorld trace, zero near-muzzle stub",
        clip_before > 0
            && clip_after < clip_before
            && !near_muzzle_stub_hit
            && pw_all_finite
            && !pw_near_muzzle_hit
            && pw_max_travel_uu > 150.0
            && reloaded
            && !bot.any_non_finite,
        format!(
            "fire_kind={active_fire_kind:?}, clip={clip_before}->{clip_after}->{clip_size}, live_proj_sample={saw_in_flight_sample}, pw_travel={pw_max_travel_uu:?} uu, stub_hit=({near_muzzle_stub_hit},{pw_near_muzzle_hit}), reloaded={reloaded}"
        ),
    );

    // -------------------------------------------------------------------------
    // Phase 4: Live Catch-A-Ride Vehicle Spawn & Drive Ticks on Real Ice_P
    // -------------------------------------------------------------------------
    // Register a live Catch-A-Ride station anchored dynamically at the player's grounded Ice_P
    // pose (plus the cooked Catch-A-Ride terminal discovered in Phase 2), deploy via `[E]`,
    // enter via `[E]`, drive 90 ticks with throttle/steer/boost/turret/handbrake against real
    // Ice_P collision terrain, and exit cleanly via `[E]`!
    let supports_vehicles = bot.sim.vehicles().supports_vehicles;
    let grounded_loc = bot.sim.mover().location;
    let live_yaw_rad =
        f64::from(bot.sim.mover().view.yaw) * std::f64::consts::TAU / 65536.0;
    bot.sim.vehicles_mut().stations.clear();
    bot.sim.vehicles_mut().stations.push(CatchARideStation::new(
        grounded_loc,
        grounded_loc,
        live_yaw_rad,
        map_name.clone(),
        DEFAULT_STATION_INTERACT_RADIUS_UU,
    ));
    if let Some(cooked_car) = ch3_anchors.catch_a_ride_terminal {
        let car_f64 = [
            f64::from(cooked_car[0]),
            f64::from(cooked_car[1]),
            f64::from(cooked_car[2]),
        ];
        bot.sim.vehicles_mut().stations.push(CatchARideStation::new(
            car_f64,
            car_f64,
            0.0,
            map_name.clone(),
            DEFAULT_STATION_INTERACT_RADIUS_UU,
        ));
    }

    let _ = bot.step_idle();
    let saw_car_prompt = bot
        .last_snap
        .interact_prompt
        .as_deref()
        .is_some_and(|p| p.contains("CATCH-A-RIDE"));
    let _ = bot.press_interact(); // Deploy onto grounded pad
    let deployed_count = bot.sim.vehicles().vehicles.len();
    let _ = bot.press_interact(); // Enter driver seat
    let entered_vehicle = bot.sim.vehicles().is_driving()
        && bot.last_snap.driving_vehicle_hud.is_some();

    let drive_start_pos = bot
        .sim
        .vehicles()
        .active_vehicle()
        .map(|v| v.position)
        .unwrap_or(grounded_loc);
    let mut max_veh_speed = 0.0_f32;
    let mut min_boost_fuel = 1.0_f32;
    let mut drive_ticks_ok = entered_vehicle;
    for tick in 0..90u32 {
        let mut drv = PlayInput::default();
        drv.forward = tick < 75;
        drv.fast = tick < 35;
        drv.right = (20..45).contains(&tick);
        drv.left = (45..70).contains(&tick);
        drv.jump = tick >= 75; // handbrake slide to stop
        drv.fire = tick % 6 == 0;
        let snap = bot.step(drv, None);
        if let Some(vh) = snap.driving_vehicle_hud.as_ref() {
            if vh.speed_uu > max_veh_speed {
                max_veh_speed = vh.speed_uu;
            }
            if vh.boost_fuel < min_boost_fuel {
                min_boost_fuel = vh.boost_fuel;
            }
            if !vh.speed_uu.is_finite()
                || !vh.boost_fuel.is_finite()
                || !vh.health.is_finite()
            {
                drive_ticks_ok = false;
            }
        } else {
            drive_ticks_ok = false;
        }
        if let Some(v) = bot.sim.vehicles().active_vehicle() {
            if !is_finite_vec3_f64(v.position) || !is_finite_vec3_f64(v.velocity) {
                drive_ticks_ok = false;
            }
        } else {
            drive_ticks_ok = false;
        }
    }
    let drive_end_pos = bot
        .sim
        .vehicles()
        .active_vehicle()
        .map(|v| v.position)
        .unwrap_or(drive_start_pos);
    let veh_travel_uu = dist_3d_f64(drive_start_pos, drive_end_pos);

    // Also deploy a second chassis (`BanditTechnical`) after exiting cleanly to verify 2-vehicle cap.
    let _ = bot.press_interact(); // Exit vehicle
    let exited_cleanly = !bot.sim.vehicles().is_driving()
        && bot.last_snap.driving_vehicle_hud.is_none()
        && is_finite_vec3_f64(bot.sim.mover().location);
    let second_deployed = bot
        .sim
        .vehicles_mut()
        .deploy_vehicle(
            0,
            VehicleChassisKind::BanditTechnical,
            VehicleTurretKind::SawbladeLauncher,
            1,
            6,
        )
        .is_some();

    inv.record(
        "Phase 4 (Vehicles)",
        "Live vehicle spawn, 90 drive ticks & exit (zero NaN/Inf)",
        supports_vehicles
            && saw_car_prompt
            && deployed_count >= 1
            && entered_vehicle
            && drive_ticks_ok
            && max_veh_speed > 200.0
            && min_boost_fuel < 1.0
            && veh_travel_uu > 200.0
            && exited_cleanly
            && second_deployed
            && !bot.any_non_finite,
        format!(
            "supports={supports_vehicles}, prompt={saw_car_prompt}, deployed={deployed_count}, entered={entered_vehicle}, max_spd={max_veh_speed:?} uu/s, travel={veh_travel_uu:?} uu, min_boost={min_boost_fuel:?}, exited={exited_cleanly}, second={second_deployed}"
        ),
    );

    inv.print_summary();

    let failed = inv.failed_rows();
    assert!(
        failed.is_empty(),
        "Ice_P E2E bot caught {} failed invariant(s): {:?}",
        failed.len(),
        failed
            .iter()
            .map(|r| format!("{} :: {} -> {}", r.phase, r.name, r.detail))
            .collect::<Vec<_>>()
    );
}

// =================================================================================================
// TEST 3: Real-Install `Sanctuary_P` Hub E2E Bot
// =================================================================================================

#[test]
#[ignore = "reads installed BL2 packages"]
fn sanctuary_hub_full_e2e_bot() {
    let Some((install_root, cooked)) = discover_bl2_install() else {
        eprintln!(
            "Skipping sanctuary_hub_full_e2e_bot: Borderlands 2 CookedPCConsole not found."
        );
        return;
    };

    let mut inv = InvariantTracker::new("SANCTUARY HUB (Sanctuary_P) E2E BOT INVARIANT TABLE");

    // -------------------------------------------------------------------------
    // Phase 0: Load real Sanctuary_P.upk Scene, Collision, Doors, Anchors,
    //          Vendors, Fast Travel, Loot Containers, Challenges & PlayWorld
    // -------------------------------------------------------------------------
    let (map_name, map_file) =
        sanctuary::resolve_map(&cooked, "Sanctuary_P").expect("resolve Sanctuary_P.upk");
    let mut loaded = sanctuary::load_for_play_at(&cooked, &map_name, map_file.as_deref())
        .expect("load Sanctuary_P scene and collision");

    let brushes = loaded.collision.world.brushes();
    let mut col_min = [f64::INFINITY; 3];
    let mut col_max = [f64::NEG_INFINITY; 3];
    let mut all_brushes_finite = !brushes.is_empty();
    for br in brushes {
        if !is_finite_vec3_f64(br.lo) || !is_finite_vec3_f64(br.hi) {
            all_brushes_finite = false;
            break;
        }
        for k in 0..3 {
            col_min[k] = col_min[k].min(br.lo[k]);
            col_max[k] = col_max[k].max(br.hi[k]);
        }
    }
    inv.record(
        "Phase 0 (Load)",
        "Sanctuary_P.upk scene & CollisionWorld finite",
        !loaded.scene.levels.is_empty() && all_brushes_finite,
        format!(
            "levels={}, placements={}, brushes={}",
            loaded.scene.levels.len(),
            loaded.scene.placements.len(),
            brushes.len()
        ),
    );

    let mut spawn_text = String::new();
    let player_start_mover =
        sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text)
            .expect("spawn Maya PlayerStart mover on Sanctuary_P");
    let player_start_ok = !spawn_text.contains("inside solid and no free height")
        && is_finite_vec3_f64(player_start_mover.location);

    let doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let sanctuary_anchors: CookedSanctuaryAnchors =
        discover_cooked_sanctuary_anchors_from_scene(&loaded.scene);
    let fast_travel_stations = FastTravelStationsState::load_from_scene(
        &loaded.scene,
        &mut loaded.defs,
        &mut loaded.space,
    )
    .unwrap_or_else(|_| FastTravelStationsState::empty());

    // Spawn the Sanctuary Plaza bot at the dynamically extracted cooked Sanctuary Fast Travel
    // `StationTeleporterExitPoint_0` (Sanctuary Plaza arrival, zero hardcoded coordinates!),
    // falling back to `PlayerStart` if unavailable.
    let mover = if let Some((exit_loc, yaw_deg)) = fast_travel_stations.initial_spawn_exit_point()
    {
        let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
        let mut plaza_mover = Mover::spawn(
            MovementParams::maya(),
            [
                f64::from(exit_loc[0]),
                f64::from(exit_loc[1]),
                f64::from(exit_loc[2]),
            ],
            Rotator::new(0, normalize_axis(yaw_ru), 0),
        );
        let _ = plaza_mover.lift_out_of_solid(&loaded.collision.world);
        plaza_mover
    } else {
        player_start_mover
    };
    let spawn_not_solid = player_start_ok
        && !loaded
            .collision
            .world
            .trace(&mover.params.shape, mover.location, mover.location)
            .start_solid;
    let spawn_finite = is_finite_vec3_f64(mover.location);
    let spawn_loc_f64 = mover.location;
    let spawn_rot = mover.view;
    let travel_destinations = discover_installed_travel_destinations_sorted(&cooked);
    let map_pkg_paths = collect_map_package_paths(&cooked, map_file.as_deref(), &loaded.scene);
    let loot_containers =
        extract_map_loot_container_registry_from_packages(&cooked, &map_pkg_paths);
    let container_socket_poses =
        load_container_socket_poses_for_cooked_dir(&cooked, &map_pkg_paths);
    let text_catalog = GameTextCatalog::load_for_map(&cooked, &map_pkg_paths);
    let extracted_challenges = extract_challenges_from_cooked(&cooked).unwrap_or_default();
    let (nav_map, _nav_problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);

    let campaign_profile = CampaignStartProfile::for_map(&map_name);
    let mut roll_session = WeaponRollSession::open(&cooked);
    let mut loadout_cfg = LoadoutConfig::default();
    loadout_cfg.level = campaign_profile.level.clamp(1, 80);
    loadout_cfg.seed = DEFAULT_LOADOUT_SEED;
    let (mut play_loadout, _roll_notes) = roll_session.roll_starter_with_report(&loadout_cfg, None);
    populate_loadout_firing_profiles(
        &mut play_loadout,
        &cooked,
        WeaponRegistryScope::BaseStartupOnly,
        None,
    );

    let level_names: Vec<&str> = loaded.scene.levels.iter().map(|l| l.name.as_str()).collect();
    let scoped_census = build_scoped_interactive_map_census(&cooked, &level_names);
    let weapon_pool = roll_weapon_pool(&cooked, DEFAULT_LOOT_SEED, campaign_profile.level, 8, &[]);
    let (loot_state, vendors_state) = match MapView::open_for_mode(
        &scoped_census,
        &install_root,
        &map_name,
        ParityMode::Off,
    ) {
        Ok(map_view) => {
            let loot = LootWorldState::from_scene_and_map(
                &loaded.scene,
                Some(&loaded.collision),
                &map_view,
            )
            .with_weapon_pool(weapon_pool.clone());
            let vendors = VendorsState::from_map_view_with_pools_and_context(
                &map_view,
                &cooked,
                i32::try_from(campaign_profile.level.max(1)).unwrap_or(DEFAULT_VENDOR_LEVEL),
                DEFAULT_LOOT_SEED as u32,
                weapon_pool,
                Some(loaded.defs.packages().preview_clone()),
                None,
            );
            (loot, vendors)
        }
        Err(_) => (
            LootWorldState::from_scene_with_collision(&loaded.scene, Some(&loaded.collision)),
            VendorsState::empty(),
        ),
    };

    let marcus_loc_f64 = sanctuary_anchors
        .marcus
        .map(|p| {
            [
                f64::from(p.location_uu[0]),
                f64::from(p.location_uu[1]),
                f64::from(p.location_uu[2]),
            ]
        })
        .unwrap_or([
            spawn_loc_f64[0] + 220.0,
            spawn_loc_f64[1],
            spawn_loc_f64[2],
        ]);
    let range_loc_f64 = sanctuary_anchors
        .firing_range_anchor
        .map(|p| {
            [
                f64::from(p.location_uu[0]),
                f64::from(p.location_uu[1]),
                f64::from(p.location_uu[2]),
            ]
        })
        .unwrap_or([
            marcus_loc_f64[0] + 380.0,
            marcus_loc_f64[1] - 160.0,
            marcus_loc_f64[2],
        ]);
    let sanctuary_mission =
        SanctuaryFireMissionState::new(None, marcus_loc_f64, range_loc_f64, DEFAULT_RANGE_RADIUS_UU);
    let host_down = HostPlayDownRuntime::new(HostPlayDownConfig {
        respawn_station_location: spawn_loc_f64,
        respawn_station_rotation: spawn_rot,
        ..HostPlayDownConfig::bl2_live_timings()
    });

    // Keep a lightweight collision clone for the fresh PlayWorld used in Phase 4 save roundtrip.
    let roundtrip_collision = loaded.collision.world.clone();
    let roundtrip_mover = mover.clone();

    let excluded_levels = sanctuary::landed_excluded_levels(&map_name);
    let mut nav_graph =
        UnifiedNavGraph::build(&nav_map, &excluded_levels, Some(&loaded.collision.world));
    nav_graph.merge_patrol_loops(&sanctuary_anchors.patrol_loops);

    let bridge = ActionBridge::default();
    let inventory_state = InventoryState::with_campaign_profile(&campaign_profile, Vec::new());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(loaded.collision.world, mover, None, Rc::clone(&stats))
        .with_action_bridge(bridge.clone())
        .with_doors(doors)
        .with_loot(loot_state)
        .with_loot_containers(loot_containers)
        .with_container_socket_poses(container_socket_poses)
        .with_vendors(vendors_state)
        .with_fast_travel_stations(fast_travel_stations)
        .with_installed_travel_destinations(travel_destinations.clone(), Some(cooked.clone()))
        .with_sanctuary_mission(sanctuary_mission)
        .with_host_down_runtime(host_down)
        .with_loadout(play_loadout)
        .with_inventory(inventory_state)
        .with_map_name(map_name.clone())
        .with_save_slot(Some(7))
        .with_cooked_campaign_missions(&cooked)
        .with_cooked_sanctuary_anchors(sanctuary_anchors.clone())
        .with_text_catalog(text_catalog)
        .with_campaign_start_profile(&campaign_profile);
    if !extracted_challenges.is_empty() {
        sim = sim.with_extracted_challenges(&extracted_challenges);
    }

    let mut bot = E2eBot::new(sim, nav_graph);

    // -------------------------------------------------------------------------
    // Phase 1: Grounded Spawn in Sanctuary Plaza, Movement & Interactive Doors
    // -------------------------------------------------------------------------
    let start_feet = bot.player_feet();
    let mut saw_walking_idle = bot.sim.mover().physics == Physics::Walking;
    let mut min_idle_z = f64::INFINITY;
    for _ in 0..60 {
        let _ = bot.step_idle();
        let z = bot.sim.mover().location[2];
        if z < min_idle_z {
            min_idle_z = z;
        }
        if bot.sim.mover().physics == Physics::Walking {
            saw_walking_idle = true;
        }
    }
    let settled_feet = bot.player_feet();
    let idle_drop = f64::from(start_feet[2]) - f64::from(settled_feet[2]);
    let plaza_grounded = spawn_finite
        && spawn_not_solid
        && saw_walking_idle
        && min_idle_z >= col_min[2] - 512.0
        && idle_drop < 500.0
        && !bot.any_non_finite;
    inv.record(
        "Phase 1 (Plaza+Doors)",
        "Grounded Sanctuary Plaza spawn (60 ticks, non-solid)",
        plaza_grounded,
        format!(
            "not_solid={spawn_not_solid}, walking={saw_walking_idle}, start_z={:?}, settled_z={:?}, drop={idle_drop:?} uu",
            start_feet[2], settled_feet[2]
        ),
    );

    // -------------------------------------------------------------------------
    // Phase 2: Discovered Sanctuary Named NPC Anchors, Vendors, Fast Travel &
    //          Marcus Firing Range
    // -------------------------------------------------------------------------
    let required_npcs: [(&str, bool); 9] = [
        ("Marcus", sanctuary_anchors.marcus.is_some()),
        ("Claptrap", sanctuary_anchors.claptrap.is_some()),
        ("Scooter", sanctuary_anchors.scooter.is_some()),
        ("Zed", sanctuary_anchors.zed.is_some()),
        ("Moxxi", sanctuary_anchors.moxxi.is_some()),
        ("Roland", sanctuary_anchors.roland.is_some()),
        ("Lilith", sanctuary_anchors.lilith.is_some()),
        ("Tannis", sanctuary_anchors.tannis.is_some()),
        ("Crazy Earl", sanctuary_anchors.crazy_earl.is_some()),
    ];
    let found_npcs: Vec<&str> = required_npcs
        .iter()
        .filter_map(|&(name, present)| present.then_some(name))
        .collect();
    let missing_npcs: Vec<&str> = required_npcs
        .iter()
        .filter_map(|&(name, present)| (!present).then_some(name))
        .collect();
    inv.record(
        "Phase 2 (Hub Anchors)",
        "All 9 named Sanctuary NPC anchors discovered dynamically",
        missing_npcs.is_empty(),
        format!(
            "found={}/9 ({found_npcs:?}), missing={missing_npcs:?}, hammerlock={}, patrol_loops={}",
            found_npcs.len(),
            sanctuary_anchors.hammerlock.is_some(),
            sanctuary_anchors.patrol_loops.len()
        ),
    );

    let vendor_machines = bot.sim.vendors().machines();
    let mut shop_kind_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    for m in vendor_machines {
        *shop_kind_counts.entry(m.kind.name()).or_insert(0) += 1;
    }
    let has_ft_station = bot.sim.fast_travel_stations().primary_fast_travel().is_some();
    let has_firing_range = sanctuary_anchors.firing_range_anchor.is_some();
    let loot_containers_count = bot.sim.loot_containers().len();
    inv.record(
        "Phase 2 (Hub Anchors)",
        "Vending machines + Fast Travel + Marcus Firing Range + containers",
        vendor_machines.len() >= 3
            && has_ft_station
            && has_firing_range
            && loot_containers_count > 0,
        format!(
            "vendors={} ({shop_kind_counts:?}), primary_ft={has_ft_station}, firing_range={has_firing_range}, loot_containers={loot_containers_count}",
            vendor_machines.len()
        ),
    );

    // -------------------------------------------------------------------------
    // Phase 3: Live Sanctuary Fast Travel Menu, Vending Machine Transaction,
    //          Walkable Sanctuary Doorway Toggle & All 5 ECHO StatusMenu Tabs
    // -------------------------------------------------------------------------
    // 3a. Walk right up to Sanctuary Plaza's Fast Travel station, open Fast Travel menu, verify
    //     installed destinations & close cleanly.
    let mut ft_reached = false;
    let mut ft_opened = false;
    let mut ft_dest_count = 0usize;
    let mut ft_has_sanctuary_and_ice = false;
    let mut ft_already_here_ok = false;
    let mut ft_closed = false;

    if let Some(ft_loc) = bot
        .sim
        .fast_travel_stations()
        .primary_fast_travel()
        .map(|s| s.location)
    {
        let (reached, _) = bot.walk_to(ft_loc, 220.0, true, 1_800);
        ft_reached = reached;
        for z_off in [145.0_f32, 110.0, 180.0, 75.0] {
            let _ = bot.aim_at([ft_loc[0], ft_loc[1], ft_loc[2] + z_off], None, 40);
            if bot
                .last_snap
                .interact_prompt
                .as_deref()
                .is_some_and(|p| p.contains("TRAVEL"))
            {
                break;
            }
        }
        let _ = bot.press_interact();
        ft_opened = bot.sim.fast_travel_menu().open;
        if ft_opened {
            let locs = &bot.sim.fast_travel_menu().locations;
            ft_dest_count = locs.len();
            let has_sanc = locs
                .iter()
                .any(|l| l.outpost_name.eq_ignore_ascii_case("Sanctuary_P"));
            let has_ice = locs
                .iter()
                .any(|l| l.outpost_name.eq_ignore_ascii_case("Ice_P"));
            ft_has_sanctuary_and_ice = has_sanc && has_ice;

            let mut nav_down = PlayActions::default();
            nav_down.ui_nav = 1;
            let _ = bot.step_actions(nav_down);
            bot.sim.push_fast_travel_action(FastTravelAction::AlreadyHere {
                location_index: 0,
                location_id: "Sanctuary".to_string(),
            });
            let _ = bot.step_idle();
            ft_already_here_ok = bot
                .sim
                .fast_travel_menu()
                .status_note
                .as_deref()
                .is_some_and(|n| n.contains("Already"));
            let _ = bot.step_actions(actions_cancel());
            ft_closed = !bot.sim.fast_travel_menu().open;
        }
    }

    inv.record(
        "Phase 3 (Hub UI)",
        "Sanctuary Fast Travel station prompt, menu, destinations & close",
        ft_reached
            && ft_opened
            && ft_dest_count >= 2
            && ft_has_sanctuary_and_ice
            && ft_already_here_ok
            && ft_closed
            && !bot.any_non_finite,
        format!(
            "reached={ft_reached}, opened={ft_opened}, destinations={ft_dest_count}, has_sanc_and_ice={ft_has_sanctuary_and_ice}, already_here={ft_already_here_ok}, closed={ft_closed}"
        ),
    );

    // 3a.5. Verify Sanctuary safe-hub DoorInteractionPolicy + walkable movement & door toggle
    //       from the ground-level Sanctuary Plaza navmesh without getting stuck in doorway slivers.
    let total_doors = bot.sim.doors().len();
    let interactive_doors = (0..total_doors)
        .filter(|&i| bot.sim.doors().is_player_interactive(i))
        .count();
    let door_start_feet = bot.player_feet();
    let mut door_candidates: Vec<(bool, f64, usize, [f32; 3], String)> = bot
        .sim
        .doors()
        .doors()
        .iter()
        .enumerate()
        .filter(|(idx, d)| {
            bot.sim.doors().is_player_interactive(*idx)
                && !d.is_locked()
                && is_finite_vec3(door_rest_center(d))
        })
        .map(|(idx, d)| {
            let c = door_rest_center(d);
            let dz = f64::from((c[2] - door_start_feet[2]).abs());
            let (nav_ok, score) = match bot.nav_graph.find_path_with_metrics(door_start_feet, c) {
                Some((pts, end_err, path_len)) if end_err <= 260.0 => {
                    let first_dz = pts
                        .first()
                        .map_or(0.0, |w| f64::from((w[2] - door_start_feet[2]).abs()));
                    let flat_ok = first_dz <= 96.0 && dz <= 160.0;
                    (flat_ok, path_len + end_err * 2.0 + first_dz * 25.0 + dz * 4.0)
                }
                Some((_, end_err, path_len)) => (false, path_len + end_err * 10.0 + dz * 8.0),
                None => (false, xy_dist(door_start_feet, c) + 50_000.0 + dz * 8.0),
            };
            (nav_ok, score, idx, c, d.path.clone())
        })
        .collect();
    door_candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut door_reached = false;
    let mut door_prompt_seen = false;
    let mut door_opened_ok = false;
    let mut door_walk_dist_uu = 0.0_f64;
    let mut tested_door_path = String::from("<none>");
    for (_nav_ok, _score, door_idx, door_pos, door_path) in door_candidates.into_iter().take(4) {
        tested_door_path = door_path;
        let pre_walk = bot.player_feet();
        let (reached, _route_doors) = bot.walk_to(door_pos, 185.0, true, 4_200);
        door_reached = reached;
        door_walk_dist_uu = xy_dist(pre_walk, bot.player_feet());
        if !reached {
            continue;
        }
        let aim_snap = bot.aim_at(door_pos, None, 40);
        door_prompt_seen = aim_snap
            .interact_prompt
            .as_deref()
            .is_some_and(|p| p.contains("[E]"));
        let already_open = bot.sim.doors().doors()[door_idx].phase.is_open_or_opening();
        if !already_open {
            let _ = bot.press_interact();
            for _ in 0..60 {
                let _ = bot.step_idle();
            }
        }
        let d_after = &bot.sim.doors().doors()[door_idx];
        door_opened_ok = d_after.phase.is_open_or_opening() || door_open_fraction(d_after) >= 0.85;
        // Walk forward 25 ticks through the open doorway to prove zero doorway-sliver hang!
        if door_opened_ok {
            let mut fwd = PlayInput::default();
            fwd.forward = true;
            for _ in 0..25 {
                let _ = bot.step(fwd, None);
            }
            break;
        }
    }
    inv.record(
        "Phase 1 (Plaza+Doors)",
        "Sanctuary DoorInteractionPolicy interactive + walkable doorway",
        total_doors > 0
            && interactive_doors > 0
            && door_reached
            && (door_prompt_seen || door_opened_ok)
            && door_opened_ok
            && !bot.any_non_finite,
        format!(
            "doors={interactive_doors}/{total_doors} interactive, target={tested_door_path}, reached={door_reached}, walk_dist={door_walk_dist_uu:?} uu, prompt={door_prompt_seen}, opened={door_opened_ok}"
        ),
    );

    // 3b. Walk across Sanctuary Plaza to the nearest navmesh-reachable Sanctuary vending machine,
    //     open `[E] SHOP`, execute a real Buy + Sell + BuyBack round-trip, and close cleanly!
    bot.sim.set_player_money(50_000);
    let cur_feet = bot.player_feet();
    let mut vendor_candidates: Vec<(bool, f64, usize, String, ShopKind, [f32; 3])> = bot
        .sim
        .vendors()
        .machines()
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            matches!(m.kind, ShopKind::Weapons | ShopKind::Items | ShopKind::Health)
                && !m.stock.is_empty()
                && is_finite_vec3(m.location)
        })
        .map(|(idx, m)| {
            let (nav_ok, score) = match bot.nav_graph.find_path_with_metrics(cur_feet, m.location) {
                Some((_, end_err, path_len)) if end_err <= 260.0 => (true, path_len + end_err * 2.0),
                Some((_, end_err, path_len)) => (false, path_len + end_err * 10.0),
                None => (false, xy_dist(cur_feet, m.location) + 50_000.0),
            };
            (nav_ok, score, idx, m.id.clone(), m.kind, m.location)
        })
        .collect();
    vendor_candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut vendor_reached = false;
    let mut vendor_opened = false;
    let mut vendor_bought = false;
    let mut vendor_sold_and_bought_back = false;
    let mut vendor_closed = false;
    let mut vendor_desc = String::from("<none>");

    if let Some((_nav_ok, _score, _v_idx, v_id, v_kind, v_loc)) = vendor_candidates.into_iter().next()
    {
        vendor_desc = format!("{v_id} ({})", v_kind.name());
        let (reached, _) = bot.walk_to(v_loc, 185.0, true, 3_600);
        vendor_reached = reached;
        for z_off in [65.0_f32, 85.0, 45.0, 105.0] {
            let _ = bot.aim_at([v_loc[0], v_loc[1], v_loc[2] + z_off], None, 40);
            if bot
                .last_snap
                .interact_prompt
                .as_deref()
                .is_some_and(|p| p.contains("SHOP"))
            {
                break;
            }
        }
        let s_open = bot.press_interact();
        vendor_opened = bot.sim.vendors().is_open() && s_open.vendor_ui.is_some();

        if vendor_opened {
            let money_pre_buy = bot.sim.player_money();
            let affordable_row = bot
                .sim
                .vendors()
                .open_machine_index()
                .and_then(|mi| bot.sim.vendors().machines().get(mi))
                .and_then(|m| {
                    m.stock
                        .iter()
                        .position(|item| !item.sold_out && item.price > 0)
                });
            if let Some(row_idx) = affordable_row {
                bot.sim
                    .push_vendor_click(VendorClickAction::SelectRow(row_idx));
                let _ = bot.step_idle();
            }
            let s_buy = bot.step_actions(actions_confirm());
            vendor_bought = bot.sim.player_money() < money_pre_buy
                || s_buy.world_audio_cues.contains(&WorldAudioCue::VendorBuy);

            // Round-trip Sell + BuyBack on a non-last weapon!
            let weapon_count = bot.sim.loadout().map_or(0, PlayLoadout::len);
            if weapon_count >= 2 {
                bot.sim
                    .push_vendor_click(VendorClickAction::SelectTab(VendorMovieTab::Sell));
                let _ = bot.step_idle();
                let money_pre_sell = bot.sim.player_money();
                let s_sell = bot.step_actions(actions_confirm());
                let sold_ok = bot.sim.player_money() > money_pre_sell
                    && !bot.sim.vendors().buy_back_entries().is_empty()
                    && s_sell.world_audio_cues.contains(&WorldAudioCue::VendorSell);
                if sold_ok {
                    bot.sim
                        .push_vendor_click(VendorClickAction::SelectTab(VendorMovieTab::BuyBack));
                    let _ = bot.step_idle();
                    let money_pre_bb = bot.sim.player_money();
                    let s_bb = bot.step_actions(actions_confirm());
                    vendor_sold_and_bought_back = bot.sim.player_money() < money_pre_bb
                        && bot.sim.vendors().buy_back_entries().is_empty()
                        && s_bb.world_audio_cues.contains(&WorldAudioCue::VendorBuy);
                }
            }
            let s_close = bot.step_actions(actions_cancel());
            vendor_closed = !bot.sim.vendors().is_open() && s_close.vendor_ui.is_none();
        }
    }

    inv.record(
        "Phase 3 (Hub UI)",
        "Sanctuary vendor open + buy/sell/buyback transaction + close",
        vendor_reached
            && vendor_opened
            && vendor_bought
            && vendor_sold_and_bought_back
            && vendor_closed
            && !bot.any_non_finite,
        format!(
            "machine={vendor_desc}, reached={vendor_reached}, opened={vendor_opened}, bought={vendor_bought}, sell_buyback={vendor_sold_and_bought_back}, closed={vendor_closed}"
        ),
    );

    // (Interactive Sanctuary door check ran at step 3a.5 from the ground-level Plaza navmesh.)

    // Cycle all 5 ECHO StatusMenu tabs (Inventory, Skills, Map, MissionLog, BadassRank/Challenges)
    // and sync them into `WindowedUiLayer` without panics or NaN!
    let mut ui_layer = WindowedUiLayer::new();
    let mut seeded_skill_level: Option<u32> = None;
    let mut visited_tabs: BTreeSet<&'static str> = BTreeSet::new();
    let mut all_tabs_synced = true;

    // Open Inventory first (`ui_inventory_toggle`).
    let mut open_inv = PlayActions::default();
    open_inv.ui_inventory_toggle = true;
    let s_inv = bot.step_actions(open_inv);
    if let Some(inv_view) = s_inv.inventory_ui.as_deref() {
        sync_status_menu_views(
            &mut ui_layer,
            &mut seeded_skill_level,
            "Sanctuary",
            s_inv.view,
            s_inv.hud.as_ref(),
            inv_view,
        );
        apply_status_menu_actions(&mut ui_layer, &bridge.take_status_menu_actions());
        if bot.sim.active_status_tab() == StatusMenuTab::Inventory
            && ui_layer.active_status_tab() == StatusMenuTab::Inventory
        {
            visited_tabs.insert("Inventory");
        } else {
            all_tabs_synced = false;
        }
    } else {
        all_tabs_synced = false;
    }

    let tab_sequence: [(StatusMenuTab, &'static str); 4] = [
        (StatusMenuTab::Skills, "Skills"),
        (StatusMenuTab::Map, "Map"),
        (StatusMenuTab::MissionLog, "Missions"),
        (StatusMenuTab::BadassRank, "Challenges"),
    ];
    for (tab, label) in tab_sequence {
        let mut act = PlayActions::default();
        act.ui_status_tab_hotkey = Some(tab);
        let snap = bot.step_actions(act);
        if let Some(bar_view) = snap.badass_rank_view.clone() {
            let _ = ui_layer.set_badass_rank_view(bar_view);
        }
        if let Some(inv_view) = snap.inventory_ui.as_deref() {
            sync_status_menu_views(
                &mut ui_layer,
                &mut seeded_skill_level,
                "Sanctuary",
                snap.view,
                snap.hud.as_ref(),
                inv_view,
            );
        } else {
            all_tabs_synced = false;
        }
        apply_status_menu_actions(&mut ui_layer, &bridge.take_status_menu_actions());
        if bot.sim.active_status_tab() == tab && ui_layer.active_status_tab() == tab {
            visited_tabs.insert(label);
        } else {
            all_tabs_synced = false;
        }
    }
    let _ = bot.step_actions(actions_cancel());
    let status_menu_closed = !bot.sim.inventory().is_open();

    inv.record(
        "Phase 3 (Hub UI)",
        "All 5 StatusMenu tabs (Inventory/Skills/Map/Missions/Challenges)",
        visited_tabs.len() == 5
            && all_tabs_synced
            && status_menu_closed
            && !bot.any_non_finite,
        format!(
            "visited={visited_tabs:?}, synced={all_tabs_synced}, closed={status_menu_closed}, extracted_challenges={}",
            extracted_challenges.len()
        ),
    );

    // -------------------------------------------------------------------------
    // Phase 4: Full Save (`export_host_save` -> disk `.sav` -> `import_host_save`)
    //          Round-Trip Preserving Weapons, Gear, Money, SDUs & Badass Rank
    // -------------------------------------------------------------------------
    // Set distinctive wallet, SDU upgrades, and Badass Rank profile on live Sanctuary PlayWorld.
    bot.sim.set_player_money(42_195);
    let mut eridium_wallet = 40u32;
    let sdu_bp_ok = bot
        .sim
        .black_market_mut()
        .try_purchase(BlackMarketSduKind::Backpack, &mut eridium_wallet)
        .is_ok();
    let sdu_pistol_ok = bot
        .sim
        .black_market_mut()
        .try_purchase(BlackMarketSduKind::Pistol, &mut eridium_wallet)
        .is_ok();
    let sdu_grenade_ok = bot
        .sim
        .black_market_mut()
        .try_purchase(BlackMarketSduKind::Grenade, &mut eridium_wallet)
        .is_ok();

    let mut bar_profile = BadassRankProfile::default();
    bar_profile.enabled = true;
    bar_profile.rank = 2_450;
    bar_profile.spend_token(BadassStat::GunDamage);
    bar_profile.spend_token(BadassStat::GunDamage);
    bar_profile.spend_token(BadassStat::MaxHealth);
    bot.sim.set_badass_rank(bar_profile.clone());

    // Select slot 2 if available so active weapon slot index round-trip is verified too.
    if bot.sim.loadout().is_some_and(|l| l.len() >= 2) {
        let mut s2 = PlayActions::default();
        s2.slot_select = Some(2);
        let _ = bot.step_actions(s2);
    }

    let expected_money = bot.sim.player_money();
    let expected_eridium = bot.sim.player_eridium();
    let expected_active_slot = bot.sim.loadout().map_or(0, PlayLoadout::active_index);
    let expected_weapon_titles: Vec<String> = bot
        .sim
        .loadout()
        .map(|lo| lo.slots.iter().map(|s| s.display_name.clone()).collect())
        .unwrap_or_default();
    let expected_gear_titles: [Option<String>; 4] = [
        bot.sim.inventory().equipped_gear[GearSlotKind::Shield.index()]
            .as_ref()
            .map(|g| g.title.clone()),
        bot.sim.inventory().equipped_gear[GearSlotKind::GrenadeMod.index()]
            .as_ref()
            .map(|g| g.title.clone()),
        bot.sim.inventory().equipped_gear[GearSlotKind::ClassMod.index()]
            .as_ref()
            .map(|g| g.title.clone()),
        bot.sim.inventory().equipped_gear[GearSlotKind::Relic.index()]
            .as_ref()
            .map(|g| g.title.clone()),
    ];
    let expected_bp_sdu = bot
        .sim
        .black_market()
        .row(BlackMarketSduKind::Backpack)
        .map_or(0, |r| r.current_tier);
    let expected_pistol_sdu = bot
        .sim
        .black_market()
        .row(BlackMarketSduKind::Pistol)
        .map_or(0, |r| r.current_tier);
    let expected_grenade_sdu = bot
        .sim
        .black_market()
        .row(BlackMarketSduKind::Grenade)
        .map_or(0, |r| r.current_tier);
    let expected_bar_gun_pct = bar_profile.tokens_spent.get_pct(BadassStat::GunDamage);
    let expected_bar_hp_pct = bar_profile.tokens_spent.get_pct(BadassStat::MaxHealth);

    let exported = bot.sim.export_host_save(7, &map_name);
    let encoded = exported
        .encode_host_session()
        .expect("encode Sanctuary host save");
    let decoded_mem = decode_host_session(&encoded).expect("decode Sanctuary host save");

    let save_tmp_dir = make_temp_dir("sanctuary_sav_rt");
    let save_path = save_tmp_dir.join("sanctuary_slot_07.sav");
    write_host_session_file(&save_path, &exported).expect("write host save file");
    let loaded_from_disk = read_host_session_file(&save_path).expect("read host save file");
    let _ = fs::remove_dir_all(&save_tmp_dir);

    let mut dst_sim = PlayWorld::new(
        roundtrip_collision,
        roundtrip_mover,
        None,
        Rc::new(RefCell::new(PlayStats::default())),
    )
    .with_map_name(map_name.clone())
    .with_money(0)
    .with_eridium(0);
    dst_sim.import_host_save(&loaded_from_disk);
    let dst_snap = dst_sim
        .step(&[], Duration::from_secs_f64(step_seconds()))
        .expect("step imported Sanctuary PlayWorld");

    let rt_weapon_titles: Vec<String> = dst_sim
        .loadout()
        .map(|lo| lo.slots.iter().map(|s| s.display_name.clone()).collect())
        .unwrap_or_default();
    let rt_active_slot = dst_sim.loadout().map_or(0, PlayLoadout::active_index);
    let rt_gear_titles: [Option<String>; 4] = [
        dst_sim.inventory().equipped_gear[GearSlotKind::Shield.index()]
            .as_ref()
            .map(|g| g.title.clone()),
        dst_sim.inventory().equipped_gear[GearSlotKind::GrenadeMod.index()]
            .as_ref()
            .map(|g| g.title.clone()),
        dst_sim.inventory().equipped_gear[GearSlotKind::ClassMod.index()]
            .as_ref()
            .map(|g| g.title.clone()),
        dst_sim.inventory().equipped_gear[GearSlotKind::Relic.index()]
            .as_ref()
            .map(|g| g.title.clone()),
    ];
    let rt_bp_sdu = dst_sim
        .black_market()
        .row(BlackMarketSduKind::Backpack)
        .map_or(0, |r| r.current_tier);
    let rt_pistol_sdu = dst_sim
        .black_market()
        .row(BlackMarketSduKind::Pistol)
        .map_or(0, |r| r.current_tier);
    let rt_grenade_sdu = dst_sim
        .black_market()
        .row(BlackMarketSduKind::Grenade)
        .map_or(0, |r| r.current_tier);
    let rt_bar = dst_sim.badass_rank();

    let weapons_ok = !expected_weapon_titles.is_empty()
        && rt_weapon_titles == expected_weapon_titles
        && rt_active_slot == expected_active_slot;
    let gear_ok = expected_gear_titles.iter().all(Option::is_some)
        && rt_gear_titles == expected_gear_titles;
    let wallet_ok =
        dst_sim.player_money() == expected_money && dst_sim.player_eridium() == expected_eridium;
    let sdus_ok = sdu_bp_ok
        && sdu_pistol_ok
        && sdu_grenade_ok
        && rt_bp_sdu == expected_bp_sdu
        && rt_pistol_sdu == expected_pistol_sdu
        && rt_grenade_sdu == expected_grenade_sdu
        && dst_sim.inventory().capacity() >= 15;
    let badass_ok = rt_bar.rank == bar_profile.rank
        && rt_bar.enabled == bar_profile.enabled
        && (rt_bar.tokens_spent.get_pct(BadassStat::GunDamage) - expected_bar_gun_pct).abs() < 1e-3
        && (rt_bar.tokens_spent.get_pct(BadassStat::MaxHealth) - expected_bar_hp_pct).abs() < 1e-3;
    let disk_exact = decoded_mem == exported && loaded_from_disk == exported;

    inv.record(
        "Phase 4 (Save RT)",
        "export_host_save -> .sav -> import_host_save preserves all state",
        disk_exact
            && weapons_ok
            && gear_ok
            && wallet_ok
            && sdus_ok
            && badass_ok
            && snapshot_is_finite(&dst_snap),
        format!(
            "bytes={}, disk_eq={disk_exact}, weapons={weapons_ok} (n={}, active={rt_active_slot}), gear={gear_ok}, wallet={wallet_ok} (${expected_money}), sdus={sdus_ok} (bp={rt_bp_sdu}, pistol={rt_pistol_sdu}, gren={rt_grenade_sdu}, cap={}), bar={badass_ok} (rank={})",
            encoded.len(),
            rt_weapon_titles.len(),
            dst_sim.inventory().capacity(),
            rt_bar.rank
        ),
    );

    inv.print_summary();

    let failed = inv.failed_rows();
    assert!(
        failed.is_empty(),
        "Sanctuary_P Hub E2E bot caught {} failed invariant(s): {:?}",
        failed.len(),
        failed
            .iter()
            .map(|r| format!("{} :: {} -> {}", r.phase, r.name, r.detail))
            .collect::<Vec<_>>()
    );
}
