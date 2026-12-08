//! Owner: lane I1 (`lane/i1-sanctuary-doors`). Interactive Sanctuary door controller: discovers door
//! `Engine.InterpActor` placements from a loaded [`Scene`], tracks animated open/close state with smoothstep
//! easing, resolves player aim prompts within `PLAYER_INTERACTION_DISTANCE` (`350 uu`), emits per-frame GPU
//! placement transform updates and collision source toggles, and surfaces audio cues for Track 2.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision:
//! `docs/decisions/2026-12/2026-12-08-11-sanctuary-interactive-doors.md`.
//!
//! **UNVERIFIED host stand-in.** Door classification heuristics, swing/slide travel extents derived from local
//! mesh bounds, travel duration (`0.85 s`), collision toggle threshold (`0.35`), and aim-cone tolerance are
//! clean-room host stand-ins (the game drives doors through Kismet/Matinee `SeqAct_Interp` / `InterpTrackMove`
//! tracks and `WillowInteractiveObject` links); every heuristic rule here remains **UNVERIFIED** in the running
//! game.

use ow_assets::movement::collide::{CollisionWorld, Shape};
use ow_assets::movement::geom::V3;
use ow_assets::movement::level::LevelCollision;
use ow_assets::scene::{ExportKey, MeshStatus, Placement, Scene};
use ow_core::num::{cos_f64, sin_f64, sqrt_f64};
use ow_core::units::Rotator;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;

use crate::draw::world_affine;
use crate::frame::{Affine, ToEngine, rotator_axes};

/// Maximum interaction distance (uu), matching `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`).
pub const DOOR_INTERACT_DISTANCE: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Default open/close travel duration in seconds (**UNVERIFIED** host stand-in).
pub const DEFAULT_DOOR_TRAVEL_SECONDS: f32 = 0.85;

/// Normalized progress threshold above which a door's collision source is disabled (**UNVERIFIED** host stand-in).
pub const COLLISION_OPEN_THRESHOLD: f32 = 0.35;

/// Default hinged swing angle (90 degrees in radians; **UNVERIFIED** host stand-in).
pub const DEFAULT_HINGE_OPEN_RAD: f32 = std::f32::consts::FRAC_PI_2;

/// Minimum cosine between camera forward and vector to door bounds for cone fallback (~20 degrees; **UNVERIFIED**).
const AIM_CONE_COS_MIN: f64 = 0.94;

/// Padding (uu) applied around door world AABBs during aim ray tests so thin door leaves are easy to target.
const AIM_AABB_PAD: f64 = 10.0;

/// Maximum single world-space dimension (uu) for a candidate door (filters out giant sky/ship/bridge movers).
const MAX_DOOR_WORLD_EXTENT: f64 = 900.0;

/// Minimum largest world-space dimension (uu) for a candidate door (filters out tiny switches/bolts/handles).
const MIN_DOOR_WORLD_EXTENT: f64 = 40.0;

/// Motion model for an interactive door (**UNVERIFIED** host stand-in derived from local bounds and mesh name).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DoorMotion {
    /// Hinged rotation around `pivot_local` along unit local axis `axis_local` by `open_angle_rad`.
    Hinged {
        pivot_local: [f32; 3],
        axis_local: [f32; 3],
        open_angle_rad: f32,
    },
    /// Linear slide in local space by `delta_local` (vertical for shutters/garages/hatches, or lateral).
    Slide {
        delta_local: [f32; 3],
    },
}

/// Lifecycle phase of an interactive door.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DoorPhase {
    Closed,
    Opening(f32),
    Open,
    Closing(f32),
}

impl DoorPhase {
    /// True when the door is open or currently opening.
    pub fn is_open_or_opening(self) -> bool {
        matches!(self, DoorPhase::Open | DoorPhase::Opening(_))
    }

    /// True when the door is actively animating.
    pub fn is_moving(self) -> bool {
        matches!(self, DoorPhase::Opening(_) | DoorPhase::Closing(_))
    }
}

/// One-shot audio cue emitted when a door starts opening or closing (consumed by Track 2 Wwise playback).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DoorAudioCue {
    Open,
    Close,
}

/// Per-frame dynamic door update emitted across [`crate::sim::Snapshot`] to [`crate::render::SceneRenderer`]
/// and [`ow_assets::movement::collide::CollisionWorld`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DoorTransformUpdate {
    pub key: ExportKey,
    pub world_matrix: [[f32; 4]; 4],
    pub collision_source: Option<u32>,
    pub collision_enabled: bool,
}

/// One interactive door tracked by [`DoorsState`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Door {
    pub key: ExportKey,
    pub path: String,
    pub mesh: String,
    pub display_name: String,
    pub rest_affine: Affine,
    pub local_min: [f32; 3],
    pub local_max: [f32; 3],
    pub motion: DoorMotion,
    pub travel_seconds: f32,
    pub phase: DoorPhase,
    pub progress: f32,
    pub collision_source: Option<u32>,
    pub collision_enabled: bool,
    pub world_min: [f32; 3],
    pub world_max: [f32; 3],
    pub rest_world_min: [f32; 3],
    pub rest_world_max: [f32; 3],
}

impl Door {
    /// Evaluates the door's world affine transform at normalized eased progress `eased` in `0.0..=1.0`.
    pub fn affine_at(&self, eased: f32) -> Affine {
        let t = f64::from(eased.clamp(0.0, 1.0));
        let local_motion = match self.motion {
            DoorMotion::Hinged {
                pivot_local,
                axis_local,
                open_angle_rad,
            } => rotation_around_pivot(pivot_local, axis_local, f64::from(open_angle_rad) * t),
            DoorMotion::Slide { delta_local } => Affine {
                rows: Affine::IDENTITY.rows,
                translation: [
                    f64::from(delta_local[0]) * t,
                    f64::from(delta_local[1]) * t,
                    f64::from(delta_local[2]) * t,
                ],
            },
        };
        local_motion.then(&self.rest_affine)
    }

    /// Evaluates the door's column-major 4x4 engine world matrix at eased progress `eased`.
    pub fn world_matrix_at(&self, eased: f32) -> [[f32; 4]; 4] {
        self.affine_at(eased).to_engine().cols
    }

    /// Current column-major 4x4 engine world matrix using smoothstep easing of [`Self::progress`].
    pub fn current_world_matrix(&self) -> [[f32; 4]; 4] {
        self.world_matrix_at(smoothstep(self.progress))
    }

    /// Interaction prompt shown when the player aims at this door.
    pub fn prompt_text(&self) -> String {
        if self.phase.is_open_or_opening() {
            format!("[E] Close {}", self.display_name)
        } else {
            format!("[E] Open {}", self.display_name)
        }
    }

    fn refresh_world_bounds(&mut self, affine: &Affine) {
        let (wmin, wmax) = transform_aabb(self.local_min, self.local_max, affine);
        self.world_min = wmin;
        self.world_max = wmax;
    }
}

/// Interactive door controller state owned by [`crate::play::PlayWorld`].
#[derive(Debug, Clone, Default)]
pub struct DoorsState {
    doors: Vec<Door>,
    aimed: Option<usize>,
    active_prompt: Option<String>,
}

impl DoorsState {
    /// Empty controller (zero interactive doors).
    pub fn empty() -> Self {
        Self::default()
    }

    /// Discovers interactive door `Engine.InterpActor` placements from `scene` and maps each to its optional
    /// collision source in `collision` (**UNVERIFIED** host heuristic).
    pub fn from_scene(scene: &Scene, collision: &LevelCollision) -> Self {
        let mut doors = Vec::new();
        for (&key, placement) in scene.placements.iter() {
            if let Some(door) = build_door(scene, collision, key, placement) {
                doors.push(door);
            }
        }
        Self {
            doors,
            aimed: None,
            active_prompt: None,
        }
    }

    /// Constructs a controller from a caller-provided list of doors (for unit tests).
    pub fn from_doors(doors: Vec<Door>) -> Self {
        Self {
            doors,
            aimed: None,
            active_prompt: None,
        }
    }

    pub fn len(&self) -> usize {
        self.doors.len()
    }

    pub fn is_empty(&self) -> bool {
        self.doors.is_empty()
    }

    pub fn doors(&self) -> &[Door] {
        &self.doors
    }

    pub fn aimed_index(&self) -> Option<usize> {
        self.aimed
    }

    pub fn aimed_door(&self) -> Option<&Door> {
        self.aimed.and_then(|idx| self.doors.get(idx))
    }

    pub fn active_prompt(&self) -> Option<&str> {
        self.active_prompt.as_deref()
    }

    /// Updates which door the player is aiming at from `eye` along `rotation` within [`DOOR_INTERACT_DISTANCE`],
    /// rejecting doors occluded by solid walls in `world`. Returns the active prompt string (if any).
    pub fn update_aim(&mut self, world: &CollisionWorld, eye: V3, rotation: Rotator) -> Option<String> {
        if self.doors.is_empty() || !eye.iter().all(|c| c.is_finite()) {
            self.aimed = None;
            self.active_prompt = None;
            return None;
        }
        let [fwd, _, _] = rotator_axes(rotation);
        let mut best_ray: Option<(f64, usize)> = None;
        let mut best_cone: Option<(f64, usize)> = None;

        for (idx, door) in self.doors.iter().enumerate() {
            if !door.world_min.iter().all(|c| c.is_finite())
                || !door.world_max.iter().all(|c| c.is_finite())
            {
                continue;
            }
            let min_b = [
                f64::from(door.world_min[0].min(door.world_max[0])),
                f64::from(door.world_min[1].min(door.world_max[1])),
                f64::from(door.world_min[2].min(door.world_max[2])),
            ];
            let max_b = [
                f64::from(door.world_min[0].max(door.world_max[0])),
                f64::from(door.world_min[1].max(door.world_max[1])),
                f64::from(door.world_min[2].max(door.world_max[2])),
            ];
            let pad = AIM_AABB_PAD;
            let lo = [min_b[0] - pad, min_b[1] - pad, min_b[2] - pad];
            let hi = [max_b[0] + pad, max_b[1] + pad, max_b[2] + pad];
            let center = [
                0.5 * (min_b[0] + max_b[0]),
                0.5 * (min_b[1] + max_b[1]),
                0.5 * (min_b[2] + max_b[2]),
            ];

            if let Some(dist) = ray_aabb_distance(eye, fwd, lo, hi, DOOR_INTERACT_DISTANCE) {
                // When standing inside the padded AABB (`dist == 0`), require facing roughly toward the door center
                // so facing away from an adjacent door does not steal aim from another door ahead.
                let inside_ok = if dist <= 1e-4 {
                    let to_c = [center[0] - eye[0], center[1] - eye[1], center[2] - eye[2]];
                    let len_sq = to_c[0] * to_c[0] + to_c[1] * to_c[1] + to_c[2] * to_c[2];
                    len_sq <= 1e-6
                        || (to_c[0] * fwd[0] + to_c[1] * fwd[1] + to_c[2] * fwd[2]) / sqrt_f64(len_sq) > 0.25
                } else {
                    true
                };
                if inside_ok {
                    let target_pt = if dist > 1e-4 {
                        [eye[0] + fwd[0] * dist, eye[1] + fwd[1] * dist, eye[2] + fwd[2] * dist]
                    } else {
                        center
                    };
                    if !is_occluded_by_wall(world, eye, target_pt, door.collision_source)
                        && best_ray.is_none_or(|(best_d, _)| dist < best_d)
                    {
                        best_ray = Some((dist, idx));
                    }
                    continue;
                }
            }

            // Soft cone fallback against the closest point on the door's world AABB.
            let closest = [
                eye[0].clamp(min_b[0], max_b[0]),
                eye[1].clamp(min_b[1], max_b[1]),
                eye[2].clamp(min_b[2], max_b[2]),
            ];
            let dx = closest[0] - eye[0];
            let dy = closest[1] - eye[1];
            let dz = closest[2] - eye[2];
            let dist_sq = dx * dx + dy * dy + dz * dz;
            if dist_sq <= DOOR_INTERACT_DISTANCE * DOOR_INTERACT_DISTANCE && dist_sq > 1e-6 {
                let dist = sqrt_f64(dist_sq);
                let cos_angle = (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist;
                if cos_angle >= AIM_CONE_COS_MIN
                    && !is_occluded_by_wall(world, eye, closest, door.collision_source)
                    && best_cone.is_none_or(|(best_d, _)| dist < best_d)
                {
                    best_cone = Some((dist, idx));
                }
            }
        }

        let winner = best_ray.or(best_cone).map(|(_, idx)| idx);
        self.aimed = winner;
        self.active_prompt = winner.map(|idx| self.doors[idx].prompt_text());
        self.active_prompt.clone()
    }

    /// Toggles the currently aimed door between opening and closing, returning the audio cue if a door toggled.
    pub fn toggle_aimed(&mut self) -> Option<DoorAudioCue> {
        let idx = self.aimed?;
        self.toggle_index(idx)
    }

    /// Toggles door `idx` between opening and closing, returning the audio cue emitted.
    pub fn toggle_index(&mut self, idx: usize) -> Option<DoorAudioCue> {
        let door = self.doors.get_mut(idx)?;
        let cue = match door.phase {
            DoorPhase::Closed | DoorPhase::Closing(_) => {
                door.phase = DoorPhase::Opening(door.progress);
                DoorAudioCue::Open
            }
            DoorPhase::Open | DoorPhase::Opening(_) => {
                door.phase = DoorPhase::Closing(door.progress);
                DoorAudioCue::Close
            }
        };
        if self.aimed == Some(idx) {
            self.active_prompt = Some(door.prompt_text());
        }
        Some(cue)
    }

    /// Advances all animating doors by `dt` seconds and resolves collision toggling safely against the player's
    /// location and shape (never re-enabling collision while the player overlaps the closed doorway bounds).
    pub fn step(&mut self, dt: f32, player_location: V3, player_shape: &Shape) -> Vec<DoorTransformUpdate> {
        if self.doors.is_empty() || !dt.is_finite() || dt <= 0.0 {
            return Vec::new();
        }
        let mut updates = Vec::new();
        for door in &mut self.doors {
            let duration = if door.travel_seconds.is_finite() && door.travel_seconds > 1e-4 {
                door.travel_seconds
            } else {
                DEFAULT_DOOR_TRAVEL_SECONDS
            };
            let delta = dt / duration;
            let mut moved = false;

            match door.phase {
                DoorPhase::Opening(p) => {
                    let next = (p + delta).min(1.0);
                    door.progress = next;
                    door.phase = if next >= 1.0 {
                        DoorPhase::Open
                    } else {
                        DoorPhase::Opening(next)
                    };
                    moved = true;
                }
                DoorPhase::Closing(p) => {
                    let next = (p - delta).max(0.0);
                    door.progress = next;
                    door.phase = if next <= 0.0 {
                        DoorPhase::Closed
                    } else {
                        DoorPhase::Closing(next)
                    };
                    moved = true;
                }
                DoorPhase::Open | DoorPhase::Closed => {}
            }

            let want_collision = if door.progress >= COLLISION_OPEN_THRESHOLD {
                false
            } else if door.collision_enabled {
                true
            } else {
                // Re-enable collision below the threshold only once the player clears the closed doorway box.
                !player_overlaps_aabb(
                    player_location,
                    player_shape,
                    door.rest_world_min,
                    door.rest_world_max,
                )
            };

            let collision_changed = want_collision != door.collision_enabled;
            if collision_changed {
                door.collision_enabled = want_collision;
            }

            if moved || collision_changed {
                let affine = door.affine_at(smoothstep(door.progress));
                if moved {
                    door.refresh_world_bounds(&affine);
                }
                updates.push(DoorTransformUpdate {
                    key: door.key,
                    world_matrix: affine.to_engine().cols,
                    collision_source: door.collision_source,
                    collision_enabled: door.collision_enabled,
                });
            }
        }
        if let Some(idx) = self.aimed
            && let Some(door) = self.doors.get(idx)
        {
            self.active_prompt = Some(door.prompt_text());
        }
        updates
    }
}

/// Smoothstep cubic ease `t^2 * (3 - 2t)` clamped to `0..=1` (non-finite inputs map to `0.0`).
pub fn smoothstep(t: f32) -> f32 {
    if !t.is_finite() {
        return 0.0;
    }
    let x = t.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// Heuristic check: is `placement` an interactive door `Engine.InterpActor`? (**UNVERIFIED** host heuristic).
pub fn is_door_candidate(placement: &Placement) -> bool {
    if placement.owner_class != "Engine.InterpActor" || placement.is_hidden() {
        return false;
    }
    let mesh_lower = placement.mesh.to_ascii_lowercase();
    let path_lower = placement.path.to_ascii_lowercase();

    // Exclusions: giant sky/ship/windmill/fan/sign/light/crane/elevator/prop movers.
    const EXCLUDE: [&str; 17] = [
        "windmill",
        "fan",
        "blade",
        "sign",
        "light",
        "lamp",
        "sky",
        "ship",
        "barge",
        "dropship",
        "crane",
        "wheel",
        "propeller",
        "rotor",
        "radar",
        "antenna",
        "frame",
    ];
    let mesh_short = mesh_lower.rsplit('.').next().unwrap_or(&mesh_lower);
    if EXCLUDE
        .iter()
        .any(|kw| mesh_short.contains(kw) || path_lower.contains(kw))
    {
        return false;
    }

    const INCLUDE: [&str; 7] = [
        "door",
        "gate",
        "hatch",
        "shutter",
        "vault",
        "garage",
        "rollup",
    ];
    INCLUDE
        .iter()
        .any(|kw| mesh_lower.contains(kw) || path_lower.contains(kw))
}

fn build_door(
    scene: &Scene,
    collision: &LevelCollision,
    key: ExportKey,
    placement: &Placement,
) -> Option<Door> {
    if !is_door_candidate(placement) {
        return None;
    }
    let rest_affine = world_affine(&placement.pose)?;
    let (local_min, local_max) = mesh_local_bounds(scene, &placement.mesh)?;
    let (rest_world_min, rest_world_max) = transform_aabb(local_min, local_max, &rest_affine);

    let ext_x = f64::from(rest_world_max[0] - rest_world_min[0]);
    let ext_y = f64::from(rest_world_max[1] - rest_world_min[1]);
    let ext_z = f64::from(rest_world_max[2] - rest_world_min[2]);
    let max_ext = ext_x.max(ext_y).max(ext_z);
    if !max_ext.is_finite() || !(MIN_DOOR_WORLD_EXTENT..=MAX_DOOR_WORLD_EXTENT).contains(&max_ext) {
        return None;
    }

    let motion = infer_door_motion(&placement.mesh, local_min, local_max, &rest_affine);
    let display_name = derive_door_display_name(&placement.mesh);
    let collision_source = collision.placement_source(&key);

    Some(Door {
        key,
        path: placement.path.clone(),
        mesh: placement.mesh.clone(),
        display_name,
        rest_affine,
        local_min,
        local_max,
        motion,
        travel_seconds: DEFAULT_DOOR_TRAVEL_SECONDS,
        phase: DoorPhase::Closed,
        progress: 0.0,
        collision_source,
        collision_enabled: true,
        world_min: rest_world_min,
        world_max: rest_world_max,
        rest_world_min,
        rest_world_max,
    })
}

/// Derives a clean player-facing name from a door mesh path (e.g. `"Garage Door"`, `"Gate"`, `"Door"`).
pub fn derive_door_display_name(mesh: &str) -> String {
    let lower = mesh.to_ascii_lowercase();
    if lower.contains("garage") || lower.contains("rollup") {
        "Garage Door".to_string()
    } else if lower.contains("cellbars") || lower.contains("cell_bars") {
        "Cell Gate".to_string()
    } else if lower.contains("shutter") {
        "Shutter".to_string()
    } else if lower.contains("hatch") {
        "Hatch".to_string()
    } else if lower.contains("vault") {
        "Vault Door".to_string()
    } else if lower.contains("gate") {
        "Gate".to_string()
    } else {
        "Door".to_string()
    }
}

/// Chooses vertical slide, horizontal slide, or hinged swing from the mesh name and local bounds
/// (**UNVERIFIED** host stand-in).
pub fn infer_door_motion(
    mesh: &str,
    local_min: [f32; 3],
    local_max: [f32; 3],
    rest_affine: &Affine,
) -> DoorMotion {
    let lower = mesh.to_ascii_lowercase();
    let dx = (local_max[0] - local_min[0]).abs();
    let dy = (local_max[1] - local_min[1]).abs();
    let dz = (local_max[2] - local_min[2]).abs();

    // Vertical-slide doors: shutters, garages, rollups, hatches, blast doors.
    let vertical_keyword = lower.contains("garage")
        || lower.contains("rollup")
        || lower.contains("shutter")
        || lower.contains("hatch")
        || lower.contains("blast");
    if vertical_keyword {
        // Slide upward along the local axis most aligned with world +Z by ~88% of its span along that axis.
        let (up_axis, sign, span) = local_up_axis(rest_affine, [dx, dy, dz]);
        let mut delta_local = [0.0f32; 3];
        delta_local[up_axis] = sign * span * 0.88;
        return DoorMotion::Slide { delta_local };
    }

    let (up_axis, sign, _) = local_up_axis(rest_affine, [dx, dy, dz]);
    let horiz: [usize; 2] = match up_axis {
        0 => [1, 2],
        1 => [0, 2],
        _ => [0, 1],
    };
    let width_axis = if (local_max[horiz[0]] - local_min[horiz[0]]).abs()
        >= (local_max[horiz[1]] - local_min[horiz[1]]).abs()
    {
        horiz[0]
    } else {
        horiz[1]
    };
    let thick_axis = if width_axis == horiz[0] { horiz[1] } else { horiz[0] };

    // Horizontal sliding doors (e.g., sliding cell bars): slide laterally along the wider horizontal axis.
    if lower.contains("sliding") || lower.contains("slide") {
        let w_min = local_min[width_axis];
        let w_max = local_max[width_axis];
        let span = (w_max - w_min).abs();
        let dir = if w_min.abs() > w_max.abs() { 1.0 } else { -1.0 };
        let mut delta_local = [0.0f32; 3];
        delta_local[width_axis] = dir * span * 0.88;
        return DoorMotion::Slide { delta_local };
    }

    // Hinged door: rotate around the local up axis through the hinge edge.
    let mut axis_local = [0.0f32; 3];
    axis_local[up_axis] = sign;

    let w_min = local_min[width_axis];
    let w_max = local_max[width_axis];
    let width = (w_max - w_min).abs().max(1.0);
    let mut pivot_local = [0.0f32; 3];
    // If local origin is already close to one width edge (UE3 convention for hinged doors), hinge right at 0.
    if w_min.abs() <= width * 0.15 || w_max.abs() <= width * 0.15 {
        pivot_local[width_axis] = 0.0;
    } else {
        pivot_local[width_axis] = w_min;
    }
    pivot_local[thick_axis] = 0.5 * (local_min[thick_axis] + local_max[thick_axis]);
    pivot_local[up_axis] = 0.5 * (local_min[up_axis] + local_max[up_axis]);

    DoorMotion::Hinged {
        pivot_local,
        axis_local,
        open_angle_rad: DEFAULT_HINGE_OPEN_RAD,
    }
}

/// Finds which local axis `(0=X, 1=Y, 2=Z)` aligns most closely with world `+Z`, its sign (`+1` or `-1`),
/// and the local bounding extent along that axis.
fn local_up_axis(rest_affine: &Affine, extents: [f32; 3]) -> (usize, f32, f32) {
    let mut best_axis = 2usize;
    let mut best_abs_z = -1.0f64;
    let mut best_sign = 1.0f32;
    for axis in 0..3 {
        let mut unit = [0.0f64; 3];
        unit[axis] = 1.0;
        let world_dir = rest_affine.direction(unit);
        let len_sq = world_dir[0] * world_dir[0] + world_dir[1] * world_dir[1] + world_dir[2] * world_dir[2];
        if len_sq <= 1e-12 {
            continue;
        }
        let z_proj = world_dir[2] / sqrt_f64(len_sq);
        if z_proj.abs() > best_abs_z {
            best_abs_z = z_proj.abs();
            best_axis = axis;
            best_sign = if z_proj < 0.0 { -1.0 } else { 1.0 };
        }
    }
    (best_axis, best_sign, extents[best_axis])
}

/// Computes local-space LOD 0 vertex bounding box `(min, max)` for `mesh` in `scene`.
pub fn mesh_local_bounds(scene: &Scene, mesh: &str) -> Option<([f32; 3], [f32; 3])> {
    let scene_mesh = scene.meshes.get(mesh)?;
    let MeshStatus::Decoded(asset) = &scene_mesh.status else {
        return None;
    };
    let lod = asset.lods.first()?;
    if lod.vertices.is_empty() {
        return None;
    }
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for v in &lod.vertices {
        if !v.position.iter().all(|c| c.is_finite()) {
            continue;
        }
        for k in 0..3 {
            lo[k] = lo[k].min(v.position[k]);
            hi[k] = hi[k].max(v.position[k]);
        }
    }
    if lo.iter().chain(&hi).all(|c| c.is_finite()) {
        Some((lo, hi))
    } else {
        None
    }
}

/// Transforms all 8 corners of `local_min..local_max` through `affine` and returns the world AABB.
pub fn transform_aabb(local_min: [f32; 3], local_max: [f32; 3], affine: &Affine) -> ([f32; 3], [f32; 3]) {
    let mut wmin = [f64::INFINITY; 3];
    let mut wmax = [f64::NEG_INFINITY; 3];
    for i in 0..8 {
        let p = [
            f64::from(if i & 1 == 0 { local_min[0] } else { local_max[0] }),
            f64::from(if i & 2 == 0 { local_min[1] } else { local_max[1] }),
            f64::from(if i & 4 == 0 { local_min[2] } else { local_max[2] }),
        ];
        let wp = affine.point(p);
        for k in 0..3 {
            wmin[k] = wmin[k].min(wp[k]);
            wmax[k] = wmax[k].max(wp[k]);
        }
    }
    (
        [wmin[0] as f32, wmin[1] as f32, wmin[2] as f32],
        [wmax[0] as f32, wmax[1] as f32, wmax[2] as f32],
    )
}

/// Row-vector affine transform for rotating around `pivot` about `axis` by `angle_rad` (Rodrigues formula).
fn rotation_around_pivot(pivot: [f32; 3], axis: [f32; 3], angle_rad: f64) -> Affine {
    let ax = [f64::from(axis[0]), f64::from(axis[1]), f64::from(axis[2])];
    let len = sqrt_f64(ax[0] * ax[0] + ax[1] * ax[1] + ax[2] * ax[2]);
    if !len.is_finite() || len <= 1e-9 || !angle_rad.is_finite() {
        return Affine::IDENTITY;
    }
    let ux = ax[0] / len;
    let uy = ax[1] / len;
    let uz = ax[2] / len;
    let c = cos_f64(angle_rad);
    let s = sin_f64(angle_rad);
    let omc = 1.0 - c;

    // Column-vector Rodrigues matrix R; row-vector `p * rows` uses R^T.
    // Standard right-handed rotation around u:
    // R = [ c + ux^2(1-c),      ux*uy(1-c) - uz*s,  ux*uz(1-c) + uy*s ]
    //     [ uy*ux(1-c) + uz*s,  c + uy^2(1-c),      uy*uz(1-c) - ux*s ]
    //     [ uz*ux(1-c) - uy*s,  uz*uy(1-c) + ux*s,  c + uz^2(1-c)     ]
    // Rows of `Affine` are the images of basis vectors (1,0,0), (0,1,0), (0,0,1), i.e., columns of R:
    let rows = [
        [c + ux * ux * omc, uy * ux * omc + uz * s, uz * ux * omc - uy * s],
        [ux * uy * omc - uz * s, c + uy * uy * omc, uz * uy * omc + ux * s],
        [ux * uz * omc + uy * s, uy * uz * omc - ux * s, c + uz * uz * omc],
    ];
    let p = [f64::from(pivot[0]), f64::from(pivot[1]), f64::from(pivot[2])];
    if !p.iter().all(|c| c.is_finite()) {
        return Affine {
            rows: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            translation: [0.0; 3],
        };
    }
    let rot_only = Affine {
        rows,
        translation: [0.0; 3],
    };
    let rp = rot_only.direction(p);
    Affine {
        rows,
        translation: [p[0] - rp[0], p[1] - rp[1], p[2] - rp[2]],
    }
}

/// True when a solid wall brush (not belonging to `door_source`) blocks the ray from `eye` to `target`.
fn is_occluded_by_wall(
    world: &CollisionWorld,
    eye: V3,
    target: V3,
    door_source: Option<u32>,
) -> bool {
    const RAY_SHAPE: Shape = Shape::Cylinder {
        radius: 0.0,
        half_height: 0.0,
    };
    let hit = world.trace(&RAY_SHAPE, eye, target);
    let Some(brush_idx) = hit.brush else {
        return false;
    };
    if hit.fraction >= 0.98 {
        return false;
    }
    let Some(brush) = world.brushes().get(brush_idx as usize) else {
        return false;
    };
    door_source != Some(brush.source)
}

/// Ray-vs-AABB slab intersection distance in `[0.0, max_dist]`.
fn ray_aabb_distance(origin: V3, dir: V3, lo: V3, hi: V3, max_dist: f64) -> Option<f64> {
    let mut t_min = 0.0f64;
    let mut t_max = max_dist;
    for k in 0..3 {
        if dir[k].abs() <= 1e-12 {
            if origin[k] < lo[k] || origin[k] > hi[k] {
                return None;
            }
        } else {
            let inv = 1.0 / dir[k];
            let mut t1 = (lo[k] - origin[k]) * inv;
            let mut t2 = (hi[k] - origin[k]) * inv;
            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            t_min = t_min.max(t1);
            t_max = t_max.min(t2);
            if t_min > t_max {
                return None;
            }
        }
    }
    (t_min <= max_dist && t_max >= 0.0).then_some(t_min.max(0.0))
}

/// True when the player's collision box (expanded by a small safety margin) overlaps `lo..hi`.
fn player_overlaps_aabb(player_location: V3, shape: &Shape, lo: [f32; 3], hi: [f32; 3]) -> bool {
    let ext = shape.extent();
    const MARGIN: f64 = 6.0;
    for k in 0..3 {
        let p_lo = player_location[k] - ext[k] - MARGIN;
        let p_hi = player_location[k] + ext[k] + MARGIN;
        if p_hi < f64::from(lo[k]) || p_lo > f64::from(hi[k]) {
            return false;
        }
    }
    true
}

// `DoorTransformUpdate` and `DoorAudioCue` cross the `Send` snapshot boundary (decision D18).
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<DoorMotion>();
    is_send::<DoorPhase>();
    is_send::<DoorAudioCue>();
    is_send::<DoorTransformUpdate>();
    is_send::<Door>();
    is_send::<DoorsState>();
};

#[cfg(test)]
mod tests;
