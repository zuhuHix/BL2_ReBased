//! Wave 32 4-Map Real-Install Audit & Hardening E2E Suite
//! (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
//!
//! AI-assisted (Antigravity / remote zuhuPC worker).
//! - Synthetic CI tests run by default (zero local BL2 install required; invented values per
//!   `AGENTS.md` Rule 9).
//! - Real-install audit tests are marked `#[ignore = "requires local BL2 install"]` and inspect
//!   real cooked packages from the player's own BL2 install (`AGENTS.md` Rule 1; zero game
//!   payloads stored in the repository).
//! - All host tunings, limits, and heuristics remain **UNVERIFIED** against running
//!   `Borderlands2.exe` (`AGENTS.md` Rule 7).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use ow_assets::movement::collide::Shape;
use ow_assets::navmesh::NONE;
use ow_assets::story_cast::{
    StoryActorArchetype, StoryAnimRole, StoryHeldPropKind, load_story_cast_for_map,
};
use ow_core::DetMap;
use ow_core::fmt::fmt_f;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_host::doors::{
    COLLISION_OPEN_THRESHOLD, Door, DoorAudioPhaseTracker, DoorInteractivityClass, DoorLockState,
    DoorPhase, DoorToggleOutcome, DoorsState, LockedBounce, MAX_DOOR_STEP_DT_SEC,
    extract_generic_button_slots, extract_southern_shelf_lever_slots,
    seed_early_game_story_interactables,
};
use ow_host::early_campaign::{
    discover_cooked_chapter1_anchors, discover_cooked_chapter2_anchors,
    discover_cooked_chapter3_anchors, discover_cooked_sanctuary_anchors_from_scene,
};
use ow_host::nav::{
    MAX_NAV_DROP_DOWN_UU, MAX_NAV_DROP_DOWN_WHEEL_UU, MAX_NAV_STEP_UP_UU, NavAgentKind, NavError,
    NavMap, NavTraversalLimits,
};
use ow_host::story_actors::{
    NpcIdleScheduleController, StoryActorDrawInstance, StoryActorLayer,
    default_look_at_controls_for_skeleton, locate_claptrap_antenna_tip_bone,
    locate_claptrap_wheel_bone, project_actor_ground_shadow, select_story_clip,
    story_archetypes_for_map,
};

const BL2_INSTALL_ENV_VARS: &[&str] = &[
    "OW_COOKED_DIR",
    "BL2_COOKED",
    "OW_BL2_ROOT",
    "OPENWILLOW_BL2",
    "BL2_ROOT",
    "OW_GAME_DIR",
    "BL2_GAME_DIR",
];

const COOKED_SUBPATHS: &[&str] = &[
    "WillowGame/CookedPCConsole",
    "steamassets/willowgame/cookedpcconsole",
];

fn discover_cooked_dir() -> PathBuf {
    for var in BL2_INSTALL_ENV_VARS {
        if let Some(val) = std::env::var_os(var) {
            if val.is_empty() {
                continue;
            }
            let p = PathBuf::from(val);
            if p.join("Glacial_P.upk").is_file() || p.join("glacial_p.upk").is_file() {
                return p;
            }
            for sub in COOKED_SUBPATHS {
                let joined = p.join(sub);
                if joined.join("Glacial_P.upk").is_file() || joined.join("glacial_p.upk").is_file()
                {
                    return joined;
                }
            }
        }
    }
    let fallback = Path::new("/mnt/games/SteamLibrary/steamapps/common/Borderlands 2/WillowGame/CookedPCConsole");
    if fallback.join("Glacial_P.upk").is_file() {
        return fallback.to_path_buf();
    }
    panic!("BL2 CookedPCConsole not found via env vars {BL2_INSTALL_ENV_VARS:?}");
}

fn to_v3(p: [f32; 3]) -> [f64; 3] {
    [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])]
}

fn player_shape() -> Shape {
    Shape::Cylinder {
        radius: 34.0,
        half_height: 82.0,
    }
}

fn audit_nav_route(
    map_stem: &str,
    nav: &NavMap,
    world: &ow_assets::movement::CollisionWorld,
    label: &str,
    start: [f64; 3],
    end: [f64; 3],
    agent: NavAgentKind,
) {
    let radius = match agent {
        NavAgentKind::Bipedal => 22.0,
        NavAgentKind::Wheeled => 28.0,
    };
    let s_loc = nav.locate(start, radius);
    let e_loc = nav.locate(end, radius);
    let path_res = nav.find_path_for_agent(start, end, radius, agent);
    let limits = NavTraversalLimits::for_agent(agent);
    match path_res {
        Ok(path) => {
            let finite_ok = path.waypoints.iter().all(|w| w.iter().all(|c| c.is_finite()))
                && path.length.is_finite();
            let vlim_ok = path.validate_vertical_limits(&limits);
            let col_res = path.check_collision(world, radius, 80.0);
            println!(
                "  [nav:{map_stem}] route {label} ({agent:?}): OK tris={} wps={} len={} finite={finite_ok} vlim={vlim_ok} col={:?}",
                path.triangles.len(),
                path.waypoints.len(),
                fmt_f(path.length, 1),
                col_res.as_ref().map(|_| "OK").map_err(|e| format!("{e}")),
            );
            assert!(finite_ok, "{map_stem} {label}: non-finite path output");
        }
        Err(e) => {
            println!(
                "  [nav:{map_stem}] route {label} ({agent:?}): ERR={e} start_loc={} end_loc={}",
                s_loc.is_some(),
                e_loc.is_some(),
            );
        }
    }
}

fn map_routes(
    map_stem: &str,
    scene: &ow_assets::scene::Scene,
) -> Vec<(String, [f64; 3], [f64; 3])> {
    let mut routes = Vec::new();
    match map_stem {
        "Glacial_P" => {
            let a = discover_cooked_chapter1_anchors(scene);
            println!(
                "  [anchors:Glacial_P] claptrap_hub={:?} cabinet={:?} switch={:?} kd={:?} dens={} move_nodes={}",
                a.claptrap_hub,
                a.pistol_cabinet,
                a.power_switch,
                a.knuckle_dragger,
                a.bullymong_den_count,
                a.move_node_count,
            );
            if let (Some(c), Some(sw)) = (a.claptrap_hub, a.power_switch) {
                routes.push(("claptrap_hub->power_switch".into(), to_v3(c), to_v3(sw)));
            }
            if let (Some(c), Some(kd)) = (a.claptrap_hub, a.knuckle_dragger) {
                routes.push(("claptrap_hub->knuckle_dragger".into(), to_v3(c), to_v3(kd)));
            }
            if let (Some(sw), Some(kd)) = (a.power_switch, a.knuckle_dragger) {
                routes.push(("power_switch->knuckle_dragger".into(), to_v3(sw), to_v3(kd)));
            }
            if a.bullymong_den_count > 0 {
                if let Some(c) = a.claptrap_hub {
                    routes.push((
                        "claptrap_hub->bullymong_den0".into(),
                        to_v3(c),
                        to_v3(a.bullymong_dens[0]),
                    ));
                }
            }
        }
        "SouthernShelf_P" => {
            let a = discover_cooked_chapter2_anchors(scene);
            println!(
                "  [anchors:SouthernShelf_P] hammerlock={:?} claptrap={:?} boom={:?} bewm={:?} bertha={:?} flynt={:?} liars_sw={:?} elev_lever={:?}",
                a.hammerlock,
                a.claptrap_ep2,
                a.boom_bewm_arena,
                a.bewm_arena,
                a.big_bertha_turret,
                a.captain_flynt_arena,
                a.liars_berg_switch,
                a.flynt_elevator_lever,
            );
            if let (Some(h), Some(b)) = (a.hammerlock, a.boom_bewm_arena) {
                routes.push(("hammerlock->boom_arena".into(), to_v3(h), to_v3(b)));
            }
            if let (Some(b), Some(f)) = (a.boom_bewm_arena, a.captain_flynt_arena) {
                routes.push(("boom_arena->flynt_arena".into(), to_v3(b), to_v3(f)));
            }
            if let (Some(h), Some(sw)) = (a.hammerlock, a.liars_berg_switch) {
                routes.push(("hammerlock->liars_berg_switch".into(), to_v3(h), to_v3(sw)));
            }
            if let (Some(l), Some(f)) = (a.flynt_elevator_lever, a.captain_flynt_arena) {
                routes.push(("elevator_lever->flynt_arena".into(), to_v3(l), to_v3(f)));
            }
        }
        "Ice_P" => {
            let a = discover_cooked_chapter3_anchors(scene);
            println!(
                "  [anchors:Ice_P] car={:?} reiss={:?} sanctuary_gate={:?}",
                a.catch_a_ride_terminal, a.reiss_camp, a.sanctuary_gate,
            );
            if let (Some(car), Some(r)) = (a.catch_a_ride_terminal, a.reiss_camp) {
                routes.push(("catch_a_ride->reiss_camp".into(), to_v3(car), to_v3(r)));
            }
            if let (Some(r), Some(g)) = (a.reiss_camp, a.sanctuary_gate) {
                routes.push(("reiss_camp->sanctuary_gate".into(), to_v3(r), to_v3(g)));
            }
            if let (Some(car), Some(g)) = (a.catch_a_ride_terminal, a.sanctuary_gate) {
                routes.push(("catch_a_ride->sanctuary_gate".into(), to_v3(car), to_v3(g)));
            }
        }
        "Sanctuary_P" => {
            let a = discover_cooked_sanctuary_anchors_from_scene(scene);
            println!(
                "  [anchors:Sanctuary_P] marcus={:?} zed={:?} scooter={:?} moxxi={:?} roland={:?} lilith={:?} tannis={:?} earl={:?} claptrap={:?} loops={}",
                a.marcus.map(|p| p.location_uu),
                a.zed.map(|p| p.location_uu),
                a.scooter.map(|p| p.location_uu),
                a.moxxi.map(|p| p.location_uu),
                a.roland.map(|p| p.location_uu),
                a.lilith.map(|p| p.location_uu),
                a.tannis.map(|p| p.location_uu),
                a.crazy_earl.map(|p| p.location_uu),
                a.claptrap.map(|p| p.location_uu),
                a.patrol_loops.len(),
            );
            if let Some(hub) = a.claptrap.or(a.scooter).map(|p| p.location_uu) {
                for (name, target) in [
                    ("moxxi", a.moxxi),
                    ("marcus", a.marcus),
                    ("zed", a.zed),
                    ("scooter", a.scooter),
                    ("roland", a.roland),
                    ("lilith", a.lilith),
                    ("tannis", a.tannis),
                    ("crazy_earl", a.crazy_earl),
                ] {
                    if let Some(t) = target {
                        routes.push((format!("hub->{name}"), to_v3(hub), to_v3(t.location_uu)));
                    }
                }
            }
        }
        _ => {}
    }
    routes
}

// =================================================================================================
// Real-install 4-map audits (`#[ignore = "requires local BL2 install"]`)
// =================================================================================================

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_w32_4map_navmesh_audit() {
    let cooked = discover_cooked_dir();
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let mut total_meshes = 0usize;
    let mut total_polys = 0usize;
    let mut total_problems = 0usize;

    for map_stem in maps {
        let loaded = ow_assets::movement::sanctuary::load(&cooked, map_stem)
            .unwrap_or_else(|e| panic!("load {map_stem}: {e}"));
        let (nav, problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);
        total_meshes += nav.meshes().len();
        total_problems += problems.len();

        let mut map_polys = 0usize;
        let mut non_finite_verts = 0usize;
        let mut oob_verts = 0usize;
        let mut oob_nbrs = 0usize;
        let mut empty_runs = 0usize;
        let mut max_step_dz = 0.0f64;
        let mut step_over_35_edges = 0usize;
        let mut drop_over_180_edges = 0usize;
        let mut mesh_summary = Vec::new();
        let mut sample_ok = 0usize;
        let mut sample_nopath = 0usize;
        let mut sample_notyet = 0usize;
        let mut sample_err = 0usize;
        let mut sample_vlim_fail = 0usize;
        let mut sample_col_ok = 0usize;
        let mut sample_col_err = 0usize;

        for (mi, (name, mesh)) in nav.meshes().iter().enumerate() {
            map_polys += mesh.polys.len();
            if mesh.path_sizes.is_empty() {
                empty_runs += 1;
            }
            for v in &mesh.vertices {
                if !v.iter().all(|c| c.is_finite()) {
                    non_finite_verts += 1;
                }
            }
            let mut local_oob = 0usize;
            for p in &mesh.polys {
                for &vi in &p.verts {
                    if usize::from(vi) >= mesh.vertices.len() {
                        oob_verts += 1;
                        local_oob += 1;
                    }
                }
                for &nb in &p.neighbours {
                    if nb != NONE && usize::from(nb) >= mesh.polys.len() {
                        oob_nbrs += 1;
                    }
                }
            }
            // Check neighbour centroid Z deltas across the mesh.
            let mut mesh_max_dz = 0.0f64;
            for i in 0..mesh.polys.len() {
                let p = &mesh.polys[i];
                if p.verts.iter().any(|&vi| usize::from(vi) >= mesh.vertices.len()) {
                    continue;
                }
                let ci = [0, 1, 2].map(|k| {
                    p.verts
                        .iter()
                        .map(|&vi| f64::from(mesh.vertices[usize::from(vi)][k]))
                        .sum::<f64>()
                        / 3.0
                });
                for &nb in &p.neighbours {
                    let j = usize::from(nb);
                    if nb == NONE || j >= mesh.polys.len() || j <= i {
                        continue;
                    }
                    let q = &mesh.polys[j];
                    if q.verts.iter().any(|&vi| usize::from(vi) >= mesh.vertices.len()) {
                        continue;
                    }
                    let cj_z = q
                        .verts
                        .iter()
                        .map(|&vi| f64::from(mesh.vertices[usize::from(vi)][2]))
                        .sum::<f64>()
                        / 3.0;
                    let dz = (cj_z - ci[2]).abs();
                    if dz.is_finite() {
                        if dz > mesh_max_dz {
                            mesh_max_dz = dz;
                        }
                        if dz > max_step_dz {
                            max_step_dz = dz;
                        }
                        if dz > MAX_NAV_STEP_UP_UU {
                            step_over_35_edges += 1;
                        }
                        if dz > MAX_NAV_DROP_DOWN_UU {
                            drop_over_180_edges += 1;
                        }
                    }
                }
            }
            mesh_summary.push(format!(
                "{name}(mi={mi},polys={},verts={},runs={},oob={local_oob},max_dz={})",
                mesh.polys.len(),
                mesh.vertices.len(),
                mesh.path_sizes.len(),
                fmt_f(mesh_max_dz, 1),
            ));

            // Sample up to 6 deterministic BFS hop-4 pairs restricted to the fitting radius-22.0 run.
            let mut run_range: Option<(usize, usize)> = None;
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
            let mut best_r = f64::INFINITY;
            for (i, &(start, r, h)) in starts.iter().enumerate() {
                let end = starts.get(i + 1).map_or(mesh.polys.len(), |n| n.0);
                if start < end
                    && end <= mesh.polys.len()
                    && r.is_finite()
                    && r >= 22.0
                    && h.is_finite()
                    && h > 0.0
                    && r < best_r
                {
                    best_r = r;
                    run_range = Some((start, end));
                }
            }
            if let Some((lo, hi)) = run_range {
                let span = hi - lo;
                let step = (span / 6).max(1);
                let mut tested = 0usize;
                for start_tri in (lo..hi).step_by(step) {
                    if tested >= 6 {
                        break;
                    }
                    let mut frontier = vec![start_tri];
                    let mut seen = std::collections::BTreeSet::from([start_tri]);
                    for _ in 0..4 {
                        let mut next = Vec::new();
                        for &t in &frontier {
                            for &nb in &mesh.polys[t].neighbours {
                                let j = usize::from(nb);
                                if nb != NONE && j >= lo && j < hi && seen.insert(j) {
                                    next.push(j);
                                }
                            }
                        }
                        if next.is_empty() {
                            break;
                        }
                        frontier = next;
                    }
                    let Some(&end_tri) = frontier.iter().find(|&&j| j != start_tri) else {
                        continue;
                    };
                    let sp = &mesh.polys[start_tri];
                    let ep = &mesh.polys[end_tri];
                    if sp.verts.iter().any(|&vi| usize::from(vi) >= mesh.vertices.len())
                        || ep.verts.iter().any(|&vi| usize::from(vi) >= mesh.vertices.len())
                    {
                        continue;
                    }
                    let sc = [0, 1, 2].map(|k| {
                        sp.verts
                            .iter()
                            .map(|&vi| f64::from(mesh.vertices[usize::from(vi)][k]))
                            .sum::<f64>()
                            / 3.0
                    });
                    let ec = [0, 1, 2].map(|k| {
                        ep.verts
                            .iter()
                            .map(|&vi| f64::from(mesh.vertices[usize::from(vi)][k]))
                            .sum::<f64>()
                            / 3.0
                    });
                    tested += 1;
                    match nav.find_path_for_agent(sc, ec, 22.0, NavAgentKind::Bipedal) {
                        Ok(path) => {
                            sample_ok += 1;
                            assert!(path.waypoints.iter().all(|w| w.iter().all(|c| c.is_finite())));
                            assert!(path.length.is_finite());
                            if !path.validate_vertical_limits(&NavTraversalLimits::bipedal()) {
                                sample_vlim_fail += 1;
                            }
                            match path.check_collision(&loaded.collision.world, 22.0, 80.0) {
                                Ok(()) => sample_col_ok += 1,
                                Err(_) => sample_col_err += 1,
                            }
                        }
                        Err(NavError::NoPath) => sample_nopath += 1,
                        Err(NavError::NotYet(_)) => sample_notyet += 1,
                        Err(e) => {
                            sample_err += 1;
                            println!("  [nav:{map_stem}] unexpected err mesh={name} s={start_tri} e={end_tri}: {e}");
                        }
                    }
                }
            }
        }
        total_polys += map_polys;

        println!(
            "[w32-nav] {map_stem}: meshes={} polys={map_polys} problems={} non_finite_v={non_finite_verts} oob_v={oob_verts} oob_nbr={oob_nbrs} empty_runs={empty_runs} max_adj_dz={} dz>35={step_over_35_edges} dz>180={drop_over_180_edges}",
            nav.meshes().len(),
            problems.len(),
            fmt_f(max_step_dz, 1),
        );
        if !problems.is_empty() {
            println!("  [nav:{map_stem}] problems: {problems:?}");
        }
        println!("  [nav:{map_stem}] meshes: {}", mesh_summary.join(", "));
        println!(
            "  [nav:{map_stem}] bfs_samples: ok={sample_ok} nopath={sample_nopath} notyet={sample_notyet} err={sample_err} vlim_fail={sample_vlim_fail} col_ok={sample_col_ok} col_err={sample_col_err}"
        );

        // Edge-case torture on real NavMap: NaN, Inf, zero radius, negative radius must never panic.
        assert!(nav.locate([f64::NAN, 0.0, 0.0], 22.0).is_none());
        assert!(nav.locate([0.0, f64::INFINITY, 0.0], 22.0).is_none());
        assert!(nav.locate([0.0, 0.0, 0.0], 0.0).is_none());
        assert!(nav.locate([0.0, 0.0, 0.0], -5.0).is_none());
        assert!(nav.locate([0.0, 0.0, 0.0], f64::NAN).is_none());
        assert!(nav.find_path([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], 22.0).is_err());
        assert!(nav.find_path([0.0, 0.0, 0.0], [f64::INFINITY, 0.0, 0.0], 22.0).is_err());
        assert!(nav.find_path([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], 0.0).is_err());
        assert!(nav.find_path_for_agent([0.0, 0.0, 0.0], [0.0, 0.0, 0.0], f64::NAN, NavAgentKind::Wheeled).is_err());

        assert_eq!(non_finite_verts, 0, "{map_stem}: non-finite navmesh vertices");
        assert_eq!(oob_verts, 0, "{map_stem}: out-of-bounds navmesh vertex indices");
        assert_eq!(oob_nbrs, 0, "{map_stem}: out-of-bounds navmesh neighbour indices");
        if map_stem == "Sanctuary_P" {
            assert!(problems.is_empty(), "Sanctuary_P navmesh read problems: {problems:?}");
        }

        // Route checks from cooked anchors.
        let routes = map_routes(map_stem, &loaded.scene);
        for (label, start, end) in routes {
            audit_nav_route(
                map_stem,
                &nav,
                &loaded.collision.world,
                &label,
                start,
                end,
                NavAgentKind::Bipedal,
            );
            if map_stem == "Ice_P" {
                audit_nav_route(
                    map_stem,
                    &nav,
                    &loaded.collision.world,
                    &label,
                    start,
                    end,
                    NavAgentKind::Wheeled,
                );
            }
        }
        // Print nearest triangle diagnostics for off-mesh Sanctuary anchors.
        if map_stem == "Sanctuary_P" {
            let a = discover_cooked_sanctuary_anchors_from_scene(&loaded.scene);
            for (name, pose) in [
                ("claptrap", a.claptrap),
                ("marcus", a.marcus),
                ("crazy_earl", a.crazy_earl),
            ] {
                if let Some(p) = pose {
                    let v = to_v3(p.location_uu);
                    if nav.locate(v, 22.0).is_none() {
                        let mut best: Option<(f64, f64, &str)> = None;
                        for (mname, mesh) in nav.meshes() {
                            for poly in &mesh.polys {
                                if poly.verts.iter().any(|&vi| usize::from(vi) >= mesh.vertices.len()) {
                                    continue;
                                }
                                let c = [0, 1, 2].map(|k| {
                                    poly.verts
                                        .iter()
                                        .map(|&vi| f64::from(mesh.vertices[usize::from(vi)][k]))
                                        .sum::<f64>()
                                        / 3.0
                                });
                                let dxy = sqrt_f64((c[0] - v[0]) * (c[0] - v[0]) + (c[1] - v[1]) * (c[1] - v[1]));
                                let dz = c[2] - v[2];
                                if best.is_none_or(|(bd, _, _)| dxy < bd) {
                                    best = Some((dxy, dz, mname.as_str()));
                                }
                            }
                        }
                        println!(
                            "  [nav:Sanctuary_P] off-mesh anchor {name} ({},{},{}) nearest={best:?}",
                            fmt_f(v[0], 1),
                            fmt_f(v[1], 1),
                            fmt_f(v[2], 1),
                        );
                    }
                }
            }
        }
    }

    println!(
        "[w32-nav] TOTAL across 4 maps: meshes={total_meshes} polys={total_polys} ow_assets_special_move_refusals={total_problems}"
    );
    assert!(total_meshes > 0, "expected real NavMeshes across 4 maps");
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_w32_4map_doors_audit() {
    let cooked = discover_cooked_dir();
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let shape = player_shape();
    let far_player = [1_000_000.0, 1_000_000.0, 1_000_000.0];
    let mut total_doors = 0usize;

    for map_stem in maps {
        let loaded = ow_assets::movement::sanctuary::load(&cooked, map_stem)
            .unwrap_or_else(|e| panic!("load {map_stem}: {e}"));
        let interp_total = loaded
            .scene
            .placements
            .values()
            .filter(|p| p.owner_class == "Engine.InterpActor")
            .count();
        let mut doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
        total_doors += doors.len();
        if map_stem == "Ice_P" {
            for p in loaded.scene.placements.values() {
                if p.owner_class == "Engine.InterpActor" {
                    let l = p.mesh.to_ascii_lowercase();
                    if l.contains("gate") || l.contains("sanctuary") || l.contains("bloodshot") || l.contains("rampart") || l.contains("door") {
                        println!("  [ice-interp] mesh={} path={}", p.mesh, p.path);
                    }
                }
            }
        }

        let mut class_counts: BTreeMap<String, usize> = BTreeMap::new();
        let mut with_col = 0usize;
        let mut with_tag = 0usize;
        let mut with_att = 0usize;
        let mut locked = 0usize;
        let mut non_finite_rest = 0usize;
        let mut non_finite_step = 0usize;
        let mut col_toggle_ok = 0usize;
        let mut audio_edges = 0usize;
        let mut tracker_phases = 0usize;

        for i in 0..doors.len() {
            let cls = format!("{:?}", doors.door_interactivity_class(i));
            *class_counts.entry(cls).or_insert(0) += 1;
            let d = &doors.doors()[i];
            if d.collision_source.is_some() {
                with_col += 1;
            }
            if d.story_tag.is_some() {
                with_tag += 1;
            }
            with_att += d.attachments.len();
            if d.is_locked() {
                locked += 1;
            }
            let rest = d.current_world_matrix();
            if !rest.iter().flatten().all(|v| v.is_finite()) {
                non_finite_rest += 1;
            }
            if !d.travel_seconds.is_finite() || d.travel_seconds <= 0.0 {
                println!(
                    "  [door:{map_stem}] WARN bad travel_seconds={} name={} path={}",
                    d.travel_seconds, d.display_name, d.path
                );
            }
            println!(
                "  [door:{map_stem}][{i}] name={:?} mesh={:?} cls={:?} lock={:?} tag={:?} col={:?} att={} dur={}s motion={:?}",
                d.display_name,
                d.mesh,
                doors.door_interactivity_class(i),
                d.lock_state,
                d.story_tag,
                d.collision_source,
                d.attachments.len(),
                fmt_f(f64::from(d.travel_seconds), 2),
                d.motion,
            );
        }

        // Open and close every door via `set_open_index` (including Kismet/story doors) and verify
        // finite transforms, collision toggle transitions, and audio edge events.
        let mut trackers: Vec<DoorAudioPhaseTracker> =
            (0..doors.len()).map(|_| DoorAudioPhaseTracker::new()).collect();
        let mut prev_progress: Vec<f32> = doors.doors().iter().map(|d| d.progress).collect();
        let initial_col: Vec<bool> = doors.doors().iter().map(|d| d.collision_enabled).collect();
        let mut col_changed = vec![false; doors.len()];

        // Toxic dt safety before stepping normally.
        for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -1.0] {
            let updates = doors.step(bad_dt, far_player, &shape);
            for u in &updates {
                if !u.world_matrix.iter().flatten().all(|v| v.is_finite()) {
                    non_finite_step += 1;
                }
            }
        }

        for i in 0..doors.len() {
            let _ = doors.set_open_index(i, true);
        }
        // Step up to 15s (covering 12.05s drawbridge) at clamped MAX_DOOR_STEP_DT_SEC.
        let steps = ((15.0 / MAX_DOOR_STEP_DT_SEC).ceil() as usize).max(1);
        for _ in 0..steps {
            let updates = doors.step(MAX_DOOR_STEP_DT_SEC, far_player, &shape);
            for u in &updates {
                if !u.world_matrix.iter().flatten().all(|v| v.is_finite()) {
                    non_finite_step += 1;
                }
            }
            for i in 0..doors.len() {
                let next_p = doors.doors()[i].progress;
                tracker_phases += trackers[i].update(prev_progress[i], next_p).len();
                prev_progress[i] = next_p;
                if doors.doors()[i].collision_enabled != initial_col[i] {
                    col_changed[i] = true;
                }
            }
            audio_edges += doors.drain_edge_audio_events().len();
        }
        for i in 0..doors.len() {
            let d = &doors.doors()[i];
            if d.phase != DoorPhase::Open {
                println!(
                    "  [door:{map_stem}] WARN door[{i}] {} did not reach Open: phase={:?} progress={}",
                    d.display_name, d.phase, d.progress
                );
            }
            if d.collision_enabled {
                println!(
                    "  [door:{map_stem}] WARN door[{i}] {} still has collision_enabled=true when Open (progress={})",
                    d.display_name, d.progress
                );
            }
            if col_changed[i] {
                col_toggle_ok += 1;
            }
        }

        // Now close every door again and check return to Closed.
        for i in 0..doors.len() {
            let _ = doors.set_open_index(i, false);
        }
        for _ in 0..steps {
            let updates = doors.step(MAX_DOOR_STEP_DT_SEC, far_player, &shape);
            for u in &updates {
                if !u.world_matrix.iter().flatten().all(|v| v.is_finite()) {
                    non_finite_step += 1;
                }
            }
            for i in 0..doors.len() {
                let next_p = doors.doors()[i].progress;
                tracker_phases += trackers[i].update(prev_progress[i], next_p).len();
                prev_progress[i] = next_p;
            }
            audio_edges += doors.drain_edge_audio_events().len();
        }
        let closed_ok = doors
            .doors()
            .iter()
            .filter(|d| d.phase == DoorPhase::Closed && d.collision_enabled)
            .count();

        let btn_slots = extract_generic_button_slots(&loaded.scene);
        let lever_slots = extract_southern_shelf_lever_slots(&loaded.scene);
        let seeded = seed_early_game_story_interactables(map_stem);

        println!(
            "[w32-doors] {map_stem}: interp={interp_total} doors={} with_col={with_col} with_tag={with_tag} att={with_att} locked={locked} non_finite_rest={non_finite_rest} non_finite_step={non_finite_step} col_toggled={col_toggle_ok} closed_ok={closed_ok} audio_edges={audio_edges} tracker_phases={tracker_phases} buttons={} levers={} seeded_story={} classes={class_counts:?}",
            doors.len(),
            btn_slots.len(),
            lever_slots.len(),
            seeded.len(),
        );
        assert_eq!(non_finite_rest, 0, "{map_stem}: non-finite rest door matrix");
        assert_eq!(non_finite_step, 0, "{map_stem}: non-finite stepped door matrix");
        assert!(!doors.is_empty(), "{map_stem}: expected at least 1 door");
    }

    println!("[w32-doors] TOTAL across 4 maps: doors={total_doors}");
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_w32_4map_story_actors_audit() {
    let cooked = discover_cooked_dir();
    let maps = ["Glacial_P", "SouthernShelf_P", "Ice_P", "Sanctuary_P"];
    let mut loaded_union: BTreeMap<String, usize> = BTreeMap::new();
    let mut missing_entries = Vec::new();
    let mut non_finite_skin_total = 0usize;

    let all_roles = [
        StoryAnimRole::Idle,
        StoryAnimRole::Move,
        StoryAnimRole::Attack,
        StoryAnimRole::Death,
        StoryAnimRole::Talk,
        StoryAnimRole::Work,
        StoryAnimRole::Wave,
        StoryAnimRole::IntroDig,
        StoryAnimRole::IntroSpeech,
        StoryAnimRole::TitleCard,
        StoryAnimRole::Typing,
        StoryAnimRole::DoorEnter,
        StoryAnimRole::BlindIdle,
        StoryAnimRole::BlindMove,
        StoryAnimRole::EyeRip,
        StoryAnimRole::EyeRipVictim,
        StoryAnimRole::HitReact,
    ];

    for map_stem in maps {
        let roster = story_archetypes_for_map(map_stem);
        let cast = load_story_cast_for_map(&cooked, map_stem, roster);
        println!(
            "[w32-actors] {map_stem}: roster={} loaded={}",
            roster.len(),
            cast.len()
        );
        let mut layer = StoryActorLayer::new();
        for &arch in roster {
            let Some(asset) = cast.get(&arch) else {
                println!("  [actor:{map_stem}] MISSING {arch:?}");
                missing_entries.push(format!("{map_stem}:{arch:?}"));
                continue;
            };
            let key = format!("{arch:?}");
            *loaded_union.entry(key).or_insert(0) += 1;

            let mesh = &asset.mesh.mesh;
            let nan_verts = mesh
                .vertices
                .iter()
                .filter(|v| !v.position.iter().all(|c| c.is_finite()))
                .count();
            let oob_bones = mesh
                .vertices
                .iter()
                .flat_map(|v| v.influences.iter())
                .filter(|inf| inf.bone >= mesh.bones.len())
                .count();
            let oob_indices = mesh
                .indices
                .iter()
                .filter(|&&idx| idx as usize >= mesh.vertices.len())
                .count();
            let notify_count: usize = asset.clips.values().map(|c| c.ak_notifies.len()).sum();
            let prop_kinds: Vec<StoryHeldPropKind> =
                asset.held_props.iter().map(|p| p.kind).collect();
            let skel_res = ow_host::anim::pose::Skeleton::new(mesh);
            let look_at_ct = skel_res
                .as_ref()
                .ok()
                .map(|s| default_look_at_controls_for_skeleton(arch, s).len())
                .unwrap_or(0);
            let wheel_bone = skel_res
                .as_ref()
                .ok()
                .and_then(|s| locate_claptrap_wheel_bone(s));
            let antenna_bone = locate_claptrap_antenna_tip_bone(mesh);
            let mut bound_clips = DetMap::new();
            let mut bound_notifies = DetMap::new();
            for (&role, clip) in &asset.clips {
                bound_clips.insert(role, clip.bound.clone());
                bound_notifies.insert(role, clip.ak_notifies.clone());
            }
            let selected_roles = all_roles
                .iter()
                .filter(|&&r| select_story_clip(&bound_clips, r).is_some())
                .count();

            let reg_ok = layer.register_mesh_template(
                arch,
                mesh.clone(),
                bound_clips,
                bound_notifies,
                asset.ground_offset_z_uu,
            );
            let mut eval_skin_mats = 0usize;
            let mut eval_non_finite = 0usize;
            if reg_ok {
                let mut inst = StoryActorDrawInstance::new(
                    format!("{map_stem}_{arch:?}"),
                    arch,
                    [0.0, 0.0, 0.0],
                    0.0,
                );
                inst.anim_role = StoryAnimRole::Idle;
                inst.anim_time_sec = 0.25;
                let frame = layer.evaluate_cpu_frame(&[inst], Some(1.0 / 60.0));
                for (_, mats) in &frame {
                    eval_skin_mats += mats.len();
                    for m in mats {
                        if !m.is_finite() {
                            eval_non_finite += 1;
                        }
                    }
                }
            }
            non_finite_skin_total += eval_non_finite;

            let mut shadow_ok = false;
            if let Ok(skel) = &skel_res {
                let _ = skel;
                let sh = project_actor_ground_shadow(
                    [20.0, 20.0],
                    asset.bounds_height_uu,
                    [0.0, 0.0],
                    0.0,
                    0.0,
                    0.0,
                    arch.default_scale(),
                    [0.3, 0.4, 0.86],
                );
                shadow_ok = sh.is_some();
            }

            println!(
                "  [actor:{map_stem}] {arch:?}: pkg={} mesh={} verts={} bones={} mats={} secs={} clips={}({selected_roles}roles) notifies={notify_count} props={prop_kinds:?} look_at={look_at_ct} wheel={wheel_bone:?} antenna={} nan_v={nan_verts} oob_b={oob_bones} oob_i={oob_indices} reg={reg_ok} skin_mats={eval_skin_mats} non_fin_skin={eval_non_finite} shadow={shadow_ok} h={} goff={}",
                asset.package_name,
                asset.mesh_export,
                mesh.vertices.len(),
                mesh.bones.len(),
                mesh.materials.len(),
                mesh.sections.len(),
                asset.clips.len(),
                antenna_bone.is_some(),
                fmt_f(f64::from(asset.bounds_height_uu), 1),
                fmt_f(f64::from(asset.ground_offset_z_uu), 1),
            );
            assert_eq!(nan_verts, 0, "{map_stem} {arch:?}: NaN vertices");
            assert_eq!(oob_bones, 0, "{map_stem} {arch:?}: OOB bone influence");
            assert_eq!(oob_indices, 0, "{map_stem} {arch:?}: OOB index");
            assert_eq!(eval_non_finite, 0, "{map_stem} {arch:?}: non-finite skin matrix");

            // Check Claptrap specifically for held props (Shovel / EchoDevice / ClaptrapEye),
            // antenna tip bone, and wheel bone.
            if arch == StoryActorArchetype::Claptrap && map_stem == "Glacial_P" {
                println!(
                    "  [claptrap:Glacial_P] shovel={} echo={} eye={} wheel={wheel_bone:?} antenna={antenna_bone:?}",
                    asset.held_prop(StoryHeldPropKind::Shovel).is_some(),
                    asset.held_prop(StoryHeldPropKind::EchoDevice).is_some(),
                    asset.held_prop(StoryHeldPropKind::ClaptrapEye).is_some(),
                );
            }
        }
    }

    println!(
        "[w32-actors] SUMMARY: unique_loaded={} missing={} non_finite_skin_total={non_finite_skin_total}",
        loaded_union.len(),
        missing_entries.len(),
    );
    if !missing_entries.is_empty() {
        println!("[w32-actors] MISSING ENTRIES: {missing_entries:?}");
    }
    assert!(
        !loaded_union.is_empty(),
        "expected story actors to load from real BL2 install"
    );
}

// =================================================================================================
// Synthetic CI tests (fast, zero BL2 install needed)
// =================================================================================================

#[test]
fn synthetic_nav_traversal_limits_and_nan_guards() {
    let bi = NavTraversalLimits::bipedal();
    assert_eq!(bi.max_step_up_uu, MAX_NAV_STEP_UP_UU);
    assert_eq!(bi.max_drop_down_uu, MAX_NAV_DROP_DOWN_UU);
    let wh = NavTraversalLimits::wheeled();
    assert_eq!(wh.max_drop_down_uu, MAX_NAV_DROP_DOWN_WHEEL_UU);

    assert!(bi.allows_vertical_transition([0.0, 0.0, 0.0], [100.0, 0.0, MAX_NAV_STEP_UP_UU]));
    assert!(!bi.allows_vertical_transition([0.0, 0.0, 0.0], [1.0, 0.0, MAX_NAV_STEP_UP_UU + 5.0]));
    assert!(bi.allows_vertical_transition([0.0, 0.0, 200.0], [10.0, 0.0, 200.0 - MAX_NAV_DROP_DOWN_UU]));
    assert!(!wh.allows_vertical_transition([0.0, 0.0, 200.0], [10.0, 0.0, 200.0 - MAX_NAV_DROP_DOWN_UU]));
    assert!(!bi.allows_vertical_transition([f64::NAN, 0.0, 0.0], [0.0, 0.0, 0.0]));

    let empty = NavMap::new(Vec::new());
    assert!(empty.locate([0.0, 0.0, 0.0], 22.0).is_none());
    assert!(empty.locate([f64::NAN, 0.0, 0.0], 22.0).is_none());
    assert!(empty.find_path([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 0.0).is_err());
    assert!(empty.find_path_for_agent([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], -1.0, NavAgentKind::Bipedal).is_err());
}

#[test]
fn synthetic_doors_edge_transitions_locked_bounce_and_non_finite_dt() {
    let key = ow_assets::scene::ExportKey { level: 0, export: 1 };
    let door = Door::synthetic_sliding(
        key,
        "Test_Dynamic.TheWorld:PersistentLevel.InterpActor_1",
        [150.0, 0.0, 0.0],
        [0.0, 0.0, 120.0],
        0.8,
        DoorLockState::LockedByStory {
            reason: "Power off".into(),
        },
        Some("test_gate".into()),
        Some(1),
    );
    let mut doors = DoorsState::from_doors(vec![door]);
    let world = ow_assets::movement::CollisionWorld::new(Vec::new());
    let shape = player_shape();
    let _ = doors.update_aim(&world, [0.0, 0.0, 80.0], Rotator::new(0, 0, 0));
    assert_eq!(doors.try_toggle_aimed(), Some(DoorToggleOutcome::Locked));
    assert!(doors.trigger_locked_bounce(0));
    assert!(doors.has_active_locked_bounce());

    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -0.5] {
        let _ = doors.step(bad_dt, [1000.0, 0.0, 0.0], &shape);
        let m = doors.door_matrix_with_feedback(0).expect("door 0 matrix");
        assert!(m.iter().flatten().all(|v| v.is_finite()));
    }

    let mut bounce = LockedBounce::trigger();
    assert!(!bounce.step(f32::NAN));
    assert!(bounce.sample_factor().is_finite());

    assert_eq!(doors.unlock_by_tag("test_gate"), 1);
    assert_eq!(doors.set_open_index(0, true), Some(ow_host::doors::DoorAudioCue::Open));
    for _ in 0..10 {
        let _ = doors.step(MAX_DOOR_STEP_DT_SEC, [1000.0, 0.0, 0.0], &shape);
    }
    assert_eq!(doors.doors()[0].phase, DoorPhase::Open);
    assert!(!doors.doors()[0].collision_enabled);
    assert!(doors.doors()[0].progress >= COLLISION_OPEN_THRESHOLD);
    let edges = doors.drain_edge_audio_events();
    assert!(!edges.is_empty());
    assert_eq!(
        doors.door_interactivity_class(0),
        Some(DoorInteractivityClass::PlayerUsable)
    );
}

#[test]
fn synthetic_doors_toggle_by_tag_ignores_locks_and_sanitizes_nan_eased() {
    let key = ow_assets::scene::ExportKey { level: 0, export: 42 };
    let door = Door::synthetic_elevator(
        key,
        "SouthernShelf_Dynamic.TheWorld:PersistentLevel.InterpActor_Lift",
        [0.0, 0.0, 0.0],
        [100.0, 100.0],
        16.0,
        292.0,
        1.0,
        Some("flynt_elevator".into()),
        Some(42),
    )
    .with_lock_state(DoorLockState::LockedByStory {
        reason: "Story locked".into(),
    });
    let mut doors = DoorsState::from_doors(vec![door]);
    assert!(doors.doors()[0].is_locked());
    assert_eq!(
        doors.toggle_by_tag("flynt_elevator"),
        vec![ow_host::doors::DoorAudioCue::Open]
    );
    assert!(matches!(doors.doors()[0].phase, DoorPhase::Opening(_)));
    assert_eq!(
        doors.toggle_by_tag("flynt_elevator"),
        vec![ow_host::doors::DoorAudioCue::Close]
    );
    assert!(matches!(doors.doors()[0].phase, DoorPhase::Closing(_)));

    assert!(doors.doors()[0].affine_at(f32::NAN).is_finite());
    assert!(doors.doors()[0].affine_at(f32::INFINITY).is_finite());
    assert!(doors.doors()[0].affine_at_with_bounce(f32::NAN, 0.5).is_finite());
    assert!(doors.doors()[0].affine_at_with_bounce(f32::NEG_INFINITY, f32::NAN).is_finite());
}

#[test]
fn synthetic_story_actor_idle_controller_and_shadow_non_finite_guards() {
    let mut ctrl = NpcIdleScheduleController::new(StoryActorArchetype::Claptrap);
    for bad_dt in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -2.0] {
        let _ = ctrl.step(bad_dt, [f32::NAN, 0.0, 0.0], 0.0, Some([f32::INFINITY, 0.0, 0.0]));
        assert!(ctrl.breathing_phase_01().is_finite());
        assert!(ctrl.gesture_cooldown_remaining_sec().is_finite());
        assert!(ctrl.gaze().yaw_deg.is_finite());
        assert!(ctrl.gaze().pitch_deg.is_finite());
    }
    let sh = project_actor_ground_shadow(
        [f32::NAN, 10.0],
        f32::INFINITY,
        [0.0, 0.0],
        0.0,
        f32::NAN,
        0.0,
        1.0,
        [0.0, 0.0, 1.0],
    );
    assert!(sh.is_none(), "non-finite shadow bounds must return None");
    assert!(
        project_actor_ground_shadow([20.0, 20.0], -50.0, [0.0, 0.0], 0.0, 0.0, 0.0, 1.0, [1.0, 0.0, 1.0])
            .is_none(),
        "negative height_uu must return None instead of inverting shadow shift"
    );
    assert!(
        project_actor_ground_shadow([-5.0, 20.0], 100.0, [0.0, 0.0], 0.0, 0.0, 0.0, 1.0, [1.0, 0.0, 1.0])
            .is_none(),
        "negative half_xy_uu must return None"
    );
    let ok_sh = project_actor_ground_shadow(
        [20.0, 20.0],
        150.0,
        [0.0, 0.0],
        0.0,
        0.0,
        0.0,
        1.0,
        [1.0, 0.0, 1.0],
    )
    .expect("valid shadow must emit");
    assert!(ok_sh.opacity.is_finite());
    assert!(ok_sh.center[0] <= 0.0, "shadow must shift away from +X sun");
    assert!(ok_sh.radius_major_uu.is_finite() && ok_sh.radius_minor_uu.is_finite());
}
