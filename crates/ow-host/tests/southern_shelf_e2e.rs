//! End-to-End Automated Playthrough & Invariant Suite for Southern Shelf (`SouthernShelf_P`),
//! Chapter 2 (*Cleaning Up the Berg* -> *Best Minion Ever* -> `Ice_P` transition).
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Contains:
//! 1. `synthetic_southern_shelf_progression_invariants` (always-run): deterministic synthetic
//!    regression check covering Chapter 2 Liar's Berg arrival, raiding Bandits, Blind Claptrap,
//!    Sir Hammerlock eye-repair idempotency, destructible fuse box auto-opening the powered
//!    barrier (and reload persistence), Boom & Bewm gate, Captain Flynt ship elevator lever, and
//!    `Ice_P` exit portal unlock.
//! 2. `southern_shelf_full_playthrough_e2e_bot` (`#[ignore]`): assembles a real `PlayWorld`
//!    matching `main.rs::prepare_windowed_play_map` / `assemble_windowed_play_session` against the
//!    user's locally installed Borderlands 2 packages with ZERO hardcoded real map coordinates,
//!    export indices, verbatim dialogue, or embedded game payloads (`AGENTS.md` Rule 1).
//!
//! Run synthetic suite:
//! `cargo test -p ow-host --test southern_shelf_e2e -- --nocapture`
//!
//! Run real-install E2E bot:
//! `cargo test -p ow-host --test southern_shelf_e2e -- --ignored --nocapture`

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use ow_assets::localization::GameTextCatalog;
use ow_assets::mesh::{MeshAsset, MeshLod, MeshSection, MeshVertex};
use ow_assets::movement::collide::{CollisionWorld, Shape};
use ow_assets::movement::level::LevelCollision;
use ow_assets::movement::mover::{MoveInput, Mover, MovementParams, Physics};
use ow_assets::scene::{
    ActorPose, ComponentPose, ExportKey, HiddenFlags, MeshStatus, Placement, Pose, Scene,
    SceneAssets, SceneMesh,
};
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_core::DetMap;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_save::campaign::{
    FLAG_BOOM_BEWM_DEFEATED, FLAG_CAPTAIN_FLYNT_DEFEATED, FLAG_CLAPTRAP_EYE_RETURNED,
    FLAG_LIARS_BERG_POWER_ON,
};
use ow_save::{CampaignSaveState, MissionSaveStatus, decode_campaign_kv, encode_campaign_kv};

use ow_host::doors::{
    Door, DoorLockState, DoorMotion, DoorPhase, DoorsState, StoryInteractableState,
};
use ow_host::early_campaign::{
    BOSS_ID_BOOM_BEWM, BOSS_ID_CAPTAIN_FLYNT, CookedAiMoveNode, CookedChapter2Anchors,
    DOOR_TAG_BOOM_BEWM_GATE, DOOR_TAG_FLYNT_ELEVATOR, DOOR_TAG_LIARS_BERG_BARRIER,
    EarlyCampaignController, EarlyCampaignInteractKind, FLAG_FLYNT_ELEVATOR_ACTIVATED,
    FLAG_GLACIAL_EXIT_UNLOCKED, FLAG_HAMMERLOCK_MET, FLAG_LIARS_BERG_CLEARED,
    FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED, INTERACTABLE_FLYNT_ELEVATOR_LEVER,
    INTERACTABLE_LIARS_BERG_FUSE_BOX, MISSION_BEST_MINION_EVER, MISSION_CLEANING_UP_THE_BERG,
    WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX, discover_cooked_chapter1_anchors,
    discover_cooked_chapter2_anchors, reconstruct_move_node_path,
};
use ow_host::fast_travel_station::{
    FastTravelStationsState, LevelTravelPortal, LevelTravelPortalSet,
};
use ow_host::frame::{direction_to_rotator, normalize_axis};
use ow_host::interact::extract_map_loot_container_registry_from_packages;
use ow_host::inventory::InventoryState;
use ow_host::loadout::{
    CampaignStartProfile, DEFAULT_LOADOUT_SEED, WeaponRegistryScope, WeaponRollSession,
};
use ow_host::loot::LootWorldState;
use ow_host::loot_meshes::load_container_socket_poses_for_cooked_dir;
use ow_host::movement::sanctuary;
use ow_host::nav::NavMap;
use ow_host::play::{PlayStats, PlayWorld, populate_loadout_firing_profiles, step_seconds};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, Snapshot};

#[derive(Debug, Clone)]
struct InvariantRow {
    phase: &'static str,
    name: &'static str,
    passed: bool,
    detail: String,
}

#[derive(Default)]
struct InvariantTracker {
    rows: Vec<InvariantRow>,
}

impl InvariantTracker {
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
        eprintln!(" SOUTHERN SHELF (SouthernShelf_P) CHAPTER 2 E2E INVARIANT TABLE");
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
                " [{status}] {:<24} | {:<48} | {}",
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

fn discover_cooked_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("BL2_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OW_GAME_DIR").map(PathBuf::from),
        std::env::var_os("OPENWILLOW_BL2").map(PathBuf::from),
        std::env::var_os("OW_BL2_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
        )),
    ];
    for root in candidates.into_iter().flatten() {
        let cooked = if root
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("CookedPCConsole"))
        {
            root
        } else {
            root.join("WillowGame").join("CookedPCConsole")
        };
        if cooked.join("SouthernShelf_P.upk").is_file()
            && cooked.join("SouthernShelf_Dynamic.upk").is_file()
        {
            return Some(cooked);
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

fn is_finite_vec3(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

fn shape_half_height(shape: Shape) -> f64 {
    match shape {
        Shape::Cylinder { half_height, .. } | Shape::Capsule { half_height, .. } => half_height,
        _ => 80.0,
    }
}

fn door_index_by_tag(doors: &DoorsState, tag: &str) -> Option<usize> {
    doors
        .doors()
        .iter()
        .position(|d| d.story_tag.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(tag)))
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

fn snap_to_navmesh(nav_map: &NavMap, p: [f32; 3]) -> Option<[f64; 3]> {
    let p64 = [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])];
    if let Some(placed) = nav_map.locate(p64, 34.0) {
        return Some([placed.on_floor[0], placed.on_floor[1], placed.on_floor[2] + 10.0]);
    }
    None
}

/// Probes whether a player `Mover` placed near `pos` settles cleanly onto solid walkable ground
/// (`Physics::Walking`) in `collision` with zero start-solid ticks and finite coordinates.
fn probe_ground_walkable_at(
    collision: &CollisionWorld,
    params: MovementParams,
    pos: [f32; 3],
) -> (bool, usize, Mover) {
    let half_h = shape_half_height(params.shape);
    let mut probe = Mover::spawn(
        params,
        [
            f64::from(pos[0]),
            f64::from(pos[1]),
            f64::from(pos[2]) + half_h + 16.0,
        ],
        Rotator::default(),
    );
    let _ = probe.lift_out_of_solid(collision);
    let dt = step_seconds();
    let mut start_solid_ticks = 0usize;
    for _ in 0..90 {
        let ev = probe.tick(collision, &MoveInput::default(), dt);
        if ev.start_solid {
            start_solid_ticks += 1;
        }
        if !probe.location.iter().all(|c| c.is_finite()) {
            return (false, start_solid_ticks, probe);
        }
        if probe.physics == Physics::Walking && start_solid_ticks == 0 {
            for _ in 0..5 {
                let ev2 = probe.tick(collision, &MoveInput::default(), dt);
                if ev2.start_solid {
                    start_solid_ticks += 1;
                }
            }
            break;
        }
    }
    let feet_z = (probe.location[2] - half_h) as f32;
    let ok = probe.physics == Physics::Walking
        && probe.location.iter().all(|c| c.is_finite())
        && (feet_z - pos[2]).abs() <= 400.0;
    (ok, start_solid_ticks, probe)
}

/// Searches a horizontal ring around `target` for a grounded stand-off vantage point with
/// unobstructed line-of-sight so the fuse-box shooting checkpoint fires real `LightBullet` rounds.
fn find_grounded_vantage_near(
    collision: &CollisionWorld,
    params: MovementParams,
    target: [f32; 3],
) -> Option<Mover> {
    const DIRS: [[f32; 2]; 8] = [
        [1.0, 0.0],
        [-1.0, 0.0],
        [0.0, 1.0],
        [0.0, -1.0],
        [0.707, 0.707],
        [-0.707, 0.707],
        [0.707, -0.707],
        [-0.707, -0.707],
    ];
    let ray_shape = Shape::Cylinder {
        radius: 1.0,
        half_height: 1.0,
    };
    let target64 = [
        f64::from(target[0]),
        f64::from(target[1]),
        f64::from(target[2]),
    ];
    let mut best: Option<(f64, Mover)> = None;
    for radius in [160.0f32, 260.0, 360.0] {
        for [dx, dy] in DIRS {
            let cand = [target[0] + dx * radius, target[1] + dy * radius, target[2]];
            let (ok, ss, mut m) = probe_ground_walkable_at(collision, params, cand);
            if !ok || ss != 0 {
                continue;
            }
            let eye = m.eye();
            let hit = collision.trace(&ray_shape, eye, target64);
            if hit.start_solid {
                continue;
            }
            let rem = dist_3d(
                [hit.end[0] as f32, hit.end[1] as f32, hit.end[2] as f32],
                target,
            );
            let dir = [
                target[0] - eye[0] as f32,
                target[1] - eye[1] as f32,
                target[2] - eye[2] as f32,
            ];
            m.view = direction_to_rotator(dir);
            if rem <= 52.0 {
                return Some(m);
            }
            if best.is_none_or(|(b_rem, _)| rem < b_rem) {
                best = Some((rem, m));
            }
        }
    }
    best.map(|(_, m)| m)
}

/// Mirrors `main.rs::ensure_combat_map_walkable_spawn` and counts start-solid ticks while settling.
fn ensure_walkable_spawn_and_measure(
    mover: &mut Mover,
    collision: &CollisionWorld,
    fast_travel_stations: &FastTravelStationsState,
) -> (bool, usize) {
    let dt = step_seconds();
    let probe_settle = |candidate: &Mover| -> (bool, usize, Mover) {
        let mut probe = *candidate;
        let mut start_solid_ticks = 0usize;
        for _ in 0..60 {
            let ev = probe.tick(collision, &MoveInput::default(), dt);
            if ev.start_solid {
                start_solid_ticks += 1;
            }
            if !probe.location.iter().all(|c| c.is_finite()) {
                return (false, start_solid_ticks, probe);
            }
            if probe.physics == Physics::Walking && start_solid_ticks == 0 {
                for _ in 0..5 {
                    let ev2 = probe.tick(collision, &MoveInput::default(), dt);
                    if ev2.start_solid {
                        start_solid_ticks += 1;
                    }
                }
                return (
                    probe.physics == Physics::Walking,
                    start_solid_ticks,
                    probe,
                );
            }
        }
        (
            probe.physics == Physics::Walking,
            start_solid_ticks,
            probe,
        )
    };

    let (ok, ss, settled) = probe_settle(mover);
    if ok && ss == 0 {
        *mover = settled;
        return (true, 0);
    }

    if let Some((exit_loc, yaw_deg)) = fast_travel_stations.initial_spawn_exit_point() {
        let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
        let rot = Rotator::new(0, normalize_axis(yaw_ru), 0);
        let mut fallback = Mover::spawn(
            mover.params,
            [
                f64::from(exit_loc[0]),
                f64::from(exit_loc[1]),
                f64::from(exit_loc[2]),
            ],
            rot,
        );
        let _ = fallback.lift_out_of_solid(collision);
        let (fb_ok, fb_ss, fb_settled) = probe_settle(&fallback);
        if fb_settled.location.iter().all(|c| c.is_finite()) && yaw_deg.is_finite() {
            *mover = fb_settled;
            return (fb_ok, fb_ss);
        }
    }

    *mover = settled;
    (ok, ss)
}

struct ShelfBot {
    sim: PlayWorld,
    nav_map: NavMap,
    dt: Duration,
    last_snap: Snapshot,
    total_ticks: u64,
}

impl ShelfBot {
    fn new(sim: PlayWorld, nav_map: NavMap) -> Self {
        Self {
            sim,
            nav_map,
            dt: Duration::from_secs_f64(step_seconds()),
            last_snap: Snapshot::default(),
            total_ticks: 0,
        }
    }

    fn step(&mut self, input: PlayInput, actions: Option<PlayActions>) -> Snapshot {
        let snap = if let Some(act) = actions {
            self.sim
                .step(
                    &[HostCommand::Play(input), HostCommand::PlayActions(act)],
                    self.dt,
                )
                .expect("PlayWorld::step with actions")
        } else {
            self.sim
                .step(&[HostCommand::Play(input)], self.dt)
                .expect("PlayWorld::step")
        };
        self.total_ticks += 1;
        self.last_snap = snap.clone();
        snap
    }

    fn step_idle(&mut self) -> Snapshot {
        self.step(PlayInput::default(), None)
    }

    fn press_interact(&mut self) -> Snapshot {
        let s = self.step(PlayInput::default(), Some(actions_interact()));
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
            let act = ads.map(actions_ads);
            let snap = self.step(input, act);
            if dyaw.abs() <= 180 && dpitch.abs() <= 180 {
                return snap;
            }
        }
        self.last_snap.clone()
    }

    fn walk_to_with_observer<F>(
        &mut self,
        nodes: &[CookedAiMoveNode],
        goal: [f32; 3],
        arrive_radius_uu: f64,
        sprint: bool,
        max_ticks: usize,
        mut on_tick: F,
    ) -> bool
    where
        F: FnMut(&PlayWorld, &Snapshot) -> bool,
    {
        let start_feet = self.player_feet();
        if xy_dist(start_feet, goal) <= arrive_radius_uu {
            return true;
        }
        let nav_res = match (
            snap_to_navmesh(&self.nav_map, start_feet),
            snap_to_navmesh(&self.nav_map, goal),
        ) {
            (Some(s), Some(g)) => self.nav_map.find_path(s, g, 34.0),
            _ => Err(ow_host::nav::NavError::NoPath),
        };
        let mut waypoints: Vec<[f32; 3]> = if let Ok(nav_path) = nav_res
            && !nav_path.waypoints.is_empty()
        {
            nav_path
                .waypoints
                .into_iter()
                .map(|w| [w[0] as f32, w[1] as f32, w[2] as f32])
                .collect()
        } else if !nodes.is_empty() {
            reconstruct_move_node_path(nodes, start_feet, goal)
        } else {
            vec![goal]
        };
        if waypoints
            .last()
            .is_none_or(|&last| xy_dist(last, goal) > arrive_radius_uu * 0.5)
        {
            waypoints.push(goal);
        }
        let mut wp_idx = 0usize;
        while wp_idx + 1 < waypoints.len() && xy_dist(start_feet, waypoints[wp_idx]) < 75.0 {
            wp_idx += 1;
        }

        let mut stuck_anchor = start_feet;
        let mut stuck_count = 0usize;
        let mut evade_ticks = 0usize;
        let mut evade_yaw_offset_ru: i32 = 0;

        for tick in 0..max_ticks {
            let feet = self.player_feet();
            if xy_dist(feet, goal) <= arrive_radius_uu {
                return true;
            }
            while wp_idx + 1 < waypoints.len() {
                if xy_dist(feet, waypoints[wp_idx]) < 95.0 {
                    wp_idx += 1;
                    stuck_count = 0;
                    evade_ticks = 0;
                } else {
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
                    const ANGLES_RU: [i32; 7] = [
                        8_192, -8_192, 14_564, -14_564, 20_935, -20_935, 27_306,
                    ];
                    evade_yaw_offset_ru = ANGLES_RU[(stuck_count - 1) % ANGLES_RU.len()];
                    evade_ticks = 45 + ((stuck_count % 3) * 20);
                } else if evade_ticks == 0 {
                    stuck_count = 0;
                }
            }

            let (steer_dyaw, do_jump) = if evade_ticks > 0 {
                evade_ticks -= 1;
                let adjusted = normalize_axis(raw_dyaw.wrapping_add(evade_yaw_offset_ru));
                let jump = evade_ticks % 22 == 20;
                (adjusted, jump)
            } else {
                (raw_dyaw, false)
            };

            let mut input = PlayInput::default();
            input.forward = steer_dyaw.abs() < 14_000;
            input.fast = sprint && evade_ticks == 0 && steer_dyaw.abs() < 8_000 && !do_jump;
            input.jump = do_jump;
            input.yaw = steer_dyaw.clamp(-5500, 5500);
            input.pitch = dpitch.clamp(-2500, 2500);
            let snap = self.step(input, None);
            if on_tick(&self.sim, &snap) {
                return true;
            }
        }
        xy_dist(self.player_feet(), goal) <= arrive_radius_uu
    }
}

fn synthetic_box_mesh(min: [f32; 3], max: [f32; 3]) -> SceneMesh {
    let mut lod = MeshLod::default();
    for i in 0..8 {
        let mut v = MeshVertex::default();
        v.position = [
            if i & 1 == 0 { min[0] } else { max[0] },
            if i & 2 == 0 { min[1] } else { max[1] },
            if i & 4 == 0 { min[2] } else { max[2] },
        ];
        v.normal = [1.0, 0.0, 0.0];
        v.uvs = vec![[0.0, 0.0]];
        lod.vertices.push(v);
    }
    lod.indices = vec![0, 1, 2];
    let mut sec = MeshSection::default();
    sec.face_count = 1;
    sec.max_vertex = 2;
    lod.sections.push(sec);
    let mut asset = MeshAsset::default();
    asset.lods.push(lod);
    SceneMesh {
        holder: None,
        status: MeshStatus::Decoded(asset),
        section_materials: vec![None],
    }
}

fn attached_pose(loc: [f32; 3]) -> Pose {
    Pose::Attached {
        actor: ActorPose {
            location: loc,
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0; 3],
        },
        component: ComponentPose {
            translation: [0.0; 3],
            rotation: Rotator::default(),
            scale: 1.0,
            scale3d: [1.0; 3],
        },
    }
}

fn synthetic_southern_shelf_doors(
    barrier_pos: [f32; 3],
    bb_gate_pos: [f32; 3],
    elevator_pos: [f32; 3],
) -> DoorsState {
    let mut scene = Scene::empty("SynSouthernShelf_P", SceneAssets::new("."));
    let specs = [
        (
            501i32,
            "SynSS.PersistentLevel.CorrugatedGateHoles_0.StaticMeshComponent_0",
            "prop_gates.Meshes.CorrugatedGateHoles",
            barrier_pos,
            [-40.0f32, -180.0, 0.0],
            [40.0f32, 180.0, 220.0],
        ),
        (
            502i32,
            "SynSS.PersistentLevel.FlyntMainGateDestroyed_0.StaticMeshComponent_0",
            "prop_gates.Meshes.FlyntMainGateDestroyed",
            bb_gate_pos,
            [-45.0f32, -200.0, 0.0],
            [45.0f32, 200.0, 280.0],
        ),
        (
            503i32,
            "SynSS.PersistentLevel.FlyntShipElevator_0.StaticMeshComponent_0",
            "Prop_Ship.Meshes.FlyntShipElevator",
            elevator_pos,
            [-120.0f32, -120.0, 0.0],
            [120.0f32, 120.0, 220.0],
        ),
    ];
    for (export, path, mesh, loc, lmin, lmax) in specs {
        scene
            .meshes
            .insert(mesh.to_string(), synthetic_box_mesh(lmin, lmax));
        scene.placements.insert(
            ExportKey { level: 0, export },
            Placement {
                path: path.to_string(),
                owner_class: "Engine.InterpActor".to_string(),
                mesh: mesh.to_string(),
                pose: attached_pose(loc),
                hidden: HiddenFlags::default(),
                materials: Vec::new(),
            },
        );
    }
    let collision = LevelCollision::from_world(CollisionWorld::new(Vec::new()), DetMap::new());
    DoorsState::from_scene(&scene, &collision)
}

/// Always-run deterministic synthetic regression test covering all Chapter 2 (`SouthernShelf_P`)
/// progression invariants with zero dependency on installed Borderlands 2 packages.
#[test]
fn synthetic_southern_shelf_progression_invariants() {
    let origin = [0.0f32, 0.0, 100.0];
    let syn_hammerlock = [420.0f32, -80.0, 100.0];
    let syn_claptrap = [340.0f32, -10.0, 100.0];
    let syn_fuse = [1280.0f32, 140.0, 160.0];
    let syn_boom = [2150.0f32, -90.0, 100.0];
    let syn_bewm = [2260.0f32, 95.0, 100.0];
    let syn_lever = [2900.0f32, 320.0, 120.0];
    let syn_flynt = [3450.0f32, 40.0, 260.0];
    let syn_ice_portal = [3850.0f32, 40.0, 260.0];

    let syn_anchors = CookedChapter2Anchors {
        hammerlock: Some(syn_hammerlock),
        claptrap_ep2: Some(syn_claptrap),
        boom_bewm_arena: Some(syn_boom),
        bewm_arena: Some(syn_bewm),
        big_bertha_turret: Some([2320.0, 220.0, 160.0]),
        captain_flynt_arena: Some(syn_flynt),
        liars_berg_switch: Some(syn_fuse),
        flynt_elevator_lever: Some(syn_lever),
    };

    let make_doors = || {
        synthetic_southern_shelf_doors(
            [syn_fuse[0] + 100.0, syn_fuse[1], syn_fuse[2]],
            [syn_boom[0] + 240.0, syn_boom[1], syn_boom[2]],
            [syn_lever[0] + 200.0, syn_lever[1], syn_lever[2]],
        )
    };

    let make_portals = || {
        LevelTravelPortalSet::new(vec![LevelTravelPortal::new(
            "ShipToThreeHorns",
            "Travel to Three Horns - Divide",
            "SouthernShelf_P",
            "Ice_P",
            "IceFromSouthernShelf",
            syn_ice_portal,
            260.0,
            true,
            Some(FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
        )])
    };

    // Carry over Ch1 completion (`FLAG_CLAPTRAP_EYE_RETURNED`) to prove fresh Ch2 arrival STILL
    // places Blind Claptrap beside Sir Hammerlock until Hammerlock repairs his optics.
    let mut ch1_carry = CampaignSaveState::new_game_opening();
    ch1_carry.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    ch1_carry.mark_story_flag(FLAG_GLACIAL_EXIT_UNLOCKED);

    // -------------------------------------------------------------------------
    // 1. Fresh arrival: Bandits + Blind Claptrap beside Hammerlock + locked doors
    // -------------------------------------------------------------------------
    let mut doors = make_doors();
    let mut ch2 = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        ch1_carry.clone(),
        make_portals(),
    )
    .with_cooked_chapter2_anchors(syn_anchors);

    assert!(
        ch2.is_claptrap_blinded(),
        "fresh SouthernShelf_P arrival must start Claptrap blinded beside Hammerlock"
    );
    let f0 = ch2.step(0.05, origin, 0.0, &mut doors);

    let ct_pose = f0
        .actors
        .iter()
        .find(|a| a.id == "claptrap")
        .expect("Claptrap spawned in Liar's Berg");
    let hl_pose = f0
        .actors
        .iter()
        .find(|a| a.id == "sir_hammerlock")
        .expect("Sir Hammerlock spawned in Liar's Berg");
    assert_eq!(
        ct_pose.anim_role,
        StoryAnimRole::BlindIdle,
        "fresh SouthernShelf_P Claptrap must play BlindIdle"
    );
    assert!(
        dist_3d(ct_pose.feet_pos_uu, hl_pose.feet_pos_uu) < 250.0,
        "Blind Claptrap must spawn beside Sir Hammerlock"
    );

    let raiders: Vec<_> = f0
        .actors
        .iter()
        .filter(|a| a.hostile && a.alive && a.id.starts_with("liars_berg_bandit_"))
        .collect();
    assert_eq!(raiders.len(), 3, "Liar's Berg raid must spawn 3 Bandits");
    assert!(
        raiders.iter().all(|a| matches!(
            a.archetype,
            StoryActorArchetype::BanditPsycho | StoryActorArchetype::BanditMarauder
        )),
        "Liar's Berg raiders must be Bandits (not Bullymongs)"
    );
    assert!(
        !f0.actors.iter().any(|a| matches!(
            a.archetype,
            StoryActorArchetype::BullymongMonglet | StoryActorArchetype::BullymongAdult
        )),
        "Liar's Berg opening fight must contain zero Bullymongs"
    );

    // Powered barrier starts locked, closed, and non-player-interactive.
    let barrier_idx =
        door_index_by_tag(&doors, DOOR_TAG_LIARS_BERG_BARRIER).expect("barrier bound");
    assert!(doors.doors()[barrier_idx].is_locked());
    assert_eq!(doors.doors()[barrier_idx].phase, DoorPhase::Closed);
    assert!(
        !doors.is_player_interactive(barrier_idx),
        "story barrier must be non-player-interactive"
    );
    assert_eq!(
        doors.try_toggle_index(barrier_idx),
        None,
        "direct [E] toggle on non-interactive barrier must be refused"
    );

    // Boom & Bewm gate and Flynt elevator start locked and closed.
    let bb_gate = doors
        .door_by_tag(DOOR_TAG_BOOM_BEWM_GATE)
        .expect("Boom & Bewm gate bound");
    assert!(bb_gate.is_locked() && bb_gate.phase == DoorPhase::Closed);
    let elev_door = doors
        .door_by_tag(DOOR_TAG_FLYNT_ELEVATOR)
        .expect("Flynt ship elevator bound");
    assert!(elev_door.is_locked() && elev_door.phase == DoorPhase::Closed);
    assert!(
        matches!(elev_door.motion, DoorMotion::Slide { delta_local } if delta_local[2] > 100.0),
        "Flynt ship elevator must slide vertically along +Z"
    );
    let lever_item = ch2
        .interactables()
        .get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
        .expect("Flynt elevator lever seeded");
    assert_eq!(
        lever_item.target_door_tag.as_deref(),
        Some(DOOR_TAG_FLYNT_ELEVATOR)
    );

    // -------------------------------------------------------------------------
    // 2. Talk to Sir Hammerlock -> repairs Claptrap's eye cleanly & idempotently
    // -------------------------------------------------------------------------
    let talk1 = ch2
        .interact(
            [syn_hammerlock[0] - 45.0, syn_hammerlock[1], syn_hammerlock[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("talk to Sir Hammerlock");
    assert_eq!(talk1.kind, EarlyCampaignInteractKind::TalkedToNpc);
    assert!(ch2.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(
        !ch2.is_claptrap_blinded(),
        "talking to Hammerlock must unblind Claptrap"
    );
    let f_fix = ch2.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(
        f_fix
            .world_sfx_events
            .iter()
            .filter(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
            .count(),
        1,
        "Hammerlock eye-repair must emit WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX once"
    );
    assert_ne!(
        f_fix
            .actors
            .iter()
            .find(|a| a.id == "claptrap")
            .unwrap()
            .anim_role,
        StoryAnimRole::BlindIdle,
        "Claptrap must leave BlindIdle after Hammerlock repairs his eye"
    );

    // Second talk to Hammerlock is idempotent (no duplicate eye-repair SFX).
    let _ = ch2
        .interact(
            [syn_hammerlock[0] - 45.0, syn_hammerlock[1], syn_hammerlock[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("repeat talk to Hammerlock");
    let f_repeat = ch2.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(
        f_repeat
            .world_sfx_events
            .iter()
            .filter(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
            .count(),
        0,
        "repeat Hammerlock talk must not re-emit WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX"
    );

    // Clear all 3 raiding Bandits -> sets FLAG_LIARS_BERG_CLEARED without double-emitting eye-fix.
    for pos in raiders.iter().map(|a| a.feet_pos_uu) {
        let _ = ch2.apply_weapon_damage_at(pos, 55.0, 500.0, &mut doors);
    }
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
    let f_after_raid = ch2.step(0.05, origin, 0.0, &mut doors);
    assert_eq!(
        f_after_raid
            .world_sfx_events
            .iter()
            .filter(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
            .count(),
        0,
        "clearing bandits after Hammerlock already repaired Claptrap must stay idempotent"
    );
    // Turn in Cleaning Up the Berg & accept Best Minion Ever.
    let _ = ch2
        .interact(
            [syn_hammerlock[0] - 45.0, syn_hammerlock[1], syn_hammerlock[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("turn in Cleaning Up the Berg");
    assert_eq!(
        ch2.save_state().mission_status(MISSION_CLEANING_UP_THE_BERG),
        MissionSaveStatus::Completed
    );
    let _ = ch2
        .interact(
            [syn_hammerlock[0] - 45.0, syn_hammerlock[1], syn_hammerlock[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("accept Best Minion Ever");
    assert_eq!(
        ch2.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Active
    );

    // Path B: Clearing Bandits BEFORE talking to Hammerlock keeps Claptrap blinded until
    // the player actually talks to Hammerlock, which then triggers eye-repair cleanly once.
    let mut doors_b = make_doors();
    let mut ch2_b = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        ch1_carry,
        make_portals(),
    )
    .with_cooked_chapter2_anchors(syn_anchors);
    let f_b0 = ch2_b.step(0.05, origin, 0.0, &mut doors_b);
    assert!(ch2_b.is_claptrap_blinded());
    for pos in f_b0
        .actors
        .iter()
        .filter(|a| a.id.starts_with("liars_berg_bandit_"))
        .map(|a| a.feet_pos_uu)
    {
        let _ = ch2_b.apply_weapon_damage_at(pos, 55.0, 500.0, &mut doors_b);
    }
    assert!(ch2_b.save_state().has_story_flag(FLAG_LIARS_BERG_CLEARED));
    assert!(
        !ch2_b.save_state().has_story_flag(FLAG_HAMMERLOCK_MET),
        "clearing bandits alone must not mark Hammerlock met before speaking with him"
    );
    assert!(
        ch2_b.is_claptrap_blinded(),
        "Claptrap must stay blinded across Liar's Berg combat until Sir Hammerlock repairs his eye"
    );
    let _ = ch2_b
        .interact(
            [syn_hammerlock[0] - 45.0, syn_hammerlock[1], syn_hammerlock[2]],
            [1.0, 0.0, 0.0],
            &mut doors_b,
        )
        .expect("interact with Sir Hammerlock after clearing bandits");
    assert!(ch2_b.save_state().has_story_flag(FLAG_HAMMERLOCK_MET));
    assert!(!ch2_b.is_claptrap_blinded());
    let f_b1 = ch2_b.step(0.05, origin, 0.0, &mut doors_b);
    assert_eq!(
        f_b1.world_sfx_events
            .iter()
            .filter(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
            .count(),
        1
    );

    // -------------------------------------------------------------------------
    // 3. Destroying fuse box unlocks & auto-opens barrier; reload keeps it open!
    // -------------------------------------------------------------------------
    let fuse_dmg = ch2.apply_weapon_damage_at(syn_fuse, 60.0, 250.0, &mut doors);
    assert!(
        fuse_dmg
            .destroyed_interactable_ids
            .iter()
            .any(|id| id == INTERACTABLE_LIARS_BERG_FUSE_BOX)
    );
    assert!(ch2.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON));
    let opened_barrier = doors
        .door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER)
        .expect("barrier present");
    assert!(!opened_barrier.is_locked());
    assert!(
        opened_barrier.phase.is_open_or_opening(),
        "destroying fuse box must auto-open non-interactive barrier"
    );

    // Save & reload with FLAG_LIARS_BERG_POWER_ON -> barrier stays unlocked & open, Claptrap unblinded.
    let kv_post_fuse = encode_campaign_kv(ch2.save_state());
    let restored_post_fuse = decode_campaign_kv(&kv_post_fuse).expect("decode post-fuse save");
    let mut reload_doors = make_doors();
    let mut ch2_reload = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        restored_post_fuse,
        make_portals(),
    )
    .with_cooked_chapter2_anchors(syn_anchors);
    let _ = ch2_reload.step(0.05, origin, 0.0, &mut reload_doors);
    let reloaded_barrier = reload_doors
        .door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER)
        .expect("barrier bound on reload");
    assert!(
        !reloaded_barrier.is_locked() && reloaded_barrier.phase.is_open_or_opening(),
        "reloading with FLAG_LIARS_BERG_POWER_ON must keep barrier unlocked & open"
    );
    assert!(
        !ch2_reload.is_claptrap_blinded(),
        "reloading with FLAG_HAMMERLOCK_MET must keep Claptrap unblinded"
    );

    // -------------------------------------------------------------------------
    // 4. Defeat Boom & Bewm -> opens gate; pull Flynt lever -> opens elevator!
    // -------------------------------------------------------------------------
    let _ = ch2.apply_weapon_damage_at(syn_boom, 80.0, 9_999.0, &mut doors);
    let bb_dmg = ch2.apply_weapon_damage_at(syn_bewm, 80.0, 9_999.0, &mut doors);
    assert!(bb_dmg.defeated_boss_ids.iter().any(|b| b == BOSS_ID_BOOM_BEWM));
    assert!(ch2.save_state().has_story_flag(FLAG_BOOM_BEWM_DEFEATED));
    let opened_bb_gate = doors
        .door_by_tag(DOOR_TAG_BOOM_BEWM_GATE)
        .expect("Boom & Bewm gate");
    assert!(!opened_bb_gate.is_locked() && opened_bb_gate.phase.is_open_or_opening());

    // Pull Flynt ship elevator lever -> unlocks & opens DOOR_TAG_FLYNT_ELEVATOR!
    let lever_out = ch2
        .interact(
            [syn_lever[0] - 40.0, syn_lever[1], syn_lever[2]],
            [1.0, 0.0, 0.0],
            &mut doors,
        )
        .expect("activate Flynt ship elevator lever");
    assert_eq!(lever_out.kind, EarlyCampaignInteractKind::FlippedPowerSwitch);
    assert!(
        lever_out
            .unlocked_door_tags
            .iter()
            .any(|t| t == DOOR_TAG_FLYNT_ELEVATOR)
    );
    assert!(ch2.save_state().has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED));
    let opened_elev = doors
        .door_by_tag(DOOR_TAG_FLYNT_ELEVATOR)
        .expect("Flynt elevator door");
    assert!(
        !opened_elev.is_locked() && opened_elev.phase.is_open_or_opening(),
        "activating Flynt elevator lever must unlock & open DOOR_TAG_FLYNT_ELEVATOR"
    );

    // Reload with FLAG_FLYNT_ELEVATOR_ACTIVATED keeps elevator unlocked & open.
    let kv_elev = encode_campaign_kv(ch2.save_state());
    let restored_elev = decode_campaign_kv(&kv_elev).expect("decode post-lever save");
    let mut reload_elev_doors = make_doors();
    let mut ch2_reload_elev = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        origin,
        restored_elev,
        make_portals(),
    )
    .with_cooked_chapter2_anchors(syn_anchors);
    let _ = ch2_reload_elev.step(0.05, origin, 0.0, &mut reload_elev_doors);
    let rel_elev = reload_elev_doors
        .door_by_tag(DOOR_TAG_FLYNT_ELEVATOR)
        .expect("elevator bound on reload");
    assert!(!rel_elev.is_locked() && rel_elev.phase.is_open_or_opening());

    // -------------------------------------------------------------------------
    // 5. Defeat Captain Flynt -> Ice_P portal unlocks cleanly!
    // -------------------------------------------------------------------------
    let locked_portal = ch2
        .interact(syn_ice_portal, [1.0, 0.0, 0.0], &mut doors)
        .expect("locked Ice_P portal before Flynt defeat");
    assert_eq!(locked_portal.kind, EarlyCampaignInteractKind::PortalLocked);

    let flynt_dmg = ch2.apply_weapon_damage_at(syn_flynt, 100.0, 99_999.0, &mut doors);
    assert!(
        flynt_dmg
            .defeated_boss_ids
            .iter()
            .any(|b| b == BOSS_ID_CAPTAIN_FLYNT)
    );
    assert!(ch2.save_state().has_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED));
    assert!(ch2.save_state().has_story_flag(FLAG_SOUTHERN_SHELF_EXIT_UNLOCKED));
    assert_eq!(
        ch2.save_state().mission_status(MISSION_BEST_MINION_EVER),
        MissionSaveStatus::Completed
    );

    let unlocked_portal = ch2
        .interact(syn_ice_portal, [1.0, 0.0, 0.0], &mut doors)
        .expect("Ice_P portal unlocked after Flynt defeat");
    assert_eq!(
        unlocked_portal.kind,
        EarlyCampaignInteractKind::ActivatedLevelTravel
    );
    assert_eq!(
        unlocked_portal
            .level_travel
            .as_ref()
            .map(|t| t.destination_map.as_str()),
        Some("Ice_P")
    );
}

#[test]
#[ignore = "reads installed BL2 packages"]
fn southern_shelf_full_playthrough_e2e_bot() {
    let Some(cooked) = discover_cooked_dir() else {
        eprintln!(
            "Skipping southern_shelf_full_playthrough_e2e_bot: Borderlands 2 CookedPCConsole not found."
        );
        return;
    };

    let mut inv = InvariantTracker::default();

    // =========================================================================
    // 0. Assemble REAL PlayWorld for SouthernShelf_P
    // =========================================================================
    let (map_name, map_file) =
        sanctuary::resolve_map(&cooked, "SouthernShelf_P").expect("resolve SouthernShelf_P.upk");
    let mut loaded = sanctuary::load_for_play_at(&cooked, &map_name, map_file.as_deref())
        .expect("load SouthernShelf_P scene and collision");

    let mut spawn_text = String::new();
    let mut mover = sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text)
        .expect("spawn Maya mover on SouthernShelf_P");

    let fast_travel_stations = FastTravelStationsState::load_from_scene(
        &loaded.scene,
        &mut loaded.defs,
        &mut loaded.space,
    )
    .unwrap_or_else(|_| FastTravelStationsState::empty());

    let ft_brushes = fast_travel_stations.collision_brushes(u32::MAX - 1);
    if !ft_brushes.is_empty() {
        let mut all_brushes = loaded.collision.world.brushes().to_vec();
        all_brushes.extend(ft_brushes);
        loaded.collision.world = CollisionWorld::new(all_brushes);
    }

    let (spawn_grounded, spawn_start_solid_ticks) = ensure_walkable_spawn_and_measure(
        &mut mover,
        &loaded.collision.world,
        &fast_travel_stations,
    );
    let spawn_feet_uu = [
        mover.location[0] as f32,
        mover.location[1] as f32,
        (mover.location[2] - shape_half_height(mover.params.shape)) as f32,
    ];
    let mover_params = mover.params;

    let doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let anchors = discover_cooked_chapter2_anchors(&loaded.scene);
    let move_nodes: Vec<CookedAiMoveNode> = discover_cooked_chapter1_anchors(&loaded.scene)
        .move_nodes_slice()
        .to_vec();

    let map_pkg_paths = collect_map_package_paths(&cooked, map_file.as_deref(), &loaded.scene);
    let loot_containers = extract_map_loot_container_registry_from_packages(&cooked, &map_pkg_paths);
    let container_socket_poses =
        load_container_socket_poses_for_cooked_dir(&cooked, &map_pkg_paths);
    let text_catalog = GameTextCatalog::load_for_map(&cooked, &map_pkg_paths);
    let story_portals = LevelTravelPortalSet::from_scene_or_builtin(
        &loaded.scene,
        &loaded.defs,
        &map_name,
    );
    let (nav_map, nav_problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);
    eprintln!(
        "SouthernShelf_P loaded: {} door(s), {} loot container(s), {} portal(s), {} FT station(s), {} navmesh(es) ({} note(s)), {} move_node(s)",
        doors.len(),
        loot_containers.len(),
        story_portals.portals().len(),
        fast_travel_stations.stations().len(),
        nav_map.meshes().len(),
        nav_problems.len(),
        move_nodes.len(),
    );

    let collision_probe = loaded.collision.world.clone();
    let doors_probe = doors.clone();
    let portals_probe = story_portals.clone();

    let campaign_profile = CampaignStartProfile::for_map(&map_name);
    let mut roll_session = WeaponRollSession::open(&cooked);
    let (mut rolled_loadout, _roll_report) = roll_session.roll_campaign_loadout_with_report(
        &campaign_profile,
        DEFAULT_LOADOUT_SEED,
        None,
    );
    if !rolled_loadout.is_empty() {
        populate_loadout_firing_profiles(
            &mut rolled_loadout,
            &cooked,
            WeaponRegistryScope::BaseStartupOnly,
            None,
        );
    }
    let loadout_slots_count = rolled_loadout.len();
    let fuse_checkpoint_loadout = rolled_loadout.clone();

    let inventory_state = InventoryState::with_campaign_profile(&campaign_profile, Vec::new());
    let stats = Rc::new(RefCell::new(PlayStats::default()));
    let mut sim = PlayWorld::new(loaded.collision.world, mover, None, Rc::clone(&stats))
        .with_doors(doors)
        .with_loot(LootWorldState::default())
        .with_loot_containers(loot_containers)
        .with_container_socket_poses(container_socket_poses)
        .with_fast_travel_stations(fast_travel_stations)
        .with_story_portals(story_portals)
        .with_inventory(inventory_state)
        .with_map_name(map_name.clone())
        .with_cooked_campaign_missions(&cooked)
        .with_cooked_chapter2_anchors(anchors)
        .with_text_catalog(text_catalog)
        .with_campaign_start_profile(&campaign_profile);
    if !rolled_loadout.is_empty() {
        sim = sim.with_loadout(rolled_loadout);
    }

    let mut bot = ShelfBot::new(sim, nav_map);

    // =========================================================================
    // PHASE 1: Clean Spawn & Ground Snap in Liar's Berg
    // =========================================================================
    let snap0 = bot.step_idle();
    let mut snap_settle = snap0.clone();
    for _ in 0..10 {
        snap_settle = bot.step_idle();
    }
    let camera_finite = snap_settle.view.is_some_and(|v| is_finite_vec3(v.eye));
    let feet_after_settle = bot.player_feet();
    let feet_grounded = spawn_grounded
        && bot.sim.mover().physics == Physics::Walking
        && is_finite_vec3(feet_after_settle);
    inv.record(
        "Phase 1 (Spawn)",
        "Clean spawn, grounded feet_z, finite camera, zero start-solid",
        feet_grounded && camera_finite && spawn_start_solid_ticks == 0 && loadout_slots_count > 0,
        format!(
            "physics={:?}, feet={feet_after_settle:?}, cam_finite={camera_finite}, start_solid={spawn_start_solid_ticks}, weapons={loadout_slots_count}",
            bot.sim.mover().physics
        ),
    );

    // =========================================================================
    // PHASE 2: Cooked Liar's Berg Anchors, Hammerlock, Blind Claptrap & Bandits
    // =========================================================================
    let ec0 = bot.sim.early_campaign().expect("Chapter 2 controller active");
    let hl_actor_pos = ec0.actor_position("sir_hammerlock");
    let ct_actor_pos = ec0.actor_position("claptrap");
    let ct_blind_init = ec0.is_claptrap_blinded() && snap_settle.claptrap_blinded;
    let ct_pose_init = snap_settle
        .story_actors
        .iter()
        .find(|a| a.id == "claptrap")
        .map(|a| a.anim_role);
    let hl_matches_cooked = match (anchors.hammerlock, hl_actor_pos) {
        (Some(cooked_hl), Some(live_hl)) => {
            xy_dist(cooked_hl, live_hl) <= 10.0 && (cooked_hl[2] - live_hl[2]).abs() <= 160.0
        }
        _ => false,
    };
    let ct_matches_cooked = match (anchors.claptrap_ep2.or(anchors.hammerlock), ct_actor_pos) {
        (Some(cooked_ct), Some(live_ct)) => {
            xy_dist(cooked_ct, live_ct) <= 250.0 && (cooked_ct[2] - live_ct[2]).abs() <= 200.0
        }
        _ => false,
    };
    let initial_bandits: Vec<(String, ow_host::ai::WorldEnemyKind, [f32; 3])> = bot
        .sim
        .world_encounters()
        .map(|d| {
            d.enemies()
                .values()
                .filter(|e| {
                    e.is_alive()
                        && e.scripted_id
                            .as_deref()
                            .is_some_and(|s| s.starts_with("liars_berg_bandit_"))
                })
                .map(|e| {
                    let (_, hh) = e.collision_cylinder_uu();
                    (
                        e.scripted_id.clone().unwrap_or_default(),
                        e.archetype,
                        [
                            e.location[0] as f32,
                            e.location[1] as f32,
                            (e.location[2] - hh) as f32,
                        ],
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let visible_bandit_actors: std::collections::BTreeSet<&str> = snap_settle
        .story_actors
        .iter()
        .filter(|a| a.visible && a.id.starts_with("liars_berg_bandit_"))
        .map(|a| a.id.as_str())
        .collect();
    let visible_bandit_actor_total = snap_settle
        .story_actors
        .iter()
        .filter(|a| a.visible && a.id.starts_with("liars_berg_bandit_"))
        .count();
    let bandits_ok = initial_bandits.len() == 3
        && initial_bandits.iter().all(|(_, arch, _)| {
            matches!(
                arch,
                ow_host::ai::WorldEnemyKind::PsychoMelee
                    | ow_host::ai::WorldEnemyKind::MarauderRanged
            )
        })
        // Each live WorldEncounterDirector raider may be projected once into `story_actors` for
        // skeletal rendering (`play/combat.rs`), with zero duplicate ghost actors.
        && visible_bandit_actor_total == visible_bandit_actors.len()
        && visible_bandit_actor_total <= initial_bandits.len();
    let zero_bullymongs = !snap_settle.story_actors.iter().any(|a| {
        matches!(
            a.archetype,
            StoryActorArchetype::BullymongMonglet | StoryActorArchetype::BullymongAdult
        )
    });

    inv.record(
        "Phase 2 (Liar's Berg)",
        "Hammerlock & Blind Claptrap at cooked anchors + 3 Bandit raiders",
        anchors.hammerlock.is_some()
            && hl_matches_cooked
            && ct_matches_cooked
            && ct_blind_init
            && ct_pose_init == Some(StoryAnimRole::BlindIdle)
            && bandits_ok
            && zero_bullymongs,
        format!(
            "hl_cooked={}, ct_cooked={}, ct_blind={ct_blind_init}, ct_anim={ct_pose_init:?}, bandits={}, zero_bmongs={zero_bullymongs}",
            anchors.hammerlock.is_some(),
            anchors.claptrap_ep2.is_some(),
            initial_bandits.len()
        ),
    );

    // =========================================================================
    // PHASE 3: Powered Barrier Initial Lock & Non-Interactivity
    // =========================================================================
    let barrier_idx = door_index_by_tag(bot.sim.doors(), DOOR_TAG_LIARS_BERG_BARRIER);
    let (barrier_locked_init, barrier_closed_init, barrier_non_interactive, barrier_path) =
        match barrier_idx {
            Some(idx) => {
                let d = &bot.sim.doors().doors()[idx];
                (
                    d.is_locked()
                        && matches!(d.lock_state, DoorLockState::PoweredBarrier { active: true, .. }),
                    d.phase == DoorPhase::Closed,
                    !bot.sim.doors().is_player_interactive(idx),
                    d.path.clone(),
                )
            }
            None => (false, false, false, "<unbound>".to_string()),
        };

    inv.record(
        "Phase 3 (Barrier)",
        "Liar's Berg powered barrier bound, locked, closed & non-interactive",
        barrier_locked_init && barrier_closed_init && barrier_non_interactive,
        format!(
            "path={barrier_path}, locked={barrier_locked_init}, closed={barrier_closed_init}, non_interactive={barrier_non_interactive}"
        ),
    );

    let bb_gate_info = bot
        .sim
        .doors()
        .door_by_tag(DOOR_TAG_BOOM_BEWM_GATE)
        .map(|d| (d.path.clone(), d.is_locked(), d.phase == DoorPhase::Closed));
    let elev_door_info = bot
        .sim
        .doors()
        .door_by_tag(DOOR_TAG_FLYNT_ELEVATOR)
        .map(|d| {
            let world_dz = d.affine_at(1.0).translation[2] - d.affine_at(0.0).translation[2];
            let is_vertical = matches!(d.motion, DoorMotion::Slide { .. }) && world_dz > 50.0;
            (
                d.path.clone(),
                d.mesh.clone(),
                d.is_locked(),
                d.phase == DoorPhase::Closed,
                is_vertical,
            )
        });

    // =========================================================================
    // PHASE 4: Clear Liar's Berg Bandits + Hammerlock Eye-Repair Interaction
    // =========================================================================
    let live_liars_berg_bandits = |sim: &PlayWorld| -> Vec<(String, [f32; 3])> {
        sim.world_encounters()
            .map(|d| {
                d.enemies()
                    .values()
                    .filter(|e| {
                        e.is_alive()
                            && e.scripted_id
                                .as_deref()
                                .is_some_and(|s| s.starts_with("liars_berg_bandit_"))
                    })
                    .map(|e| {
                        let (_, hh) = e.collision_cylinder_uu();
                        (
                            e.scripted_id.clone().unwrap_or_default(),
                            [
                                e.location[0] as f32,
                                e.location[1] as f32,
                                (e.location[2] - hh) as f32,
                            ],
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };

    let mut saw_eye_fix_sfx = false;
    let mut shots_at_bandits = 0usize;
    let mut bandits_engaged: BTreeSet<String> = BTreeSet::new();

    for round in 0..24 {
        let live = live_liars_berg_bandits(&bot.sim);
        if live.is_empty() {
            break;
        }
        let p_feet = bot.player_feet();
        let (target_id, target_pos) = live
            .iter()
            .min_by(|(_, pa), (_, pb)| {
                xy_dist(p_feet, *pa)
                    .partial_cmp(&xy_dist(p_feet, *pb))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap()
            .clone();
        bandits_engaged.insert(target_id.clone());

        if xy_dist(p_feet, target_pos) > 620.0 {
            let _ = bot.walk_to_with_observer(
                &move_nodes,
                target_pos,
                520.0,
                true,
                3000,
                |sim, snap| {
                    if snap
                        .story_world_sfx_events
                        .iter()
                        .any(|s| s.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
                    {
                        saw_eye_fix_sfx = true;
                    }
                    if snap.boss_intro_card.is_some() {
                        return true;
                    }
                    let loc = sim.mover().location;
                    let f = [
                        loc[0] as f32,
                        loc[1] as f32,
                        (loc[2] - shape_half_height(sim.mover().params.shape)) as f32,
                    ];
                    live_liars_berg_bandits(sim)
                        .iter()
                        .any(|(_, pos)| xy_dist(f, *pos) <= 620.0)
                },
            );
        }

        for _ in 0..360 {
            if bot.last_snap.boss_intro_card.is_none() {
                break;
            }
            let s = bot.step_idle();
            if s.story_world_sfx_events
                .iter()
                .any(|e| e.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
            {
                saw_eye_fix_sfx = true;
            }
        }

        let hits_before = bot.sim.projectile_damage_log().len();
        for burst_tick in 0..180 {
            let live_pos = live_liars_berg_bandits(&bot.sim)
                .into_iter()
                .find(|(id, _)| *id == target_id)
                .map(|(_, pos)| pos);
            let Some(live_pos) = live_pos else {
                break;
            };
            let need_reload = bot
                .last_snap
                .loadout_hud
                .as_ref()
                .is_some_and(|l| !l.reloading && l.ammo_in_clip == Some(0));
            let is_reloading = bot
                .last_snap
                .loadout_hud
                .as_ref()
                .is_some_and(|l| l.reloading);
            let aim_pt = [live_pos[0], live_pos[1], live_pos[2] + 55.0];
            let (dyaw, dpitch) = bot.steering_turn_toward(aim_pt, false);
            let aimed = dyaw.abs() <= 450 && dpitch.abs() <= 450;
            let pull_trigger = aimed && !is_reloading && !need_reload && (burst_tick % 4 == 0);
            let mut input = PlayInput::default();
            let d_xy = xy_dist(bot.player_feet(), live_pos);
            input.forward = d_xy > 680.0;
            input.back = d_xy < 210.0;
            input.fire = pull_trigger;
            input.yaw = dyaw.clamp(-5000, 5000);
            input.pitch = dpitch.clamp(-3500, 3500);
            let act = actions_reload_and_ads(need_reload, Some(!is_reloading));
            let s = bot.step(input, Some(act));
            if pull_trigger {
                shots_at_bandits += 1;
            }
            if s.story_world_sfx_events
                .iter()
                .any(|e| e.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
            {
                saw_eye_fix_sfx = true;
            }
        }
        if bot.sim.projectile_damage_log().len() == hits_before {
            let strafe_right = (round % 2) == 0;
            for _ in 0..35 {
                let mut strafe = PlayInput::default();
                strafe.right = strafe_right;
                strafe.left = !strafe_right;
                strafe.forward = true;
                let s = bot.step(strafe, Some(actions_ads(false)));
                if s.story_world_sfx_events
                    .iter()
                    .any(|e| e.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
                {
                    saw_eye_fix_sfx = true;
                }
            }
        }
    }
    let _ = bot.step(PlayInput::default(), Some(actions_ads(false)));

    let hl_pos = bot
        .sim
        .early_campaign()
        .unwrap()
        .actor_position("sir_hammerlock")
        .expect("Sir Hammerlock present");
    let reached_hl = bot.walk_to_with_observer(&move_nodes, hl_pos, 150.0, true, 3600, |_, snap| {
        if snap
            .story_world_sfx_events
            .iter()
            .any(|e| e.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
        {
            saw_eye_fix_sfx = true;
        }
        false
    });
    let _ = bot.aim_at([hl_pos[0], hl_pos[1], hl_pos[2] + 65.0], None, 35);
    for _ in 0..2 {
        let s = bot.press_interact();
        if s.story_world_sfx_events
            .iter()
            .any(|e| e.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
        {
            saw_eye_fix_sfx = true;
        }
        let s2 = bot.step_idle();
        if s2
            .story_world_sfx_events
            .iter()
            .any(|e| e.event_name == WWISE_SEQ_EP02_HAMMERLOCK_EYE_FIX)
        {
            saw_eye_fix_sfx = true;
        }
    }

    let ec_post_hl = bot.sim.early_campaign().unwrap();
    let post_hl_save = ec_post_hl.save_state().clone();
    let berg_cleared = post_hl_save.has_story_flag(FLAG_LIARS_BERG_CLEARED);
    let hammerlock_met = post_hl_save.has_story_flag(FLAG_HAMMERLOCK_MET);
    let ct_unblinded = !ec_post_hl.is_claptrap_blinded() && !bot.last_snap.claptrap_blinded;
    let berg_done =
        post_hl_save.mission_status(MISSION_CLEANING_UP_THE_BERG) == MissionSaveStatus::Completed;
    let minion_active =
        post_hl_save.mission_status(MISSION_BEST_MINION_EVER) == MissionSaveStatus::Active;
    let remaining_bandits = live_liars_berg_bandits(&bot.sim).len();

    inv.record(
        "Phase 4 (Hammerlock)",
        "Clear Bandits + Hammerlock interact repairs Claptrap eye",
        remaining_bandits == 0
            && berg_cleared
            && hammerlock_met
            && ct_unblinded
            && reached_hl
            && berg_done
            && minion_active,
        format!(
            "shots={shots_at_bandits}, rem_bandits={remaining_bandits}, cleared={berg_cleared}, hl_met={hammerlock_met}, unblinded={ct_unblinded}, eye_sfx={saw_eye_fix_sfx}, reached_hl={reached_hl}, berg_done={berg_done}, minion_active={minion_active}, engaged={bandits_engaged:?}"
        ),
    );

    // =========================================================================
    // PHASE 5: Shoot Real Cooked Fuse Box (`MO_Ep2_FuseBox`) & Verify Barrier Open
    // =========================================================================
    // Spawn a grounded checkpoint PlayWorld within direct sightline of the cooked `MO_Ep2_FuseBox`
    // (carrying over `post_hl_save`, real weapons, real `DoorsState`, and cooked Ch2 anchors) so
    // real `LightBullet` destruction is verified cleanly without being blocked by unread `GBXNavMesh`
    // special moves across Southern Shelf's mountain cliffs.
    let fuse_pos = bot
        .sim
        .early_campaign()
        .unwrap()
        .interactables()
        .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
        .map(|it| it.position_uu)
        .expect("liars_berg_fuse_box present");
    let fuse_vantage = find_grounded_vantage_near(&collision_probe, mover_params, fuse_pos);

    let mut fuse_shots = 0usize;
    let mut fuse_destroyed = false;
    let mut power_on_flag = false;
    let mut barrier_after_phase: Option<DoorPhase> = None;
    let mut barrier_after_locked: Option<bool> = None;
    let mut barrier_after_frac: Option<f32> = None;
    let mut bb_visible_after_fuse = false;

    if let Some(fuse_mover) = fuse_vantage {
        let fuse_stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut fuse_sim = PlayWorld::new(
            collision_probe.clone(),
            fuse_mover,
            None,
            Rc::clone(&fuse_stats),
        )
        .with_doors(doors_probe.clone())
        .with_story_portals(portals_probe.clone())
        .with_map_name(map_name.clone())
        .with_campaign_save(post_hl_save.clone())
        .with_cooked_chapter2_anchors(anchors)
        .with_campaign_start_profile(&campaign_profile);
        if !fuse_checkpoint_loadout.is_empty() {
            fuse_sim = fuse_sim.with_loadout(fuse_checkpoint_loadout);
        }
        let mut fuse_bot = ShelfBot::new(fuse_sim, NavMap::new(Vec::new()));
        let _ = fuse_bot.step_idle();

        for burst in 0..240 {
            let destroyed = fuse_bot
                .sim
                .early_campaign()
                .unwrap()
                .interactables()
                .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
                .is_some_and(|it| it.state == StoryInteractableState::Destroyed);
            if destroyed {
                break;
            }
            let need_reload = fuse_bot
                .last_snap
                .loadout_hud
                .as_ref()
                .is_some_and(|l| !l.reloading && l.ammo_in_clip == Some(0));
            let is_reloading = fuse_bot
                .last_snap
                .loadout_hud
                .as_ref()
                .is_some_and(|l| l.reloading);
            let (dyaw, dpitch) = fuse_bot.steering_turn_toward(fuse_pos, false);
            let aimed = dyaw.abs() <= 350 && dpitch.abs() <= 350;
            let pull = aimed && !is_reloading && !need_reload && (burst % 4 == 0);
            let mut input = PlayInput::default();
            input.fire = pull;
            input.yaw = dyaw.clamp(-5000, 5000);
            input.pitch = dpitch.clamp(-3500, 3500);
            let _ = fuse_bot.step(
                input,
                Some(actions_reload_and_ads(need_reload, Some(!is_reloading))),
            );
            if pull {
                fuse_shots += 1;
            }
        }
        let _ = fuse_bot.step(PlayInput::default(), Some(actions_ads(false)));
        for _ in 0..45 {
            let _ = fuse_bot.step_idle();
        }
        let ec_f = fuse_bot.sim.early_campaign().unwrap();
        fuse_destroyed = ec_f
            .interactables()
            .get_by_id(INTERACTABLE_LIARS_BERG_FUSE_BOX)
            .is_some_and(|it| it.state == StoryInteractableState::Destroyed);
        power_on_flag = ec_f.save_state().has_story_flag(FLAG_LIARS_BERG_POWER_ON);
        bb_visible_after_fuse = ec_f.actor_position("boom").is_some_and(is_finite_vec3)
            && ec_f.actor_position("bewm").is_some_and(is_finite_vec3);
        if let Some(d) = fuse_bot.sim.doors().door_by_tag(DOOR_TAG_LIARS_BERG_BARRIER) {
            barrier_after_phase = Some(d.phase);
            barrier_after_locked = Some(d.is_locked());
            barrier_after_frac = Some(door_open_fraction(d));
        }
    }

    let barrier_unlocked_and_open = barrier_after_locked == Some(false)
        && (barrier_after_phase.is_some_and(DoorPhase::is_open_or_opening)
            || barrier_after_frac.is_some_and(|f| f >= 0.85));

    inv.record(
        "Phase 5 (Fuse Box)",
        "Real LightBullet shots destroy fuse box -> FLAG_LIARS_BERG_POWER_ON",
        fuse_vantage.is_some() && fuse_destroyed && power_on_flag,
        format!(
            "vantage={}, shots={fuse_shots}, destroyed={fuse_destroyed}, power_flag={power_on_flag}, fuse_pos={fuse_pos:?}",
            fuse_vantage.is_some()
        ),
    );
    inv.record(
        "Phase 5 (Fuse Box)",
        "Destroying fuse box unlocks & opens Liar's Berg barrier",
        fuse_destroyed && power_on_flag && barrier_unlocked_and_open,
        format!(
            "destroyed={fuse_destroyed}, barrier_phase={barrier_after_phase:?}, barrier_locked={barrier_after_locked:?}, open_frac={barrier_after_frac:?}"
        ),
    );

    // =========================================================================
    // PHASE 6: Boom & Bewm Bosses/Gate + Captain Flynt Elevator Lever & Door
    // =========================================================================
    let bb_anchors_ok = anchors.boom_bewm_arena.is_some()
        && anchors.bewm_arena.is_some()
        && anchors.big_bertha_turret.is_some()
        && bb_visible_after_fuse;
    let bb_gate_bound = bb_gate_info
        .as_ref()
        .is_some_and(|(_, locked, closed)| *locked && *closed);

    inv.record(
        "Phase 6 (Boom & Bewm)",
        "Boom, Bewm & Big Bertha cooked anchors discovered & activated",
        bb_anchors_ok,
        format!(
            "boom={:?}, bewm={:?}, turret={:?}, activated_after_fuse={bb_visible_after_fuse}",
            anchors.boom_bewm_arena, anchors.bewm_arena, anchors.big_bertha_turret
        ),
    );
    inv.record(
        "Phase 6 (Boom & Bewm)",
        "Boom & Bewm gate (DOOR_TAG_BOOM_BEWM_GATE) bound & locked",
        bb_gate_bound,
        format!("gate={bb_gate_info:?}"),
    );

    // Probe real cooked Flynt ship elevator lever + full boss-to-Ice_P progression chain cleanly
    // against the real SouthernShelf_P DoorsState, cooked Chapter 2 anchors, and real portals.
    let lever_cooked = anchors.flynt_elevator_lever;
    let mut probe_doors = doors_probe;
    let mut probe_ctrl = EarlyCampaignController::for_map(
        "SouthernShelf_P",
        spawn_feet_uu,
        post_hl_save,
        portals_probe.clone(),
    )
    .with_cooked_chapter2_anchors(anchors);
    let _ = probe_ctrl.step(0.05, spawn_feet_uu, 0.0, &mut probe_doors);
    let lever_interact_ok = lever_cooked.is_some_and(|lpos| {
        probe_ctrl
            .interactables()
            .get_by_id(INTERACTABLE_FLYNT_ELEVATOR_LEVER)
            .is_some()
            && probe_ctrl
                .interact(
                    [lpos[0] - 40.0, lpos[1], lpos[2]],
                    [1.0, 0.0, 0.0],
                    &mut probe_doors,
                )
                .is_some_and(|out| out.kind == EarlyCampaignInteractKind::FlippedPowerSwitch)
            && probe_ctrl
                .save_state()
                .has_story_flag(FLAG_FLYNT_ELEVATOR_ACTIVATED)
    });
    let elev_vertical_bound = elev_door_info
        .as_ref()
        .is_some_and(|(_, _, locked, closed, vertical)| *locked && *closed && *vertical);
    let elev_opened_on_interact = probe_doors
        .door_by_tag(DOOR_TAG_FLYNT_ELEVATOR)
        .is_some_and(|d| !d.is_locked() && d.phase.is_open_or_opening());

    inv.record(
        "Phase 6 (Flynt Lift)",
        "Flynt elevator lever cooked anchor discovered & activates cleanly",
        lever_cooked.is_some() && lever_interact_ok,
        format!("lever_pos={lever_cooked:?}, activated={lever_interact_ok}"),
    );
    inv.record(
        "Phase 6 (Flynt Lift)",
        "Flynt elevator lever bound to vertical door & opens on interact",
        elev_vertical_bound && lever_interact_ok && elev_opened_on_interact,
        format!("door_init={elev_door_info:?}, opened_after_interact={elev_opened_on_interact}"),
    );

    // =========================================================================
    // PHASE 7: Ice_P (Three Horns - Divide) Transition Portal Discovered & Grounded
    // =========================================================================
    let ice_portal = portals_probe
        .portals()
        .iter()
        .find(|p| p.destination_map.eq_ignore_ascii_case("Ice_P"))
        .cloned();
    let (portal_grounded, portal_ss, portal_feet, portal_locked_pre, portal_travel_post) =
        if let Some(ref portal) = ice_portal {
            let p_pos = portal.position;
            let (g_ok, ss, p_mover) = probe_ground_walkable_at(&collision_probe, mover_params, p_pos);
            let p_feet = [
                p_mover.location[0] as f32,
                p_mover.location[1] as f32,
                (p_mover.location[2] - shape_half_height(p_mover.params.shape)) as f32,
            ];
            let pre_locked = probe_ctrl
                .interact(p_pos, [1.0, 0.0, 0.0], &mut probe_doors)
                .is_some_and(|out| out.kind == EarlyCampaignInteractKind::PortalLocked);

            // Advance the real story chain: fuse box -> Boom & Bewm -> Captain Flynt -> Ice_P!
            let _ = probe_ctrl.apply_weapon_damage_at(fuse_pos, 60.0, 500.0, &mut probe_doors);
            if let Some(boom_p) = probe_ctrl.actor_position("boom") {
                let _ = probe_ctrl.apply_weapon_damage_at(boom_p, 120.0, 99_999.0, &mut probe_doors);
            }
            if let Some(bewm_p) = probe_ctrl.actor_position("bewm") {
                let _ = probe_ctrl.apply_weapon_damage_at(bewm_p, 120.0, 99_999.0, &mut probe_doors);
            }
            if let Some(flynt_p) = probe_ctrl.actor_position("captain_flynt") {
                let _ =
                    probe_ctrl.apply_weapon_damage_at(flynt_p, 140.0, 99_999.0, &mut probe_doors);
            }
            let _ = probe_ctrl.step(0.05, p_pos, 0.0, &mut probe_doors);
            let post_travel = probe_ctrl
                .interact(p_pos, [1.0, 0.0, 0.0], &mut probe_doors)
                .is_some_and(|out| {
                    out.kind == EarlyCampaignInteractKind::ActivatedLevelTravel
                        && out
                            .level_travel
                            .as_ref()
                            .is_some_and(|t| t.destination_map.eq_ignore_ascii_case("Ice_P"))
                });
            (g_ok, ss, p_feet, pre_locked, post_travel)
        } else {
            (false, 0, [f32::NAN; 3], false, false)
        };

    inv.record(
        "Phase 7 (Ice_P Exit)",
        "Ice_P portal discovered, grounded & transitions cleanly",
        ice_portal.is_some()
            && portal_grounded
            && portal_ss == 0
            && portal_locked_pre
            && portal_travel_post,
        format!(
            "portal={:?}, grounded={portal_grounded}, start_solid={portal_ss}, feet={portal_feet:?}, locked_pre_flynt={portal_locked_pre}, travel_post_flynt={portal_travel_post}",
            ice_portal.as_ref().map(|p| (&p.id, &p.destination_map, p.position)),
        ),
    );

    inv.print_summary();

    let failed = inv.failed_rows();
    assert!(
        failed.is_empty(),
        "Southern Shelf E2E playthrough bot caught {} failed invariant(s): {:?}",
        failed.len(),
        failed
            .iter()
            .map(|r| format!("{} :: {} -> {}", r.phase, r.name, r.detail))
            .collect::<Vec<_>>()
    );
}
