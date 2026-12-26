//! Wave 9B #6 (Gameplay) — Companion/NPC Navigation Step-Up (`<= 35 uu`), Ledge-Drop & Multi-Map
//! NavMesh Hardening E2E suite.
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! Synthetic fixtures only (`AGENTS.md` rule 9). Every host navigation limit (`35 uu` step-up,
//! `180 uu` bipedal drop-down, `64 uu` Claptrap wheel drop-down, `0.75 s` stuck window, `1.0 s`
//! replan cooldown) is **UNVERIFIED** against running `Borderlands2.exe` (`AGENTS.md` rules 4 & 7).

use ow_assets::navmesh::{NONE, NavMesh, PLACED_ACTOR_PREFIX, TRAILING_BYTES, read_navmesh};
use ow_core::num::sqrt_f64;
use ow_host::movement::{Brush, CollisionWorld};
use ow_host::nav::{
    AStarConfig, AiMoveNode, AiMoveNodeGraph, DEFAULT_STUCK_REPLAN_COOLDOWN_SEC,
    DEFAULT_STUCK_WINDOW_SEC, MAX_NAV_DROP_DOWN_UU, MAX_NAV_DROP_DOWN_WHEEL_UU,
    MAX_NAV_STEP_UP_UU, NavAgentKind, NavError, NavMap, NavPath, NavStuckDetector,
    NavTraversalLimits, PatrolCursor, PatrolLoopConfig, PatrolLoopState, PatrolNode,
    PathSteeringConfig, SeparationAgent, SeparationConfig, SmoothedPathStepInput,
    StuckRecoveryAction, StuckRecoveryConfig, WallClearanceHint, Which, advance_patrol_cursor,
    clamp_terrain_z_step, compute_local_separation_xy, compute_wall_clearance_xy, find_path_astar,
    sample_path_lookahead, shortest_yaw_delta_rad, smooth_nav_path_waypoints, smooth_steer_yaw,
    steer_along_path, step_smoothed_path_motion, step_terrain_z_guarded,
    validate_path_vertical_limits, wrap_yaw_rad,
};
use ow_package::package::Package;
use ow_package::testkit::PackageBuilder;

/// Synthetic `GBXNavMesh` builder serialized through a real `PackageBuilder` + `read_navmesh`
/// round-trip (invented coordinates only; `AGENTS.md` rule 9).
struct MeshBuilder {
    vertices: Vec<[f32; 3]>,
    triangles: Vec<[u16; 3]>,
}

impl MeshBuilder {
    fn new() -> Self {
        Self {
            vertices: Vec::new(),
            triangles: Vec::new(),
        }
    }

    fn vertex(&mut self, p: [f32; 3]) -> u16 {
        if let Some(idx) = self.vertices.iter().position(|q| *q == p) {
            return idx as u16;
        }
        self.vertices.push(p);
        (self.vertices.len() - 1) as u16
    }

    /// Appends a quad split into two triangles (`[a, b, c]` and `[c, d, a]`) with shared vertex
    /// deduplication so adjacent quads automatically share exact portal edges.
    fn add_quad(&mut self, a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3]) {
        let va = self.vertex(a);
        let vb = self.vertex(b);
        let vc = self.vertex(c);
        let vd = self.vertex(d);
        self.triangles.push([va, vb, vc]);
        self.triangles.push([vc, vd, va]);
    }

    /// Appends a flat horizontal rectangle `[x0..x1] x [y0..y1]` at constant `z`.
    fn add_flat_rect(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, z: f32) {
        self.add_quad([x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y1, z]);
    }

    /// Appends a sloped/step quad transitioning linearly in Z along X (`x0` at `z0` -> `x1` at `z1`).
    fn add_x_slope(&mut self, x0: f32, x1: f32, y0: f32, y1: f32, z0: f32, z1: f32) {
        self.add_quad([x0, y0, z0], [x1, y0, z1], [x1, y1, z1], [x0, y1, z0]);
    }

    fn build_mesh(&self, radius: f32, cell_size: f32) -> NavMesh {
        let mut min_x = f32::MAX;
        let mut max_x = f32::MIN;
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;
        for v in &self.vertices {
            min_x = min_x.min(v[0]);
            max_x = max_x.max(v[0]);
            min_y = min_y.min(v[1]);
            max_y = max_y.max(v[1]);
        }
        let origin = [min_x, min_y, 0.0f32];
        let xc = (((max_x - min_x) / cell_size).ceil() as i32).max(1);
        let yc = (((max_y - min_y) / cell_size).ceil() as i32).max(1);

        let neighbours: Vec<[u16; 3]> = self
            .triangles
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let mut n = [NONE; 3];
                for k in 0..3 {
                    let e = [t[k], t[(k + 1) % 3]];
                    if let Some(j) = self.triangles.iter().enumerate().position(|(j, u)| {
                        j != i
                            && (0..3).any(|m| {
                                let ue = [u[m], u[(m + 1) % 3]];
                                ue == [e[1], e[0]] || ue == e
                            })
                    }) {
                        n[k] = j as u16;
                    }
                }
                n
            })
            .collect();

        let mut tail = Vec::new();
        let push_i32 = |buf: &mut Vec<u8>, v: i32| buf.extend_from_slice(&v.to_le_bytes());
        let push_f32 = |buf: &mut Vec<u8>, v: f32| buf.extend_from_slice(&v.to_le_bytes());
        let push_u16 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_le_bytes());

        push_i32(&mut tail, self.vertices.len() as i32);
        for v in &self.vertices {
            for &c in v {
                push_f32(&mut tail, c);
            }
        }
        push_i32(&mut tail, self.triangles.len() as i32);
        for (tri, nb) in self.triangles.iter().zip(neighbours.iter()) {
            for &x in tri.iter().chain(nb.iter()) {
                push_u16(&mut tail, x);
            }
            push_u16(&mut tail, NONE);
        }
        push_i32(&mut tail, 0); // poly_data
        push_i32(&mut tail, 1); // path_sizes
        push_f32(&mut tail, radius);
        push_f32(&mut tail, 220.0);
        tail.extend_from_slice(&[0; 8]);
        push_i32(&mut tail, 0);

        push_i32(&mut tail, xc);
        push_i32(&mut tail, yc);
        for c in origin {
            push_f32(&mut tail, c);
        }
        for c in [cell_size, cell_size, 0.0f32] {
            push_f32(&mut tail, c);
        }

        let mut lists = Vec::new();
        let mut indices = Vec::new();
        for cy in 0..yc {
            for cx in 0..xc {
                let x0 = origin[0] + cx as f32 * cell_size;
                let y0 = origin[1] + cy as f32 * cell_size;
                let x1 = x0 + cell_size;
                let y1 = y0 + cell_size;
                let list: Vec<u16> = self
                    .triangles
                    .iter()
                    .enumerate()
                    .filter(|(_, tri)| {
                        let xs = tri.map(|idx| self.vertices[idx as usize][0]);
                        let ys = tri.map(|idx| self.vertices[idx as usize][1]);
                        let hi_x = xs[0].max(xs[1]).max(xs[2]);
                        let lo_x = xs[0].min(xs[1]).min(xs[2]);
                        let hi_y = ys[0].max(ys[1]).max(ys[2]);
                        let lo_y = ys[0].min(ys[1]).min(ys[2]);
                        hi_x >= x0 && lo_x <= x1 && hi_y >= y0 && lo_y <= y1
                    })
                    .map(|(idx, _)| idx as u16)
                    .collect();
                if list.is_empty() {
                    indices.push(-1);
                } else {
                    indices.push(lists.len() as i32);
                    lists.push(list);
                }
            }
        }
        push_i32(&mut tail, indices.len() as i32);
        for i in indices {
            push_i32(&mut tail, i);
        }
        push_i32(&mut tail, lists.len() as i32);
        for list in lists {
            push_i32(&mut tail, list.len() as i32);
            for t in list {
                push_u16(&mut tail, t);
            }
        }
        push_i32(&mut tail, 0); // obstacles
        tail.extend(std::iter::repeat_n(0u8, TRAILING_BYTES));

        let mut pb = PackageBuilder::new_empty();
        pb.names(["None"]);
        let mut payload = vec![0u8; PLACED_ACTOR_PREFIX];
        payload.extend(pb.none());
        payload.extend(tail);
        let cls = pb.add_import("Core", "Class", 0, "GBXNavMesh");
        pb.add_export(cls, "GBXNavMesh_0", payload);
        let pkg = Package::from_decoded(Default::default(), "w9b_nav".into(), pb.build())
            .expect("synthetic package decodes");
        read_navmesh(&pkg, 1).expect("synthetic navmesh reads")
    }
}

fn box_brush(lo: [f64; 3], hi: [f64; 3]) -> Brush {
    let pts: Vec<_> = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 4 == 0 { lo[2] } else { hi[2] },
            ]
        })
        .collect();
    Brush::from_hull(&pts, &[], 0).expect("synthetic brush")
}

// =================================================================================================
// 1. Step-Up (<= 35 uu) Stair Climb vs > 35 uu Sheer Ledge Rejection & Ramp Reroute
// =================================================================================================

#[test]
fn navmesh_and_astar_climb_35uu_stairs_but_reject_sheer_ledge_and_reroute_around_ramp() {
    assert_eq!(MAX_NAV_STEP_UP_UU, 35.0);

    // Part A: Multi-step staircase (Flynt's ship stairs) with risers of 32 uu and exact 35 uu
    // separated by flat walkable treads. Both bipedal bandits and Claptrap's wheel climb cleanly.
    let mut stairs = MeshBuilder::new();
    stairs.add_flat_rect(0.0, 80.0, 0.0, 100.0, 0.0);
    stairs.add_x_slope(80.0, 90.0, 0.0, 100.0, 0.0, 32.0); // 32 uu steep riser (<= 35 uu)
    stairs.add_flat_rect(90.0, 150.0, 0.0, 100.0, 32.0);
    stairs.add_x_slope(150.0, 160.0, 0.0, 100.0, 32.0, 67.0); // exact 35 uu riser (<= 35 uu)
    stairs.add_flat_rect(160.0, 240.0, 0.0, 100.0, 67.0);
    let stair_map = NavMap::new(vec![("FlyntStairs".into(), stairs.build_mesh(24.0, 100.0))]);

    for agent in [NavAgentKind::Bipedal, NavAgentKind::Wheeled] {
        let path = stair_map
            .find_path_for_agent([30.0, 50.0, 0.0], [210.0, 50.0, 67.0], 22.0, agent)
            .expect("<= 35 uu staircase must be traversable");
        assert!(path.waypoints.len() >= 4);
        assert_eq!(path.waypoints.first(), Some(&[30.0, 50.0, 0.0]));
        assert_eq!(path.waypoints.last(), Some(&[210.0, 50.0, 67.0]));
        assert!(path.validate_vertical_limits(&NavTraversalLimits::for_agent(agent)));
        let smoothed = path.smooth_waypoints(&NavTraversalLimits::for_agent(agent), 2.0);
        assert_eq!(smoothed.first(), Some(&[30.0, 50.0, 0.0]));
        assert_eq!(smoothed.last(), Some(&[210.0, 50.0, 67.0]));
        assert!(validate_path_vertical_limits(&smoothed, &NavTraversalLimits::for_agent(agent)));
    }

    // Part B: Direct sheer ledge (> 35 uu, here +60 uu over 10 uu run) vs parallel walkable ramp
    // (+60 uu over 200 uu run along y = 100..200, |n.z| ~ 0.958 >= 0.70).
    let mut ledge_vs_ramp = MeshBuilder::new();
    // Bottom landing spanning y = 0..200 so both the sheer ledge (y=0..100) and ramp (y=100..200)
    // share exact edges with it.
    ledge_vs_ramp.add_flat_rect(0.0, 100.0, 0.0, 100.0, 0.0);
    ledge_vs_ramp.add_flat_rect(0.0, 100.0, 100.0, 200.0, 0.0);
    // Direct sheer +60 uu ledge along y = 0..100 (dx = 10 -> |n.z| ~ 0.164 < 0.70, rise = 60 > 35).
    ledge_vs_ramp.add_x_slope(100.0, 110.0, 0.0, 100.0, 0.0, 60.0);
    ledge_vs_ramp.add_flat_rect(110.0, 300.0, 0.0, 100.0, 60.0);
    // Walkable ramp along y = 100..200 (dx = 200 -> |n.z| ~ 0.958 >= 0.70).
    ledge_vs_ramp.add_x_slope(100.0, 300.0, 100.0, 200.0, 0.0, 60.0);
    // Upper terrace connecting ramp exit (y=100..200) over to direct target (y=0..100).
    ledge_vs_ramp.add_flat_rect(300.0, 400.0, 0.0, 100.0, 60.0);
    ledge_vs_ramp.add_flat_rect(300.0, 400.0, 100.0, 200.0, 60.0);

    let reroute_map = NavMap::new(vec![(
        "LedgeVsRamp".into(),
        ledge_vs_ramp.build_mesh(24.0, 100.0),
    )]);
    for agent in [NavAgentKind::Bipedal, NavAgentKind::Wheeled] {
        let path = reroute_map
            .find_path_for_agent([50.0, 50.0, 0.0], [200.0, 50.0, 60.0], 22.0, agent)
            .expect("must reroute around the sheer ledge via the ramp");
        assert!(
            path.waypoints.iter().any(|p| p[1] > 105.0),
            "path for {agent:?} must detour through the y > 100 ramp, got {:?}",
            path.waypoints
        );
        assert!(
            !path.waypoints.iter().any(|p| p[0] > 100.5 && p[0] < 109.5 && p[1] < 99.5),
            "path for {agent:?} must never climb the sheer 60 uu ledge"
        );
    }

    // Part C: Sheer 36 uu boundary ledge (just 1 uu over 35 uu!) and stacked vertical 30+30 uu
    // cliff slices with NO flat tread in between are both rejected cleanly (NavError::NoPath).
    let mut sheer_36 = MeshBuilder::new();
    sheer_36.add_flat_rect(0.0, 100.0, 0.0, 100.0, 0.0);
    sheer_36.add_x_slope(100.0, 110.0, 0.0, 100.0, 0.0, 36.0);
    sheer_36.add_flat_rect(110.0, 210.0, 0.0, 100.0, 36.0);
    let sheer_36_map = NavMap::new(vec![("Sheer36".into(), sheer_36.build_mesh(24.0, 100.0))]);
    assert_eq!(
        sheer_36_map.find_path([50.0, 50.0, 0.0], [160.0, 50.0, 36.0], 22.0),
        Err(NavError::NoPath),
        "36 uu sheer ledge (> 35 uu) must be refused"
    );

    let mut stacked_cliff = MeshBuilder::new();
    stacked_cliff.add_flat_rect(0.0, 100.0, 0.0, 100.0, 0.0);
    stacked_cliff.add_x_slope(100.0, 108.0, 0.0, 100.0, 0.0, 30.0);
    stacked_cliff.add_x_slope(108.0, 116.0, 0.0, 100.0, 30.0, 60.0);
    stacked_cliff.add_x_slope(116.0, 124.0, 0.0, 100.0, 60.0, 90.0);
    stacked_cliff.add_flat_rect(124.0, 224.0, 0.0, 100.0, 90.0);
    let stacked_map = NavMap::new(vec![(
        "StackedCliff".into(),
        stacked_cliff.build_mesh(24.0, 100.0),
    )]);
    assert_eq!(
        stacked_map.find_path([50.0, 50.0, 0.0], [180.0, 50.0, 90.0], 22.0),
        Err(NavError::NoPath),
        "unbroken chain of steep vertical slices totaling 90 uu must not bypass 35 uu cap"
    );

    // Part D: Same <= 35 uu step-up vs > 35 uu sheer ledge + ramp reroute on AiMoveNodeGraph.
    let node_positions = vec![
        [0.0, 0.0, 0.0],     // 0: bottom start
        [20.0, 0.0, 48.0],   // 1: sheer +48 uu ledge (> 35 uu, steep)
        [30.0, 60.0, 35.0],  // 2: valid 35 uu stair step 1
        [150.0, 60.0, 70.0], // 3: gentle ramp continuation (+35 uu)
        [160.0, 0.0, 80.0],  // 4: upper deck goal
    ];
    let graph = AiMoveNodeGraph::from_edges(
        &node_positions,
        &[(0, 1), (1, 4), (0, 2), (2, 3), (3, 4)],
        false,
    );
    for agent in [NavAgentKind::Bipedal, NavAgentKind::Wheeled] {
        let res = find_path_astar(&graph, 0, 4, &AStarConfig::for_agent(agent));
        assert!(res.reached_goal);
        assert_eq!(
            res.node_indices,
            vec![0, 2, 3, 4],
            "{agent:?} must refuse +48 uu sheer ledge (node 1) and climb <= 35 uu stair/ramp"
        );
    }

    // step_terrain_z_guarded allows <= 35 uu steps and gentle ramps, rejects > 35 uu sheer climbs.
    let biped_lim = NavTraversalLimits::bipedal();
    assert!(step_terrain_z_guarded(0.0, 35.0, 10.0, &biped_lim, 240.0, 0.1).is_some());
    assert!(step_terrain_z_guarded(0.0, 36.0, 10.0, &biped_lim, 240.0, 0.1).is_none());
    assert!(step_terrain_z_guarded(0.0, 120.0, 40.0, &biped_lim, 240.0, 0.1).is_none());
    assert!(step_terrain_z_guarded(0.0, 80.0, 200.0, &biped_lim, 240.0, 0.1).is_some());
}

// =================================================================================================
// 2. Wheel vs Bipedal Drop-Down Limit Enforcement (64 uu vs 180 uu) & Path Smoothing
// =================================================================================================

#[test]
fn wheel_vs_bipedal_drop_down_limits_and_vertical_safe_path_smoothing() {
    assert_eq!(MAX_NAV_DROP_DOWN_UU, 180.0);
    assert_eq!(MAX_NAV_DROP_DOWN_WHEEL_UU, 64.0);

    // Part A: Catwalk at z = 100 with a direct 100 uu sheer drop (y=0..100, dx=10) AND a gentle
    // downhill ramp (y=100..200, dx=260, |n.z| ~ 0.933 >= 0.70).
    let mut catwalk = MeshBuilder::new();
    catwalk.add_flat_rect(0.0, 100.0, 0.0, 100.0, 100.0);
    catwalk.add_flat_rect(0.0, 100.0, 100.0, 200.0, 100.0);
    // Direct 100 uu drop ledge along y = 0..100: safe for Bipedal (<= 180), unsafe for Wheeled (> 64).
    catwalk.add_x_slope(100.0, 110.0, 0.0, 100.0, 100.0, 0.0);
    catwalk.add_flat_rect(110.0, 360.0, 0.0, 100.0, 0.0);
    // Gentle downhill ramp along y = 100..200 for Claptrap's wheel.
    catwalk.add_x_slope(100.0, 360.0, 100.0, 200.0, 100.0, 0.0);
    catwalk.add_flat_rect(360.0, 440.0, 0.0, 100.0, 0.0);
    catwalk.add_flat_rect(360.0, 440.0, 100.0, 200.0, 0.0);

    let catwalk_map = NavMap::new(vec![("LiarsBergCatwalk".into(), catwalk.build_mesh(24.0, 100.0))]);

    let biped_drop = catwalk_map
        .find_path_for_agent([50.0, 50.0, 100.0], [200.0, 50.0, 0.0], 22.0, NavAgentKind::Bipedal)
        .expect("bipedal bandit can drop 100 uu safely");
    assert!(
        biped_drop.waypoints.iter().all(|p| p[1] < 105.0),
        "bipedal jumper should take the direct 100 uu drop: {:?}",
        biped_drop.waypoints
    );

    let wheel_ramp = catwalk_map
        .find_path_for_agent([50.0, 50.0, 100.0], [200.0, 50.0, 0.0], 22.0, NavAgentKind::Wheeled)
        .expect("Claptrap must reroute down the gentle ramp instead of dropping 100 uu");
    assert!(
        wheel_ramp.waypoints.iter().any(|p| p[1] > 105.0),
        "Claptrap's wheel must take the y > 100 downhill ramp: {:?}",
        wheel_ramp.waypoints
    );
    assert!(wheel_ramp.length > biped_drop.length);

    // Part B: Exact boundary checks on drop-only meshes (64 uu vs 65 uu for Wheeled; 180 uu vs 220 uu pit).
    let make_drop_only = |drop_uu: f32| {
        let mut b = MeshBuilder::new();
        b.add_flat_rect(0.0, 100.0, 0.0, 100.0, drop_uu);
        b.add_x_slope(100.0, 110.0, 0.0, 100.0, drop_uu, 0.0);
        b.add_flat_rect(110.0, 210.0, 0.0, 100.0, 0.0);
        NavMap::new(vec![("DropOnly".into(), b.build_mesh(24.0, 100.0))])
    };

    let drop_64 = make_drop_only(64.0);
    assert!(
        drop_64
            .find_path_for_agent([50.0, 50.0, 64.0], [160.0, 50.0, 0.0], 22.0, NavAgentKind::Wheeled)
            .is_ok(),
        "64 uu drop sits at Claptrap's wheel limit and must succeed"
    );
    // Asymmetric: cannot climb back UP the same 64 uu ledge!
    assert_eq!(
        drop_64.find_path_for_agent([160.0, 50.0, 0.0], [50.0, 50.0, 64.0], 22.0, NavAgentKind::Bipedal),
        Err(NavError::NoPath),
        "climbing back up a 64 uu drop ledge must be refused"
    );

    let drop_65 = make_drop_only(65.0);
    assert_eq!(
        drop_65.find_path_for_agent([50.0, 50.0, 65.0], [160.0, 50.0, 0.0], 22.0, NavAgentKind::Wheeled),
        Err(NavError::NoPath),
        "65 uu drop exceeds Claptrap's 64 uu wheel limit"
    );
    assert!(
        drop_65
            .find_path_for_agent([50.0, 50.0, 65.0], [160.0, 50.0, 0.0], 22.0, NavAgentKind::Bipedal)
            .is_ok(),
        "65 uu drop is well within bipedal 180 uu limit"
    );

    let drop_180 = make_drop_only(180.0);
    assert!(
        drop_180
            .find_path_for_agent([50.0, 50.0, 180.0], [160.0, 50.0, 0.0], 22.0, NavAgentKind::Bipedal)
            .is_ok(),
        "180 uu drop sits at bipedal limit"
    );

    let pit_220 = make_drop_only(220.0);
    for agent in [NavAgentKind::Bipedal, NavAgentKind::Wheeled] {
        assert_eq!(
            pit_220.find_path_for_agent([50.0, 50.0, 220.0], [160.0, 50.0, 0.0], 22.0, agent),
            Err(NavError::NoPath),
            "220 uu sheer pit must be refused for {agent:?}"
        );
    }

    // Part C: AiMoveNodeGraph drop-down enforcement (wheel vs bipedal vs pit).
    let drop_nodes = vec![
        [0.0, 0.0, 120.0],    // 0: upper catwalk
        [20.0, 0.0, 0.0],     // 1: -120 uu direct drop (ok bipedal, refused wheel)
        [150.0, 120.0, 60.0], // 2: downhill ramp mid (-60 uu over 192 uu)
        [300.0, 120.0, 0.0],  // 3: downhill ramp base
        [20.0, -100.0, -100.0], // 4: -220 uu pit from node 0
    ];
    let drop_graph = AiMoveNodeGraph::from_edges(
        &drop_nodes,
        &[(0, 1), (0, 2), (2, 3), (3, 1), (0, 4)],
        false,
    );
    let biped_astar = find_path_astar(&drop_graph, 0, 1, &AStarConfig::bipedal());
    assert!(biped_astar.reached_goal);
    assert_eq!(biped_astar.node_indices, vec![0, 1]);

    let wheel_astar = find_path_astar(&drop_graph, 0, 1, &AStarConfig::wheeled());
    assert!(wheel_astar.reached_goal);
    assert_eq!(
        wheel_astar.node_indices,
        vec![0, 2, 3, 1],
        "wheeled A* must reroute down the gentle ramp instead of dropping -120 uu"
    );

    let pit_astar = find_path_astar(&drop_graph, 0, 4, &AStarConfig::bipedal());
    assert!(!pit_astar.reached_goal && pit_astar.partial_fallback);

    // Part D: Vertical-safe path smoothing collapses collinear ramp points while preserving stair
    // risers and doorway corners.
    let collinear_ramp = vec![
        [0.0, 0.0, 0.0],
        [100.0, 0.0, 25.0],
        [200.0, 0.0, 50.0],
        [300.0, 0.0, 75.0],
    ];
    let smoothed_ramp = smooth_nav_path_waypoints(&collinear_ramp, &NavTraversalLimits::wheeled(), 2.0);
    assert_eq!(smoothed_ramp, vec![[0.0, 0.0, 0.0], [300.0, 0.0, 75.0]]);
    assert!(validate_path_vertical_limits(&smoothed_ramp, &NavTraversalLimits::wheeled()));

    // L-shaped Sanctuary alley corner must NEVER be cut across!
    let alley_corner = vec![
        [0.0, 0.0, 0.0],
        [120.0, 0.0, 0.0],
        [120.0, 120.0, 0.0],
    ];
    let smoothed_corner = smooth_nav_path_waypoints(&alley_corner, &NavTraversalLimits::bipedal(), 4.0);
    assert_eq!(smoothed_corner, alley_corner);
}

// =================================================================================================
// 3. Narrow Doorways (Claptrap's Place / Sanctuary Alleys) & Multi-Map Overlapping NavMeshes
// =================================================================================================

#[test]
fn narrow_doorway_clearance_and_overlapping_multi_level_navmeshes() {
    // Narrow doorway (18 uu clearance) vs wide alley (48 uu clearance).
    let nodes = vec![
        AiMoveNode::new([0.0, 0.0, 0.0], vec![1, 2]),
        AiMoveNode::new([100.0, 0.0, 0.0], vec![3]).with_wall_clearance(18.0), // tight doorway
        AiMoveNode::new([100.0, 140.0, 0.0], vec![3]).with_wall_clearance(48.0), // wide alley
        AiMoveNode::new([200.0, 0.0, 0.0], vec![]),
    ];
    let graph = AiMoveNodeGraph::new(nodes);

    // Claptrap (radius ~16 uu) fits cleanly through the narrow doorway.
    let claptrap_cfg = AStarConfig {
        min_wall_clearance_uu: 16.0,
        ..AStarConfig::wheeled()
    };
    let claptrap_path = find_path_astar(&graph, 0, 3, &claptrap_cfg);
    assert!(claptrap_path.reached_goal);
    assert_eq!(claptrap_path.node_indices, vec![0, 1, 3]);

    // Wide Bullymong (requires >= 28 uu clearance) refuses the narrow doorway and takes the alley.
    let bullymong_cfg = AStarConfig {
        min_wall_clearance_uu: 28.0,
        ..AStarConfig::bipedal()
    };
    let bullymong_path = find_path_astar(&graph, 0, 3, &bullymong_cfg);
    assert!(bullymong_path.reached_goal);
    assert_eq!(bullymong_path.node_indices, vec![0, 2, 3]);

    // Overlapping multi-level NavMap (simulating Sanctuary_P + Sanctuary_Land overlap seam):
    // Mesh 0 covers x = 0..200; Mesh 1 overlaps x = 100..200 and continues to x = 300.
    let mut mesh_a = MeshBuilder::new();
    mesh_a.add_flat_rect(0.0, 100.0, 0.0, 100.0, 0.0);
    mesh_a.add_flat_rect(100.0, 200.0, 0.0, 100.0, 0.0);
    let mut mesh_b = MeshBuilder::new();
    mesh_b.add_flat_rect(100.0, 200.0, 0.0, 100.0, 0.0);
    mesh_b.add_flat_rect(200.0, 300.0, 0.0, 100.0, 0.0);
    let multi_map = NavMap::new(vec![
        ("LevelA".into(), mesh_a.build_mesh(24.0, 100.0)),
        ("LevelB".into(), mesh_b.build_mesh(24.0, 100.0)),
    ]);

    // Start at [150, 50, 0] lies on BOTH LevelA and LevelB; end at [250, 50, 0] lies on LevelB.
    // Hardened multi-mesh lookup resolves LevelB cleanly instead of failing with cross-mesh NotYet!
    let overlap_path = multi_map
        .find_path_for_agent([150.0, 50.0, 0.0], [250.0, 50.0, 0.0], 22.0, NavAgentKind::Wheeled)
        .expect("overlapping sub-level mesh seam must resolve cleanly");
    assert_eq!(overlap_path.mesh, 1);
    assert_eq!(overlap_path.waypoints.last(), Some(&[250.0, 50.0, 0.0]));

    // Truly disjoint cross-level query (start only on LevelA, end only on LevelB) still reports NotYet.
    assert!(matches!(
        multi_map.find_path([50.0, 50.0, 0.0], [250.0, 50.0, 0.0], 22.0),
        Err(NavError::NotYet(_))
    ));
}

// =================================================================================================
// 4. Stuck Detection (>= 0.75 s), Sidestep Nudge & Cooldown-Bounded Replanning
// =================================================================================================

#[test]
fn stuck_detection_sidestep_and_cooldown_bounded_replanning_prevent_astar_thrashing() {
    assert!((DEFAULT_STUCK_WINDOW_SEC - 0.75).abs() < 1e-9);
    assert!(DEFAULT_STUCK_REPLAN_COOLDOWN_SEC >= 0.75);

    let graph = AiMoveNodeGraph::from_edges(
        &[[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [200.0, 0.0, 0.0]],
        &[(0, 1), (1, 2)],
        true,
    );
    let astar_cfg = AStarConfig::wheeled();

    // Configure Claptrap stuck detector: 0.75 s window, 1 sidestep nudge, 1.5 s replan cooldown,
    // up to 3 cooldown-gated replans before clean UnreachableAbort.
    let mut detector = NavStuckDetector::new()
        .with_replan_cooldown_sec(1.5)
        .with_max_repaths(3);
    let stuck_cfg = StuckRecoveryConfig {
        stuck_window_sec: 0.75,
        min_progress_uu: 18.0,
        nudge_speed_uu_s: 140.0,
        max_nudges: 1,
    };

    let dt = 1.0 / 60.0;
    let mut sim_time = 0.0;
    let mut repath_timestamps = Vec::new();
    let mut sidestep_velocities = Vec::new();
    let mut saw_abort = false;

    // Simulate 10 seconds (600 ticks) of Claptrap wedged against a doorway jamb while bobbing
    // vertically +-20 uu (vertical bobbing must NOT fool horizontal stuck detection!).
    for tick in 0..600 {
        sim_time += dt;
        let z_bob = if tick % 2 == 0 { 20.0 } else { 0.0 };
        let wedged_pos = [50.0, 10.0, z_bob];

        match detector.update(wedged_pos, [1.0, 0.0], true, &stuck_cfg, dt) {
            StuckRecoveryAction::Clear => {}
            StuckRecoveryAction::Nudge { velocity_xy, .. } => {
                assert!(velocity_xy[0].abs() < 1e-6 && velocity_xy[1].abs() > 100.0);
                sidestep_velocities.push(velocity_xy);
            }
            StuckRecoveryAction::RepathRequested => {
                repath_timestamps.push(sim_time);
                // Immediately after RepathRequested, cooldown MUST be armed so direct try_replan
                // calls on the same or next frame do NOT thrash A*!
                assert!(!detector.can_replan());
                assert!(detector.replan_cooldown_remaining_sec() > 1.4);
                assert!(
                    detector.try_replan_astar(&graph, 0, 2, &astar_cfg).is_none(),
                    "try_replan_astar must refuse while cooldown is active"
                );
            }
            StuckRecoveryAction::UnreachableAbort => {
                saw_abort = true;
                break;
            }
        }
    }

    assert!(saw_abort, "detector must terminate cleanly after max_repaths");
    assert_eq!(repath_timestamps.len(), 3, "must fire exactly max_repaths=3 replans");
    assert!(sidestep_velocities.len() >= 3, "must emit alternating obstacle sidesteps");
    assert!(
        sidestep_velocities[0][1] * sidestep_velocities[1][1] < 0.0,
        "consecutive sidesteps must alternate left/right"
    );
    // Every consecutive replan must respect >= 1.5 s cooldown (zero per-frame A* thrashing!).
    for pair in repath_timestamps.windows(2) {
        let gap = pair[1] - pair[0];
        assert!(
            gap >= 1.5 - 1e-6,
            "replans fired too close together ({gap} s < 1.5 s): {repath_timestamps:?}"
        );
    }

    // Verify direct cooldown-gated try_replan_astar & try_replan_navmesh after reset.
    let mut flat_mesh = MeshBuilder::new();
    flat_mesh.add_flat_rect(0.0, 200.0, 0.0, 100.0, 0.0);
    let nav_map = NavMap::new(vec![("FlatCorridor".into(), flat_mesh.build_mesh(24.0, 100.0))]);

    detector.reset();
    assert!(detector.can_replan());
    let first_plan = detector.try_replan_astar(&graph, 0, 2, &astar_cfg);
    assert!(first_plan.is_some_and(|r| r.reached_goal));
    assert!(!detector.can_replan());
    assert!(
        detector
            .try_replan_navmesh(
                &nav_map,
                [20.0, 50.0, 0.0],
                [180.0, 50.0, 0.0],
                22.0,
                &NavTraversalLimits::wheeled(),
            )
            .is_none(),
        "try_replan_navmesh must refuse while cooldown is active"
    );
    // Calling try_replan_astar every frame for 1.0 s (< 1.5 s cooldown) fires ZERO additional A* runs!
    for _ in 0..60 {
        detector.tick_cooldown(dt);
        assert!(detector.try_replan_astar(&graph, 0, 2, &astar_cfg).is_none());
    }
    // Advancing another 0.6 s clears the 1.5 s cooldown and allows try_replan_navmesh once.
    for _ in 0..36 {
        detector.tick_cooldown(dt);
    }
    assert!(detector.can_replan());
    let nav_replan = detector.try_replan_navmesh(
        &nav_map,
        [20.0, 50.0, 0.0],
        [180.0, 50.0, 0.0],
        22.0,
        &NavTraversalLimits::wheeled(),
    );
    assert!(nav_replan.is_some_and(|r| r.is_ok()));
    assert!(!detector.can_replan());
    assert_eq!(detector.total_replans_triggered(), 2);

    // Genuine horizontal progress clears stall counters while preserving active cooldown.
    let clear = detector.update([200.0, 10.0, 0.0], [1.0, 0.0], true, &stuck_cfg, dt);
    assert_eq!(clear, StuckRecoveryAction::Clear);
    assert!(!detector.is_stalled());
    assert!(!detector.can_replan(), "micro/single progress must not clear active replan cooldown");
}

// =================================================================================================
// 5. Disconnected Islands, Empty Graphs, Degenerate Polygons & Exhaustive NaN/Inf Audit
// =================================================================================================

#[test]
fn disconnected_islands_empty_graphs_degenerate_polys_and_nan_inf_inputs_never_panic() {
    // 1. Empty NavMap & empty AiMoveNodeGraph.
    let empty_map = NavMap::new(Vec::new());
    assert_eq!(empty_map.locate([0.0, 0.0, 0.0], 22.0), None);
    assert_eq!(
        empty_map.find_path([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 22.0),
        Err(NavError::NoRunFits(22.0))
    );
    assert_eq!(
        empty_map.find_path_for_agent([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 22.0, NavAgentKind::Wheeled),
        Err(NavError::NoRunFits(22.0))
    );

    let empty_graph = AiMoveNodeGraph::default();
    assert!(empty_graph.is_empty());
    assert_eq!(empty_graph.nearest_node([0.0, 0.0, 0.0]), None);
    let empty_astar = find_path_astar(&empty_graph, 0, 0, &AStarConfig::bipedal());
    assert!(!empty_astar.reached_goal && empty_astar.node_indices.is_empty());

    // 2. Disconnected nav islands on both NavMap and AiMoveNodeGraph + expansion cap.
    let mut islands = MeshBuilder::new();
    islands.add_flat_rect(0.0, 100.0, 0.0, 100.0, 0.0);
    islands.add_flat_rect(300.0, 400.0, 0.0, 100.0, 0.0);
    let island_map = NavMap::new(vec![("Islands".into(), islands.build_mesh(24.0, 100.0))]);
    assert_eq!(
        island_map.find_path([50.0, 50.0, 0.0], [350.0, 50.0, 0.0], 22.0),
        Err(NavError::NoPath)
    );
    assert_eq!(
        island_map.find_path([200.0, 50.0, 0.0], [50.0, 50.0, 0.0], 22.0),
        Err(NavError::OffMesh(Which::Start, [200.0, 50.0, 0.0]))
    );
    assert_eq!(
        island_map.find_path([50.0, 50.0, 0.0], [200.0, 50.0, 0.0], 22.0),
        Err(NavError::OffMesh(Which::End, [200.0, 50.0, 0.0]))
    );

    let island_graph = AiMoveNodeGraph::from_edges(
        &[[0.0, 0.0, 0.0], [100.0, 0.0, 0.0], [500.0, 0.0, 0.0], [600.0, 0.0, 0.0]],
        &[(0, 1), (2, 3)],
        true,
    );
    let island_astar = find_path_astar(&island_graph, 0, 3, &AStarConfig::wheeled());
    assert!(!island_astar.reached_goal && island_astar.partial_fallback);
    assert_eq!(island_astar.node_indices, vec![0, 1]);

    // Strict expansion cap (including 0 and usize::MAX) terminates cleanly.
    let cap_zero = find_path_astar(
        &island_graph,
        0,
        1,
        &AStarConfig { max_expansions: 0, ..AStarConfig::bipedal() },
    );
    assert_eq!(cap_zero.expanded_nodes, 1);
    let cap_huge = find_path_astar(
        &island_graph,
        0,
        1,
        &AStarConfig { max_expansions: usize::MAX, ..AStarConfig::bipedal() },
    );
    assert!(cap_huge.reached_goal);

    // 3. Degenerate collinear polygon, self-loop neighbor, non-finite path_size, and NaN vertex.
    let mut degen_mesh = islands.build_mesh(24.0, 100.0);
    // Collapse triangle 0 ([0, 1, 2]) to collinear zero-area points while leaving triangle 1 valid:
    // locate must skip degenerate triangle 0 and land on valid triangle 1 cleanly.
    degen_mesh.vertices[0] = [0.0, 0.0, 0.0];
    degen_mesh.vertices[1] = [50.0, 0.0, 0.0];
    degen_mesh.vertices[2] = [100.0, 0.0, 0.0];
    degen_mesh.polys[0].neighbours = [0, 0, 0];
    if let Some(v) = degen_mesh.vertices.get_mut(4) {
        *v = [f32::NAN, f32::INFINITY, 0.0];
    }
    let partial_degen_map = NavMap::new(vec![("PartialDegenerate".into(), degen_mesh.clone())]);
    assert_eq!(
        partial_degen_map.locate([50.0, 0.0, 0.0], 22.0).map(|p| p.triangle),
        Some(1),
        "degenerate triangle 0 must be skipped in favor of valid triangle 1"
    );
    assert!(partial_degen_map.find_path([50.0, 50.0, 0.0], [350.0, 50.0, 0.0], 22.0).is_err());

    // Collapse vertex 3 onto the same line so BOTH triangles in the cell are degenerate -> None.
    let mut all_degen_mesh = degen_mesh.clone();
    all_degen_mesh.vertices[3] = [25.0, 0.0, 0.0];
    let all_degen_map = NavMap::new(vec![("AllDegenerate".into(), all_degen_mesh)]);
    assert_eq!(all_degen_map.locate([50.0, 0.0, 0.0], 22.0), None);
    assert!(all_degen_map.find_path([50.0, 0.0, 0.0], [350.0, 50.0, 0.0], 22.0).is_err());

    let mut inf_run_mesh = degen_mesh;
    inf_run_mesh.path_sizes[0].radius = f32::INFINITY;
    inf_run_mesh.path_sizes[0].height = f32::INFINITY;
    let inf_run_map = NavMap::new(vec![("InfRun".into(), inf_run_mesh)]);
    assert_eq!(
        inf_run_map.find_path([50.0, 50.0, 0.0], [350.0, 50.0, 0.0], 22.0),
        Err(NavError::NoRunFits(22.0))
    );

    // Single steep cliff triangle: same-triangle climb > 35 uu is refused cleanly.
    let mut single_cliff = MeshBuilder::new();
    single_cliff.add_x_slope(0.0, 40.0, 0.0, 100.0, 0.0, 120.0);
    let single_cliff_map = NavMap::new(vec![("SingleCliff".into(), single_cliff.build_mesh(24.0, 100.0))]);
    assert_eq!(
        single_cliff_map.find_path([4.0, 10.0, 12.0], [36.0, 10.0, 108.0], 22.0),
        Err(NavError::NoPath)
    );

    // 4. Exhaustive NaN / Inf / extreme-f64 audit across every public nav entry point.
    let bad_vals = [f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
    for bad in bad_vals {
        assert_eq!(island_map.locate([bad, 50.0, 0.0], 22.0), None);
        assert_eq!(island_map.locate([50.0, 50.0, 0.0], bad), None);
        assert_eq!(
            island_map.find_path([bad, 50.0, 0.0], [50.0, 50.0, 0.0], 22.0),
            Err(NavError::InvalidInput)
        );
        assert_eq!(
            island_map.find_path([50.0, 50.0, 0.0], [50.0, bad, 0.0], 22.0),
            Err(NavError::InvalidInput)
        );
        assert_eq!(
            island_map.find_path([50.0, 50.0, 0.0], [50.0, 50.0, 0.0], bad),
            Err(NavError::InvalidInput)
        );

        let bad_limits = NavTraversalLimits {
            max_step_up_uu: bad,
            max_drop_down_uu: bad,
            walkable_floor_z: bad,
            max_expansions: 0,
        };
        assert!(!bad_limits.is_valid());
        assert_eq!(
            island_map.find_path_with_limits([50.0, 50.0, 0.0], [50.0, 50.0, 0.0], 22.0, &bad_limits),
            Err(NavError::InvalidInput)
        );
        assert!(bad_limits.sanitized().is_valid());
        assert!(!bad_limits.allows_step_delta(bad, bad));
        assert!(!bad_limits.allows_vertical_transition([bad, 0.0, 0.0], [0.0, 0.0, 0.0]));

        assert!(wrap_yaw_rad(bad).is_finite());
        assert!(shortest_yaw_delta_rad(bad, 1.0).is_finite());
        assert!(smooth_steer_yaw(bad, bad, bad, bad).is_finite());
        assert!(clamp_terrain_z_step(bad, bad, bad, bad, bad, bad).is_finite());
        assert_eq!(step_terrain_z_guarded(bad, 0.0, 10.0, &NavTraversalLimits::bipedal(), 180.0, 0.1), None);
        assert!(!validate_path_vertical_limits(&[[bad, 0.0, 0.0]], &NavTraversalLimits::bipedal()));
        assert!(smooth_nav_path_waypoints(&[[bad, bad, bad]], &NavTraversalLimits::bipedal(), bad).is_empty());

        let sep = compute_local_separation_xy(
            [bad, 0.0, 0.0],
            bad,
            &[SeparationAgent::new([bad, 0.0, 0.0], bad)],
            &SeparationConfig {
                personal_space_margin_uu: bad,
                max_vertical_delta_uu: bad,
                strength_uu_per_sec: bad,
                max_impulse_uu_per_sec: bad,
            },
        );
        assert!(sep[0].is_finite() && sep[1].is_finite());

        let mut patrol = PatrolLoopState::new(
            vec![PatrolNode::new([bad, 0.0, 0.0], bad).with_arrival_radius(bad)],
            [bad, bad, bad],
            bad,
        );
        let p_out = patrol.step(&PatrolLoopConfig::for_agent(NavAgentKind::Wheeled), Some(bad), [bad, bad], bad);
        assert!(p_out.position.iter().all(|c| c.is_finite()));
        let p_look = patrol.step_with_lookahead(
            &PatrolLoopConfig::for_agent(NavAgentKind::Bipedal),
            bad,
            Some(bad),
            &[WallClearanceHint::new([bad, bad], bad)],
            [bad, bad],
            bad,
        );
        assert!(p_look.position.iter().all(|c| c.is_finite()));

        let sm = step_smoothed_path_motion(&SmoothedPathStepInput {
            position: [bad, 0.0, 0.0],
            yaw_rad: bad,
            target_waypoint: [bad, bad, bad],
            target_ground_z: Some(bad),
            move_speed_uu: bad,
            max_turn_rate_rad_per_sec: bad,
            max_step_up_uu: bad,
            max_step_down_uu: bad,
            max_z_speed_uu: bad,
            self_radius_uu: bad,
            neighbors: &[],
            separation_cfg: SeparationConfig::default(),
            dt_sec: bad,
        });
        assert!(sm.position.iter().all(|c| c.is_finite()));

        let cur = advance_patrol_cursor(&[[bad, bad, bad]], PatrolCursor::new(99), [bad, 0.0, 0.0], bad, true);
        assert_eq!(cur.waypoint_index, 0);
        let la = sample_path_lookahead(&[[bad, bad, bad]], 99, [bad, 0.0, 0.0], bad, false);
        assert!(la.iter().all(|c| c.is_finite()));
        let wc = compute_wall_clearance_xy(&[WallClearanceHint::new([bad, bad], bad)], bad, bad);
        assert!(wc[0].is_finite() && wc[1].is_finite());
        let st = steer_along_path(
            &[[bad, 0.0, 0.0]],
            PatrolCursor::new(0),
            [bad, 0.0, 0.0],
            bad,
            Some(bad),
            &[WallClearanceHint::new([bad, bad], bad)],
            [bad, bad],
            &PathSteeringConfig::for_agent(NavAgentKind::Wheeled),
            bad,
        );
        assert!(st.position.iter().all(|c| c.is_finite()));

        let mut det = NavStuckDetector::new().with_replan_cooldown_sec(bad);
        det.tick_cooldown(bad);
        assert_eq!(
            det.update(
                [bad, 0.0, 0.0],
                [bad, bad],
                true,
                &StuckRecoveryConfig {
                    stuck_window_sec: bad,
                    min_progress_uu: bad,
                    nudge_speed_uu_s: bad,
                    max_nudges: 1,
                },
                bad,
            ),
            StuckRecoveryAction::Clear
        );
        assert!(det.replan_cooldown_sec().is_finite());
        assert!(det.replan_cooldown_remaining_sec().is_finite());
    }

    // Extreme finite coordinates that previously risked overflow / infinite loop in check_collision & A*.
    let extreme_world = CollisionWorld::new(vec![box_brush([-100.0, -100.0, -50.0], [100.0, 100.0, 0.0])]);
    let mut bad_path: NavPath = island_map
        .find_path([20.0, 50.0, 0.0], [80.0, 50.0, 0.0], 22.0)
        .expect("small valid island path");
    bad_path.run_radius = f64::NAN;
    assert_eq!(bad_path.check_collision(&extreme_world, 22.0, 80.0), Err(NavError::InvalidInput));

    bad_path.run_radius = 24.0;
    bad_path.waypoints = vec![[0.0, 0.0, 0.0], [1.0e300, 0.0, 0.0]];
    assert_eq!(bad_path.check_collision(&extreme_world, 22.0, 80.0), Err(NavError::InvalidInput));

    let extreme_graph = AiMoveNodeGraph::from_edges(
        &[[-1.0e308, 0.0, 0.0], [1.0e308, 0.0, 0.0]],
        &[(0, 1)],
        true,
    );
    let extreme_res = find_path_astar(&extreme_graph, 0, 1, &AStarConfig::bipedal());
    assert!(!extreme_res.reached_goal && extreme_res.node_indices.is_empty());

    // Sanity check ow_core::num::sqrt_f64 usage (no raw .sqrt() anywhere).
    assert!((sqrt_f64(16.0) - 4.0).abs() < 1e-12);
}
