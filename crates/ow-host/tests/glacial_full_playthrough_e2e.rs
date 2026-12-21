//! End-to-End Automated Playthrough Bot for Windshear Waste (`Glacial_P`), Frame 0 -> `BLINDSIDED`.
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Assembles a real `PlayWorld` matching `main.rs::assemble_windowed_play_session` against the
//! user's locally installed Borderlands 2 packages with ZERO hardcoded real map coordinates,
//! export indices, verbatim dialogue, or embedded game payloads (`AGENTS.md` Rule 1).
//!
//! Run manually with:
//! `cargo test -p ow-host --test glacial_full_playthrough_e2e -- --ignored --nocapture`

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use ow_assets::localization::GameTextCatalog;
use ow_core::num::sqrt_f64;
use ow_core::units::Rotator;
use ow_save::MissionSaveStatus;
use ow_save::campaign::FLAG_CLAPTRAP_EYE_RETURNED;

use ow_assets::movement::collide::Shape;
use ow_assets::story_cast::{StoryActorArchetype, StoryAnimRole};
use ow_host::doors::{
    Door, DoorPhase, DoorsState, StoryInteractableState, extract_generic_button_slots,
};
use ow_host::early_campaign::{
    BOSS_ID_KNUCKLE_DRAGGER, Chapter1RendezvousRole, CookedAiMoveNode,
    DOOR_TAG_GLACIAL_BACK_EXIT, DOOR_TAG_GLACIAL_COURTYARD_GATE, DOOR_TAG_GLACIAL_DOGGY_DOOR,
    DOOR_TAG_GLACIAL_FRONT_DOOR, INTERACTABLE_CLAPTRAP_EYE, INTERACTABLE_PISTOL_CABINET,
    MISSION_BLINDSIDED, MISSION_MY_FIRST_GUN, OpeningCinematicPhase,
    discover_cooked_chapter1_anchors, discover_cooked_chapter1_eye_rip_matinee,
    reconstruct_move_node_path,
};
use ow_host::fast_travel_station::{FastTravelStationsState, LevelTravelPortalSet};
use ow_host::frame::{direction_to_rotator, normalize_axis};
use ow_host::hud_movie::HudBootupModule;
use ow_host::interact::{
    LootContainerMeshHint, extract_map_loot_container_registry_from_packages,
};
use ow_host::inventory::InventoryState;
use ow_host::loadout::{
    BL2_STARTER_PISTOL_BALANCE, CampaignStartProfile, DEFAULT_LOADOUT_SEED, PlayLoadout,
    WeaponRegistryScope, WeaponRollSession,
};
use ow_host::loot::{LootWorldState, PERCHED_CONTAINER_REVEAL_FRACTION};
use ow_host::loot_meshes::load_container_socket_poses_for_cooked_dir;
use ow_host::material::MaterialLibrary;
use ow_host::movement::sanctuary;
use ow_host::nav::NavMap;
use ow_host::play::{
    PlayStats, PlayWorld, extract_cabinet_door_slots, extract_cabinet_item1_socket,
    populate_loadout_firing_profiles, step_seconds,
};
use ow_host::sim::{HostCommand, PlayActions, PlayInput, Simulation, Snapshot};
use ow_host::viewmodel::load_native_maya_arms;

const VO_EP1_FOLLOW_GO: &str = "Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap";
const VO_EP1_ANGEL_ECHO: &str = "Ak_Play_VO_Ep2_Pt1_01_echo_Angel";
const INTRO_CAMERA_MIN_FEET_CLEARANCE_UU: f64 = 36.0;
const CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC: f32 = 0.85;
const CLAPTRAP_DOOR_CROSS_RADIUS_UU: f64 = 110.0;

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
        eprintln!(" WINDSHEAR WASTE (Glacial_P) E2E PLAYTHROUGH INVARIANT TABLE");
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
                " [{status}] {:<24} | {:<42} | {}",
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
        if cooked.join("Glacial_Dynamic.upk").is_file() && cooked.join("Glacial_P.upk").is_file() {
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

fn shape_half_height(shape: Shape) -> f64 {
    match shape {
        Shape::Cylinder { half_height, .. } | Shape::Capsule { half_height, .. } => half_height,
        _ => 80.0,
    }
}

struct EscortMonitor {
    prev_ct_pos: [f32; 3],
    max_ct_step_uu: f64,
    front_door_phase_violation: Option<f32>,
    shelter_entry_max_step_uu: f64,
    in_shelter_entry_leg: bool,
    boss_hud_seen: bool,
}

impl EscortMonitor {
    fn new(ct_start: [f32; 3], boss_hud_seen: bool) -> Self {
        Self {
            prev_ct_pos: ct_start,
            max_ct_step_uu: 0.0,
            front_door_phase_violation: None,
            shelter_entry_max_step_uu: 0.0,
            in_shelter_entry_leg: false,
            boss_hud_seen,
        }
    }

    fn observe(&mut self, sim: &PlayWorld, snap: &Snapshot) -> bool {
        if snapshot_boss_hud(snap).is_some() {
            self.boss_hud_seen = true;
        }
        if let Some(ct) = sim.early_campaign().and_then(|ec| ec.actor_position("claptrap")) {
            let step_d = xy_dist(self.prev_ct_pos, ct);
            if step_d > self.max_ct_step_uu {
                self.max_ct_step_uu = step_d;
            }
            if self.in_shelter_entry_leg && step_d > self.shelter_entry_max_step_uu {
                self.shelter_entry_max_step_uu = step_d;
            }
            if let Some(door) = sim.doors().door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
                && let Some(bad_frac) = door_phasing_violation(self.prev_ct_pos, ct, door)
                && self.front_door_phase_violation.is_none()
            {
                self.front_door_phase_violation = Some(bad_frac);
            }
            self.prev_ct_pos = ct;
        }
        false
    }
}

struct BlindExitMonitor {
    prev_ct_pos: [f32; 3],
    phase_violation: Option<(&'static str, f32)>,
    opened_doors: BTreeSet<&'static str>,
}

impl BlindExitMonitor {
    fn new(ct_start: [f32; 3]) -> Self {
        Self {
            prev_ct_pos: ct_start,
            phase_violation: None,
            opened_doors: BTreeSet::new(),
        }
    }

    fn observe(&mut self, sim: &PlayWorld, _snap: &Snapshot) -> bool {
        if let Some(ct) = sim.early_campaign().and_then(|ec| ec.actor_position("claptrap")) {
            for tag in [
                DOOR_TAG_GLACIAL_DOGGY_DOOR,
                DOOR_TAG_GLACIAL_COURTYARD_GATE,
                DOOR_TAG_GLACIAL_BACK_EXIT,
            ] {
                if let Some(d) = sim.doors().door_by_tag(tag) {
                    if door_open_fraction(d) >= CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC {
                        self.opened_doors.insert(tag);
                    }
                    if let Some(bad_frac) = door_phasing_violation(self.prev_ct_pos, ct, d)
                        && self.phase_violation.is_none()
                    {
                        self.phase_violation = Some((tag, bad_frac));
                    }
                }
            }
            self.prev_ct_pos = ct;
        }
        false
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

fn is_finite_vec3(v: [f32; 3]) -> bool {
    v.iter().all(|c| c.is_finite())
}

/// Applies the exact ground-clearance clamp from `PlayDrawer::resolve_wake_camera_offset` to a
/// real decoded `ClaptrapIntro` `Camera` bone 6-DOF delta so Act 1 snow clearance can be verified
/// end-to-end against real `Glacial_Dynamic.upk` animation tracks.
fn compute_wake_camera_z(
    standing_eye_z: f32,
    feet_z: f32,
    eye_height_uu: f32,
    camera_bone_delta_z: f32,
) -> f32 {
    let effective_eye_height = if eye_height_uu.is_finite() && eye_height_uu > 0.0 {
        f64::from(eye_height_uu)
    } else {
        64.0
    };
    let eye_scale = (effective_eye_height / 64.0).clamp(0.5, 1.0);
    let half_height = f64::from(standing_eye_z) - f64::from(feet_z) - effective_eye_height;
    let max_safe_drop_z = (half_height + effective_eye_height - INTRO_CAMERA_MIN_FEET_CLEARANCE_UU)
        .max(0.0);
    let dz_local = (f64::from(camera_bone_delta_z) * eye_scale).max(-max_safe_drop_z);
    (f64::from(standing_eye_z) + dz_local) as f32
}

fn snap_to_navmesh(nav_map: &NavMap, p: [f32; 3]) -> Option<[f64; 3]> {
    let p64 = [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])];
    if let Some(placed) = nav_map.locate(p64, 34.0) {
        return Some([placed.on_floor[0], placed.on_floor[1], placed.on_floor[2] + 10.0]);
    }
    // Find nearest triangle centroid on any loaded GBXNavMesh within 800 uu.
    let mut best: Option<(f64, [f64; 3])> = None;
    for (_, mesh) in nav_map.meshes() {
        for poly in &mesh.polys {
            let (Some(a), Some(b), Some(c)) = (
                mesh.vertices.get(usize::from(poly.verts[0])),
                mesh.vertices.get(usize::from(poly.verts[1])),
                mesh.vertices.get(usize::from(poly.verts[2])),
            ) else {
                continue;
            };
            let cx = (f64::from(a[0]) + f64::from(b[0]) + f64::from(c[0])) / 3.0;
            let cy = (f64::from(a[1]) + f64::from(b[1]) + f64::from(c[1])) / 3.0;
            let cz = (f64::from(a[2]) + f64::from(b[2]) + f64::from(c[2])) / 3.0;
            let dx = cx - p64[0];
            let dy = cy - p64[1];
            let dz = (cz - p64[2]) * 1.5;
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2 < 800.0 * 800.0 && best.is_none_or(|(bd, _)| d2 < bd) {
                best = Some((d2, [cx, cy, cz + 10.0]));
            }
        }
    }
    best.map(|(_, pos)| pos)
}

struct Bot {
    sim: PlayWorld,
    nav_map: NavMap,
    dt: Duration,
    last_snap: Snapshot,
    total_ticks: u64,
}

impl Bot {
    fn new(sim: PlayWorld, nav_map: NavMap) -> Self {
        let dt = Duration::from_secs_f64(step_seconds());
        Self {
            sim,
            nav_map,
            dt,
            last_snap: Snapshot::default(),
            total_ticks: 0,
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
        self.last_snap = snap.clone();
        snap
    }

    fn step_idle(&mut self) -> Snapshot {
        self.step(PlayInput::default(), None)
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

    fn current_view_rot(&self) -> Rotator {
        self.sim.mover().view
    }

    /// Computes `(dyaw, dpitch)` in UE3 rotator units to turn from current view toward `target`.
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
        let cur = self.current_view_rot();
        let dyaw = normalize_axis(desired.yaw.wrapping_sub(cur.yaw));
        let target_pitch = if horizontal_only { 0 } else { desired.pitch };
        let dpitch = normalize_axis(target_pitch.wrapping_sub(cur.pitch));
        (dyaw, dpitch)
    }

    /// Smoothly aims directly at `target` using real `PlayInput` yaw/pitch turns.
    fn aim_at(&mut self, target: [f32; 3], ads: Option<bool>, max_ticks: usize) -> Snapshot {
        for _ in 0..max_ticks {
            let (dyaw, dpitch) = self.steering_turn_toward(target, false);
            let mut input = PlayInput::default();
            input.yaw = dyaw.clamp(-6000, 6000);
            input.pitch = dpitch.clamp(-4000, 4000);
            let act = ads.map(actions_ads);
            let snap = self.step(input, act);
            if dyaw.abs() <= 160 && dpitch.abs() <= 160 {
                return snap;
            }
        }
        self.last_snap.clone()
    }

    /// Walks the real mover along cooked `WillowAIMoveNode` waypoints toward `goal` using real
    /// steering (`PlayInput` yaw/pitch/forward/sprint + stuck recovery jump/strafe), ZERO teleport.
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
        // Prefer Gearbox's real cooked `GBXNavMesh` floor path (`NavMap::find_path`); fall back
        // to the cooked `WillowAIMoveNode` road graph if either endpoint sits off-navmesh.
        let nav_res = match (
            snap_to_navmesh(&self.nav_map, start_feet),
            snap_to_navmesh(&self.nav_map, goal),
        ) {
            (Some(s), Some(g)) => self.nav_map.find_path(s, g, 34.0),
            _ => Err(ow_host::nav::NavError::NoPath),
        };
        let used_navmesh = nav_res.is_ok();
        let mut waypoints: Vec<[f32; 3]> = if let Ok(nav_path) = nav_res
            && !nav_path.waypoints.is_empty()
        {
            nav_path
                .waypoints
                .into_iter()
                .map(|w| [w[0] as f32, w[1] as f32, w[2] as f32])
                .collect()
        } else {
            reconstruct_move_node_path(nodes, start_feet, goal)
        };
        if waypoints
            .last()
            .is_none_or(|&last| xy_dist(last, goal) > arrive_radius_uu * 0.5)
        {
            waypoints.push(goal);
        }
        // Drop initial waypoints already right on top of the player.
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
            // Advance waypoint index ONLY when we actually arrive near the current waypoint.
            while wp_idx + 1 < waypoints.len() {
                let d_cur = xy_dist(feet, waypoints[wp_idx]);
                if d_cur < 95.0 {
                    wp_idx += 1;
                    stuck_count = 0;
                    evade_ticks = 0;
                } else {
                    break;
                }
            }
            let target_wp = waypoints[wp_idx];
            let (raw_dyaw, dpitch) = self.steering_turn_toward(target_wp, true);

            // Detect movement snags (e.g. step lip, rock, railing, doorframe corner) and run a
            // progressive angular wall-avoidance maneuver instead of skipping corridor waypoints!
            if tick % 25 == 24 {
                let moved = xy_dist(feet, stuck_anchor);
                stuck_anchor = feet;
                if moved < 22.0 {
                    stuck_count += 1;
                    // Progressive deflection angles in UE3 rotator units (~182 ru/deg):
                    // +45°, -45°, +80°, -80°, +115°, -115°, +150° (backs out of corners/alcoves)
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

            // If an unlocked closed door blocks our path within 220 uu (e.g. Frostbite Crevasse
            // entrance gate `InterpActor_2`), aim at it and press `[E]` just like a player!
            if tick % 20 == 0 {
                let blocking_unlocked_door = self
                    .sim
                    .doors()
                    .doors()
                    .iter()
                    .find(|d| {
                        !d.is_locked()
                            && d.phase == DoorPhase::Closed
                            && d.collision_enabled
                            && xy_dist(feet, door_rest_center(d)) <= 220.0
                    })
                    .map(door_rest_center);
                if let Some(d_center) = blocking_unlocked_door {
                    let _ = self.aim_at(d_center, None, 25);
                    let _ = self.press_interact();
                    for _ in 0..45 {
                        let s = self.step_idle();
                        if on_tick(&self.sim, &s) {
                            return true;
                        }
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
            let snap = self.step(input, None);
            if on_tick(&self.sim, &snap) {
                return true;
            }
        }
        let reached = xy_dist(self.player_feet(), goal) <= arrive_radius_uu;
        if !reached {
            let feet = self.player_feet();
            eprintln!(
                "  [BOT-NAV] did not reach goal (navmesh={used_navmesh}): feet={:?}, goal={:?}, dist_xy={:?}, wp_idx={}/{}, active_wp={:?}, stuck_count={}",
                feet,
                goal,
                xy_dist(feet, goal),
                wp_idx,
                waypoints.len(),
                waypoints.get(wp_idx),
                stuck_count
            );
            for d in self.sim.doors().doors() {
                let c = door_rest_center(d);
                let dd = xy_dist(feet, c);
                if dd < 1_500.0 {
                    eprintln!(
                        "    [NEARBY-DOOR] path={}, tag={:?}, phase={:?}, locked={}, coll={}, dist={:?} uu, center={:?}",
                        d.path, d.story_tag, d.phase, d.is_locked(), d.collision_enabled, dd, c
                    );
                }
            }
        }
        reached
    }

    fn press_interact(&mut self) -> Snapshot {
        let s = self.step(PlayInput::default(), Some(actions_interact()));
        let _ = self.step_idle();
        s
    }
}

/// Checks whether `pos` has crossed onto the far side of `door` relative to `entry_side_ref`
/// (or entered within `CLAPTRAP_DOOR_CROSS_RADIUS_UU` of the door leaf center) while `open_frac < 0.85`.
fn door_phasing_violation(
    prev_pos: [f32; 3],
    curr_pos: [f32; 3],
    door: &Door,
) -> Option<f32> {
    let open_frac = door_open_fraction(door);
    if open_frac >= CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC {
        return None;
    }
    let center = door_rest_center(door);
    let d_prev = xy_dist(prev_pos, center);
    let d_curr = xy_dist(curr_pos, center);
    // Detect stepping straight into the closed door core (`< 55 uu` while moving inward).
    if d_curr < 55.0 && d_curr + 0.5 < d_prev && d_prev > 55.0 {
        return Some(open_frac);
    }
    // Also detect crossing the door's plane from > 75 uu on one side to > 75 uu on the opposite side.
    if d_prev <= CLAPTRAP_DOOR_CROSS_RADIUS_UU && d_curr <= CLAPTRAP_DOOR_CROSS_RADIUS_UU {
        let v1x = f64::from(prev_pos[0]) - f64::from(center[0]);
        let v1y = f64::from(prev_pos[1]) - f64::from(center[1]);
        let v2x = f64::from(curr_pos[0]) - f64::from(center[0]);
        let v2y = f64::from(curr_pos[1]) - f64::from(center[1]);
        let dot = v1x * v2x + v1y * v2y;
        if dot < -400.0 {
            return Some(open_frac);
        }
    }
    None
}

fn collect_map_package_paths(cooked: &Path, map_upk: Option<&Path>, scene: &ow_host::scene::Scene) -> Vec<PathBuf> {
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

fn snapshot_boss_hud(snap: &Snapshot) -> Option<&ow_host::hud_movie::BossEnemyHudState> {
    snap.hud.as_ref().and_then(|h| h.boss_enemy_hud.as_ref())
}

#[test]
#[ignore = "reads installed BL2 packages"]
fn glacial_full_playthrough_end_to_end_bot() {
    let Some(cooked) = discover_cooked_dir() else {
        eprintln!(
            "Skipping glacial_full_playthrough_end_to_end_bot: Borderlands 2 CookedPCConsole not found."
        );
        return;
    };

    let mut inv = InvariantTracker::default();

    // =========================================================================
    // 0. Assemble REAL PlayWorld matching `main.rs::assemble_windowed_play_session`
    // =========================================================================
    let (map_name, map_file) =
        sanctuary::resolve_map(&cooked, "Glacial_P").expect("resolve Glacial_P.upk");
    let mut loaded =
        sanctuary::load_for_play_at(&cooked, &map_name, map_file.as_deref())
            .expect("load Glacial_P scene and collision");

    let mut spawn_text = String::new();
    let mover = sanctuary::spawn(&loaded.scene, &loaded.collision.world, &mut spawn_text)
        .expect("spawn Maya mover on Glacial_P");
    let spawn_feet_uu = [
        mover.location[0] as f32,
        mover.location[1] as f32,
        (mover.location[2] - shape_half_height(mover.params.shape)) as f32,
    ];
    eprintln!(
        "Spawned Maya on {map_name}: feet=({:?}, {:?}, {:?}), yaw={}",
        spawn_feet_uu[0], spawn_feet_uu[1], spawn_feet_uu[2], mover.view.yaw
    );

    let doors = DoorsState::from_scene(&loaded.scene, &loaded.collision);
    let anchors = discover_cooked_chapter1_anchors(&loaded.scene);
    let eye_rip_matinee = discover_cooked_chapter1_eye_rip_matinee(&loaded.scene)
        .expect("InterpData_11 Eye-Rip Matinee must decode from Glacial_Dynamic");
    let move_nodes: Vec<CookedAiMoveNode> = anchors.move_nodes_slice().to_vec();

    let ridge1 = anchors
        .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge1)
        .expect("SnowfieldRidge1 cooked gate");
    let ridge2 = anchors
        .rendezvous_gate(Chapter1RendezvousRole::SnowfieldRidge2)
        .expect("SnowfieldRidge2 cooked gate");
    let signpost = anchors
        .rendezvous_gate(Chapter1RendezvousRole::Signpost)
        .expect("Signpost cooked gate");
    let front_door_gate = anchors
        .rendezvous_gate(Chapter1RendezvousRole::FrontDoor)
        .expect("FrontDoor cooked gate");
    let shelter_stage = anchors
        .rendezvous_gate(Chapter1RendezvousRole::ShelterStage)
        .expect("ShelterStage cooked gate");
    let eye_rip_origin_uu = eye_rip_matinee
        .claptrap_start_pos_uu()
        .unwrap_or(shelter_stage.claptrap_wait_node_uu);

    let map_wd2_pkg_paths =
        collect_map_package_paths(&cooked, map_file.as_deref(), &loaded.scene);
    let loot_containers =
        extract_map_loot_container_registry_from_packages(&cooked, &map_wd2_pkg_paths);
    let container_socket_poses =
        load_container_socket_poses_for_cooked_dir(&cooked, &map_wd2_pkg_paths);
    let text_catalog = GameTextCatalog::load_for_map(&cooked, &map_wd2_pkg_paths);
    let story_portals = LevelTravelPortalSet::from_scene_or_builtin(
        &loaded.scene,
        &loaded.defs,
        &map_name,
    );
    let fast_travel_stations = FastTravelStationsState::load_from_scene(
        &loaded.scene,
        &mut loaded.defs,
        &mut loaded.space,
    )
    .unwrap_or_else(|_| FastTravelStationsState::empty());
    let cabinet_door_slots = extract_cabinet_door_slots(&loaded.scene, Some(&loaded.collision));
    let cabinet_item1_socket = extract_cabinet_item1_socket(&loaded.scene);
    let generic_button_slots = extract_generic_button_slots(&loaded.scene);

    let campaign_profile = CampaignStartProfile::for_map(&map_name);
    let mut roll_session = WeaponRollSession::open(&cooked);
    let starter_bal = campaign_profile
        .starter_weapon_balances
        .first()
        .copied()
        .unwrap_or(BL2_STARTER_PISTOL_BALANCE);
    let starter_lvl = campaign_profile.level.clamp(1, 80);
    let starter_pistol_slot = roll_session
        .roll_balance_slot(starter_bal, starter_lvl, DEFAULT_LOADOUT_SEED)
        .or_else(|_| roll_session.roll_starter_pistol_slot(starter_lvl, DEFAULT_LOADOUT_SEED))
        .ok()
        .map(|slot| {
            let mut single = PlayLoadout::new(vec![slot]);
            populate_loadout_firing_profiles(
                &mut single,
                &cooked,
                WeaponRegistryScope::BaseStartupOnly,
                None,
            );
            single
                .slots
                .into_iter()
                .next()
                .expect("rolled starter pistol slot")
        });
    assert!(
        starter_pistol_slot.is_some(),
        "must roll cooked starter pistol slot from installed packages"
    );

    // Load real native Maya arms + cooked `Anim_Glacial.Anim_UnarmedHands.ClaptrapIntro` clip
    // BEFORE moving `loaded.collision.world` into `PlayWorld`, so we can sample real Act 1
    // camera bone clearance (`0..13 s`).
    let (nav_map, nav_problems) = NavMap::from_scene(&loaded.scene, &loaded.defs);
    eprintln!(
        "Loaded cooked GBXNavMesh for {map_name}: {} mesh(es), {} note(s)",
        nav_map.meshes().len(),
        nav_problems.len()
    );
    let mut mat_lib = MaterialLibrary::default();
    let _ = mat_lib.set_max_decode_mip_dim(Some(64));
    let mut native_arms = load_native_maya_arms(
        &cooked,
        &mut loaded.defs,
        &mut loaded.space,
        &loaded.scene,
        &mut mat_lib,
    )
    .ok()
    .map(|(arms, _)| arms);

    // Dynamically probe the cooked Cabinet -> KnuckleDragger move-node chain for any unmanaged
    // `Engine.InterpActor` blockade (e.g. a scripted boulder/barrier left permanently solid in
    // `CollisionWorld` because `DoorsState::from_scene` did not classify it as a dynamic blocker).
    let mut unmanaged_interp_blockers: Vec<String> = Vec::new();
    if let (Some(cab), Some(kd)) = (anchors.pistol_cabinet, anchors.knuckle_dragger) {
        let probe_path = reconstruct_move_node_path(&move_nodes, cab, kd);
        let probe_shape = Shape::Cylinder {
            radius: 30.0,
            half_height: 60.0,
        };
        let coll_labels = loaded.collision.source_labels(&loaded.scene);
        for w in probe_path.windows(2) {
            let a = [f64::from(w[0][0]), f64::from(w[0][1]), f64::from(w[0][2]) + 90.0];
            let b = [f64::from(w[1][0]), f64::from(w[1][1]), f64::from(w[1][2]) + 90.0];
            let hit = loaded.collision.world.trace(&probe_shape, a, b);
            if hit.blocked() {
                let lbl = hit
                    .brush
                    .and_then(|bi| loaded.collision.world.brushes().get(bi as usize))
                    .and_then(|br| coll_labels.get(br.source as usize))
                    .map(String::as_str)
                    .unwrap_or("<unknown>");
                let in_doors = doors.doors().iter().any(|d| lbl.contains(&d.path));
                let dx = b[0] - a[0];
                let dy = b[1] - a[1];
                let len = sqrt_f64(dx * dx + dy * dy).max(1.0);
                let (px, py) = (-dy / len, dx / len);
                let mut open_offsets = Vec::new();
                for off in [-1200.0_f64, -900.0, -600.0, -300.0, 300.0, 600.0, 900.0, 1200.0] {
                    let a2 = [a[0] + px * off, a[1] + py * off, a[2]];
                    let b2 = [b[0] + px * off, b[1] + py * off, b[2]];
                    if !loaded.collision.world.trace(&probe_shape, a2, b2).blocked() {
                        open_offsets.push(off as i32);
                    }
                }
                if lbl.contains("InterpActor_") && !in_doors && open_offsets.is_empty() {
                    unmanaged_interp_blockers.push(lbl.to_string());
                }
            }
        }
    }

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
        .with_cooked_chapter1_anchors(anchors.clone())
        .with_cooked_eye_rip_matinee(eye_rip_matinee.clone())
        .with_text_catalog(text_catalog)
        .with_cabinet_door_slots(cabinet_door_slots)
        .with_generic_button_slots(generic_button_slots)
        .with_starter_pistol_slot(starter_pistol_slot)
        .with_campaign_start_profile(&campaign_profile);
    if let Some((pos, rot)) = cabinet_item1_socket {
        sim = sim.with_cabinet_item1_socket(pos, rot);
    }

    let mut bot = Bot::new(sim, nav_map);

    // =========================================================================
    // PHASE 1: Act 1 & Act 2 Opening Invariants
    // =========================================================================
    let snap0 = bot.step_idle();
    let frame0_no_talk = !snap0
        .interact_prompt
        .as_deref()
        .is_some_and(|p| p.to_ascii_uppercase().contains("TALK"));
    inv.record(
        "Phase 1 (Opening)",
        "Frame 0 hud_booted=false, unarmed, no TALK",
        !snap0.hud_booted && frame0_no_talk && bot.sim.is_unarmed(),
        format!(
            "hud_booted={}, unarmed={}, prompt={:?}",
            snap0.hud_booted,
            bot.sim.is_unarmed(),
            snap0.interact_prompt
        ),
    );

    // Sample `ClaptrapIntro` camera clearance across Act 1 (`0..13 s`) and press `[E]` mid-Act 1
    // & mid-Act 2 while tracking all emitted opening VO events for duplicates.
    let mut seen_opening_vo_counts: BTreeMap<String, usize> = BTreeMap::new();
    let record_vo = |snap: &Snapshot, counts: &mut BTreeMap<String, usize>| {
        for req in &snap.story_dialog_requests {
            if let Some(ev) = req.event_name.as_ref() {
                *counts.entry(ev.clone()).or_insert(0) += 1;
            }
        }
    };
    record_vo(&snap0, &mut seen_opening_vo_counts);

    let mut min_cam_clearance_uu = f32::INFINITY;
    let mut cooked_intro_clip_checked = false;
    let mut act1_e_press_checked = false;
    let mut act1_e_press_safe = true;
    let mut act2_e_press_checked = false;
    let mut act2_e_press_safe = true;
    let mut handover_seen = false;
    let mut handover_ok = false;
    let mut handover_detail = String::from("not reached");
    let mut escort_start_tick: Option<u64> = None;
    let mut angel_delayed_behind_claptrap = false;
    let mut angel_appeared_after_delay = false;
    let mut boss_hud_ever_seen_before_crevasse = snapshot_boss_hud(&snap0).is_some();

    // Step through Act 1 (`30.0667 s`) + Act 2 (`27.1857 s`) + ~6 s post-escort-start (~64 s = 3840 ticks)
    for tick in 1..=4100u64 {
        let phase_before = bot
            .sim
            .early_campaign()
            .expect("early campaign active")
            .opening_phase();

        // Press [E] near Claptrap during Act 1 (~t=8s) and during Act 2 (~t=5s) to prove it
        // neither cancels the opening cinematic nor prematurely completes `follow_claptrap`.
        let press_e = match phase_before {
            OpeningCinematicPhase::Act1SnowWake { elapsed_sec }
                if !act1_e_press_checked && elapsed_sec >= 8.0 =>
            {
                act1_e_press_checked = true;
                true
            }
            OpeningCinematicPhase::Act2WelcomeEcho { elapsed_sec }
                if !act2_e_press_checked && elapsed_sec >= 5.0 =>
            {
                act2_e_press_checked = true;
                true
            }
            _ => false,
        };

        let snap = if press_e {
            bot.step(PlayInput::default(), Some(actions_interact()))
        } else {
            bot.step_idle()
        };
        record_vo(&snap, &mut seen_opening_vo_counts);

        if snapshot_boss_hud(&snap).is_some() {
            boss_hud_ever_seen_before_crevasse = true;
        }

        let ec = bot.sim.early_campaign().expect("early campaign active");
        let phase_after = ec.opening_phase();

        if press_e {
            let follow_done = ec.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap");
            match phase_before {
                OpeningCinematicPhase::Act1SnowWake { .. } => {
                    if !matches!(phase_after, OpeningCinematicPhase::Act1SnowWake { .. })
                        || follow_done
                    {
                        act1_e_press_safe = false;
                    }
                }
                OpeningCinematicPhase::Act2WelcomeEcho { .. } => {
                    if !matches!(phase_after, OpeningCinematicPhase::Act2WelcomeEcho { .. })
                        || follow_done
                    {
                        act2_e_press_safe = false;
                    }
                }
                OpeningCinematicPhase::Complete => {}
            }
        }

        // Sample Act 1 `ClaptrapIntro` camera clearance across `0..13 s`.
        if let OpeningCinematicPhase::Act1SnowWake { elapsed_sec } = phase_after
            && elapsed_sec <= 13.0
            && (tick % 15 == 0)
        {
            let feet_z = bot.player_feet()[2];
            if let Some(view) = snap.view {
                let raw_clearance = view.eye[2] - feet_z;
                if raw_clearance < min_cam_clearance_uu {
                    min_cam_clearance_uu = raw_clearance;
                }
                if let Some(arms) = native_arms.as_mut()
                    && arms.has_unarmed_intro_clip()
                {
                    arms.set_unarmed(true);
                    arms.sync_unarmed_intro_time(elapsed_sec);
                    if let Some((dpos, _)) = arms.active_intro_camera_delta_6dof() {
                        cooked_intro_clip_checked = true;
                        let clamped_eye_z = compute_wake_camera_z(
                            view.eye[2],
                            feet_z,
                            snap.down_camera.eye_height_uu as f32,
                            dpos[2],
                        );
                        let clearance = clamped_eye_z - feet_z;
                        if clearance < min_cam_clearance_uu {
                            min_cam_clearance_uu = clearance;
                        }
                    }
                }
            }
        }

        // Detect exact ECHO handover tick (`Act2 t ~ 14.8 s`).
        if !handover_seen && snap.hud_booted {
            handover_seen = true;
            let bootup_health = snap
                .hud_bootup
                .is_some_and(|b| b.active && b.module == HudBootupModule::Health);
            let dur_ok = (HudBootupModule::Health.duration_sec() - 16.0).abs() < 1e-4;
            let no_banner_collision =
                snap.world_discovery.is_none() && snap.mission_fanfare.is_none();
            handover_ok = bootup_health && dur_ok && no_banner_collision;
            handover_detail = format!(
                "phase={phase_after:?}, hud_bootup={:?}, health_dur={:?}, world_discovery_none={}, mission_fanfare_none={}",
                snap.hud_bootup.map(|b| (b.active, b.module)),
                HudBootupModule::Health.duration_sec(),
                snap.world_discovery.is_none(),
                snap.mission_fanfare.is_none()
            );
        }

        // Detect `begin_glacial_escort` tick when Act 2 finishes (`Complete`).
        if escort_start_tick.is_none()
            && matches!(phase_after, OpeningCinematicPhase::Complete)
        {
            escort_start_tick = Some(tick);
            // Angel's ECHO banner MUST wait behind Claptrap's `VO_EP1_FOLLOW_GO` (`delay_sec`).
            angel_delayed_behind_claptrap = snap.echo_caller.is_none();
        }
        if let Some(start_t) = escort_start_tick {
            if snap
                .echo_caller
                .as_ref()
                .is_some_and(|e| e.active && e.caller_name.eq_ignore_ascii_case("Angel"))
            {
                angel_appeared_after_delay = true;
                // Wait at least 1 tick after Angel appears so we've verified the transition,
                // then proceed into Phase 2!
                if tick >= start_t + 10 {
                    break;
                }
            }
            if tick > start_t + 420 {
                break;
            }
        }
    }

    inv.record(
        "Phase 1 (Opening)",
        "Act 1 camera clearance >= feet_z + 36 uu",
        min_cam_clearance_uu >= 35.99 && min_cam_clearance_uu.is_finite(),
        format!(
            "min_clearance={min_cam_clearance_uu:?} uu, cooked_intro_clip_sampled={cooked_intro_clip_checked}"
        ),
    );
    inv.record(
        "Phase 1 (Opening)",
        "[E] during Act 1 & Act 2 does not skip/complete",
        act1_e_press_checked && act1_e_press_safe && act2_e_press_checked && act2_e_press_safe,
        format!(
            "act1_checked={act1_e_press_checked} safe={act1_e_press_safe}, act2_checked={act2_e_press_checked} safe={act2_e_press_safe}"
        ),
    );
    inv.record(
        "Phase 1 (Opening)",
        "ECHO handover flips hud_booted + Health 16s + no collision",
        handover_seen && handover_ok,
        handover_detail,
    );
    let duplicate_vos: Vec<(String, usize)> = seen_opening_vo_counts
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(k, v)| (k.clone(), *v))
        .collect();
    inv.record(
        "Phase 1 (Opening)",
        "Zero duplicate opening VO events",
        duplicate_vos.is_empty() && seen_opening_vo_counts.contains_key(VO_EP1_FOLLOW_GO),
        format!(
            "unique_events={}, duplicates={duplicate_vos:?}",
            seen_opening_vo_counts.len()
        ),
    );
    inv.record(
        "Phase 1 (Opening)",
        "Angel ECHO waits behind VO_EP1_FOLLOW_GO then appears",
        escort_start_tick.is_some()
            && seen_opening_vo_counts.contains_key(VO_EP1_ANGEL_ECHO)
            && angel_delayed_behind_claptrap
            && angel_appeared_after_delay,
        format!(
            "delayed_on_start={angel_delayed_behind_claptrap}, appeared_after={angel_appeared_after_delay}"
        ),
    );

    // =========================================================================
    // PHASE 2: Cooked 5-Gate "Follow Claptrap" Escort (ZERO Teleport Bot!)
    // =========================================================================
    let front_door_locked_initial = bot
        .sim
        .doors()
        .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
        .is_some_and(|d| d.is_locked());

    // Stress Test 2a: Stay at spawn while Claptrap rolls ahead to SnowfieldRidge1;
    // verify separation exceeds 1,100 uu AND Claptrap reaches SnowfieldRidge1 wait node!
    let mut max_fall_behind_uu = 0.0_f64;
    for _ in 0..2400 {
        let snap = bot.step_idle();
        if snapshot_boss_hud(&snap).is_some() {
            boss_hud_ever_seen_before_crevasse = true;
        }
        let ec = bot.sim.early_campaign().unwrap();
        let ct = ec.actor_position("claptrap").expect("claptrap present");
        let sep = xy_dist(bot.player_feet(), ct);
        if sep > max_fall_behind_uu {
            max_fall_behind_uu = sep;
        }
        if xy_dist(ct, ridge1.claptrap_wait_node_uu) <= 80.0 {
            break;
        }
    }
    let ct_at_ridge1 = bot
        .sim
        .early_campaign()
        .unwrap()
        .actor_position("claptrap")
        .unwrap();
    let ridge1_ct_dist = xy_dist(ct_at_ridge1, ridge1.claptrap_wait_node_uu);
    inv.record(
        "Phase 2 (Escort)",
        "Fall behind > 1100 uu: Claptrap reaches wait node",
        max_fall_behind_uu > 1_100.0 && ridge1_ct_dist <= 160.0,
        format!(
            "max_separation={max_fall_behind_uu:?} uu, ct_dist_to_ridge1={ridge1_ct_dist:?} uu"
        ),
    );

    // Track Claptrap step sizes & closed-door phasing across all remaining escort legs.
    let mut escort_mon = EscortMonitor::new(ct_at_ridge1, boss_hud_ever_seen_before_crevasse);

    // Walk bot to SnowfieldRidge1, catch up to Claptrap, aim at Claptrap, verify NO `[E] TALK`
    // and pressing `[E]` does NOT complete `follow_claptrap`.
    let reached_ridge1 = bot.walk_to_with_observer(
        &move_nodes,
        ridge1.claptrap_wait_node_uu,
        140.0,
        true,
        2400,
        |sim, snap| escort_mon.observe(sim, snap),
    );
    let ct_pos_r1 = bot
        .sim
        .early_campaign()
        .unwrap()
        .actor_position("claptrap")
        .unwrap();
    let aim_r1 = bot.aim_at([ct_pos_r1[0], ct_pos_r1[1], ct_pos_r1[2] + 55.0], None, 30);
    let mid_road_no_talk_r1 = !aim_r1
        .interact_prompt
        .as_deref()
        .is_some_and(|p| p.to_ascii_uppercase().contains("TALK"));
    let _ = bot.press_interact();
    let mid_road_not_completed_r1 = !bot
        .sim
        .early_campaign()
        .unwrap()
        .has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
        && !bot.sim.early_campaign().unwrap().is_pistol_cabinet_unlocked();

    // Walk through Gate 2 (`SnowfieldRidge2`) & Gate 3 (`Signpost`), testing mid-road [E] at Signpost too.
    let reached_ridge2 = bot.walk_to_with_observer(
        &move_nodes,
        ridge2.claptrap_wait_node_uu,
        160.0,
        true,
        2400,
        |sim, snap| escort_mon.observe(sim, snap),
    );
    // Let Claptrap arrive near Ridge2 if he's still rolling
    for _ in 0..900 {
        let snap = bot.step_idle();
        escort_mon.observe(&bot.sim, &snap);
        let ct = bot.sim.early_campaign().unwrap().actor_position("claptrap").unwrap();
        if xy_dist(ct, ridge2.claptrap_wait_node_uu) > 250.0
            && xy_dist(ct, signpost.claptrap_wait_node_uu) < xy_dist(ct, ridge2.claptrap_wait_node_uu)
        {
            break;
        }
    }
    let reached_signpost = bot.walk_to_with_observer(
        &move_nodes,
        signpost.claptrap_wait_node_uu,
        180.0,
        true,
        2800,
        |sim, snap| escort_mon.observe(sim, snap),
    );
    // Wait briefly if Claptrap hasn't reached Signpost yet, then verify mid-road [E] stays blocked.
    for _ in 0..900 {
        let snap = bot.step_idle();
        escort_mon.observe(&bot.sim, &snap);
        let ct = bot.sim.early_campaign().unwrap().actor_position("claptrap").unwrap();
        if xy_dist(ct, signpost.claptrap_wait_node_uu) <= 260.0 {
            break;
        }
    }
    let ct_pos_sp = bot.sim.early_campaign().unwrap().actor_position("claptrap").unwrap();
    let aim_sp = bot.aim_at([ct_pos_sp[0], ct_pos_sp[1], ct_pos_sp[2] + 55.0], None, 30);
    let mid_road_no_talk_sp = !aim_sp
        .interact_prompt
        .as_deref()
        .is_some_and(|p| p.to_ascii_uppercase().contains("TALK"));
    let _ = bot.press_interact();
    let mid_road_not_completed_sp = !bot
        .sim
        .early_campaign()
        .unwrap()
        .has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap")
        && !bot.sim.early_campaign().unwrap().is_pistol_cabinet_unlocked();

    inv.record(
        "Phase 2 (Escort)",
        "Mid-road catch-up + [E]: no TALK, no premature complete",
        reached_ridge1
            && reached_ridge2
            && reached_signpost
            && mid_road_no_talk_r1
            && mid_road_not_completed_r1
            && mid_road_no_talk_sp
            && mid_road_not_completed_sp,
        format!(
            "gates=({reached_ridge1},{reached_ridge2},{reached_signpost}), no_talk=({mid_road_no_talk_r1},{mid_road_no_talk_sp}), not_done=({mid_road_not_completed_r1},{mid_road_not_completed_sp})"
        ),
    );

    // Verify Front Door is STILL locked before entering FrontDoor cooked trigger volume!
    let front_door_locked_before_trigger = bot
        .sim
        .doors()
        .door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR)
        .is_some_and(|d| d.is_locked());

    // Walk into FrontDoor cooked trigger volume -> wait for Claptrap to arrive, scan, unlock,
    // and open `DOOR_TAG_GLACIAL_FRONT_DOOR` (>= 0.85) without phasing through it!
    let reached_front_door = bot.walk_to_with_observer(
        &move_nodes,
        front_door_gate.trigger.center_uu(),
        180.0,
        true,
        3600,
        |sim, snap| escort_mon.observe(sim, snap),
    );
    let mut front_door_unlocked = false;
    let mut front_door_opened_85 = false;
    for _ in 0..2400 {
        let snap = bot.step_idle();
        escort_mon.observe(&bot.sim, &snap);
        if let Some(d) = bot.sim.doors().door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR) {
            if !d.is_locked() {
                front_door_unlocked = true;
            }
            if door_open_fraction(d) >= CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC {
                front_door_opened_85 = true;
                break;
            }
        }
    }

    inv.record(
        "Phase 2 (Escort)",
        "Front Door locked until trigger, opens >= 0.85, zero phasing",
        front_door_locked_initial
            && front_door_locked_before_trigger
            && reached_front_door
            && front_door_unlocked
            && front_door_opened_85
            && escort_mon.front_door_phase_violation.is_none(),
        format!(
            "locked_init={front_door_locked_initial}, locked_pre={front_door_locked_before_trigger}, reached={reached_front_door}, unlocked={front_door_unlocked}, open85={front_door_opened_85}, phase_violation={:?}",
            escort_mon.front_door_phase_violation
        ),
    );

    // Shelter entry leg: let Claptrap roll into Claptrap's Place igloo (`ShelterStage`) while
    // verifying zero teleportation (`step <= 1,950 uu`) and arrival inside igloo near `InterpData_11`.
    escort_mon.in_shelter_entry_leg = true;
    for _ in 0..2400 {
        let snap = bot.step_idle();
        escort_mon.observe(&bot.sim, &snap);
        let ct = bot.sim.early_campaign().unwrap().actor_position("claptrap").unwrap();
        if xy_dist(ct, shelter_stage.claptrap_wait_node_uu) <= 180.0 {
            break;
        }
    }
    boss_hud_ever_seen_before_crevasse = escort_mon.boss_hud_seen;
    let ct_at_shelter = bot
        .sim
        .early_campaign()
        .unwrap()
        .actor_position("claptrap")
        .unwrap();
    let ct_to_shelter_stage = xy_dist(ct_at_shelter, shelter_stage.claptrap_wait_node_uu);
    let ct_to_interp11 = xy_dist(ct_at_shelter, eye_rip_origin_uu);
    inv.record(
        "Phase 2 (Escort)",
        "Shelter entry wall-safe, zero >1950uu jump, inside igloo",
        escort_mon.max_ct_step_uu < 1_950.0
            && escort_mon.shelter_entry_max_step_uu < 1_950.0
            && ct_to_shelter_stage <= 320.0
            && ct_to_interp11 <= 650.0,
        format!(
            "max_ct_step={:?} uu, shelter_max_step={:?} uu, dist_stage={ct_to_shelter_stage:?} uu, dist_interp11={ct_to_interp11:?} uu",
            escort_mon.max_ct_step_uu, escort_mon.shelter_entry_max_step_uu
        ),
    );

    // =========================================================================
    // PHASE 3: Real Cooked `InterpData_11` Eye-Rip Cutscene Invariants
    // =========================================================================
    let cabinet_unlocked_before_cutscene = bot
        .sim
        .early_campaign()
        .unwrap()
        .is_pistol_cabinet_unlocked();

    // Steer player bot through the open Front Door into `ShelterStage` cooked trigger volume!
    if let Some(d) = bot.sim.doors().door_by_tag(DOOR_TAG_GLACIAL_FRONT_DOOR) {
        eprintln!(
            "  [DIAG Phase 3] FrontDoor phase={:?}, progress={:?}, locked={}, coll_enabled={}, player_feet={:?}, door_center={:?}, shelter_trigger={:?}",
            d.phase,
            d.progress,
            d.is_locked(),
            d.collision_enabled,
            bot.player_feet(),
            door_rest_center(d),
            shelter_stage.trigger.center_uu()
        );
    }
    let mut eye_rip_started = false;
    let reached_shelter = bot.walk_to_with_observer(
        &move_nodes,
        shelter_stage.trigger.center_uu(),
        220.0,
        true,
        3600,
        |sim, snap| {
            if snapshot_boss_hud(snap).is_some() {
                boss_hud_ever_seen_before_crevasse = true;
            }
            if sim
                .early_campaign()
                .is_some_and(|ec| ec.active_eye_rip_cutscene().is_some())
            {
                eye_rip_started = true;
                return true;
            }
            false
        },
    );
    if !eye_rip_started {
        for _ in 0..600 {
            let snap = bot.step_idle();
            if snapshot_boss_hud(&snap).is_some() {
                boss_hud_ever_seen_before_crevasse = true;
            }
            if bot
                .sim
                .early_campaign()
                .unwrap()
                .active_eye_rip_cutscene()
                .is_some()
            {
                eye_rip_started = true;
                break;
            }
        }
    }

    let mut saw_director_camera = false;
    let mut director_camera_groups: BTreeSet<String> = BTreeSet::new();
    let mut cutscene_boss_hud_none = true;
    let mut saw_matinee_kd_prop = false;
    let mut live_kd_hidden_during_cutscene = true;
    let mut kd_hostile_during_cutscene = false;
    let mut follow_stayed_incomplete_during_cutscene = true;
    let mut cabinet_stayed_locked_during_cutscene = !cabinet_unlocked_before_cutscene;
    let mut max_eye_rip_elapsed = 0.0_f32;

    if eye_rip_started {
        for _ in 0..2400 {
            let snap = bot.step_idle();
            let ec = bot.sim.early_campaign().unwrap();
            if let Some(cut) = ec.active_eye_rip_cutscene() {
                if cut.elapsed_sec > max_eye_rip_elapsed {
                    max_eye_rip_elapsed = cut.elapsed_sec;
                }
                if let Some(cam) = snap.matinee_director_camera.as_ref() {
                    saw_director_camera = true;
                    director_camera_groups.insert(cam.camera_group.clone());
                }
                if snapshot_boss_hud(&snap).is_some() {
                    cutscene_boss_hud_none = false;
                    boss_hud_ever_seen_before_crevasse = true;
                }
                if snap
                    .story_actors
                    .iter()
                    .any(|a| a.id == "eye_rip_knuckle_dragger_prop" && a.matinee_driven)
                {
                    saw_matinee_kd_prop = true;
                }
                if snap.story_actors.iter().any(|a| a.id == BOSS_ID_KNUCKLE_DRAGGER) {
                    live_kd_hidden_during_cutscene = false;
                }
                if ec
                    .minimap_actors()
                    .iter()
                    .any(|(_, hostile, id)| *hostile && id.contains("knuckle_dragger"))
                {
                    kd_hostile_during_cutscene = true;
                }
                if ec.has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap") {
                    follow_stayed_incomplete_during_cutscene = false;
                }
                if ec.is_pistol_cabinet_unlocked() {
                    cabinet_stayed_locked_during_cutscene = false;
                }
            } else {
                break;
            }
        }
    }

    let eye_rip_finished = bot
        .sim
        .early_campaign()
        .unwrap()
        .active_eye_rip_cutscene()
        .is_none();
    let follow_completed_after_cutscene = bot
        .sim
        .early_campaign()
        .unwrap()
        .has_completed_objective(MISSION_MY_FIRST_GUN, "follow_claptrap");
    let cabinet_unlocked_after_cutscene = bot
        .sim
        .early_campaign()
        .unwrap()
        .is_pistol_cabinet_unlocked();

    inv.record(
        "Phase 3 (Eye-Rip)",
        "InterpData_11 starts + emits 3 cooked director cameras",
        reached_shelter
            && eye_rip_started
            && saw_director_camera
            && director_camera_groups.len() >= 3,
        format!(
            "started={eye_rip_started}, cameras={director_camera_groups:?}, max_t={max_eye_rip_elapsed:?} s"
        ),
    );
    inv.record(
        "Phase 3 (Eye-Rip)",
        "boss_enemy_hud=None & non-hostile matinee KD prop",
        cutscene_boss_hud_none
            && !boss_hud_ever_seen_before_crevasse
            && saw_matinee_kd_prop
            && live_kd_hidden_during_cutscene
            && !kd_hostile_during_cutscene,
        format!(
            "boss_hud_none={cutscene_boss_hud_none}, pre_crevasse_none={}, matinee_prop={saw_matinee_kd_prop}, live_hidden={live_kd_hidden_during_cutscene}, hostile={kd_hostile_during_cutscene}",
            !boss_hud_ever_seen_before_crevasse
        ),
    );
    inv.record(
        "Phase 3 (Eye-Rip)",
        "follow_claptrap & cabinet unlock ONLY after cutscene ends",
        cabinet_stayed_locked_during_cutscene
            && follow_stayed_incomplete_during_cutscene
            && eye_rip_finished
            && follow_completed_after_cutscene
            && cabinet_unlocked_after_cutscene,
        format!(
            "locked_during={cabinet_stayed_locked_during_cutscene}, incomplete_during={follow_stayed_incomplete_during_cutscene}, done_after={follow_completed_after_cutscene}, unlocked_after={cabinet_unlocked_after_cutscene}"
        ),
    );

    // =========================================================================
    // PHASE 4: Cabinet `MY FIRST GUN` + Hyperion Ammo Crate 3D Tray Sockets
    // =========================================================================
    let cabinet_pos = bot
        .sim
        .early_campaign()
        .unwrap()
        .interactables()
        .get_by_id(INTERACTABLE_PISTOL_CABINET)
        .map(|it| it.position_uu)
        .or(anchors.pistol_cabinet)
        .expect("Ep1_WeaponLocker position must resolve dynamically");

    let reached_cabinet = bot.walk_to_with_observer(
        &move_nodes,
        cabinet_pos,
        125.0,
        true,
        2400,
        |_, _| false,
    );
    let _ = bot.aim_at([cabinet_pos[0], cabinet_pos[1], cabinet_pos[2] + 45.0], None, 40);
    let _ = bot.press_interact();
    // Step a few ticks so cabinet weapon grant & HUD sync settle.
    let mut after_cab_snap = bot.last_snap.clone();
    for _ in 0..15 {
        after_cab_snap = bot.step_idle();
    }
    let armed_after_cabinet = !bot.sim.is_unarmed() && after_cab_snap.loadout_hud.is_some();
    let my_first_gun_completed = bot
        .sim
        .early_campaign()
        .unwrap()
        .save_state()
        .mission_status(MISSION_MY_FIRST_GUN)
        == MissionSaveStatus::Completed;
    let blindsided_active = bot
        .sim
        .early_campaign()
        .unwrap()
        .save_state()
        .mission_status(MISSION_BLINDSIDED)
        == MissionSaveStatus::Active;

    inv.record(
        "Phase 4 (Cabinet+Loot)",
        "Ep1_WeaponLocker equips starter pistol & completes MY FIRST GUN",
        reached_cabinet && armed_after_cabinet && my_first_gun_completed && blindsided_active,
        format!(
            "reached={reached_cabinet}, armed={armed_after_cabinet}, my_first_gun_done={my_first_gun_completed}, blindsided_active={blindsided_active}, gun={:?}",
            after_cab_snap.loadout_hud.as_ref().map(|l| l.title.as_str())
        ),
    );

    // Note: Opening the cabinet starts Blind Claptrap's door-gated exit route!
    // Track Blind Claptrap's door clearance continuously while we also visit a nearby HyperionAmmo
    // container and then follow him into Frostbite Crevasse!
    let mut blind_mon = BlindExitMonitor::new(
        bot.sim
            .early_campaign()
            .unwrap()
            .actor_position("claptrap")
            .unwrap(),
    );

    // Dynamically discover the nearest closed `HyperionAmmo` container in `Glacial_P`!
    let player_now = bot.player_feet();
    let chosen_ammo = bot
        .sim
        .loot_containers()
        .containers()
        .iter()
        .filter(|c| c.is_closed() && c.mesh_hint == LootContainerMeshHint::HyperionAmmo)
        .min_by(|a, b| {
            xy_dist(player_now, a.pos)
                .partial_cmp(&xy_dist(player_now, b.pos))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|c| (c.id, c.pos, c.open_duration_s(), c.object_path.clone()));

    let (ammo_id, ammo_pos, ammo_dur_s, ammo_path) =
        chosen_ammo.expect("Glacial_P must contain at least one closed HyperionAmmo container");
    let ammo_dur_ok = ammo_dur_s > 1.5;

    let reached_ammo = bot.walk_to_with_observer(
        &move_nodes,
        ammo_pos,
        130.0,
        true,
        3600,
        |sim, snap| blind_mon.observe(sim, snap),
    );
    // Try aiming at crate center and pressing [E]; if slightly out of line/range, step slightly closer.
    let mut ammo_opened = false;
    for attempt in 0..5 {
        let aim_z_off = 30.0 + (attempt as f32) * 8.0;
        let _ = bot.aim_at([ammo_pos[0], ammo_pos[1], ammo_pos[2] + aim_z_off], None, 35);
        let snap = bot.press_interact();
        blind_mon.observe(&bot.sim, &snap);
        if bot
            .sim
            .loot_containers()
            .get(ammo_id)
            .is_some_and(|c| !c.is_closed())
        {
            ammo_opened = true;
            break;
        }
        // Step closer if needed
        let _ = bot.walk_to_with_observer(
            &move_nodes,
            ammo_pos,
            95.0,
            false,
            180,
            |sim, snap| blind_mon.observe(sim, snap),
        );
    }

    // Check perched pickups at `open_fraction < 0.45` (after ~0.40 s = 24 ticks -> frac ~0.245).
    for _ in 0..22 {
        let s = bot.step_idle();
        blind_mon.observe(&bot.sim, &s);
    }
    let early_frac = bot
        .sim
        .loot_containers()
        .linear_open_fraction_at(ammo_id, bot.last_snap.sim_time.as_secs_f64());
    let bound_pickups_early: Vec<(bool, bool)> = bot
        .sim
        .loot()
        .pickups()
        .iter()
        .filter(|p| p.container_socket.as_ref().is_some_and(|(cid, _)| *cid == ammo_id))
        .map(|p| (p.suppress_beam, p.non_interactive))
        .collect();
    let early_hidden_ok = !bound_pickups_early.is_empty()
        && early_frac < PERCHED_CONTAINER_REVEAL_FRACTION
        && bound_pickups_early
            .iter()
            .all(|&(sup, non_int)| sup && non_int);

    // Step past full 1.6333 s open duration (~100 more ticks -> total > 2.0 s; open_fraction == 1.0).
    for _ in 0..105 {
        let s = bot.step_idle();
        blind_mon.observe(&bot.sim, &s);
    }
    let final_frac = bot
        .sim
        .loot_containers()
        .linear_open_fraction_at(ammo_id, bot.last_snap.sim_time.as_secs_f64());
    let bound_pickups_final: Vec<([f32; 3], bool, bool)> = bot
        .sim
        .loot()
        .pickups()
        .iter()
        .filter(|p| p.container_socket.as_ref().is_some_and(|(cid, _)| *cid == ammo_id))
        .map(|p| (p.position, p.suppress_beam, p.non_interactive))
        .collect();
    let mut max_span_xy = 0.0_f64;
    let mut min_z_above_base = f32::INFINITY;
    for i in 0..bound_pickups_final.len() {
        let dz = bound_pickups_final[i].0[2] - ammo_pos[2];
        if dz < min_z_above_base {
            min_z_above_base = dz;
        }
        for j in (i + 1)..bound_pickups_final.len() {
            let d = xy_dist(bound_pickups_final[i].0, bound_pickups_final[j].0);
            if d > max_span_xy {
                max_span_xy = d;
            }
        }
    }
    let final_revealed_ok = !bound_pickups_final.is_empty()
        && final_frac >= 0.999
        && bound_pickups_final
            .iter()
            .all(|&(_, sup, non_int)| !sup && !non_int)
        && max_span_xy > 60.0
        && min_z_above_base > 45.0;

    inv.record(
        "Phase 4 (Cabinet+Loot)",
        "HyperionAmmo open_duration > 1.5s & hidden < 0.45",
        ammo_opened && ammo_dur_ok && early_hidden_ok,
        format!(
            "id={ammo_id} ({ammo_path}), reached={reached_ammo}, dur={ammo_dur_s:?}s, opened={ammo_opened}, early_frac={early_frac:?}, perched_count={}",
            bound_pickups_early.len()
        ),
    );
    inv.record(
        "Phase 4 (Cabinet+Loot)",
        "HyperionAmmo open=1.0: tray span > 60uu & z > base+45uu",
        final_revealed_ok,
        format!(
            "final_frac={final_frac:?}, count={}, span_xy={max_span_xy:?} uu, min_dz={min_z_above_base:?} uu",
            bound_pickups_final.len()
        ),
    );

    // =========================================================================
    // PHASE 5: Gunplay (ADS, Reload, Blind Exit Doors, & Frostbite Crevasse Combat)
    // =========================================================================

    // 5a. ADS Straightness, LightBullet Fire (ZERO 75 uu ShotVfxEvent stub!), & Reload
    let clip_before_ads = bot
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

    let mut ads_blend_reached = 0.0_f32;
    let mut ads_nan_free = true;
    for _ in 0..35 {
        let s = bot.step(PlayInput::default(), Some(actions_ads(true)));
        blind_mon.observe(&bot.sim, &s);
        if s.active_ads_blend > ads_blend_reached {
            ads_blend_reached = s.active_ads_blend;
        }
        if !s.active_ads_blend.is_finite()
            || !is_finite_vec3(s.weapon_feel_offset.0)
            || !is_finite_vec3(s.weapon_feel_offset.1)
            || s.view.is_some_and(|v| !is_finite_vec3(v.eye))
        {
            ads_nan_free = false;
        }
    }
    // Fire one ADS LightBullet shot
    let mut fire_input = PlayInput::default();
    fire_input.fire = true;
    let ads_fire_snap = bot.step(fire_input, Some(actions_ads(true)));
    blind_mon.observe(&bot.sim, &ads_fire_snap);
    let mut zero_fake_shot_vfx_stub = ads_fire_snap.shot_vfx.is_empty();
    let clip_after_shot = ads_fire_snap
        .loadout_hud
        .as_ref()
        .and_then(|l| l.ammo_in_clip)
        .unwrap_or(clip_before_ads);
    let mag_decremented = clip_after_shot < clip_before_ads;

    // Release ADS & reload -> verify reload restores magazine cleanly
    let _ = bot.step(
        PlayInput::default(),
        Some(actions_reload_and_ads(true, Some(false))),
    );
    let mut reload_completed = false;
    for _ in 0..240 {
        let s = bot.step_idle();
        blind_mon.observe(&bot.sim, &s);
        if let Some(lh) = s.loadout_hud.as_ref()
            && !lh.reloading
            && lh.ammo_in_clip == Some(clip_size)
        {
            reload_completed = true;
            break;
        }
    }
    inv.record(
        "Phase 5 (Combat)",
        "ADS blend -> 1.0, NaN-free, LightBullet no stub, reload",
        ads_blend_reached >= 0.95
            && ads_nan_free
            && zero_fake_shot_vfx_stub
            && mag_decremented
            && reload_completed,
        format!(
            "ads_blend={ads_blend_reached:?}, nan_free={ads_nan_free}, no_stub={zero_fake_shot_vfx_stub}, clip={clip_before_ads}->{clip_after_shot}->{clip_size}, reloaded={reload_completed}"
        ),
    );

    // 5b. Follow Blind Claptrap through his door-gated exit (DoggyDoor / CourtyardGate -> BackExit)
    for _ in 0..3600 {
        let s = bot.step_idle();
        blind_mon.observe(&bot.sim, &s);
        let back_open = bot
            .sim
            .doors()
            .door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT)
            .is_none_or(|d| door_open_fraction(d) >= CLAPTRAP_DOOR_CLEARANCE_OPEN_FRAC);
        let has_hostiles = !bot
            .sim
            .early_campaign()
            .unwrap()
            .minimap_actors()
            .iter()
            .filter(|(_, hostile, _)| *hostile)
            .collect::<Vec<_>>()
            .is_empty();
        if back_open && has_hostiles {
            break;
        }
    }
    inv.record(
        "Phase 5 (Combat)",
        "Blind Claptrap door-gated exit >= 0.85, zero phasing",
        blind_mon.phase_violation.is_none()
            && blind_mon.opened_doors.contains(DOOR_TAG_GLACIAL_BACK_EXIT),
        format!(
            "opened_doors={:?}, phase_violation={:?}",
            blind_mon.opened_doors, blind_mon.phase_violation
        ),
    );
    inv.record(
        "Phase 5 (Combat)",
        "Zero unmanaged InterpActor blockade on Frostbite Crevasse road",
        unmanaged_interp_blockers.is_empty(),
        format!("blockers={unmanaged_interp_blockers:?}"),
    );

    // Walk player bot through CourtyardGate & BackExit into Frostbite Crevasse!
    let back_exit_pos = bot
        .sim
        .doors()
        .door_by_tag(DOOR_TAG_GLACIAL_BACK_EXIT)
        .map(door_rest_center);
    if let Some(be_pos) = back_exit_pos {
        let _ = bot.walk_to_with_observer(
            &move_nodes,
            be_pos,
            160.0,
            true,
            3600,
            |sim, snap| blind_mon.observe(sim, snap),
        );
    }

    // 5c. Frostbite Crevasse Combat: Aim & shoot real `LightBullet` rounds at Bullymongs & Knuckle Dragger
    //     inside the ONE unified `WorldEncounterDirector` (ZERO duplicates in `snap.story_actors`!).
    let live_crevasse_hostiles =
        |sim: &PlayWorld, snap: &Snapshot| -> Vec<(String, StoryActorArchetype, [f32; 3])> {
            assert!(
                !snap.story_actors.iter().any(|a| {
                    a.visible
                        && a.anim_role != StoryAnimRole::Death
                        && !a.matinee_driven
                        && matches!(
                            a.archetype,
                            StoryActorArchetype::BullymongMonglet
                                | StoryActorArchetype::BullymongAdult
                                | StoryActorArchetype::BossKnuckleDragger
                        )
                }),
                "hostile Bullymongs & Knuckle Dragger must live exclusively in WorldEncounterDirector, not story_actors"
            );
            let Some(dir) = sim.world_encounters() else {
                return Vec::new();
            };
            dir.enemies()
                .values()
                .filter(|e| {
                    e.is_alive()
                        && matches!(
                            e.archetype,
                            ow_host::ai::WorldEnemyKind::BullymongMonglet
                                | ow_host::ai::WorldEnemyKind::BullymongAdult
                                | ow_host::ai::WorldEnemyKind::BossKnuckleDragger
                        )
                })
                .map(|e| {
                    let id = e
                        .boss_id
                        .clone()
                        .or_else(|| e.scripted_id.clone())
                        .unwrap_or_else(|| format!("world_enemy_{}", e.entity_id));
                    let arch = match e.archetype {
                        ow_host::ai::WorldEnemyKind::BossKnuckleDragger => {
                            StoryActorArchetype::BossKnuckleDragger
                        }
                        ow_host::ai::WorldEnemyKind::BullymongAdult => {
                            StoryActorArchetype::BullymongAdult
                        }
                        _ => StoryActorArchetype::BullymongMonglet,
                    };
                    let (_, hh) = e.collision_cylinder_uu();
                    let feet = [
                        e.location[0] as f32,
                        e.location[1] as f32,
                        (e.location[2] - hh) as f32,
                    ];
                    (id, arch, feet)
                })
                .collect()
        };

    let mut saw_crevasse_boss_hud = false;
    let mut saw_enemy_damaged = false;
    let mut saw_floating_damage = false;
    let mut enemies_engaged: BTreeSet<String> = BTreeSet::new();
    let mut shots_fired_in_combat = 0usize;

    // Combat loop: navigate toward the nearest live hostile, stop immediately if ANY hostile enters
    // engagement range (`<= 700 uu`), wait out any boss intro splash card, then aim & fire real
    // `LightBullet` rounds until every Bullymong and Knuckle Dragger is defeated!
    let mut no_progress_rounds = 0usize;
    let mut prev_round_feet = bot.player_feet();
    let mut prev_hits = 0usize;
    for combat_round in 0..40 {
        let hostiles = live_crevasse_hostiles(&bot.sim, &bot.last_snap);
        if hostiles.is_empty() {
            break;
        }
        let cur_hits = bot.sim.projectile_damage_log().len();
        if combat_round > 0 && xy_dist(bot.player_feet(), prev_round_feet) < 250.0 && cur_hits == prev_hits {
            no_progress_rounds += 1;
            if no_progress_rounds >= 2 {
                break;
            }
        } else {
            no_progress_rounds = 0;
        }
        prev_round_feet = bot.player_feet();
        prev_hits = cur_hits;

        // Always engage the NEAREST live hostile so we never ignore an aggroed Bullymong!
        let p_feet = bot.player_feet();
        let (target_id, _target_arch, target_pos) = hostiles
            .iter()
            .min_by(|(_, _, pa), (_, _, pb)| {
                xy_dist(p_feet, *pa)
                    .partial_cmp(&xy_dist(p_feet, *pb))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap()
            .clone();
        enemies_engaged.insert(target_id.clone());

        // Walk toward the nearest hostile until ANY hostile is within clean firing range (`<= 680 uu`).
        if xy_dist(p_feet, target_pos) > 680.0 {
            let _ = bot.walk_to_with_observer(
                &move_nodes,
                target_pos,
                620.0,
                true,
                3600,
                |sim, snap| {
                    if snapshot_boss_hud(snap).is_some() {
                        saw_crevasse_boss_hud = true;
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
                    live_crevasse_hostiles(sim, snap)
                        .iter()
                        .any(|(_, _, pos)| xy_dist(f, *pos) <= 680.0)
                },
            );
        }

        // Wait out any boss intro splash card freeze (`boss_intro_card`) if active.
        for _ in 0..420 {
            if bot.last_snap.boss_intro_card.is_none() {
                break;
            }
            let s = bot.step_idle();
            if snapshot_boss_hud(&s).is_some() {
                saw_crevasse_boss_hud = true;
            }
        }

        // Re-pick the closest live hostile right now (a closer Bullymong may have rushed in!).
        let cur_hostiles = live_crevasse_hostiles(&bot.sim, &bot.last_snap);
        let p_now = bot.player_feet();
        let Some((active_id, active_arch, _)) = cur_hostiles
            .iter()
            .min_by(|(_, _, pa), (_, _, pb)| {
                xy_dist(p_now, *pa)
                    .partial_cmp(&xy_dist(p_now, *pb))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .cloned()
        else {
            break;
        };
        enemies_engaged.insert(active_id.clone());

        let hits_before_burst = bot.sim.projectile_damage_log().len();
        let aim_z_offset = if active_arch == StoryActorArchetype::BossKnuckleDragger {
            95.0
        } else {
            50.0
        };
        for burst_tick in 0..240 {
            let live_pos = live_crevasse_hostiles(&bot.sim, &bot.last_snap)
                .into_iter()
                .find(|(id, _, _)| *id == active_id)
                .map(|(_, _, pos)| pos);
            let Some(live_pos) = live_pos else {
                break;
            };

            let d_xy = xy_dist(bot.player_feet(), live_pos);
            if d_xy > 1_100.0 {
                break;
            }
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

            let aim_pt = [live_pos[0], live_pos[1], live_pos[2] + aim_z_offset];
            let (dyaw, dpitch) = bot.steering_turn_toward(aim_pt, false);
            let aimed = dyaw.abs() <= 450 && dpitch.abs() <= 450;
            // Pulse trigger every 4 ticks for semi-auto pistols while holding ADS!
            let pull_trigger = aimed && !is_reloading && !need_reload && (burst_tick % 4 == 0);
            let step_back = d_xy < 240.0;
            let step_fwd = d_xy > 750.0;

            let mut input = PlayInput::default();
            input.forward = step_fwd;
            input.back = step_back;
            input.fire = pull_trigger;
            input.yaw = dyaw.clamp(-5000, 5000);
            input.pitch = dpitch.clamp(-3500, 3500);
            let act = actions_reload_and_ads(need_reload, Some(!is_reloading));
            let snap = bot.step(input, Some(act));
            if pull_trigger {
                shots_fired_in_combat += 1;
                if !snap.shot_vfx.is_empty() {
                    zero_fake_shot_vfx_stub = false;
                }
            }
            if snapshot_boss_hud(&snap).is_some() {
                saw_crevasse_boss_hud = true;
            }
            if !snap.floating_damage.is_empty() {
                saw_floating_damage = true;
            }
            if snap.enemy_health_bars.iter().any(|b| b.health_frac < 0.999)
                || snapshot_boss_hud(&snap).is_some_and(|b| b.health_frac < 0.999)
            {
                saw_enemy_damaged = true;
            }
        }

        // If a full burst registered zero hits (e.g. terrain lip/rock blocking LOS), reposition laterally
        // toward a clearer angle for 40 ticks before re-engaging!
        if bot.sim.projectile_damage_log().len() == hits_before_burst {
            let strafe_right = (combat_round % 2) == 0;
            for _ in 0..40 {
                let mut strafe_in = PlayInput::default();
                strafe_in.right = strafe_right;
                strafe_in.left = !strafe_right;
                strafe_in.forward = true;
                let s = bot.step(strafe_in, Some(actions_ads(false)));
                if snapshot_boss_hud(&s).is_some() {
                    saw_crevasse_boss_hud = true;
                }
            }
        }
    }
    // Release ADS after combat
    let _ = bot.step(PlayInput::default(), Some(actions_ads(false)));

    let remaining_hostiles: Vec<String> = live_crevasse_hostiles(&bot.sim, &bot.last_snap)
        .into_iter()
        .map(|(id, _, _)| id)
        .collect();
    let kd_defeated = !remaining_hostiles
        .iter()
        .any(|id| id == BOSS_ID_KNUCKLE_DRAGGER);
    let projectile_hits = bot.sim.projectile_damage_log().len();
    let combat_kills = stats.borrow().combat_kills;

    inv.record(
        "Phase 5 (Combat)",
        "Frostbite Crevasse boss_enemy_hud appears HERE (not earlier)",
        saw_crevasse_boss_hud && !boss_hud_ever_seen_before_crevasse,
        format!(
            "seen_in_crevasse={saw_crevasse_boss_hud}, seen_earlier={boss_hud_ever_seen_before_crevasse}"
        ),
    );
    inv.record(
        "Phase 5 (Combat)",
        "Real LightBullet hits damage & kill Bullymongs + Knuckle Dragger",
        projectile_hits > 0
            && (saw_enemy_damaged || saw_floating_damage)
            && zero_fake_shot_vfx_stub
            && kd_defeated
            && remaining_hostiles.is_empty()
            && combat_kills >= 1,
        format!(
            "shots={shots_fired_in_combat}, proj_hits={projectile_hits}, kills={combat_kills}, engaged={enemies_engaged:?}, remaining={remaining_hostiles:?}, no_stub={zero_fake_shot_vfx_stub}, player_feet={:?}",
            bot.player_feet()
        ),
    );

    // 5d. Pick up Claptrap's dropped eye (`INTERACTABLE_CLAPTRAP_EYE`) if present, then walk back
    //     to Claptrap -> verify `[E] Return Claptrap's Eye` prompt appears -> interact -> `BLINDSIDED` complete!
    let mut eye_collected = false;
    if let Some(eye_pos) = bot
        .sim
        .early_campaign()
        .unwrap()
        .interactables()
        .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
        .filter(|it| it.state == StoryInteractableState::Ready)
        .map(|it| it.position_uu)
    {
        let reached_eye =
            bot.walk_to_with_observer(&move_nodes, eye_pos, 110.0, true, 3600, |_, _| false);
        for attempt in 0..10 {
            let aim_eye_snap = bot.aim_at(eye_pos, None, 30);
            let _ = bot.press_interact();
            let _after_eye = bot.step_idle();
            let collected_now = bot
                .sim
                .early_campaign()
                .unwrap()
                .interactables()
                .get_by_id(INTERACTABLE_CLAPTRAP_EYE)
                .is_some_and(|it| it.state == StoryInteractableState::Collected);
            if collected_now {
                eye_collected = true;
                println!(
                    "  [DIAG Phase 5d] picked up Claptrap's Eye on attempt {} (reached_eye={reached_eye}, prompt={:?}, player={:?})",
                    attempt + 1,
                    aim_eye_snap.interact_prompt,
                    bot.player_feet()
                );
                break;
            }
        }
        if !eye_collected {
            println!(
                "  [DIAG Phase 5d] FAILED to collect Claptrap's Eye! reached_eye={reached_eye}, eye_pos={eye_pos:?}, player={:?}, last_prompt={:?}",
                bot.player_feet(),
                bot.last_snap.interact_prompt
            );
        }
    }

    let ct_return_pos = bot
        .sim
        .early_campaign()
        .unwrap()
        .actor_position("claptrap")
        .expect("Claptrap present for eye return");
    println!(
        "  [DIAG Phase 5d] walking to Claptrap for eye turn-in: eye_collected={eye_collected}, ct_return_pos={ct_return_pos:?}, player={:?}",
        bot.player_feet()
    );
    let reached_ct_return = bot.walk_to_with_observer(
        &move_nodes,
        ct_return_pos,
        130.0,
        true,
        4200,
        |_, _| false,
    );
    let ct_final_pos = bot
        .sim
        .early_campaign()
        .unwrap()
        .actor_position("claptrap")
        .unwrap();
    let aim_ct_snap = bot.aim_at(
        [ct_final_pos[0], ct_final_pos[1], ct_final_pos[2] + 55.0],
        None,
        40,
    );
    let saw_return_eye_prompt = aim_ct_snap
        .interact_prompt
        .as_deref()
        .is_some_and(|p| p.contains("Return Claptrap's Eye"));
    let _ = bot.press_interact();
    let final_snap = bot.step_idle();

    let ec_final = bot.sim.early_campaign().unwrap();
    let blindsided_completed =
        ec_final.save_state().mission_status(MISSION_BLINDSIDED) == MissionSaveStatus::Completed;
    let eye_returned_flag = ec_final.save_state().has_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
    // In real BL2 (fixed in W6-10), handing Claptrap his ripped-out eye on Glacial_P completes
    // BLINDSIDED while keeping him blind across the barge into SouthernShelf_P until Sir Hammerlock
    // repairs his eye in Liar's Berg.
    let claptrap_stays_blind = final_snap.claptrap_blinded && ec_final.is_claptrap_blinded();

    inv.record(
        "Phase 5 (Turn-In)",
        "[E] Return Claptrap's Eye completes BLINDSIDED & keeps Claptrap blind until Hammerlock",
        reached_ct_return
            && saw_return_eye_prompt
            && blindsided_completed
            && eye_returned_flag
            && claptrap_stays_blind,
        format!(
            "reached_ct={reached_ct_return}, prompt={:?}, blindsided_done={blindsided_completed}, eye_flag={eye_returned_flag}, still_blind={claptrap_stays_blind}, dist_ct={:?} uu",
            aim_ct_snap.interact_prompt,
            dist_3d(bot.player_feet(), ct_final_pos)
        ),
    );

    inv.print_summary();

    let failed = inv.failed_rows();
    assert!(
        failed.is_empty(),
        "Windshear Waste E2E playthrough bot caught {} failed invariant(s): {:?}",
        failed.len(),
        failed
            .iter()
            .map(|r| format!("{} :: {} -> {}", r.phase, r.name, r.detail))
            .collect::<Vec<_>>()
    );
}
